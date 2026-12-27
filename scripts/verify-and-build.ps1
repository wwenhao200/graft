# Copyright 2026 Graft Contributors
# SPDX-License-Identifier: Apache-2.0
# Fast multi-threaded verification + release build + Windows zip packaging script for Graft

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $RepoRoot

$Jobs = [Math]::Max(4, [int]($env:NUMBER_OF_PROCESSORS))
$env:CARGO_BUILD_JOBS = "$Jobs"
$env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS = "16"
$env:CARGO_PROFILE_RELEASE_LTO = "off"
$env:CARGO_PROFILE_RELEASE_INCREMENTAL = "true"

$TotalTimer = [System.Diagnostics.Stopwatch]::StartNew()

function Run-Step {
    param(
        [string]$Label,
        [scriptblock]$Action
    )
    Write-Host "`n==> $Label" -ForegroundColor Cyan
    $StepTimer = [System.Diagnostics.Stopwatch]::StartNew()
    & $Action
    if ($LASTEXITCODE -ne 0) {
        Write-Host "FAILED: $Label (exit code $LASTEXITCODE)" -ForegroundColor Red
        exit $LASTEXITCODE
    }
    $StepTimer.Stop()
    Write-Host ("    OK ({0:N1}s)" -f $StepTimer.Elapsed.TotalSeconds) -ForegroundColor DarkGreen
}

Write-Host "Graft Verify & Build (jobs=$Jobs, codegen-units=16, lto=off, incremental=true)" -ForegroundColor Yellow

Run-Step "1/10 cargo fmt --all" {
    cargo fmt --all
}

Run-Step "2/10 cargo clippy (workspace)" {
    cargo clippy -j $Jobs --workspace --all-targets -- -D warnings
}

Run-Step "3/10 cargo clippy (gui)" {
    cargo clippy -j $Jobs -p graft-app --features gui --all-targets -- -D warnings
}

Run-Step "4/10 Commit panel performance & memory regression gate (L1 + static, fail-fast)" {
    cargo test -j $Jobs -p graft-app --features gui commit_panel_10k_perf_and_memory_budget_regression_guard
    if ($LASTEXITCODE -ne 0) { return }
    cargo test -j $Jobs -p graft-app --features gui ui_and_gpui_safety_guardrails
}

Run-Step "5/10 Live L3 GPUI Commit perf + UI verification (fail-fast)" {
    cargo run -j $Jobs -p graft-app --features gui -- --verify-ui
}

Run-Step "6/10 cargo test (workspace)" {
    cargo test -j $Jobs --workspace
}

Run-Step "7/10 cargo test (ui-shell + app gui)" {
    cargo test -j $Jobs -p graft-ui-shell --features gui
    if ($LASTEXITCODE -ne 0) { return }
    cargo test -j $Jobs -p graft-app --features gui
}

Run-Step "8/10 cargo build --release (gui, $Jobs threads)" {
    cargo build --release -j $Jobs -p graft-app --features gui
}

Run-Step "9/10 Stage dist\graft.exe + hc.exe sidecar & run --smoke-test" {
    New-Item -ItemType Directory -Force -Path "dist" | Out-Null
    Copy-Item -Force "target\release\graft.exe" "dist\graft.exe"
    & "$PSScriptRoot\bundle-herdr-core.ps1" -OutDir "dist" -Optional
    & ".\dist\graft.exe" --smoke-test
}

Run-Step "10/10 Package dist\graft-windows-x86_64.zip" {
    $stage = "dist\stage"
    if (Test-Path -LiteralPath $stage) {
        Remove-Item -Recurse -Force $stage
    }
    New-Item -ItemType Directory -Force -Path $stage | Out-Null
    Copy-Item -Force "dist\graft.exe" "$stage\graft.exe"
    if (Test-Path -LiteralPath "dist\hc.exe") {
        Copy-Item -Force "dist\hc.exe" "$stage\hc.exe"
    }
    Copy-Item -Force "LICENSE", "NOTICE", "README.md" "$stage\"

    $archive = "dist\graft-windows-x86_64.zip"
    if (Test-Path -LiteralPath $archive) {
        Remove-Item -Force $archive
    }
    Compress-Archive -Path "$stage\*" -DestinationPath $archive -Force
    Remove-Item -Recurse -Force $stage

    $sizeMb = [Math]::Round((Get-Item -LiteralPath $archive).Length / 1MB, 2)
    Write-Host "    Archive ready: $archive ($sizeMb MB)" -ForegroundColor DarkGreen
}

$TotalTimer.Stop()
Write-Host ("`nALL CHECKS, BUILD & PACKAGE PASSED in {0:N1}s -> dist\graft-windows-x86_64.zip" -f $TotalTimer.Elapsed.TotalSeconds) -ForegroundColor Green
