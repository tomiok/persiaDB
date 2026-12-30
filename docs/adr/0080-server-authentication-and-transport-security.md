# ADR-0080: Server authentication and transport security: TLS by rustls on ring with the server's own handshake, API keys as SHA-256 digests in a file, optional client certificates, and no start on a public address without authentication

- Status: proposed
- Date: 2026-12-29
- Related: SPEC §12.2 ("Load limits", "Health", "Errors"), §12.3, §14, §17; ROADMAP 13.0.11, 13.0.27, 13.0.51,
  13.0.52, 13.0.53, 11.4.1, 11.4.10–11.4.12; ADR-0001, ADR-0002, ADR-0063, ADR-0078, ADR-0079 (items 12, 13, 14, 15)

## Context

Until this decision the server had no authentication and spoke cleartext, so its default address was loopback
(SPEC §14). ROADMAP 13.0.11 asks for API keys, TLS by rustls, and optional mTLS, with rustls on ring (ADR-0078 bans
`aws-lc-*`, `openssl*` and `native-tls`). SPEC §12.3 was one line. The owner proposed the design on 2026-12-29 and
decided the open points after a design step that ran the experiments below on a scratch copy of the server
(part 40). Out of scope by the owner's decision: scoped keys, enforced filters and key expiry (ROADMAP 11.4.10 to
11.4.12, v1.1), configuration from the environment or a file (11.4.1), and the image build in CI (13.0.15).

Three facts shaped it.

- **The health checks share the port** (ADR-0079 item 13): a probe is an HTTP/1.1 `GET` with no key and, under
  Kubernetes, no client certificate, on a connection that may be one of the reserve (item 14).
- **tonic 0.14.11's TLS serves `h2` only.** Its `tls-ring` feature builds a rustls configuration whose ALPN list
  is `h2` and nothing else, with no setting for it. Measured with the feature on: a probe by `curl --http1.1`
  (ALPN `http/1.1`) fails its handshake (curl's exit status 35), while one that offers both or none is answered.
  Go's HTTP client offers either both or none, so the kubelet's probe would pass, but any HTTP/1.1-only client
  would not. tonic also bounds a handshake with a timeout of its own and reads the files through its own types,
  which leaves no way to replace a certificate without a new server (ROADMAP 13.0.51).
- **The server already owns its listener** (ADR-0079 item 12): the stream of connections it gives tonic is its
  own code, and tonic takes any stream of connections that implement its `Connected`.

## Decision

1. **rustls on the ring provider, installed as the process's default at the start.** `persia-server` depends on
   `rustls` (already allowed for the binaries, ADR-0078) and builds its configuration with the ring provider named
   explicitly, with rustls's safe default versions (TLS 1.2 and 1.3). It also installs that provider as the
   process's default before anything else, so no code in the process can fall back to another one. The PEM files
   are parsed by rustls's own types (`rustls::pki_types`), so no PEM crate is added. rustls deprecated the ring
   provider in 0.23.48 for its lack of post-quantum key exchange; ADR-0078 took ring anyway, since rustls's
   default provider needs cmake, and the cost here is the same: the server offers no post-quantum key exchange
   until that decision changes.

2. **The handshake is the server's own, with `tokio-rustls` as a direct dependency** (owner, 2026-12-29).
   `tokio-rustls` 0.26 was already in the lock file through `reqwest` and `tonic`; it becomes a direct dependency
   of `persia-server` only (`cargo xtask check-deps`), and tonic's `tls-ring` feature stays off in the server
   itself. The server's stream of connections accepts, then runs each handshake in a task of its own, and yields
   the connection when its handshake has finished. What that buys, each measured on the scratch copy:
   - ALPN `h2` and `http/1.1`: a probe by `curl --http1.1` is answered 200 over TLS.
   - One bound: the 10 seconds of the peer that never speaks (ADR-0079 item 12) now run from the accept to the
     first byte of a request, handshake included, and a connection of the reserve still lives 1 second, handshake
     included (a half-sent `ClientHello` on a reserve connection was closed after 1.003 s). Without a timer of
     the server's own after the handshake, a peer that finished it and sent no request was closed by the
     transport's library after its 30 seconds (found by a mutation of this part's tests).
   - The connection carries whether its peer presented a client certificate to each of its requests, through the
     connection information the reserve's mark already travels in (item 14).
   - A later reload replaces the configuration the next handshake reads, with no new transport.
   The server therefore spawns tasks of its own, one a handshake, at most `--max-connections` plus the reserve at
   a time, since a connection holds its place from the accept. A handshake in progress at the stop is dropped: its
   peer reads a closed connection, as it would read a refused one a moment later.

3. **API keys are stored as SHA-256 digests, in a file** (owner, 2026-12-29). `--api-keys-file` names a file of
   `sha256:<64 hex>` lines, read once at the start. `sha2` is already in the workspace for blob ids (ADR-0002) and
   becomes a dependency of `persia-server`. A copy of the file (a backup, a mounted secret read by another
   container) gives no key. SHA-256 is fast, which is acceptable only because a key is random: the SPEC requires
   at least 128 bits and the server refuses a key under 32 characters, so the digest is not a password hash and
   must not be used as one. A slow hash (argon2, bcrypt) would be a new dependency and a cost on every call, which
   the server would then have to cache. No key is a flag's value: a process's arguments are readable by other
   users of the machine.

4. **A call carries `authorization: Bearer <key>` and is refused at its headers.** The request-id service, which
   every request passes (ADR-0079 items 7, 12, 13, 14), checks it after the health checks and the two plain-HTTP
   refusals and before the reserve's refusal and the place among the calls: a peer with no key takes no place,
   has no message read, and is refused the same way whatever the server's load (the reserve's connection is
   still closed after its second, which a peer can see). The service hashes the key it was sent and
   compares the digest with every stored one, with no early exit, in code of its own (32 bytes folded with OR of
   XOR, behind `black_box`, which is a hint to the compiler and no promise): what it compares are digests, so a
   timing difference would say little, and the constant time costs nothing. It removes the header from the
   request before the handler runs.

5. **A new embedded code, `16 PERSIA_UNAUTHENTICATED`** (owner, 2026-12-29), appended to `persia::ErrorCode` and
   to `docs/sdk/c-abi.md`, reserved for the server as `Busy` and `Panic` are reserved for the C ABI: the embedded
   API never returns it. Its gRPC code is `UNAUTHENTICATED`. The alternative, `UNAUTHENTICATED` with no
   `persia-error-code`, would be the one refusal of the service without the key every client branches on. One
   status for every cause (no header, a malformed one, an unknown key, no client certificate): the cause's kind
   goes to the log at `debug`.

6. **Client certificates are asked for and not required by the handshake; the service requires them.**
   `--tls-client-ca` builds a verifier that admits a peer without a certificate and refuses one whose certificate
   does not chain to the CAs. The request-id service refuses every call on a connection without a certificate,
   and answers the health checks on it. Requiring the certificate in the handshake would fail every probe; a
   second port for the probes was rejected in ADR-0079 item 13. With a key file too, a call needs both, and the
   certificate is asked first, so a peer without one learns nothing of a key. A certificate maps to no identity,
   and no revocation list is read.
   - With a client CA the server resumes no session (no session cache, no TLS 1.3 tickets). rustls keeps the
     verified client certificate with a resumable session and does not verify it again at the resumption, so a
     certificate that expired would authenticate for as long as its sessions are resumed. A gRPC connection is
     long-lived, so a full handshake a connection costs little. Without a client CA sessions are resumed as the
     library's default has it: nothing of a client is verified there.
   - Every certificate of the file is a trust anchor: the library takes any certificate as one, and the server
     reads no extension of it to check that it is a CA's. The file is the operator's.

7. **No start on an address that is not loopback without authentication**, unless `--allow-unauthenticated` says
   so by name. A key file or a client CA satisfies the rule; TLS alone does not, since it authenticates the
   server only. Keys without TLS on such an address start with a warning, not a refusal: a deployment that ends
   TLS in front of the server (a sidecar, a load balancer) is legitimate. The default address stays loopback.

8. **A call needs gRPC's content type: 415 otherwise.** tonic checks neither the HTTP version nor the content
   type of a call (ADR-0079 item 13). Part 38 closed the hole over HTTP/1 with the 505 and noted that no browser
   speaks HTTP/2 in cleartext. Under TLS a browser does speak HTTP/2, and measured on the scratch copy, a call
   posted with `content-type: text/plain` over TLS ran (`grpc-status: 0`). A content type a form can send needs
   no preflight, and the browser would add a client certificate it holds. The request-id service now refuses,
   always, a request over HTTP/2 that is neither a health check nor of content type `application/grpc` (alone, or
   followed by `+` or `;`), as the gRPC protocol says a server should.

9. **The server's log holds no record of the TLS library's own** (found by the security review of part 40).
   rustls logs with the `log` crate, and at `warn` it logs what a peer sent before it authenticated anything: an
   alert, and a server name that is not a host name, quoted, up to the length of a handshake message. With
   `tracing-subscriber`'s default bridge those records were in the server's log at its default level, so a peer
   with no credentials could write lines to it, each with bytes of its own. The binary sets its subscriber as the
   default without installing the bridge: no `log` record is written, at any level, and a failed handshake is the
   server's own line, at `debug`, with the library's reason. Turning rustls's `logging` feature off instead would
   change the workspace's declaration of rustls, which `persia-cloud` shares, and a test build would unify the
   feature back in; dropping `tracing-log` from `tracing-subscriber` is the same fix as a manifest change. What
   is lost is rustls's own detail at `debug` and `trace`.

10. **A file of a flag is at most 1 MiB, and is not read past that** (the same review): the certificate, the
    private key, the client CAs and the key file. A flag that names a device that never ends is refused for its
    length and does not grow the process.

11. **What a handshake may cost** (part 41; ROADMAP 13.0.53). Measured before it was decided, on a release build, as
    processor time of the server for one handshake: 1.34 ms with a P-256 certificate, of which 1 ms was the key
    exchange, because the library's server takes P-384 from any client that offers it; 0.39 ms with X25519. The
    order of the provider's list changes nothing (a fixed rank decides, read in rustls 0.23.49 and seen in a test),
    so the server reads the client's first message before it chooses its configuration (tokio-rustls's
    `LazyConfigAcceptor`): one with X25519 alone for a client that offers it, one with all three groups for any
    other. Dropping P-384 would be simpler, and would refuse the clients whose policy allows nothing else. A client that guesses P-384, as
    rustls's own does on the ring provider, now makes one more round trip on its first connection. A client chain of some 125 certificates
    that verifies nothing cost 16 ms under a CA with a P-256 key and 132 ms under one with P-384: the library stops
    at 100 signatures. The limit is a verifier around the library's, which is asked about no chain of more than 2 intermediates (3
    in part 41; 2 since part 42). The worst chain within a limit is not a cut of the long one, as the first
    measurement had it (3.6 ms, three copies of
    one certificate; found in the review): three intermediates with keys of their own that all carry the CA's name,
    which the server sends to every peer, are tried in every order, 16 signatures and 19.5 ms under a CA with a
    P-384 key, and 39 ms when the file holds two CAs of one name, as during a rotation. So the limit is 2
    (owner, 2026-12-30; ROADMAP 13.0.56): 5 orders, 6.0 ms, and 12.0 ms with two CAs of one name. It refuses the
    clients that send 3 certificates beside their own, a root sent along included, which a server never needs. The
    alternatives: refusing a chain in which two intermediates carry one name (refuses a CA sent with its
    cross-signed twin), and threads of their own for the handshakes (the next lines).
    Handshakes stay on the threads that serve calls: a flood of 16 hostile handshakes at a time leaves a client's
    99th percentile at 4.0 ms (5.5 ms with the two CAs), where it was 86 ms without a limit, and a second pool of threads would add a
    queue whose length needs a bound of its own.

12. **At the limit a new connection replaces one that has authenticated nothing** (owner, 2026-12-30; ROADMAP
    13.0.53). `--max-connections` was one limit for every peer, so whoever opened that many connections and sent one
    byte on each kept every client out for as long as they liked. This narrows ADR-0079 item 14, "refused at the
    limit": it still holds on a server that authenticates nobody, and where every connection has authenticated.
    - Which one goes: the oldest of the address that holds the most. Oldest first alone would let one address with
      many connections push out a client that has just connected from another. The addresses are those of the open
      connections, so the table has the size of the limit and nothing is kept of a peer that has gone. An IPv6
      address counts by its /64, which one host usually has whole. It protects a client from peers of other
      addresses only: behind one proxy or NAT they are all one address, whose oldest goes.
    - The choice looks at every connection that has authenticated nothing, at each accept past the limit: 33 us at
      512 of them, 0.5 ms at 4 096, 10.6 ms at 65 536, the flag's maximum (measured in the review, each of another
      address). An index by address would make it constant, and is not worth its code at the default.
    - What authenticates a connection: a call that was admitted, or the certificate where that is all the server
      asks for. A call on a connection that was ended a moment before is refused, so no write starts there.
    - A place that came free is taken before anyone is ended, and is looked for under the lock of the table, where a
      connection also gives its place back. Looked for before it, a flood whose peers leave by themselves had given
      back 12 to 14 of 16 places by the time the table was read, and a client alone on its address was ended (found
      by the tests of part 41, in some 1 of 5 runs; none in 60 since).
    - The new connection waits for the place of the ended one, at most 100 ms, so the server never holds more than
      the limit and its reserve.
    - Rejected: a share of the limit for connections that have not authenticated (a number to choose, and the peers
      fill the share, which keeps new clients out as before); a time in which a connection must authenticate (it
      ends clients that connect early and call late, also when there is room, and 512 connections every few seconds
      cost a peer little).

13. **Failed attempts slow their connection** (owner, 2026-12-30; ROADMAP 13.0.52): from the 17th refusal for
    credentials in a row on, each waits a second. The peer is the connection: an address is a proxy's or a NAT's
    for many clients at once, so a count by address would let one client with an old key slow the others, and a
    table of addresses needs a bound that a peer with a /64 fills. Slowed and not cut: a cut costs the peer a
    handshake and the server one too, and it ends the other calls of a connection that several users of a gateway
    share. The aim is the server's log and processor time under a client that retries without backoff, not
    guessing, which the key's 128 bits bound.

## Alternatives

- **tonic's own TLS** (`tls-ring`): less code, but `h2` only, a second handshake bound beside the server's, and
  no path to a reload. Both were built and run side by side before the choice (evidence of part 40).
- **Keys in the file as they are.** Simpler to operate, but the file is then a credential wherever it is copied.
- **A key as a flag or an environment variable.** Visible in the process list, or inherited by every child.
- **Requiring a client certificate in the handshake**, with the probes on another port: a flag, a socket and a
  second thing to secure.
- **Refusing keys without TLS on a public address.** It would refuse the deployments that end TLS in front.
- **A limit on failed attempts by address.** Item 13 says why the connection was taken instead.

## Consequences

- `persia-server` gains three direct dependencies, each already in the lock file: `rustls`, `tokio-rustls` and
  `sha2`. Its release binary for Windows links two more system libraries through ring's random source
  (`bcrypt.dll` and `advapi32.dll`, read in getrandom 0.2.17 and confirmed by the release dry run of #224, which
  failed on exactly those two): `scripts/dist.sh` allows them in its own pull request (#225), as #215 did for
  `ws2_32`.
- The server parses three new inputs: the key file, the `authorization` header, and PEM files (the last by
  rustls). The first two are added to the fuzz targets ROADMAP 13.0.27 asks for.
- Certificates and keys are read once: replacing them needs a restart until ROADMAP 13.0.51.
- A peer with no key still holds a connection while there is room, and may connect again for 16 more attempts at
  full speed (SPEC §12.3 "What authentication does not bound"). A handshake's cost is paid before a peer has
  authenticated anything.
- A client certificate is verified at the handshake only: a connection that stays open is served after its
  certificate expired.
- `ErrorCode` has 16 codes. It is `#[non_exhaustive]`, so the new one breaks no caller.
