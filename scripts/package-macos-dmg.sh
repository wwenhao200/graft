#!/usr/bin/env bash
# Copyright 2026 Graft Contributors
# SPDX-License-Identifier: Apache-2.0
#
# Build a macOS drag-to-Applications DMG installer for Graft.
#
# Usage:
#   # Package an already-built Graft.app (used by GitHub Actions release.yml):
#   ./scripts/package-macos-dmg.sh --app dist/stage/Graft.app --output dist/graft-v0.1.3-macos-aarch64.dmg
#
#   # Local one-step build (cargo build --release + assemble Graft.app + create DMG):
#   ./scripts/package-macos-dmg.sh

set -euo pipefail

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "Error: package-macos-dmg.sh must be run on macOS." >&2
  exit 1
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
cd "${REPO_ROOT}"

APP_PATH=""
OUTPUT_DMG=""
VOLUME_NAME="Install Graft"
SKIP_FINDER_LAYOUT=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --app)
      APP_PATH="$2"
      shift 2
      ;;
    --output)
      OUTPUT_DMG="$2"
      shift 2
      ;;
    --volume-name)
      VOLUME_NAME="$2"
      shift 2
      ;;
    --skip-finder-layout)
      SKIP_FINDER_LAYOUT=1
      shift
      ;;
    -h|--help)
      sed -n '4,13p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "Unknown argument: $1" >&2
      exit 1
      ;;
  esac
done

ARCH="$(uname -m)"
if [[ "${ARCH}" == "arm64" ]]; then
  ARCH_LABEL="aarch64"
else
  ARCH_LABEL="${ARCH}"
fi

VERSION="$(awk -F'"' '/^version = / { print $2; exit }' "${REPO_ROOT}/Cargo.toml")"
VERSION="${VERSION:-0.1.0}"

WORK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/graft-dmg.XXXXXX")"
MOUNT_DIR=""
RW_DMG="${WORK_DIR}/Graft-rw.dmg"

cleanup() {
  if [[ -n "${MOUNT_DIR}" && -d "${MOUNT_DIR}" ]]; then
    hdiutil detach "${MOUNT_DIR}" -force >/dev/null 2>&1 || true
  fi
  rm -rf "${WORK_DIR}"
}
trap cleanup EXIT

# If no --app was provided, build release binary and assemble Graft.app locally.
if [[ -z "${APP_PATH}" ]]; then
  if ! command -v cargo >/dev/null 2>&1 && [[ -d "${HOME}/.cargo/bin" ]]; then
    export PATH="${HOME}/.cargo/bin:${PATH}"
  fi
  echo "==> Building graft release binary..."
  cargo build -p graft-app --release --features gui

  APP_PATH="${WORK_DIR}/Graft.app"
  mkdir -p "${APP_PATH}/Contents/MacOS" "${APP_PATH}/Contents/Resources"
  cp "${REPO_ROOT}/target/release/graft" "${APP_PATH}/Contents/MacOS/graft"
  chmod +x "${APP_PATH}/Contents/MacOS/graft"

  if [[ -f "${REPO_ROOT}/scripts/bundle-herdr-core.sh" ]]; then
    bash "${REPO_ROOT}/scripts/bundle-herdr-core.sh" "${APP_PATH}/Contents/MacOS" --optional
  fi

  ICONSET="${WORK_DIR}/Graft.iconset"
  mkdir -p "${ICONSET}"
  for sz in 16 32 128 256 512; do
    sips -z "${sz}" "${sz}" "${REPO_ROOT}/assets/icons/app-icon.png" \
      --out "${ICONSET}/icon_${sz}x${sz}.png" >/dev/null
    sz2=$((sz * 2))
    sips -z "${sz2}" "${sz2}" "${REPO_ROOT}/assets/icons/app-icon.png" \
      --out "${ICONSET}/icon_${sz}x${sz}@2x.png" >/dev/null
  done
  iconutil -c icns "${ICONSET}" -o "${APP_PATH}/Contents/Resources/Graft.icns"

  cat > "${APP_PATH}/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Graft</string>
  <key>CFBundleDisplayName</key><string>Graft</string>
  <key>CFBundleIdentifier</key><string>dev.graft.app</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleExecutable</key><string>graft</string>
  <key>CFBundleIconFile</key><string>Graft</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
  <key>NSHumanReadableCopyright</key><string>Copyright 2026 Graft Contributors (Apache-2.0)</string>
</dict>
</plist>
EOF

  if [[ -x "${APP_PATH}/Contents/MacOS/hc" ]]; then
    codesign --force --sign - "${APP_PATH}/Contents/MacOS/hc"
  fi
  codesign --force --sign - "${APP_PATH}"
fi

if [[ ! -d "${APP_PATH}" ]]; then
  echo "Error: app bundle not found at ${APP_PATH}" >&2
  exit 1
fi

if [[ -z "${OUTPUT_DMG}" ]]; then
  OUTPUT_DMG="${REPO_ROOT}/dist/graft-v${VERSION}-macos-${ARCH_LABEL}.dmg"
fi
mkdir -p "$(dirname "${OUTPUT_DMG}")"

DMG_STAGE="${WORK_DIR}/stage"
mkdir -p "${DMG_STAGE}/.background"

echo "==> Staging Graft.app and Applications link..."
ditto "${APP_PATH}" "${DMG_STAGE}/Graft.app"
ln -s /Applications "${DMG_STAGE}/Applications"

if [[ -f "${APP_PATH}/Contents/Resources/Graft.icns" ]]; then
  cp "${APP_PATH}/Contents/Resources/Graft.icns" "${DMG_STAGE}/.VolumeIcon.icns"
fi

BG_PNG="${DMG_STAGE}/.background/background.png"
echo "==> Generating Retina drag-to-Applications installer background..."
if command -v swift >/dev/null 2>&1; then
  swift - "${BG_PNG}" <<'SWIFT'
import AppKit
import Foundation

let outPath = CommandLine.arguments[1]
let width = 1320
let height = 800

guard let rep = NSBitmapImageRep(
    bitmapDataPlanes: nil,
    pixelsWide: width,
    pixelsHigh: height,
    bitsPerSample: 8,
    samplesPerPixel: 4,
    hasAlpha: true,
    isPlanar: false,
    colorSpaceName: .deviceRGB,
    bytesPerRow: 0,
    bitsPerPixel: 0
) else {
    fputs("Failed to allocate bitmap\n", stderr)
    exit(1)
}
rep.size = NSSize(width: 660, height: 400)

NSGraphicsContext.saveGraphicsState()
guard let ctx = NSGraphicsContext(bitmapImageRep: rep) else {
    fputs("Failed to create graphics context\n", stderr)
    exit(1)
}
NSGraphicsContext.current = ctx
let cg = ctx.cgContext

// IntelliJ Islands dark background (#1E1F22 -> #18191C)
let bgGrad = NSGradient(
    starting: NSColor(calibratedRed: 0.125, green: 0.133, blue: 0.153, alpha: 1.0),
    ending: NSColor(calibratedRed: 0.094, green: 0.098, blue: 0.110, alpha: 1.0)
)!
bgGrad.draw(in: NSRect(x: 0, y: 0, width: 660, height: 400), angle: -90)

// Subtle top accent glow
let glow = NSGradient(
    starting: NSColor(calibratedRed: 0.208, green: 0.455, blue: 0.941, alpha: 0.14),
    ending: NSColor(calibratedRed: 0.208, green: 0.455, blue: 0.941, alpha: 0.0)
)!
glow.draw(
    fromCenter: NSPoint(x: 330, y: 390),
    radius: 10,
    toCenter: NSPoint(x: 330, y: 360),
    radius: 260,
    options: []
)

// Subtle drop-zone cards aligned behind Graft.app (175, 200) and Applications (485, 200)
// Note: AppKit y=0 is bottom, Finder y=200 in 400px window is also centered vertically (y=200).
let cardFill = NSColor(calibratedRed: 0.169, green: 0.176, blue: 0.192, alpha: 0.85)
let cardStroke = NSColor(calibratedRed: 0.267, green: 0.278, blue: 0.306, alpha: 0.75)

for cx in [175.0, 485.0] {
    let rect = NSRect(x: cx - 82, y: 112, width: 164, height: 176)
    let path = NSBezierPath(roundedRect: rect, xRadius: 16, yRadius: 16)
    cardFill.setFill()
    path.fill()
    cardStroke.setStroke()
    path.lineWidth = 1.0
    path.stroke()
}

// Dashed highlight ring on Applications target card
let targetRing = NSBezierPath(
    roundedRect: NSRect(x: 485 - 78, y: 116, width: 156, height: 168),
    xRadius: 13,
    yRadius: 13
)
NSColor(calibratedRed: 0.208, green: 0.455, blue: 0.941, alpha: 0.45).setStroke()
targetRing.lineWidth = 1.25
let dash: [CGFloat] = [5, 4]
targetRing.setLineDash(dash, count: dash.count, phase: 0)
targetRing.stroke()

// Center directional arrow pointing from Graft.app -> Applications
let arrowColor = NSColor(calibratedRed: 0.314, green: 0.569, blue: 0.980, alpha: 0.95)
arrowColor.setStroke()
arrowColor.setFill()

let shaft = NSBezierPath()
shaft.move(to: NSPoint(x: 288, y: 204))
shaft.line(to: NSPoint(x: 364, y: 204))
shaft.lineWidth = 3.0
shaft.lineCapStyle = .round
shaft.stroke()

let head = NSBezierPath()
head.move(to: NSPoint(x: 355, y: 215))
head.line(to: NSPoint(x: 370, y: 204))
head.line(to: NSPoint(x: 355, y: 193))
head.lineWidth = 3.0
head.lineCapStyle = .round
head.lineJoinStyle = .round
head.stroke()

// Header title & instructional subtitle
let para = NSMutableParagraphStyle()
para.alignment = .center

let titleAttrs: [NSAttributedString.Key: Any] = [
    .font: NSFont.systemFont(ofSize: 20, weight: .semibold),
    .foregroundColor: NSColor(calibratedRed: 0.92, green: 0.93, blue: 0.95, alpha: 1.0),
    .paragraphStyle: para,
]
NSAttributedString(string: "Install Graft", attributes: titleAttrs)
    .draw(in: NSRect(x: 40, y: 334, width: 580, height: 28))

let subAttrs: [NSAttributedString.Key: Any] = [
    .font: NSFont.systemFont(ofSize: 13, weight: .regular),
    .foregroundColor: NSColor(calibratedRed: 0.63, green: 0.66, blue: 0.71, alpha: 1.0),
    .paragraphStyle: para,
]
NSAttributedString(string: "Drag Graft to Applications to install", attributes: subAttrs)
    .draw(in: NSRect(x: 40, y: 308, width: 580, height: 20))

let footerAttrs: [NSAttributedString.Key: Any] = [
    .font: NSFont.systemFont(ofSize: 11, weight: .regular),
    .foregroundColor: NSColor(calibratedRed: 0.48, green: 0.51, blue: 0.56, alpha: 1.0),
    .paragraphStyle: para,
]
NSAttributedString(string: "拖动 Graft 图标到右侧 Applications 文件夹即可完成安装", attributes: footerAttrs)
    .draw(in: NSRect(x: 40, y: 52, width: 580, height: 18))

cg.flush()
NSGraphicsContext.restoreGraphicsState()

guard let png = rep.representation(using: .png, properties: [:]) else {
    fputs("Failed to encode PNG\n", stderr)
    exit(1)
}
try png.write(to: URL(fileURLWithPath: outPath))
SWIFT
else
  echo "Warning: swift not found; skipping custom DMG background image."
fi

# Compute size with generous headroom so HFS+ metadata + .DS_Store fit comfortably.
APP_KB="$(du -sk "${DMG_STAGE}" | awk '{print $1}')"
DMG_MB="$(( (APP_KB / 1024) + 32 ))"

echo "==> Creating temporary read-write DMG (${DMG_MB}MB)..."
hdiutil create \
  -srcfolder "${DMG_STAGE}" \
  -volname "${VOLUME_NAME}" \
  -fs HFS+ \
  -fsargs "-c c=64,a=16,e=16" \
  -format UDRW \
  -size "${DMG_MB}m" \
  "${RW_DMG}" >/dev/null

echo "==> Mounting temporary DMG..."
ATTACH_OUT="$(hdiutil attach -readwrite -noverify -noautoopen "${RW_DMG}")"
MOUNT_DIR="$(echo "${ATTACH_OUT}" | awk -F'\t' '/\/Volumes\// {print $NF; exit}')"
if [[ -z "${MOUNT_DIR}" || ! -d "${MOUNT_DIR}" ]]; then
  echo "Error: failed to mount ${RW_DMG}" >&2
  exit 1
fi

if [[ -f "${MOUNT_DIR}/.VolumeIcon.icns" ]] && command -v SetFile >/dev/null 2>&1; then
  SetFile -a C "${MOUNT_DIR}" || true
fi

if [[ "${SKIP_FINDER_LAYOUT}" -eq 0 ]] && command -v osascript >/dev/null 2>&1; then
  echo "==> Applying Finder drag-to-Applications window layout..."
  if ! osascript <<EOF
tell application "Finder"
  tell disk "${VOLUME_NAME}"
    open
    set current view of container window to icon view
    set toolbar visible of container window to false
    set statusbar visible of container window to false
    set the bounds of container window to {200, 140, 860, 540}
    set viewOptions to the icon view options of container window
    set arrangement of viewOptions to not arranged
    set icon size of viewOptions to 112
    set text size of viewOptions to 13
    try
      set background picture of viewOptions to file ".background:background.png"
    end try
    set position of item "Graft.app" of container window to {175, 200}
    set position of item "Applications" of container window to {485, 200}
    close
    open
    update without registering applications
    delay 1
    close
  end tell
end tell
EOF
  then
    echo "Warning: Finder AppleScript layout was skipped (headless environment); DMG still contains Graft.app + Applications symlink."
  fi
fi

# Ensure hidden background & volume icon stay invisible and flush filesystem buffers.
chmod -Rf go-w "${MOUNT_DIR}" >/dev/null 2>&1 || true
sync

echo "==> Detaching temporary DMG..."
for _ in 1 2 3 4 5; do
  if hdiutil detach "${MOUNT_DIR}" >/dev/null 2>&1; then
    MOUNT_DIR=""
    break
  fi
  sleep 1
done
if [[ -n "${MOUNT_DIR}" ]]; then
  hdiutil detach "${MOUNT_DIR}" -force >/dev/null 2>&1 || true
  MOUNT_DIR=""
fi

echo "==> Compressing final DMG to ${OUTPUT_DMG}..."
rm -f "${OUTPUT_DMG}"
hdiutil convert "${RW_DMG}" \
  -format UDZO \
  -imagekey zlib-level=9 \
  -o "${OUTPUT_DMG}" >/dev/null

echo "==> Created macOS installer DMG: ${OUTPUT_DMG}"
ls -lh "${OUTPUT_DMG}"
