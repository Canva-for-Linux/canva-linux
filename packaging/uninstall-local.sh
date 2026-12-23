#!/bin/sh
# Removes what install-local.sh installed. Canva itself and your data stay: "canva-linux uninstall" is for them.
set -eu
data=${XDG_DATA_HOME:-$HOME/.local/share}
if [ -e "$data/canva-linux/install.json" ]; then
	echo "Canva is still installed. Remove it first: ~/.local/bin/canva-linux uninstall" >&2
	exit 1
fi
rm -f "$HOME/.local/bin/canva-linux" "$HOME/.local/lib/canva-linux/canva-linux" \
	"$data/icons/hicolor/scalable/apps/io.github.canva_for_linux.Manager.svg" \
	"$data/applications/io.github.canva_for_linux.Manager.desktop"
rmdir "$HOME/.local/lib/canva-linux" 2>/dev/null || true
echo "Removed"
