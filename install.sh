#!/bin/sh
# Install wphotos for the current user only (nothing outside $HOME):
#   ~/.local/bin/wphotos, its .desktop file and icon.
# It offers itself for images ("Open with") but does not make itself the default app.
# Usage: ./install.sh
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
cargo build --release
bin="${XDG_BIN_HOME:-$HOME/.local/bin}"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
mkdir -p "$bin" "$data/applications" "$data/icons/hicolor/scalable/apps" "$data/icons/hicolor/16x16/apps"
install -m 755 target/release/wphotos "$bin/wphotos"
# absolute paths (Exec and the live tile's command): work even when ~/.local/bin is not in the
# PATH of Plasma or of the dock
sed -e "s|^Exec=wphotos|Exec=$bin/wphotos|" -e "s|^X-W11-Tile=wphotos|X-W11-Tile=$bin/wphotos|" \
  "$here/assets/wphotos.desktop" > "$data/applications/wphotos.desktop"
chmod 644 "$data/applications/wphotos.desktop"
install -m 644 "$here/assets/wphotos.svg" "$data/icons/hicolor/scalable/apps/wphotos.svg"
# the 16 px drawing of the same icon (flat glyph, for the panel and small lists)
install -m 644 "$here/assets/wphotos-16.svg" "$data/icons/hicolor/16x16/apps/wphotos.svg"
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t "$data/icons/hicolor" 2>/dev/null || true
command -v update-desktop-database >/dev/null && update-desktop-database "$data/applications" || true
# refresh KDE's app cache so the launcher sees it at once
command -v kbuildsycoca6 >/dev/null && kbuildsycoca6 >/dev/null 2>&1 || true
echo "Installed: $bin/wphotos"
