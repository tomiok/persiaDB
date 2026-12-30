#!/usr/bin/env bash
# Regenerates the TEST certificates of this directory (ROADMAP 13.0.11). They are credentials of nothing: the
# private keys are public, in this repository, and no server outside the tests may ever use them.
#
#   bash generate.sh        # needs openssl 3; replaces every .pem and .key here
#   bash generate.sh worst  # replaces the three test-worst files only, which share nothing with the others
#
# P-256 keys in PKCS#8, valid for 100 years, so no test fails for a date. The exceptions, each for one test:
# test-expired-client was valid for one day of 2020 and test-future-client will be for one day of 2120 (a
# certificate that is not valid at this time); test-server-sec1.key is the TEST server's key in SEC1 and
# test-rsa-server an RSA certificate with its key in PKCS#1 (the three forms of a key the server reads);
# test-plain-anchor is a self-signed certificate that says it is no CA, and test-plain-client one it signed (the
# server takes every certificate of `--tls-client-ca` as a trust anchor). The signing keys are deleted after
# signing: to add a certificate, regenerate them all.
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
issue() { # issue NAME SUBJECT SIGNER EXTENSIONS: the certificate of the key NAME.key, signed by SIGNER
    openssl req -new -key "$1.key" -subj "$2" -out "$1.csr"
    printf '%s\n' "$4" >"$1.ext"
    openssl x509 -req -in "$1.csr" -CA "$3.pem" -CAkey "$3.key" -CAcreateserial -sha256 -days "$days" \
        -extfile "$1.ext" -out "$1.pem" 2>/dev/null
    rm -f "$1.csr" "$1.ext"
}
leaf() { # leaf NAME SUBJECT SIGNER EXTENSIONS
    key "$1.key"
    issue "$@"
}
dated() { # dated NAME SUBJECT CA EXTENSIONS START END: a leaf valid from START to END. `openssl x509 -req` of
    # openssl 3.0 takes no dates, so this one is signed by `openssl ca`, which needs its files beside it for the
    # time it runs.
    key "$1.key"
    openssl req -new -key "$1.key" -subj "$2" -out "$1.csr"
    printf '%s\n' "$4" >"$1.ext"
    : >ca-index.txt
    echo 01 >ca-serial
    printf '[ca]\ndefault_ca=test\n[test]\ndatabase=ca-index.txt\nnew_certs_dir=.\nserial=ca-serial\ndefault_md=sha256\npolicy=any\nunique_subject=no\n[any]\ncommonName=supplied\n' >ca.cnf
    openssl ca -batch -config ca.cnf -cert "$3.pem" -keyfile "$3.key" -notext \
        -startdate "$5" -enddate "$6" -extfile "$1.ext" -in "$1.csr" -out "$1.pem" 2>/dev/null
    rm -f "$1.csr" "$1.ext" ca.cnf ca-index.txt ca-index.txt.attr ca-index.txt.old ca-serial ca-serial.old 01.pem
}
server=$'basicConstraints=CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth\nsubjectAltName=DNS:localhost,IP:127.0.0.1,IP:::1'
client=$'basicConstraints=CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=clientAuth'
# The worst chain the server's limit of 2 intermediates admits (SPEC §12.3; ROADMAP 13.0.56): test-worst-ca holds two
# CAs of one name with P-384 keys, as during a rotation, and test-worst-chain a client's certificate and two
# intermediates with keys of their own, all three issued in that name and by neither CA, so the library tries every
# order of them under each CA. Nothing here chains to test-ca.
worst() {
    local name="/CN=Persia DB TEST CA with a P-384 key (not a real CA)" n
    for n in 1 2; do
        openssl ecparam -name secp384r1 -genkey -noout | openssl pkcs8 -topk8 -nocrypt -out "worst-ca$n.key"
        openssl req -x509 -new -key "worst-ca$n.key" -sha384 -days "$days" -subj "$name" \
            -addext "basicConstraints=critical,CA:TRUE" -addext "keyUsage=critical,keyCertSign,cRLSign" \
            -out "worst-ca$n.pem"
        ca "worst-i$n" "$name"
    done
    ca worst-stranger "$name"
    leaf test-worst-chain "/CN=Persia DB TEST client of no CA" worst-stranger "$client"
    cat worst-ca1.pem worst-ca2.pem >test-worst-ca.pem
    cat worst-i1.pem worst-i2.pem >>test-worst-chain.pem
    rm -f worst-*
    note test-worst-ca.pem "CA CERTIFICATES"
    note test-worst-chain.pem "CERTIFICATE CHAIN"
    note test-worst-chain.key "PRIVATE KEY"
}
if [ "${1:-}" = worst ]; then
    worst
    exit
fi
ca test-ca "/CN=Persia DB TEST CA (not a real CA)"
ca test-other-ca "/CN=Persia DB TEST other CA (not a real CA)"
leaf test-server "/CN=Persia DB TEST server" test-ca "$server"
openssl ec -in test-server.key -out test-server-sec1.key 2>/dev/null
openssl genrsa -traditional -out test-rsa-server.key 2048 2>/dev/null
issue test-rsa-server "/CN=Persia DB TEST server with an RSA key" test-ca "$server"
leaf test-client "/CN=Persia DB TEST client" test-ca "$client"
leaf test-other-client "/CN=Persia DB TEST client of the other CA" test-other-ca "$client"
dated test-expired-client "/CN=Persia DB TEST client whose certificate expired in 2020" test-ca "$client" \
    20200101000000Z 20200102000000Z
dated test-future-client "/CN=Persia DB TEST client whose certificate starts in 2120" test-ca "$client" \
    21200101000000Z 21200102000000Z
key test-plain-anchor.key
openssl req -x509 -new -key test-plain-anchor.key -sha256 -days "$days" \
    -subj "/CN=Persia DB TEST certificate that is no CA" \
    -addext "basicConstraints=critical,CA:FALSE" -addext "keyUsage=critical,digitalSignature" -out test-plain-anchor.pem
leaf test-plain-client "/CN=Persia DB TEST client signed by a certificate that is no CA" test-plain-anchor "$client"
rm -f test-ca.key test-other-ca.key test-plain-anchor.key ./*.srl
for name in test-ca test-other-ca; do note "$name.pem" "CA CERTIFICATE"; done
note test-plain-anchor.pem "CERTIFICATE"
for name in test-server test-rsa-server test-client test-other-client test-expired-client test-future-client \
    test-plain-client; do
    note "$name.pem" "CERTIFICATE"
    note "$name.key" "PRIVATE KEY"
done
note test-server-sec1.key "PRIVATE KEY"
worst
