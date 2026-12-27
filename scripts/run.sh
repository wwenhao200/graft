#!/usr/bin/env bash
# Copyright 2026 Graft Contributors
# SPDX-License-Identifier: Apache-2.0
#
# Build and launch Graft on macOS/Linux.
# Usage:
#   ./scripts/run.sh              # Build debug and launch (stops previous instance)
#   ./scripts/run.sh --release    # Build release and launch
#   ./scripts/run.sh --verify     # Run fmt/i18n/clippy/test before building and launching
#   ./scripts/run.sh --no-build   # Launch existing binary without rebuilding
#   ./scripts/run.sh -- <args>    # Forward extra arguments to graft

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
cd "${REPO_ROOT}"

if ! command -v cargo >/dev/null 2>&1 && [[ -d "${HOME}/.cargo/bin" ]]; then
  export PATH="${HOME}/.cargo/bin:${PATH}"
fi

PROFILE="debug"
VERIFY=0
NO_BUILD=0
EXTRA_ARGS=()

while [[ $# -gt 0 ]]; do
  case "$1" in
    -r|--release)
      PROFILE="release"
      shift
      ;;
    -v|--verify)
      VERIFY=1
      shift
      ;;
    --no-build)
      NO_BUILD=1
      shift
      ;;
    -h|--help)
      sed -n '4,11p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    --)
      shift
      EXTRA_ARGS+=("$@")
      break
      ;;
    *)
      EXTRA_ARGS+=("$1")
      shift
      ;;
  esac
done

if [[ "${VERIFY}" -eq 1 ]]; then
  echo "==> Running checks (fmt, i18n, clippy, test)..."
  cargo fmt --all -- --check
  python3 scripts/check-i18n.py
  cargo clippy --workspace --all-targets --all-features -- -D warnings
  cargo test --workspace --all-features
fi

BIN_PATH="${REPO_ROOT}/target/${PROFILE}/graft"

if [[ "${NO_BUILD}" -eq 0 ]]; then
  echo "==> Building graft (${PROFILE})..."
  if [[ "${PROFILE}" == "release" ]]; then
    cargo build --release --bin graft --all-features
  else
    cargo build --bin graft --all-features
  fi
fi

if [[ ! -x "${BIN_PATH}" ]]; then
  echo "Error: binary not found at ${BIN_PATH}. Run without --no-build first." >&2
  exit 1
fi

# Stop any previously running dev instance of the same binary before launching.
pkill -f "${BIN_PATH}" 2>/dev/null || true

echo "==> Launching ${BIN_PATH}..."
if [[ ${#EXTRA_ARGS[@]} -gt 0 ]]; then
  exec "${BIN_PATH}" "${EXTRA_ARGS[@]}"
else
  exec "${BIN_PATH}"
fi
