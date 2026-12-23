#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Builds dist/canva-linux_<version>_amd64.deb. Run it on Ubuntu 26.04 with gcc, dpkg-dev, python3 and zstd:
#   packaging/ubuntu/build-deb.sh <package of the manager, .pkg.tar.gz> <Darling runtime, .tar.zst>
set -euo pipefail
manager=$(realpath "$1") runtime=$(realpath "$2")
cd "$(dirname "$(realpath "$0")")/../.."
version=$(cat packaging/ubuntu/version)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
root=$work/root lib=$work/root/usr/lib/canva-linux
mkdir -p "$work/m" "$work/r" "$lib/bin" "$root/usr/bin" "$root/usr/share" "$root/DEBIAN" "$root/etc/apparmor.d" dist

tar -xf "$manager" -C "$work/m" usr
install -m755 "$work/m/usr/bin/canva-linux" "$lib/canva-linux"
cp -r "$work/m/usr/share/"{applications,icons,doc} "$root/usr/share/"

tar --no-same-owner -xf "$runtime" -C "$work/r" --strip-components=1
mv "$work/r" "$lib/runtime"
patches/fix-runtime.py "$lib/runtime/libexec/darling/usr/lib/system/libsystem_kernel.dylib"

gcc -std=gnu17 -O2 -Wall -Wextra -fstack-protector-strong -D_FORTIFY_SOURCE=3 -fPIE -pie -Wl,-z,relro,-z,now -s \
	-o "$root/usr/bin/canva-linux" launcher/canva-launcher.c
install -m755 launcher/7z "$lib/bin/7z"
install -m644 packaging/ubuntu/apparmor "$root/etc/apparmor.d/canva-linux"
install -m644 packaging/ubuntu/copyright "$root/usr/share/doc/canva-linux/copyright"
printf 'canva-linux (%s) resolute; urgency=medium\n\n  * Release %s.\n\n -- Mrmariix <248965667+mrmariixx@users.noreply.github.com>  %s\n' \
	"$version" "$version" "$(date -R)" | gzip -9n > "$root/usr/share/doc/canva-linux/changelog.gz"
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
dpkg-deb --root-owner-group -Zzstd -z19 --build "$root" "dist/canva-linux_${version}_amd64.deb"
