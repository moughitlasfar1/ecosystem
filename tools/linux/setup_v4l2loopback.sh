#!/usr/bin/env bash
set -euo pipefail

echo "Loading v4l2loopback kernel module for Ecosystem Continuity Camera (/dev/video10)..."
sudo modprobe v4l2loopback \
  video_nr=10 \
  card_label="Ecosystem Continuity Camera" \
  exclusive_caps=1

if [[ -e /dev/video10 ]]; then
  echo "Ready: /dev/video10 (Ecosystem Continuity Camera)"
  echo "To load automatically at boot:"
  echo '  echo "v4l2loopback" | sudo tee /etc/modules-load.d/v4l2loopback.conf'
  echo '  echo "options v4l2loopback video_nr=10 card_label=\"Ecosystem Continuity Camera\" exclusive_caps=1" | sudo tee /etc/modprobe.d/v4l2loopback.conf'
else
  echo "Warning: /dev/video10 did not appear. Check dmesg or install v4l2loopback-dkms."
  exit 1
fi
