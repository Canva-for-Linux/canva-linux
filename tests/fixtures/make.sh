#!/bin/sh
# Rebuilds the disk images in this directory. Needs mkfs.hfsplus (hfsprogs) and, on PATH, `hfsplus` and `dmg` from
# https://github.com/mozilla/libdmg-hfsplus. The results are committed so that running the tests needs neither.
set -eu
cd "$(dirname "$0")"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cargo run -q --no-default-features --example fixture_bundles -- "$work"
for tree in "$work"/*/; do
	name=$(basename "$tree")
	truncate -s 1M "$work/$name.img"
	mkfs.hfsplus -v Test "$work/$name.img" >/dev/null
	# addall copies what a link points to, so links are made afterwards
	(cd "$tree" && find . -type l -exec sh -c 'printf "%s\n%s\n" "${1#.}" "$(readlink "$1")"; rm "$1"' _ {} \;) >"$work/links"
	hfsplus "$work/$name.img" addall "$tree" >/dev/null
	while read -r link && read -r target; do
		hfsplus "$work/$name.img" symlink "$link" "$target" >/dev/null
	done <"$work/links"
	hfsplus "$work/$name.img" chmod 100755 /Canva.app/Contents/MacOS/Canva >/dev/null
	dmg build "$work/$name.img" "$name.dmg" >/dev/null
done
