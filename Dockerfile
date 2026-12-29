# The image of persia-server (ROADMAP 13.0.14; SPEC §14 "The image"): the binary and nothing to run beside it.
#
#   just image            # builds persia-server:local and tests it (scripts/image.sh); needs Docker
#   docker build -t persia-server:local .
#
# Two stages. The builder is the official Rust image at the version rust-toolchain.toml pins (`cargo test -p xtask`
# holds the two together; rust-toolchain.toml itself is left out of the build context, so rustup downloads nothing).
# The runtime is distroless `cc`: glibc, libgcc and the CA bundle, with no shell and no package manager, so nothing
# in it probes the server (no HEALTHCHECK: an orchestrator asks /livez and /readyz, SPEC §14). Both are Debian 12, so
# the binary runs on the glibc it was linked against, and both are pinned by the digest of their multi-arch index:
# the tag is a readable label. To bump one, look up the new index digest (`docker buildx imagetools inspect
# <image>:<tag>`) and change tag and digest together.
#
# The server runs as the image's `nonroot` user (65532, numeric so an orchestrator can check it) and writes only to
# its database, which lives on the volume /data: the root filesystem can be mounted read-only (`--read-only`).
# No image is published yet (ROADMAP 13.0.15): build it here.

FROM rust:1.100.1-bookworm@sha256:ee8a3230f0354f37138a93947f3e75893448215e160623e125340aa2da114b1d AS builder
WORKDIR /src
COPY . .
# `--build-arg JOBS=2` for a machine short of memory; unset, cargo uses every core.
ARG JOBS=
# /data is made here, where there is a shell, and copied with its owner below: a new volume takes that owner.
RUN cargo build --release --locked -p persia-server ${JOBS:+--jobs "$JOBS"} \
    && mkdir /data

FROM gcr.io/distroless/cc-debian12:nonroot@sha256:9dac0a79194e45a7da0158a9c6da57b217585af0786db3845d1f0ec1a0dd182f
LABEL org.opencontainers.image.title="persia-server" \
      org.opencontainers.image.description="Persia DB server: one database over gRPC, with HTTP health probes" \
      org.opencontainers.image.source="https://github.com/tomiok/persiaDB" \
      org.opencontainers.image.licenses="Apache-2.0"
COPY --from=builder /src/target/release/persia-server /usr/local/bin/persia-server
COPY --from=builder /src/LICENSE /src/NOTICE /usr/share/doc/persia-server/
COPY --from=builder --chown=65532:65532 /data /data
USER 65532:65532
VOLUME ["/data"]
EXPOSE 7878
# SIGTERM is the server's stop (SPEC §14): it answers the calls in flight, commits and exits 0.
STOPSIGNAL SIGTERM
ENTRYPOINT ["/usr/local/bin/persia-server"]
# An address beyond loopback, as a container needs. With these arguments alone the server refuses to start
# (exit 2, SPEC §12.3): add `--api-keys-file` (or TLS with `--tls-client-ca`), as docker-compose.yml does, or
# `--allow-unauthenticated`. Arguments given to `docker run` replace this whole list.
CMD ["--db", "/data/app.persia", "--listen", "0.0.0.0:7878"]
