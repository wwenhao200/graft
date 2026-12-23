# Copyright 2026 Graft Contributors
# SPDX-License-Identifier: Apache-2.0
# Unified verification gate for Graft (Windows PowerShell 7+)

$ErrorActionPreference = "Stop"

Write-Host "==> 1/5 i18n parity check" -ForegroundColor Cyan
python scripts/check-i18n.py
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "==> 2/5 cargo fmt --check" -ForegroundColor Cyan
cargo fmt --all -- --check
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "==> 3/5 cargo clippy -D warnings" -ForegroundColor Cyan
cargo clippy --workspace --all-targets -- -D warnings
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "==> 4/5 cargo test --workspace" -ForegroundColor Cyan
cargo test --workspace
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "==> 5/5 graft --smoke-test" -ForegroundColor Cyan
cargo run -p graft-app -- --smoke-test
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "ALL GRAFT CHECKS PASSED" -ForegroundColor Green
