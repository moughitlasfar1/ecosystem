#!/usr/bin/env bash
set -euo pipefail

BIN_PATH="${1:-$HOME/.local/bin/ecosystem-pc}"
SEND_BIN="${2:-$HOME/.local/bin/ecosystem-send}"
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
Keywords=airdrop;continuity;phone;tv;clipboard;webcam;sidecar;krunner;
Actions=SendToPhone;SendToTV;OpenHub;
StartupNotify=true

[Desktop Action SendToPhone]
Name=Send File to Phone
Icon=phone
Exec=$SEND_BIN --target phone --pick

[Desktop Action SendToTV]
Name=Send File to Android TV
Icon=video-television
Exec=$SEND_BIN --target tv --pick

[Desktop Action OpenHub]
Name=Open Ecosystem Hub
Icon=$ICON_NAME
Exec=$BIN_PATH
EOF

cat > "$APP_DIR/ecosystem-send-phone.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Send File to Phone (Ecosystem)
GenericName=Quick Share to Phone
Comment=Pick a file and send via Ecosystem to your Android Phone
Exec=$SEND_BIN --target phone --pick
Icon=document-send
Terminal=false
Categories=Utility;Network;
Keywords=send;phone;airdrop;file;ecosystem;share;
EOF

cat > "$APP_DIR/ecosystem-send-tv.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Send File to Android TV (Ecosystem)
GenericName=Quick Share to TV
Comment=Pick a file and send via Ecosystem to your Android TV
Exec=$SEND_BIN --target tv --pick
Icon=video-television
Terminal=false
Categories=Utility;Network;
Keywords=send;tv;airdrop;file;ecosystem;cast;
EOF

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$APP_DIR" || true
fi

echo "Installed KDE Plasma launcher & KRunner quick actions in $APP_DIR"
