#!/bin/sh
# Installs canva-linux for the current user, into ~/.local. usage: install-local.sh [program]
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
program=${1:-$root/target/release/canva-linux}
data=${XDG_DATA_HOME:-$HOME/.local/share}
install -Dm755 "$program" "$HOME/.local/bin/canva-linux"
install -Dm644 "$root/data/io.github.canva_for_linux.Manager.svg" -t "$data/icons/hicolor/scalable/apps"
mkdir -p "$data/applications"
# desktops do not always have ~/.local/bin in PATH
sed "s|^Exec=canva-linux|Exec=\"$HOME/.local/bin/canva-linux\"|" "$root/data/io.github.canva_for_linux.Manager.desktop" \
	>"$data/applications/io.github.canva_for_linux.Manager.desktop"
echo "Installed. Open \"Canva for Linux\" from the applications menu, or run ~/.local/bin/canva-linux"
