#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Builds dist/canva-linux_<version>_amd64.deb from this source and a build of the Darling fork. Run it on Ubuntu 26.04:
#   sudo apt install git cargo gcc dpkg-dev pkgconf libgtk-4-dev libadwaita-1-dev python3 zstd
#   packaging/ubuntu/build-deb.sh <Darling runtime, .tar.zst>
# The same commit, runtime and tools give the same file, byte for byte.
set -euo pipefail
runtime=$(realpath "$1")
cd "$(dirname "$(realpath "$0")")/../.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:-$(git -c safe.directory='*' log -1 --format=%ct)}
export SOURCE_DATE_EPOCH
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
root=$work/root lib=$work/root/usr/lib/canva-linux
mkdir -p "$work/r" "$lib" "$root/usr/bin" "$root/DEBIAN" "$root/etc/apparmor.d" dist

# no paths of the building machine in the program
RUSTFLAGS="--remap-path-prefix=$PWD=. --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=cargo" cargo build --release --locked
install -m755 "${CARGO_TARGET_DIR:-target}/release/canva-linux" "$lib/canva-linux"
strip "$lib/canva-linux"
install -Dm644 data/io.github.canva_for_linux.Manager.desktop -t "$root/usr/share/applications"
install -Dm644 data/io.github.canva_for_linux.Manager.svg -t "$root/usr/share/icons/hicolor/scalable/apps"
install -Dm644 ./*.md docs/*.md -t "$root/usr/share/doc/canva-linux"
packaging/third-party-licenses.py | gzip -9n > "$work/licenses.gz"
install -m644 "$work/licenses.gz" "$root/usr/share/doc/canva-linux/third-party-licenses.gz"

tar --no-same-owner -xf "$runtime" -C "$work/r" --strip-components=1
mv "$work/r" "$lib/runtime"
# made by packaging/runtime/build.sh; Canva does not start with an earlier one
[ -x "$lib/runtime/libexec/darling/usr/libexec/darling/mldr.real" ] || { echo "this Darling build cannot confine web pages" >&2; exit 1; }

gcc -std=gnu17 -O2 -Wall -Wextra -fstack-protector-strong -D_FORTIFY_SOURCE=3 -fPIE -pie -Wl,-z,relro,-z,now -s \
	-o "$root/usr/bin/canva-linux" launcher/canva-launcher.c
install -m644 packaging/ubuntu/apparmor "$root/etc/apparmor.d/canva-linux"
install -m644 packaging/ubuntu/copyright "$root/usr/share/doc/canva-linux/copyright"
printf 'canva-linux (%s) resolute; urgency=medium\n\n  * Release %s.\n\n -- Mrmariix <248965667+mrmariixx@users.noreply.github.com>  %s\n' \
	"$version" "$version" "$(date -uRd "@$SOURCE_DATE_EPOCH")" | gzip -9n > "$root/usr/share/doc/canva-linux/changelog.gz"
chmod -R u+rwX,go+rX,go-w "$root"

mkdir -p "$work/s/debian"
printf 'Source: x\n\nPackage: x\nArchitecture: any\n' > "$work/s/debian/control"
shlibs=$(cd "$work/s" && dpkg-shlibdeps -O "$lib/canva-linux" "$root/usr/bin/canva-linux" "$lib/runtime/bin/darling" \
	"$lib/runtime/bin/darlingserver" | sed -n 's/^shlibs:Depends=//p')
sed "s|@VERSION@|$version|; s|@SIZE@|$(du -sk --exclude=DEBIAN "$root" | cut -f1)|; s|@SHLIBS@|$shlibs|" \
	packaging/ubuntu/control.in > "$root/DEBIAN/control"
install -m755 packaging/ubuntu/postinst packaging/ubuntu/postrm "$root/DEBIAN/"
echo /etc/apparmor.d/canva-linux > "$root/DEBIAN/conffiles"
(cd "$root" && find . -type f -not -path './DEBIAN/*' -printf '%P\0' | sort -z | xargs -0 md5sum > DEBIAN/md5sums)
find "$root" -exec touch -hd "@$SOURCE_DATE_EPOCH" {} +
dpkg-deb --root-owner-group -Zzstd -z19 --build "$root" "dist/canva-linux_${version}_amd64.deb"
