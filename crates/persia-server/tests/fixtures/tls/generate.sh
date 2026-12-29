#!/usr/bin/env bash
# Regenerates the TEST certificates of this directory (ROADMAP 13.0.11). They are credentials of nothing: the
# private keys are public, in this repository, and no server outside the tests may ever use them.
#
#   bash generate.sh        # needs openssl 3; replaces every .pem and .key here
#
# P-256 keys, valid for 100 years, so no test fails for a date. The two CA keys are deleted after signing: to add
# a certificate, regenerate them all.
set -euo pipefail
cd "$(dirname "$0")"
days=36500
note() { # note FILE TEXT: the comment that marks a test file, above its PEM block
    local body
    body=$(cat "$1")
    printf '# TEST %s of the Persia DB tests (crates/persia-server/tests/fixtures/tls): public, never a real credential.\n%s\n' "$2" "$body" >"$1"
}
key() { openssl ecparam -name prime256v1 -genkey -noout | openssl pkcs8 -topk8 -nocrypt -out "$1"; }
ca() { # ca NAME SUBJECT
    key "$1.key"
    openssl req -x509 -new -key "$1.key" -sha256 -days "$days" -subj "$2" \
        -addext "basicConstraints=critical,CA:TRUE" -addext "keyUsage=critical,keyCertSign,cRLSign" -out "$1.pem"
}
leaf() { # leaf NAME SUBJECT CA EXTENSIONS
    key "$1.key"
    openssl req -new -key "$1.key" -subj "$2" -out "$1.csr"
    printf '%s\n' "$4" >"$1.ext"
    openssl x509 -req -in "$1.csr" -CA "$3.pem" -CAkey "$3.key" -CAcreateserial -sha256 -days "$days" \
        -extfile "$1.ext" -out "$1.pem" 2>/dev/null
    rm -f "$1.csr" "$1.ext"
}
ca test-ca "/CN=Persia DB TEST CA (not a real CA)"
ca test-other-ca "/CN=Persia DB TEST other CA (not a real CA)"
leaf test-server "/CN=Persia DB TEST server" test-ca \
    $'basicConstraints=CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth\nsubjectAltName=DNS:localhost,IP:127.0.0.1,IP:::1'
leaf test-client "/CN=Persia DB TEST client" test-ca \
    $'basicConstraints=CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=clientAuth'
leaf test-other-client "/CN=Persia DB TEST client of the other CA" test-other-ca \
    $'basicConstraints=CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=clientAuth'
rm -f test-ca.key test-other-ca.key ./*.srl
for name in test-ca test-other-ca; do note "$name.pem" "CA CERTIFICATE"; done
for name in test-server test-client test-other-client; do
    note "$name.pem" "CERTIFICATE"
    note "$name.key" "PRIVATE KEY"
done
