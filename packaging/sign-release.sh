#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Signs the checksums of a release, so that the updater can prove who made it.
#   sign-release.sh new-key KEYFILE         makes a key and prints what belongs into RELEASE_KEY in src/update.rs
#   sign-release.sh sign KEYFILE SHA256SUMS writes SHA256SUMS.sig, which is uploaded with the other files
# KEYFILE is secret. Never commit it, keep a copy offline: programs that know the key accept nothing without it.
set -eu
umask 077
public() { openssl pkey -in "$1" -pubout -outform DER | tail -c 32 | od -An -tx1 | tr -d ' \n'; }
case "${1:-}" in
new-key)
	[ ! -e "$2" ] || { echo "$2 exists already" >&2; exit 1; }
	openssl genpkey -algorithm ed25519 -out "$2"
	echo "RELEASE_KEY: $(public "$2")"
	;;
sign)
	openssl pkeyutl -sign -rawin -inkey "$2" -in "$3" -out "$3.sig"
	chmod 644 "$3.sig"
	echo "$3.sig, made with $(public "$2")"
	;;
*)
	sed -n '3,6s/^# //p' "$0" >&2
	exit 2
	;;
esac
