#!/usr/bin/env bash
set -euo pipefail

BIN_PATH="${1:-$HOME/.local/bin/ecosystem-pc}"
APP_DIR="$HOME/.local/share/applications"
ICON_DIR="$HOME/.local/share/icons/hicolor/128x128/apps"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/../.." && pwd)"

mkdir -p "$APP_DIR" "$ICON_DIR"

if [[ -f "$ROOT_DIR/pc-client/src-tauri/icons/128x128.png" ]]; then
  cp "$ROOT_DIR/pc-client/src-tauri/icons/128x128.png" "$ICON_DIR/ecosystem-pc.png"
  ICON_NAME="ecosystem-pc"
else
  ICON_NAME="network-wireless"
fi

cat > "$APP_DIR/ecosystem-pc.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Ecosystem PC Hub
GenericName=Cross-Device Continuity Hub
Comment=Encrypted LAN Continuity for Linux, Android Phone & Android TV
Exec=$BIN_PATH
Icon=$ICON_NAME
Terminal=false
Categories=Utility;Network;
Keywords=airdrop;continuity;phone;tv;clipboard;webcam;sidecar;
StartupNotify=true
EOF

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$APP_DIR" || true
fi

echo "Installed KDE Plasma launcher at $APP_DIR/ecosystem-pc.desktop"
