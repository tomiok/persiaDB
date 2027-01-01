#!/usr/bin/env bash
# The cloud backends against the emulators of docker-compose.dev.yml (ROADMAP 12.2.4; SPEC §10.1.2): MinIO (S3),
# fake-gcs-server (GCS) and Azurite (Azure). `just integration` and CI's `emulators` job run this file. It is not part
# of `just check`: it needs Docker and, the first time, the network (the three images, pinned by digest).
#
#   scripts/emulators.sh          start them, make the bucket and the container, run the tests, stop them
#   scripts/emulators.sh --keep   the same, and leave them running (`just dev-down` stops them)
#
# Emulators that exist before, running or stopped (`just dev-up`), are left running: removing them deletes their data.
#
# What an emulator cannot show is said in SPEC §10.1.2, "What the emulators show": no real provider is reached here.
# The credentials are the fixed development values of docker-compose.dev.yml and Azurite's published key, no secrets.
#
# Needs bash 4.4 or later, Docker with compose, curl 7.75 or later (`--aws-sigv4`), openssl and GNU date.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."
readonly BUCKET=persia-emulator
compose() { docker compose -f docker-compose.dev.yml "$@"; }

keep=false
case "${1:-}" in
"") ;;
--keep) keep=true ;;
*)
    echo "emulators: unknown argument: $1" >&2
    exit 2
    ;;
esac

if [ -n "$(compose ps --all --quiet)" ]; then
    echo "emulators: some exist already: they are left running at the end" >&2
    keep=true
fi

finish() {
    local status=$?
    if [ "$status" -ne 0 ]; then
        compose logs --tail 50 >&2 || true
    fi
    if [ "$keep" = false ]; then
        compose down --volumes >&2 || status=1
    fi
    exit "$status"
}
trap finish EXIT

compose up -d

# Runs `"$@"` (a curl that prints the HTTP status) until it answers one of the statuses in $2: the emulators take a
# moment to listen. 30 tries, 1 s apart; the last answer is shown when none is right.
until_status() {
    local name=$1 wanted=$2 got=""
    shift 2
    for _ in $(seq 30); do
        got=$("$@" 2>&1) || got="no answer ($got)"
        case " $wanted " in *" $got "*) return 0 ;; esac
        sleep 1
    done
    echo "emulators: $name: ${*: -1} answered $got, not one of: $wanted" >&2
    return 1
}

status=(curl -sS -m 5 -o /dev/null -w '%{http_code}')

# 409: it is there already (`--keep` before).
until_status MinIO "200 409" "${status[@]}" -X PUT --aws-sigv4 "aws:amz:us-east-1:s3" \
    --user persia:persia-dev-password "http://127.0.0.1:9000/$BUCKET"

# fake-gcs-server routes by `Host`: `localhost`, its -public-host, never 127.0.0.1.
until_status fake-gcs-server "200 409" "${status[@]}" -H 'Content-Type: application/json' \
    -d "{\"name\":\"$BUCKET\"}" http://localhost:4443/storage/v1/b

# Azurite signs like Azure: an account SAS for one hour, made with its published key.
account=devstoreaccount1
key='Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw=='
version=2022-11-02
expiry=$(date -u -d '+1 hour' +%Y-%m-%dT%H:%M:%SZ)
hexkey=$(printf %s "$key" | base64 -d | od -An -tx1 | tr -d ' \n')
signature=$(printf '%s\ncw\nb\nco\n\n%s\n\nhttps,http\n%s\n\n' "$account" "$expiry" "$version" |
    openssl dgst -sha256 -mac HMAC -macopt "hexkey:$hexkey" -binary | base64 | sed 's/+/%2B/g; s,/,%2F,g; s/=/%3D/g')
sas="sv=$version&ss=b&srt=co&sp=cw&se=$expiry&spr=https,http&sig=$signature"
until_status Azurite "201 409" "${status[@]}" -X PUT -H "x-ms-version: $version" -H 'Content-Length: 0' \
    "http://127.0.0.1:10000/$account/$BUCKET?restype=container&$sas"

# The names of others under foreign/, beside two keys (`the_names_of_others_are_skipped`): what each server takes of a
# folder marker, an empty segment, a dot segment, a control character, `\\` and `:`. MinIO refuses the segments.
# fake-gcs-server is given no control character, which its XML shows as U+FFFD, a character of a key. Nor is Azurite, for
# its own listing then answers 500, and it is given no `\`, which it stores as `/`.
seed() {
    local name=$1 wanted=$2
    shift 2
    until_status "$name" "$wanted" "${status[@]}" "$@"
}
for object in key a/key folder/ a/folder/ back%5Cslash c%3Aolon ctl%01 dir%01/x; do
    seed MinIO 200 -X PUT --aws-sigv4 "aws:amz:us-east-1:s3" --user persia:persia-dev-password \
        --data-binary x "http://127.0.0.1:9000/$BUCKET/foreign/$object"
done
for object in key a/key folder/ a//b a/%2E/b back%5Cslash c%3Aolon; do
    seed fake-gcs-server 200 -X POST --data-binary x \
        "http://localhost:4443/upload/storage/v1/b/$BUCKET/o?uploadType=media&name=foreign/$object"
done
for object in key a/key folder/ a//b a/%2E/b c%3Aolon; do
    # As written: curl takes a dot segment out of a path. (With `--aws-sigv4` a newer curl refuses the flag.)
    seed Azurite 201 --path-as-is -X PUT -H "x-ms-version: $version" -H 'x-ms-blob-type: BlockBlob' --data-binary x \
        "http://127.0.0.1:10000/$account/$BUCKET/foreign/$object?$sas"
done

PERSIA_EMULATOR_BUCKET=$BUCKET cargo test -p persia-cloud --features emulators --test emulators
