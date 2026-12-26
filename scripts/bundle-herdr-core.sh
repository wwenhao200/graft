#!/usr/bin/env bash
# Copyright 2026 Graft Contributors
# SPDX-License-Identifier: Apache-2.0
#
# Bundles the `herdr-core` (`hc`) sidecar binary into a macOS `.app` or staging directory.
# Usage:
#   bash scripts/bundle-herdr-core.sh dist/stage/Graft.app/Contents/MacOS [--optional] [--force]

set -euo pipefail

if [[ $# -lt 1 ]]; then
  echo "Usage: $0 <out_dir> [--optional] [--force]" >&2
  exit 1
fi

OUT_DIR="$1"
shift
OPTIONAL=0
FORCE=0
for arg in "$@"; do
  case "$arg" in
    --optional) OPTIONAL=1 ;;
    --force) FORCE=1 ;;
    *)
      echo "Unknown option: $arg" >&2
      exit 1
      ;;
  esac
done

mkdir -p "$OUT_DIR"
DEST="$OUT_DIR/hc"

verify_hc() {
  local bin="$1"
  if [[ -x "$bin" ]]; then
    if [[ "$(uname -s)" == "Darwin" ]]; then
      xattr -dr com.apple.quarantine "$bin" >/dev/null 2>&1 || true
      if command -v file >/dev/null 2>&1; then
        local arch_info
        arch_info="$(file "$bin" 2>/dev/null || true)"
        echo "[bundle-herdr-core] Mach-O info: $arch_info"
      fi
    fi
    local ver
    if ver="$("$bin" --version 2>/dev/null)" && [[ -n "$ver" ]]; then
      echo "[bundle-herdr-core] Bundled hc ($ver) -> $DEST"
      return 0
    fi
  fi
  return 1
}

# 0. Reuse existing valid sidecar in OUT_DIR unless --force is set
if [[ "$FORCE" -eq 0 ]] && verify_hc "$DEST"; then
  exit 0
fi

# 1. Reuse explicit local binary if provided
if [[ -n "${GRAFT_HC_PATH:-}" && -f "${GRAFT_HC_PATH}" ]]; then
  cp "${GRAFT_HC_PATH}" "$DEST"
  chmod +x "$DEST"
  if verify_hc "$DEST"; then
    exit 0
  fi
fi

# 2. Reuse already-installed hc on PATH if available
if EXISTING_HC="$(command -v hc 2>/dev/null || true)" && [[ -n "$EXISTING_HC" && -f "$EXISTING_HC" ]]; then
  cp "$EXISTING_HC" "$DEST"
  chmod +x "$DEST"
  if verify_hc "$DEST"; then
    exit 0
  fi
fi

# 3. Download via official herdr-core installer into an isolated temp HOME
TMP_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/graft-hc-bundle.XXXXXX")"
cleanup() {
  rm -rf "$TMP_ROOT"
}
trap cleanup EXIT

if HOME="$TMP_ROOT" HERDR_INSTALL_DIR="$TMP_ROOT/bin" \
  bash -c 'curl -fsSL https://releases.herdr.dev/core/install.sh | sh' >/dev/null 2>&1; then
  FOUND=""
  for candidate in \
    "$TMP_ROOT/bin/hc" \
    "$TMP_ROOT/.local/bin/hc" \
    "$TMP_ROOT/hc" \
    "$(command -v hc 2>/dev/null || true)"; do
    if [[ -n "$candidate" && -f "$candidate" ]]; then
      FOUND="$candidate"
      break
    fi
  done

  if [[ -n "$FOUND" ]]; then
    cp "$FOUND" "$DEST"
    chmod +x "$DEST"
    if verify_hc "$DEST"; then
      exit 0
    fi
  fi
fi

if [[ "$OPTIONAL" -eq 1 ]]; then
  echo "[bundle-herdr-core] Warning: skipping hc sidecar (installer unavailable)." >&2
  exit 0
fi

echo "[bundle-herdr-core] Error: failed to bundle hc binary into $DEST" >&2
exit 1
