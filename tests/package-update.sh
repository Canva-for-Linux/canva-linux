#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Tests the part of an update that runs as root, with the real package manager. Only for a container that is thrown
# away: it installs and removes packages. usage: tests/package-update.sh <canva-linux .deb or .pkg.tar.zst>
set -euo pipefail
[ "$(id -u)" = 0 ] && [ -n "${CI:-}" ] || { echo "run this as root in a container, with CI=1" >&2; exit 2; }
package=$(realpath "$1")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
program=/usr/lib/canva-linux/canva-linux
bad=0

case $package in
*.deb)
	now=$(dpkg-deb -f "$package" Version)
	install_it() { apt-get install -y --allow-downgrades "$1" >/dev/null; }
	installed() { dpkg-query -W -f='${Version}' canva-linux; }
	name() { echo "canva-linux_$1_amd64.deb"; }
	unpack() { dpkg-deb -R "$package" "$1"; }
	pack() { # <directory> <version> <file>
		sed -i "s/^Version: .*/Version: $2/" "$1/DEBIAN/control"
		dpkg-deb --root-owner-group -Zgzip -z1 --build "$1" "$3" >/dev/null
	}
	;;
*)
	now=$(pacman -Qp "$package" | cut -d' ' -f2 | cut -d- -f1)
	install_it() { pacman -U --noconfirm "$1" >/dev/null; }
	installed() { pacman -Q canva-linux | cut -d' ' -f2 | cut -d- -f1; }
	name() { echo "canva-linux-$1-1-x86_64.pkg.tar.zst"; }
	unpack() { mkdir "$1" && bsdtar -xf "$package" -C "$1"; }
	pack() {
		sed -i "s/^pkgver = .*/pkgver = $2-1/" "$1/.PKGINFO"
		(cd "$1" && bsdtar --uid 0 --gid 0 --zstd -cf "$3" .PKGINFO .MTREE usr)
	}
	;;
esac

# <version> <script that takes the place of the program>: a package that differs from the real one only in this
make() {
	unpack "$work/$1"
	printf '%s\n' "$2" >"$work/$1$program"
	chmod 755 "$work/$1$program"
	pack "$work/$1" "$1" "$work/$(name "$1")"
}
sum() { sha256sum "$1" | cut -d' ' -f1; }
cp "$package" "$work/$(name "$now")"
old=$work/$(name "$now")
make 90.0.0 '#!/bin/sh
echo canva-linux 90.0.0'
make 91.0.0 '#!/bin/sh
echo "error while loading shared libraries: libexample.so.9" >&2; exit 127'
# from the package, since another version may be installed
unpack "$work/this"
cp "$work/this$program" "$work/updater"

# <what> <expected status: 0 or 1> <expected version> <text in the output> <arguments>...
try() {
	local what=$1 want=$2 version=$3 text=$4 status=0 said
	shift 4
	said=$("$work/updater" install-package "$@" 2>&1) || status=1
	if [ "$status" = "$want" ] && [ "$(installed)" = "$version" ] && [[ $said == *"$text"* ]] && ! ls -d /var/cache/canva-linux-update-* >/dev/null 2>&1; then
		echo "ok   $what"
	else
		echo "FAIL $what: status $status, version $(installed), said: $said"
		bad=1
	fi
}
request() { echo --package "$work/$(name "$1")" --sha256 "$(sum "$work/$(name "$1")")" --as-version "$1"; }
fallback=(--fallback "$old" --fallback-sha256 "$(sum "$old")" --fallback-version "$now")
good=$(request 90.0.0) broken=$(request 91.0.0) back=$(request "$now")

install_it "$old"
# shellcheck disable=SC2046,SC2086  # several arguments in one
{
	try "a package that was changed after the check" 1 "$now" "was changed after it was checked" \
		--package "$work/$(name 90.0.0)" --sha256 "$(printf 'ab%.0s' $(seq 32))" --as-version 90.0.0
	cp "$work/$(name 90.0.0)" "$work/$(name 92.0.0)"
	try "a package that is another version than its name" 1 "$now" "not canva-linux 92.0.0" $(request 92.0.0)
	try "a version that does not start: the earlier one returns" 1 "$now" "is installed again" $broken "${fallback[@]}"
	[ "$("$program" --version)" = "canva-linux $now" ] || { echo "FAIL the earlier version does not start"; bad=1; }
	try "an update" 0 90.0.0 "" $good "${fallback[@]}"
	try "a downgrade that nobody asked for" 1 90.0.0 "is not newer" $back
	try "going back" 0 "$now" "" $back --downgrade
}
status=0
chmod 755 "$work"
# shellcheck disable=SC2086
said=$(setpriv --reuid=65534 --clear-groups "$work/updater" install-package $good 2>&1) || status=$?
if [ "$status" != 0 ] && [ "$(installed)" = "$now" ]; then echo "ok   not without root"; else echo "FAIL ran without root: $said"; bad=1; fi
[ "$bad" = 0 ] && echo "all as it should be"
exit "$bad"
