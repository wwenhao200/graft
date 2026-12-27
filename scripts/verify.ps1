# Copyright 2026 Graft Contributors
# SPDX-License-Identifier: Apache-2.0
# Unified verification gate for Graft (Windows PowerShell)

$ErrorActionPreference = "Stop"

Write-Host "==> 1/7 i18n parity check" -ForegroundColor Cyan
python scripts/check-i18n.py
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "==> 2/7 cargo fmt --check" -ForegroundColor Cyan
cargo fmt --all -- --check
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "==> 3/7 cargo clippy -D warnings (workspace + gui)" -ForegroundColor Cyan
cargo clippy --workspace --all-targets -- -D warnings
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo clippy --workspace --all-targets --all-features -- -D warnings
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "==> 4/7 Commit panel performance & memory regression gate (L1 + static, fail-fast)" -ForegroundColor Cyan
cargo test -p graft-app --features gui commit_panel_10k_perf_and_memory_budget_regression_guard
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test -p graft-app --features gui ui_and_gpui_safety_guardrails
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "==> 5/7 Live L3 GPUI Commit perf + UI verification (fail-fast)" -ForegroundColor Cyan
cargo run -p graft-app --features gui -- --verify-ui
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "==> 6/7 cargo test --workspace + gui" -ForegroundColor Cyan
cargo test --workspace
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test -p graft-app --features gui
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "==> 7/7 graft --smoke-test" -ForegroundColor Cyan
cargo run -p graft-app --features gui -- --smoke-test
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "ALL GRAFT CHECKS PASSED" -ForegroundColor Green
