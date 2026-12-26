# Copyright 2026 Graft Contributors
# SPDX-License-Identifier: Apache-2.0
#
# Bundles the `herdr-core` (`hc.exe`) sidecar binary into a Windows release staging directory.
# Usage:
#   pwsh -File scripts/bundle-herdr-core.ps1 -OutDir dist/stage

param(
    [Parameter(Mandatory = $true)]
    [string]$OutDir,

    [string]$LocalPath = $env:GRAFT_HC_PATH,

    [switch]$Optional
)

$ErrorActionPreference = "Stop"

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$dest = Join-Path $OutDir "hc.exe"

function Test-HcBinary([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        return $false
    }
    try {
        $ver = & $Path --version 2>$null
        if ($LASTEXITCODE -eq 0 -and -not [string]::IsNullOrWhiteSpace($ver)) {
            Write-Host "[bundle-herdr-core] Bundled hc.exe ($($ver.Trim())) -> $dest"
            return $true
        }
    } catch {
        return $false
    }
    return $false
}

# 1. Reuse explicit local binary if provided
if (-not [string]::IsNullOrWhiteSpace($LocalPath) -and (Test-Path -LiteralPath $LocalPath -PathType Leaf)) {
    Copy-Item -LiteralPath $LocalPath -Destination $dest -Force
    if (Test-HcBinary $dest) { exit 0 }
}

# 2. Download via official herdr-core Windows installer into an isolated staging dir
$tmpRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("graft-hc-bundle-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $tmpRoot | Out-Null

try {
    $prevInstallDir = $env:HERDR_INSTALL_DIR
    $prevUserProfile = $env:USERPROFILE
    try {
        $env:HERDR_INSTALL_DIR = $tmpRoot
        $scriptText = Invoke-RestMethod -Uri "https://releases.herdr.dev/core/install.ps1" -UseBasicParsing
        $scriptFile = Join-Path $tmpRoot "install.ps1"
        Set-Content -LiteralPath $scriptFile -Value $scriptText -Encoding UTF8
        & pwsh -NoProfile -ExecutionPolicy Bypass -File $scriptFile | Out-Null
    } finally {
        $env:HERDR_INSTALL_DIR = $prevInstallDir
        $env:USERPROFILE = $prevUserProfile
    }

    $candidates = @(
        (Join-Path $tmpRoot "hc.exe"),
        (Join-Path $tmpRoot "bin\hc.exe"),
        (Join-Path $env:LOCALAPPDATA "herdr-core\hc.exe"),
        (Join-Path $env:USERPROFILE ".local\bin\hc.exe")
    )
    $found = $candidates | Where-Object { $_ -and (Test-Path -LiteralPath $_ -PathType Leaf) } | Select-Object -First 1
    if (-not $found) {
        $cmd = Get-Command hc -ErrorAction SilentlyContinue
        if ($cmd) { $found = $cmd.Source }
    }

    if ($found) {
        Copy-Item -LiteralPath $found -Destination $dest -Force
        if (Test-HcBinary $dest) { exit 0 }
    }

    throw "hc.exe was not found after running the official herdr-core installer."
} catch {
    if ($Optional) {
        Write-Warning "[bundle-herdr-core] Skipping hc.exe sidecar: $($_.Exception.Message)"
        exit 0
    }
    throw
} finally {
    if (Test-Path -LiteralPath $tmpRoot) {
        Remove-Item -LiteralPath $tmpRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
}
