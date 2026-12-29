#!/usr/bin/env bash
# Regenerates the TEST certificates of this directory (ROADMAP 13.0.11). They are credentials of nothing: the
# private keys are public, in this repository, and no server outside the tests may ever use them.
#
#   bash generate.sh        # needs openssl 3; replaces every .pem and .key here
#
# P-256 keys, valid for 100 years, so no test fails for a date; test-expired-client was valid for one day of 2020,
# for the test of a certificate that is not valid any more. The two CA keys are deleted after signing: to add a
# certificate, regenerate them all.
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
expired() { # expired NAME SUBJECT CA EXTENSIONS: a leaf valid on 2020-01-01 only. `openssl x509 -req` of openssl 3.0
    # takes no dates, so this one is signed by `openssl ca`, which needs its files beside it for the time it runs.
    key "$1.key"
    openssl req -new -key "$1.key" -subj "$2" -out "$1.csr"
    printf '%s\n' "$4" >"$1.ext"
    : >ca-index.txt
    echo 01 >ca-serial
    printf '[ca]\ndefault_ca=test\n[test]\ndatabase=ca-index.txt\nnew_certs_dir=.\nserial=ca-serial\ndefault_md=sha256\npolicy=any\nunique_subject=no\n[any]\ncommonName=supplied\n' >ca.cnf
    openssl ca -batch -config ca.cnf -cert "$3.pem" -keyfile "$3.key" -notext \
        -startdate 20200101000000Z -enddate 20200102000000Z -extfile "$1.ext" -in "$1.csr" -out "$1.pem" 2>/dev/null
    rm -f "$1.csr" "$1.ext" ca.cnf ca-index.txt ca-index.txt.attr ca-index.txt.old ca-serial ca-serial.old 01.pem
}
ca test-ca "/CN=Persia DB TEST CA (not a real CA)"
ca test-other-ca "/CN=Persia DB TEST other CA (not a real CA)"
leaf test-server "/CN=Persia DB TEST server" test-ca \
    $'basicConstraints=CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth\nsubjectAltName=DNS:localhost,IP:127.0.0.1,IP:::1'
leaf test-client "/CN=Persia DB TEST client" test-ca \
    $'basicConstraints=CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=clientAuth'
leaf test-other-client "/CN=Persia DB TEST client of the other CA" test-other-ca \
    $'basicConstraints=CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=clientAuth'
expired test-expired-client "/CN=Persia DB TEST client whose certificate expired in 2020" test-ca \
    $'basicConstraints=CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=clientAuth'
rm -f test-ca.key test-other-ca.key ./*.srl
for name in test-ca test-other-ca; do note "$name.pem" "CA CERTIFICATE"; done
for name in test-server test-client test-other-client test-expired-client; do
    note "$name.pem" "CERTIFICATE"
    note "$name.key" "PRIVATE KEY"
done
