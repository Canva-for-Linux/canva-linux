#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Applies patches/fix-runtime.py to a runtime archive. usage: patch-runtime.sh <in.tar.zst> <out.tar.zst>
# The same archive and tools give the same file.
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
tar --no-same-owner -xf "$1" -C "$work"
top=$(ls "$work")
"$(dirname "$(realpath "$0")")/../patches/fix-runtime.py" "$work/$top/libexec/darling/usr/lib/system/libsystem_kernel.dylib"
stamp=$(stat -c %Y "$work/$top/LICENSE")
touch -d "@$stamp" "$work/$top/libexec/darling/usr/lib/system/libsystem_kernel.dylib" "$work/$top/libexec/darling/usr/lib/system"
tar --sort=name --owner=0 --group=0 --numeric-owner --format=gnu -C "$work" -cf - "$top" | zstd -q -19 -T0 -o "$2"
