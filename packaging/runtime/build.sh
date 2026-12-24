#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Makes the Darling build that this version of Canva for Linux needs, out of an earlier one:
#   the wrapper that confines web pages (launcher/canva-sandbox.c) and a darlingserver with a policy for them
#   the shader compilers with fixes for Chromium, and LLVM 18, with which Darling reads precompiled shaders
# usage: build.sh <earlier build, .tar.zst> <new build, .tar.zst>     Run it on Ubuntu 24.04:
#   sudo apt install git ca-certificates clang cmake ninja-build lld-18 gcc flex bison python3 patchelf zstd pkgconf \
#     libcap-dev libelf-dev libssl-dev libxml2-dev llvm-18-dev libvulkan-dev
# Everything is fetched from github.com/darlinghq at the commits below. WORK keeps the sources between two runs.
set -euo pipefail
here=$(dirname "$(realpath "$0")") root=$(realpath "$(dirname "$(realpath "$0")")/../..")
old=$(realpath "$1") new=$(realpath -m "$2")
work=${WORK:-$(mktemp -d)}
[ -n "${WORK:-}" ] || trap 'rm -rf "$work"' EXIT
mkdir -p "$work"
src=$work/darling
fork=be6d4b19a7153734dc3ac1d1f2720d6f441df5d2
jobs=${JOBS:-$(nproc)}

# <directory> <repository> <commit>
fetch() {
	[ -e "$1/.done" ] && return
	mkdir -p "$1"
	git -C "$1" init -q
	git -C "$1" fetch -q --depth 1 "https://github.com/$2" "$3"
	git -C "$1" checkout -qf FETCH_HEAD
	touch "$1/.done"
}
GIT_LFS_SKIP_SMUDGE=1 fetch "$src" Canva-for-Linux/darling-canva "$fork"
# <submodule> <commit>: the versions that the fork names, and a later one of indium with two fixes of its shader reader
submodules="
architecture 054cbc6639ab7dc9bbf5fe2b8783b1ee3c785de4
bootstrap_cmds 1e4960bc6d77b2ee6799894f8df743e6f1ecd3e7
cctools 4939165c9e0b7ead460aebe4e9210f653103e60d
darlingserver ab3215bfd1ccb86037b60bea4f3789828c9c4232
dyld db159e9c26e49377312f6f0cfa30056f0cb87ff5
libc cb436e86e96bb9efd59f3bcc7518353cebd14dfc
libcxx bdf7aa12d20d217bf600f3e429e611d44d0c0bf8
libcxxabi 8c786fcaf0847348bb81ae78cc9aae586a202710
libmalloc 1bd6bfac66423d98db8a4eed67de732b92003c52
libplatform 4c055c1a5558bacc12aa341660be47633c53af54
libpthread e45aaebbadb4401db5206ec8b37ea68c09c56708
xnu 1fe3ad5539f45a10ab0534a0a479d12ca8db33df
mslc bc73e4ed35544b86b7a315b7076466da8510cfcc
indium 7695ab06df31cdc6e0563c8f8a3c5dfccbd7fcf8"
while read -r name commit; do
	[ -n "$name" ] || continue
	case $name in mslc | indium | darlingserver) repo=darlinghq/$name ;; *) repo=darlinghq/darling-$name ;; esac
	fetch "$src/src/external/$name" "$repo" "$commit" &
done <<<"$submodules"
wait
for p in darlingserver:darlingserver-confined mslc:mslc-chromium-shaders indium:indium-chromium; do
	dir=$src/src/external/${p%%:*} patch=$root/patches/${p##*:}.patch
	git -C "$dir" checkout -q -- . && git -C "$dir" clean -qfd -e .done && git -C "$dir" apply "$patch"
done

stage=$(mktemp -d "$work/stage.XXXXXX")
tar --no-same-owner -xf "$old" -C "$stage"
top=$(ls "$stage")
out=$stage/$top guest=$stage/$top/libexec/darling
"$root/patches/fix-runtime.py" "$guest/usr/lib/system/libsystem_kernel.dylib"

# ---- darlingserver
cp "$here/CMakeLists.txt" "$src/CMakeLists.txt"
CC=clang CXX=clang++ cmake -GNinja -S "$src" -B "$work/server" -DCMAKE_BUILD_TYPE=RelWithDebInfo -DCOMMIT="${fork:0:9}" \
	-DCMAKE_C_FLAGS="-ffile-prefix-map=$work=." -DCMAKE_CXX_FLAGS="-ffile-prefix-map=$work=." >"$work/cmake.log"
ninja -C "$work/server" -j"$jobs" darlingserver >"$work/server.log" || { grep -m20 error: "$work/server.log"; exit 1; }
strip -o "$out/bin/darlingserver" "$work/server/src/external/darlingserver/darlingserver"

# ---- the shader compilers, which are macOS libraries
sdk=$src/Developer/Platforms/MacOSX.platform/Developer/SDKs/MacOSX.sdk ext=$src/src/external gen=$work/libs/generated
mkdir -p "$gen"
id() { cat "$@" | sha256sum | cut -d' ' -f1; }
printf '#pragma once\n#define INDIUM_TRANSLATOR_ID "%s"\n' \
	"$(id "$ext"/indium/{src/iridium/*.cpp,private-include/iridium/*.hpp,include/iridium/*.hpp})" >"$gen/iridium-id.hpp"
printf '#pragma once\n#define INDIUM_RECORD_ID "%s"\n' \
	"$(id "$ext/indium/src/indium/translation-record.cpp" "$ext/indium/private-include/indium/translation-record.private.hpp")" \
	>"$gen/record-id.hpp"
{
	echo "rule c"
	echo " command = clang++ -target x86_64-apple-macos11 -std=c++17 -O2 -fPIC -w -nostdinc++ -isystem $ext/libcxx/include" \
		"-isysroot $sdk -D__DARLING__ -DDARLING -ffile-prefix-map=$work=. -MMD -MF \$out.d \$flags -c \$in -o \$out"
	echo " depfile = \$out.d"
	echo " deps = gcc"
	echo "rule l"
	echo " command = ld64.lld-18 -dylib -arch x86_64 -platform_version macos 11.0 11.0 -syslibroot $guest" \
		"-install_name /usr/lib/darling/\$name -compatibility_version 1.0.0 -o \$out \$in \$with" \
		"$guest/usr/lib/libc++.1.dylib $guest/usr/lib/libc++abi.dylib -lSystem"
	library() { # <name> <flags> <also link> <source>...
		local name=$1 flags=$2 with=$3 objects=
		shift 3
		for f; do
			local o
			o=$work/libs/$name-$(basename "$(dirname "$f")")-$(basename "$f").o
			printf 'build %s: c %s\n flags = %s\n' "$o" "$f" "$flags"
			objects+=" $o"
		done
		printf 'build %s: l%s | %s\n name = %s.dylib\n with = %s\n' "$work/libs/$name.dylib" "$objects" "$with" "$name" "$with"
	}
	mapfile -t sources < <(sed -n "s|.*LIST_DIR}/\(src/.*cpp\).*|$ext/mslc/\1|p" "$ext/mslc/sources.cmake")
	library libmslc "-I$ext/mslc/include -I$ext/mslc/src" "" "${sources[@]}"
	flags="-I$ext/indium/include -I$ext/indium/private-include -I$gen -isystem $work/host -isystem /usr/include/llvm-c-18"
	flags+=" -isystem /usr/include/llvm-18 -DHOST_LLVM_LIBNAME='\"libLLVM-18.so\"' -DHOST_LLVM_SONAME='\"libLLVM.so.18.1\"'"
	library libiridium "$flags" "" "$ext"/indium/src/iridium/*.cpp
	library libindium "$flags" "$work/libs/libiridium.dylib" "$ext"/indium/src/indium/*.cpp
} >"$work/libs/build.ninja"
# only these headers of the host, not the rest of /usr/include
mkdir -p "$work/host"
ln -sfn /usr/include/vulkan "$work/host/vulkan"
ln -sfn /usr/include/vk_video "$work/host/vk_video"
ninja -C "$work/libs" -j"$jobs" >"$work/libs.log" || { grep -m20 -E 'error|undefined' "$work/libs.log"; exit 1; }
install -m755 "$work"/libs/lib{mslc,iridium,indium}.dylib "$guest/usr/lib/darling/"

# ---- the menus of Canva's window
clang -target x86_64-apple-macos11 -O2 -Wall -Wextra -ffreestanding -c -o "$work/libs/menus.o" "$root/launcher/menus.c"
ld64.lld-18 -dylib -arch x86_64 -platform_version macos 11.0 11.0 -syslibroot "$guest" \
	-install_name /usr/lib/darling/libcanva-menus.dylib -o "$guest/usr/lib/darling/libcanva-menus.dylib" \
	"$work/libs/menus.o" -lSystem -lobjc -F/System/Library/Frameworks -framework AppKit

# ---- the wrapper around the loader
loader=$guest/usr/libexec/darling/mldr
[ -e "$loader.real" ] || mv "$loader" "$loader.real"
gcc -std=gnu17 -O2 -static -Wall -Wextra -s -o "$loader" "$root/launcher/canva-sandbox.c"

# ---- LLVM. It alone is in the directory that the graphics process searches; what it needs stays out of the way of
# the libraries of the host.
libs=/usr/lib/x86_64-linux-gnu
cp -L "$libs/libLLVM.so.18.1" "$out/lib/libLLVM.so.18.1"
patchelf --set-rpath "\$ORIGIN/compat" "$out/lib/libLLVM.so.18.1"
for l in libedit.so.2 libbsd.so.0 libmd.so.0 libffi.so.8; do
	cp -L $libs/$l "$out/lib/compat/$l"
	patchelf --set-rpath "\$ORIGIN" "$out/lib/compat/$l"
done
chmod 644 "$out"/lib/*.so.* "$out"/lib/compat/*

# ---- their licences and where the sources are
doc=$out/share/doc/canva-linux-runtime
mkdir -p "$doc"
for p in libllvm18 libedit2 libbsd0 libmd0 libffi8t64 libffi8; do
	[ ! -e /usr/share/doc/$p/copyright ] || cp -L /usr/share/doc/$p/copyright "$doc/$p.copyright"
done
cp "$ext/mslc/LICENSE" "$doc/mslc.LICENSE"
cp "$ext/indium/LICENSE" "$doc/indium.LICENSE"
{
	echo "Sources: https://github.com/Canva-for-Linux/darling-canva at $fork, with these submodules from"
	echo "https://github.com/darlinghq and the patches of https://github.com/Canva-for-Linux/canva-linux (patches/)."
	echo "The libraries in lib/ and lib/compat/ are Ubuntu 24.04's: https://packages.ubuntu.com/noble"
	echo "$submodules"
} >"$doc/SOURCES"

# The same sources and tools give the same file.
stamp=$(stat -c %Y "$out/LICENSE")
find "$out" -newermt "@$stamp" -exec touch -hd "@$stamp" {} +
tar --sort=name --owner=0 --group=0 --numeric-owner --format=gnu -C "$stage" -cf - "$top" | zstd -q -f -19 -T0 -o "$new"
echo "$new"
