#!/usr/bin/env bash
set -euo pipefail

MENU_DIR="${HOME}/.local/share/kio/servicemenus"
BIN_PATH="${HOME}/.local/bin/ecosystem-send"
DESKTOP_FILE="${MENU_DIR}/ecosystem-send.desktop"

mkdir -p "${MENU_DIR}"

cat > "${DESKTOP_FILE}" <<EOF
[Desktop Entry]
Type=Service
MimeType=application/octet-stream;all/allfiles;
Actions=SendToPhone;SendToTV;
X-KDE-Submenu=Send via Ecosystem
X-KDE-Submenu[en]=Send via Ecosystem
Icon=document-send

[Desktop Action SendToPhone]
Name=Send to Phone
Icon=phone
Exec=${BIN_PATH} --target phone %F

[Desktop Action SendToTV]
Name=Send to Android TV
Icon=video-television
Exec=${BIN_PATH} --target tv %F
EOF

chmod +x "${DESKTOP_FILE}"
echo "Installed KDE Dolphin service menu: ${DESKTOP_FILE}"
