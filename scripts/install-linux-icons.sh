#!/usr/bin/env bash
set -euo pipefail

# Install Pawsh freedesktop icons (hicolor PNG + scalable SVG) and .desktop entry for Linux.
#
# Usage:
#   ./scripts/install-linux-icons.sh                  # installs to ~/.local/share
#   PREFIX=/usr/local ./scripts/install-linux-icons.sh # system-wide install

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DATA_DIR="${PREFIX:+${PREFIX%/}/share}"
DATA_DIR="${DATA_DIR:-${XDG_DATA_HOME:-$HOME/.local/share}}"

ICON_SRC="$REPO_ROOT/assets/icons/linux/hicolor"
ICON_DST="$DATA_DIR/icons/hicolor"
APP_DST="$DATA_DIR/applications"

for size in 16x16 24x24 32x32 48x48 64x64 128x128 256x256 512x512; do
  install -Dm644 "$ICON_SRC/$size/apps/pawsh.png" "$ICON_DST/$size/apps/pawsh.png"
done
install -Dm644 "$ICON_SRC/scalable/apps/pawsh.svg" "$ICON_DST/scalable/apps/pawsh.svg"
install -Dm644 "$REPO_ROOT/assets/icons/linux/pawsh.desktop" "$APP_DST/pawsh.desktop"

if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "$ICON_DST" || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$APP_DST" || true
fi

echo "Installed Pawsh Linux icons and desktop entry into $DATA_DIR"
