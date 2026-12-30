#!/usr/bin/env bash
# Builds the image of persia-server from the Dockerfile and tests it (ROADMAP 13.0.14, 11.5.2; SPEC §14 "The
# image"). `just image` runs this file. It is not part of `just check`: it needs Docker, the network (the two base
# images and the crates) and a release build of the server. Nothing is pushed: the image stays local, tagged
# `persia-server:local` (or $PERSIA_IMAGE).
#
#   scripts/image.sh             build, then test
#   PERSIA_IMAGE_JOBS=2 ...      cargo's job count inside the build (a machine short of memory)
#
# What is tested, on a container with a read-only root filesystem, no capabilities and a new volume for /data:
#
# - the image's user is 65532 and it declares no HEALTHCHECK; the server's process runs as that user;
# - its stop signal is SIGTERM, its volume /data, and its default arguments the two of SPEC §14;
# - it holds no shell, no package manager and nothing to probe with, and it holds the server;
# - started with the image's own arguments it refuses to start, exit 2, and says what is missing: an address
#   beyond loopback and no authentication (SPEC §12.3);
# - with a key file it answers /livez and /readyz, serves a call that carries the key (`Stats`, gRPC status 0)
#   and refuses the same call without one (status 16, PERSIA_UNAUTHENTICATED);
# - SIGTERM (`docker stop`) ends it with exit 0 within the stop bound;
# - the database is on the volume: a second container on that volume starts with `--must-exist`;
# - docker-compose.yml is a valid compose file, and what it resolves to has the properties SPEC §14 states of the
#   example: a read-only root filesystem, every capability dropped and none added, the database on a named volume
#   at /data and no other mount, the key file as a secret that the command reads, and every published port on the
#   host's loopback. The example itself is not started.
#
# Needs bash 4.4 or later (an empty array under `set -u`), GNU date (`%N`) and Docker with compose.
# The key is random and made here, in a temporary directory that is removed: it is a test key and no credential.
# The calls are gRPC over cleartext HTTP/2 by curl: `Stats` has an empty request, five zero bytes on the wire.
set -euo pipefail

cd "$(dirname "$0")/.."
image=${PERSIA_IMAGE:-persia-server:local}
port=7878
# The stop bound of the server (`--shutdown-timeout`, 5 s by default) and a margin for the container's own end.
stop_limit_ms=8000

for tool in docker curl sha256sum od tar; do
    command -v "$tool" >/dev/null || { echo "image: $tool is needed" >&2; exit 1; }
done

work=$(mktemp -d)
suffix=$$
volume="persia-image-test-$suffix"
containers=()
cleanup() {
    for container in "${containers[@]}"; do
        docker rm --force "$container" >/dev/null 2>&1 || true
    done
    docker volume rm --force "$volume" >/dev/null 2>&1 || true
    rm -rf "$work"
}
trap cleanup EXIT

fail() {
    echo "image: FAILED: $*" >&2
    for container in "${containers[@]}"; do
        echo "--- the log of $container" >&2
        docker logs "$container" >&2 2>&1 || true
    done
    exit 1
}

echo "image: building $image"
docker build --tag "$image" ${PERSIA_IMAGE_JOBS:+--build-arg "JOBS=$PERSIA_IMAGE_JOBS"} .

user=$(docker image inspect --format '{{.Config.User}}' "$image")
[ "$user" = "65532:65532" ] || fail "the image's user is '$user', not 65532:65532"
healthcheck=$(docker image inspect --format '{{if .Config.Healthcheck}}yes{{else}}no{{end}}' "$image")
[ "$healthcheck" = "no" ] || fail "the image declares a HEALTHCHECK"
# `docker stop` below would pass with SIGINT too: the server stops on either (SPEC §14).
stop_signal=$(docker image inspect --format '{{.Config.StopSignal}}' "$image")
[ "$stop_signal" = "SIGTERM" ] || fail "the image's stop signal is '$stop_signal', not SIGTERM"
arguments=$(docker image inspect --format '{{json .Config.Cmd}}' "$image")
[ "$arguments" = '["--db","/data/app.persia","--listen","0.0.0.0:7878"]' ] \
    || fail "the image's default arguments are $arguments"
volumes=$(docker image inspect --format '{{json .Config.Volumes}}' "$image")
[ "$volumes" = '{"/data":{}}' ] || fail "the image's volumes are $volumes, not /data alone"

# Every file of the image, from a container that is made and never started: nothing to run beside the server.
containers+=("persia-image-files-$suffix")
docker create --name "persia-image-files-$suffix" "$image" >/dev/null
docker export "persia-image-files-$suffix" | tar -t >"$work/files"
grep -qx 'usr/local/bin/persia-server' "$work/files" || fail "the image does not hold the server"
tools=$(grep -E '(^|/)(sh|bash|dash|ash|busybox|apt|apt-get|dpkg|curl|wget)$' "$work/files" || true)
[ -z "$tools" ] || fail "the image holds a shell, a package manager or a probe: $tools"

# The key and its file. chmod: the server's user in the container is not this one.
key=$(od -An -N32 -tx1 /dev/urandom | tr -d ' \n')
printf '# A TEST key file of scripts/image.sh: the digest of a random key that is thrown away.\nsha256:%s\n' \
    "$(printf %s "$key" | sha256sum | cut -d' ' -f1)" >"$work/test-api-keys"
chmod 0755 "$work"
chmod 0644 "$work/test-api-keys"
printf '\0\0\0\0\0' >"$work/empty-message"
docker volume create "$volume" >/dev/null

# run <name> <server arguments...>: a container as an operator should run it.
run() {
    local name=$1
    shift
    containers+=("$name")
    docker run --detach --name "$name" --read-only --cap-drop ALL --security-opt no-new-privileges:true \
        --publish "127.0.0.1::$port" --volume "$volume:/data" \
        --volume "$work/test-api-keys:/run/secrets/test-api-keys:ro" "$image" "$@" >/dev/null
}

# address <name>: the host address the container's port is published on.
address() {
    docker port "$1" "$port/tcp" | head -n 1
}

# ready <name> <address>: waits for /readyz, for 100 attempts of 2 s at most each, 0.2 s apart.
ready() {
    local attempt
    for attempt in $(seq 1 100); do
        if [ "$(curl --silent --max-time 2 --output /dev/null --write-out '%{http_code}' "http://$2/readyz")" = "200" ]; then
            return 0
        fi
        [ "$(docker inspect --format '{{.State.Running}}' "$1")" = "true" ] || fail "$1 ended before it was ready"
        sleep 0.2
    done
    fail "$1 was not ready after $attempt attempts"
}

# stats <address> <headers file> [key]: one `Stats` call; the response's headers and trailers go to the file. The
# key goes to curl in a file and not in its arguments, which other users of the machine can read (SPEC §14).
stats() {
    local authorization=()
    if [ $# -ge 3 ]; then
        printf 'authorization: Bearer %s\n' "$3" >"$work/authorization"
        authorization=(--header "@$work/authorization")
    fi
    curl --silent --show-error --max-time 10 --http2-prior-knowledge --request POST \
        --header 'content-type: application/grpc' --header 'te: trailers' "${authorization[@]}" \
        --data-binary "@$work/empty-message" --dump-header "$2" --output /dev/null \
        "http://$1/persia.v1.PersiaService/Stats"
}

# stopped <name>: `docker stop`, which is SIGTERM; exit 0 within the bound.
stopped() {
    local began ended code
    began=$(date +%s%3N)
    docker stop --time 30 "$1" >/dev/null
    ended=$(date +%s%3N)
    code=$(docker inspect --format '{{.State.ExitCode}}' "$1")
    [ "$code" = "0" ] || fail "$1 exited with $code on SIGTERM"
    [ $((ended - began)) -le "$stop_limit_ms" ] || fail "$1 took $((ended - began)) ms to stop"
    echo "image: $1 stopped with exit 0 in $((ended - began)) ms"
}

echo "image: the image's own arguments, no authentication"
containers+=("persia-image-open-$suffix")
docker run --detach --name "persia-image-open-$suffix" --read-only --volume "$volume:/data" "$image" >/dev/null
code=$(timeout 30 docker wait "persia-image-open-$suffix") || fail "the server without authentication did not end"
[ "$code" = "2" ] || fail "the server without authentication exited with $code, not 2"
# Exit 2 is every usage error: this one is the listen rule's, which names the flags that satisfy it.
docker logs "persia-image-open-$suffix" >"$work/open-log" 2>&1
grep -qF -- '--allow-unauthenticated' "$work/open-log" \
    || fail "the refusal does not say what is missing: $(cat "$work/open-log")"

echo "image: with a key file"
first="persia-image-test-$suffix"
run "$first" --db /data/app.persia --listen "0.0.0.0:$port" --api-keys-file /run/secrets/test-api-keys
at=$(address "$first")
ready "$first" "$at"
[ "$(curl --silent --max-time 2 --output /dev/null --write-out '%{http_code}' "http://$at/livez")" = "200" ] \
    || fail "/livez is not 200"
uid=$(docker top "$first" -eo pid,uid,comm | awk '$3 ~ /^persia-server/ { print $2 }')
[ "$uid" = "65532" ] || fail "the server runs as '$uid', not 65532"

stats "$at" "$work/with-key" "$key" || fail "the call with a key failed"
grep -qi '^grpc-status: 0' "$work/with-key" || fail "the call with a key: $(tr -d '\r' <"$work/with-key")"
stats "$at" "$work/without-key" || fail "the call without a key failed"
grep -qi '^grpc-status: 16' "$work/without-key" \
    || fail "the call without a key: $(tr -d '\r' <"$work/without-key")"
grep -qi '^persia-error-code: PERSIA_UNAUTHENTICATED' "$work/without-key" \
    || fail "the call without a key: $(tr -d '\r' <"$work/without-key")"
docker logs "$first" >"$work/log" 2>&1
if grep -qF "$key" "$work/log"; then
    fail "the key is in the server's log"
fi
# What the container's own layer holds beside the image: only the mount point Docker made for the key file. The
# root filesystem is read-only here, so a write would have failed in the server first: this holds the listing.
docker diff "$first" >"$work/diff" || fail "docker diff failed"
changed=$(grep -v -E '^[AC] /run(/secrets(/test-api-keys)?)?$' "$work/diff" || true)
[ -z "$changed" ] || fail "the server changed its root filesystem: $changed"
stopped "$first"

echo "image: the database is on the volume"
second="persia-image-again-$suffix"
run "$second" --db /data/app.persia --must-exist --listen "0.0.0.0:$port" \
    --api-keys-file /run/secrets/test-api-keys
ready "$second" "$(address "$second")"
stopped "$second"

echo "image: docker-compose.yml"
# The example names a key file beside it, which a checkout does not have: the check runs on a copy with one.
cp docker-compose.yml "$work/docker-compose.yml"
cp "$work/test-api-keys" "$work/persia-api-keys"
docker compose --file "$work/docker-compose.yml" config >"$work/compose-config" \
    || fail "docker-compose.yml is not valid"
# What the example resolves to, as compose prints it: its one service, a key of the service at four spaces and
# what the key holds deeper. Each property is looked for under its own key, as a whole line: `- ALL` under
# `cap_add` or `read_only: true` of a mount is not the property.
compose="$work/compose-config"
services=$(awk '/^services:$/ { inside = 1; next } /^[^ ]/ { inside = 0 } inside && /^  [^ ]/' "$compose" | wc -l)
[ "$services" -eq 1 ] || fail "docker-compose.yml has $services services, not one"
# under <key>: the lines the service's <key> holds.
under() {
    awk -v key="    $1:" '
        $0 == key { inside = 1; next }
        inside && substr($0, 1, 6) != "      " { inside = 0 }
        inside { print }' "$compose"
}
# holds <key> <line>: whether the service's <key> holds <line>, a whole line.
holds() {
    under "$1" >"$work/under"
    grep -qxF -- "$2" "$work/under"
}
grep -qx '    read_only: true' "$compose" || fail "docker-compose.yml: the root filesystem is not read-only"
[ "$(under cap_drop)" = "      - ALL" ] || fail "docker-compose.yml: cap_drop is not ALL alone: $(under cap_drop)"
for key in cap_add privileged devices; do
    if grep -q "^    $key:" "$compose"; then
        fail "docker-compose.yml: the service has $key"
    fi
done
holds security_opt '      - no-new-privileges:true' || fail "docker-compose.yml: no-new-privileges is not set"
# The key file: the server is told to read it, and it is the secret, mounted where the flag says.
flag=$(under command | grep -x -A 1 -- '      - --api-keys-file' | tail -n 1 || true)
[ "$flag" = "      - /run/secrets/persia-api-keys" ] \
    || fail "docker-compose.yml: the command does not read the key file: $(under command)"
holds secrets '      - source: persia-api-keys' || fail "docker-compose.yml: the key file is not the service's secret"
holds secrets '        target: /run/secrets/persia-api-keys' \
    || fail "docker-compose.yml: the secret is not mounted where the command reads it"
# The database on a named volume at /data, and no other mount.
mounts=$(under volumes | grep '^      - type: ' || true)
[ "$mounts" = "      - type: volume" ] || fail "docker-compose.yml: its mounts are not one named volume: $mounts"
holds volumes '        target: /data' || fail "docker-compose.yml: the volume is not at /data"
# The example serves cleartext: every port it publishes is on the host's loopback.
published=$(under ports | grep -c '^        published: ' || true)
loopback=$(under ports | grep -c -x '        host_ip: 127\.0\.0\.1' || true)
if [ "$published" -lt 1 ] || [ "$published" != "$loopback" ]; then
    fail "docker-compose.yml publishes $published ports, $loopback of them on 127.0.0.1"
fi

echo "image: OK ($image)"
