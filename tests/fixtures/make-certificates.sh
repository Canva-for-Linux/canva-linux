#!/bin/sh
# Makes the signatures in tests/fixtures/signatures. The keys are thrown away; nothing here is Apple's or Canva's.
set -eu
out=$(cd "$(dirname "$0")" && pwd)/signatures
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
ca='basicConstraints=critical,CA:TRUE'
printf '%s\n1.2.840.113635.100.6.2.6=critical,DER:0500\n' "$ca" >middle.ext
printf '%s\n' "$ca" >ca.ext
printf 'basicConstraints=critical,CA:FALSE\n1.2.840.113635.100.6.1.13=critical,DER:0500\n' >leaf.ext
printf 'basicConstraints=critical,CA:FALSE\n' >plain.ext

# issue NAME SUBJECT EXTENSIONS ISSUER
issue() {
	openssl req -newkey rsa:2048 -nodes -keyout "$1.key" -subj "$2" -out "$1.csr" 2>/dev/null
	if [ "$4" = self ]; then
		openssl x509 -req -in "$1.csr" -signkey "$1.key" -sha256 -days 36500 -extfile "$3" -out "$1.pem" 2>/dev/null
	else
		openssl x509 -req -in "$1.csr" -CA "$4.pem" -CAkey "$4.key" -set_serial "0x$(openssl rand -hex 8)" -sha256 -days 36500 \
			-extfile "$3" -out "$1.pem" 2>/dev/null
	fi
}
# sign OUTPUT LEAF OTHERS...
sign() {
	name=$1 leaf=$2
	shift 2
	: >chain.pem
	for c; do cat "$c.pem" >>chain.pem; done
	openssl cms -sign -binary -in content -signer "$leaf.pem" -inkey "$leaf.key" -certfile chain.pem -md sha256 -outform DER -out "$out/$name.cms"
}
echo 'code directory' >content
person='/O=Test Team/OU=TESTTEAM01/CN=Developer ID Application: Test Team'
issue root '/O=Test/CN=Test Root' ca.ext self
issue middle '/O=Test/CN=Test Middle' middle.ext root
issue leaf "$person" leaf.ext middle
sign good leaf middle root
issue foreign '/O=Test/CN=Test Root' ca.ext self
issue foreignmiddle '/O=Test/CN=Test Middle' middle.ext foreign
issue foreignleaf "$person" leaf.ext foreignmiddle
sign foreign-root foreignleaf foreignmiddle foreign
# claims the real root as its issuer, which did not sign it
sign false-middle foreignleaf foreignmiddle root
issue plain "$person" plain.ext middle
sign not-developer-id plain middle root
issue fake "$person" leaf.ext leaf
sign issued-by-leaf fake leaf root
openssl x509 -in root.pem -outform DER -out "$out/root.der"
