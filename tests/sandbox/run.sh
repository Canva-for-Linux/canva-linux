#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Proves that web pages are confined, by trying to get out: once confined, and once free to show that the attempt is
# a real one. usage: tests/sandbox/run.sh [Darling build]
# Without an argument it tests launcher/canva-sandbox.c alone, which needs gcc. With one (a directory with bin/darling)
# it also starts tests/sandbox/probe.c inside Darling, which needs clang and lld.
set -euo pipefail
here=$(dirname "$(realpath "$0")")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
bad=0
fail() { echo "FAIL $*"; bad=1; }

# <confined> <free> <number of lines at the top that must work>
# shellcheck disable=SC2317  # reached through the pipe
compare() {
	paste -d'|' "$1" "$2" | {
		n=0 status=0
		while IFS='|' read -r confined free; do
			n=$((n + 1)) what=${confined%: *}
			[ "$what" = "done" ] && continue
			if [ "$what" != "${free%: *}" ]; then
				echo "FAIL the runs differ: $confined | $free"; status=1; break
			elif [ "$n" -le "$3" ]; then
				if [ "$confined $free" = "$what: yes $what: yes" ]; then echo "ok   works: $what"; else echo "FAIL does not work: $what"; status=1; fi
			elif [ "${confined##*: }" != no ]; then
				echo "FAIL not stopped: $what"; status=1
			elif [ "${free##*: }" != yes ]; then
				echo "     stopped, but this system does not allow it to anyone: $what"
			else
				echo "ok   stopped: $what"
			fi
		done
		[ "$n" -gt "$3" ] || { echo "FAIL the test program did not run"; status=1; }
		return "$status"
	} || bad=1
}

echo "== the loader"
root=$work/runtime/libexec/darling bin=$work/runtime/libexec/darling/usr/libexec/darling
mkdir -p "$bin" "$work/prefix"
gcc -std=gnu17 -O2 -static -Wall -Wextra -Werror -o "$bin/mldr" "$here/../../launcher/canva-sandbox.c"
gcc -std=gnu17 -O2 -static -pthread -Wall -Wextra -Werror -o "$bin/mldr.real" "$here/inside.c"
gcc -std=gnu17 -O2 -Wall -Wextra -Werror -o "$work/without" "$here/without.c"
app="/Applications/Canva.app/Contents/Frameworks"
renderer="mldr!$app/Canva Helper (Renderer).app/Contents/MacOS/Canva Helper (Renderer)"
# in a directory that a page may read
ln -s /etc/passwd "$root/usr/link"
export LINK=$root/usr/link __mldr_sockpath=$work/prefix/.darlingserver.sock
"$bin/mldr" --canva-sandbox-check || fail "the loader's own check"
(exec -a "$renderer" "$bin/mldr" --type=renderer) >"$work/confined"
(exec -a "mldr!/usr/bin/true" "$bin/mldr") >"$work/free"
compare "$work/confined" "$work/free" 5
# a renderer is one by its name or by its argument
(exec -a "mldr!$app/Canva Helper.app/Contents/MacOS/Canva Helper" "$bin/mldr" --type=renderer) >"$work/out"
grep -q '^reads /etc/passwd: no' "$work/out" ||
	fail "a renderer without the usual name is free"
# with capabilities to lose: as root of a namespace, or as the real one where the system forbids namespaces (Ubuntu)
as_root=(unshare -Ur)
if ! unshare -Ur true 2>/dev/null; then
	as_root=(sudo -n env "__mldr_sockpath=$__mldr_sockpath")
	chmod 755 "$work"
fi
if said=$("${as_root[@]}" "$bin/mldr" --canva-sandbox-check 2>&1); then echo "ok   as root, with ${as_root[0]}"; else fail "as root, with ${as_root[0]}: $said"; fi

echo "== systems that cannot confine"
for missing in landlock old-landlock seccomp; do
	status=0
	"$work/without" $missing "$bin/mldr" "$renderer" --type=renderer >"$work/out" 2>"$work/err" || status=$?
	if [ "$status" = 71 ] && [ ! -s "$work/out" ]; then
		echo "ok   without $missing the page is not started: $(cat "$work/err")"
	else
		fail "without $missing: status $status, $(cat "$work/out" "$work/err")"
	fi
	! "$work/without" $missing "$bin/mldr" x --canva-sandbox-check >/dev/null 2>&1 || fail "the check does not notice missing $missing"
done
status=0
(unset __mldr_sockpath; exec -a "$renderer" "$bin/mldr" --type=renderer) >"$work/out" 2>/dev/null || status=$?
if [ "$status" = 71 ] && [ ! -s "$work/out" ]; then echo "ok   without a prefix the page is not started"; else fail "without a prefix: status $status"; fi
# the one way around it, which the user has to choose
CANVA_SANDBOX=off bash -c 'exec -a "$0" "$1" --type=renderer' "$renderer" "$bin/mldr" >"$work/out"
if grep -q '^reads /etc/passwd: yes' "$work/out"; then echo "ok   the user's own choice to turn it off is followed"; else fail "CANVA_SANDBOX=off"; fi

if [ -n "${1:-}" ]; then
	echo "== inside Darling"
	darling=$(realpath "$1")
	guest=$darling/libexec/darling lld=$(command -v ld64.lld || command -v ld64.lld-18)
	clang -target x86_64-apple-macos11 -Wall -Wextra -Wno-nullability-completeness -ffreestanding -c -o "$work/probe.o" "$here/probe.c"
	"$lld" -arch x86_64 -platform_version macos 11.0 11.0 -syslibroot "$guest" -o "$work/probe" "$work/probe.o" -lSystem
	unset __mldr_sockpath
	# a short path: Darling's sockets are in it
	prefix=$(mktemp -d "${TMPDIR:-/tmp}/cs.XXXXXX")/p
	dar() { env -i HOME="$HOME" USER="${USER:-$(id -un)}" PATH="$PATH" DPREFIX="$prefix" ${DARLING_NONROOT:+DARLING_NONROOT=1} DARLING_ROOTLESS=1 "$darling/bin/darling" "$@"; }
	dar prefix create "$prefix" >/dev/null
	mkdir -p "$prefix/usr/local/canva"
	cp "$work/probe" "$prefix/usr/local/canva/Probe"
	cp "$work/probe" "$prefix/usr/local/canva/Probe Helper (Renderer)"
	dar shell /usr/local/canva/Probe >"$work/free" 2>"$work/err" || true
	dar shell "/usr/local/canva/Probe Helper (Renderer)" >"$work/confined" 2>>"$work/err" || true
	compare "$work/confined" "$work/free" 3
	[ "$bad" = 0 ] || tail -5 "$work/err"
	dar shutdown >/dev/null 2>&1 || true
	for _ in $(seq 25); do [[ $(dar status --json) == *'"running":true'* ]] || break; sleep .2; done
	dar prefix delete --force "$prefix" >/dev/null
	rmdir "$(dirname "$prefix")" 2>/dev/null || true
fi
[ "$bad" = 0 ] && echo "all as it should be"
exit "$bad"
