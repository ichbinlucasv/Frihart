# Security

Frihart treats the web as hostile. That is the product.

## Reporting

Until a dedicated contact is published, report vulnerabilities privately
to the maintainers of this repository. Do not open a public issue for an
exploitable bug in the parser, network stack, IPC, or sandbox.

Please include:

- Frihart version / git revision
- OS and architecture
- A minimal document or request that triggers the bug
- Whether you believe it is exploitable out of process (once Phase 6
  exists) or only in-process

We will not ask you to use a third-party bounty platform.

## Threat model (current)

Frihart fetches HTTPS and paints a subset. JS is off. The relevant
threats are:

| Threat | Mitigation |
| --- | --- |
| Malicious profile files | Strict parsers, no `unwrap` on disk data, lockfile, 0600 |
| Hostile HTML | Rust parser, no panic on junk, subset only |
| Cookie scope | `Domain` must be this host or a dotted parent, and must not be a public suffix (`com`, `co.uk`, `github.io`). Checked on store and again on send, so a jar edited on disk cannot widen a suffix. No `Domain` stays host-only. `Path` is a segment prefix. The partition is the registrable domain (vendored Public Suffix List, MPL-2.0, that file only) plus container plus circuit. `Max-Age` and IMF-fixdate `Expires` are enforced, capped at 400 days; `Max-Age` wins. A cookie with neither is a session cookie and is not written to `cookies.json`. Jars from before this (no `persistent` field) stay until replaced or wiped. `SameSite` defaults to `Lax`: `Strict` stays on the site that set it, `Lax` is withheld from a cross-site POST and from a cross-site subresource, `None` requires `Secure`. `__Host-` requires `Secure`, no `Domain`, and `Path=/`; `__Secure-` requires `Secure`. A broken prefix or an insecure `None` is dropped on load and skipped on send. Compat jars are a separate in-memory map, cleared on wipe, reset, shred, and profile switch, and follow the same lifetime and `SameSite` rules. Servo's process-global jar is emptied around each Compat render |
| Cache leak | In-memory HTTP cache, keyed by circuit + container + first party + URL. No disk. Personalized responses (`Cookie`, `Authorization`, `Set-Cookie`) are not stored. Tor, I2P, and clearnet do not share entries |
| HTTP/2 | HTTPS only. Cleartext `h2c` is refused. Server push is off, so a pushed URL cannot skip the blocker or the circuit check. TLS early data and session tickets are off, so a ticket cannot link containers or send a request before policy runs. A connection is reused only for the same circuit, SOCKS endpoint, container, first-party host, and origin. The pool is memory only, idle 30 seconds, at most eight slots, and dropped on wipe, shred, and profile switch. Connection-specific response fields (`connection`, `transfer-encoding`, and the rest named in RFC 9113) fail the response. A certificate, SOCKS, or stream failure does not fall back to HTTP/1.1. A handshake that does not select `h2` does fall back, and no request bytes were sent on that attempt. Tor and I2P still pass the name to SOCKS and do not use local DNS. DoH stays on HTTP/1.1. A URL with userinfo is refused before any dial, and the error does not include the password |
| Symlink swap | Profile and download writes use `O_NOFOLLOW`. A symlink is unlinked, not followed. Reads of profile files refuse a symlink |
| DNS rebinding | Quad9 answers that are not public addresses are refused. A DoH failure with system fallback on is held to the same filter. A mixed answer (one public address and one private) is not cached. `doh_mode = system` is the opt-in OS resolver and may return LAN addresses; those answers are not cached |
| DNS cache | In memory only. Key is the DoH URL plus the ASCII name. Smallest address TTL, capped at five minutes. TTL zero is not stored. Not written to disk. Dropped on wipe, shred, profile switch, and a DNS plan change. Tor and I2P never read it. Not partitioned by container: the HTTP agent resolves without a container id, and an entry is a public address, not a cookie or a document. A local timing difference between containers is the remaining limit |
| User-assisted code exec | Downloads `0600`, never executed; no extension runtime |
| Tor leak | SOCKS only. Empty/dead SOCKS refuses. No clearnet fallback. Already-open Tor tabs stop when SOCKS drops, and when `tor.require_bridges` is on and Tor no longer reports bridges Active. The SOCKS probe is a loopback TCP connect: no name, no DNS |
| I2P leak | SOCKS only. Empty/dead SOCKS refuses. No clearnet fallback. Already-open I2P tabs stop when the router SOCKS is unreachable. Same loopback probe as Tor |
| Supply-chain crates | Minimal deps, no upload/telemetry SDKs |
| Local shoulder-surfing | Private windows; wipe / shred this profile; panic chord and `frihart --wipe` shred without a prompt; `--deadman DAYS` shreds on the first start after DAYS unused |

## Threat model (target)

| Threat | Mitigation |
| --- | --- |
| Hostile HTML/CSS | Parser in Rust, no panic paths, fixture + fuzz |
| Hostile JS (Phase 7) | Process isolation, permission default, no raw fingerprint APIs |
| Tracking | Policy crate, partitioned storage, frozen UA |
| Fingerprinting | Deny or bucket surfaces; document every exception |
| Network attacker | rustls, HTTPS-only, no custom CA surprises |
| Compromised content process | Sandbox, no profile access, no raw sockets. `io_uring_setup`, `io_uring_enter`, and `io_uring_register` return EPERM so a ring cannot open a socket behind the `socket` deny. If the content worker stops, the `frihart` binary does not parse that page in the browser process |
| Compromised network process | Cannot paint; cannot read chrome secrets beyond what it must send |

## Things we will not do "for security"

- Phone home to check a blocklist on Frihart servers
- Send clearnet DNS to whatever the operating system is using, unless you opt in. The default is Quad9 over HTTPS. Tor and I2P tabs do not use it.
- Ship a closed binary module (DRM, widevine, etc.)
- Hide preferences that weaken protection — we document them instead

## Known advisories

Profile and download files are written to a sibling `name.part` and
renamed into place. The part file is opened with `O_NOFOLLOW`. If that
name is already a symlink, the link is removed and a new regular file
is created. `chmod` uses the file descriptor from an `O_NOFOLLOW` open,
so it cannot follow a link that appeared at the destination. A profile
*directory* that the user replaced with a symlink is not chmodded.

`cargo audit` (2026-12-13) is clean of vulnerabilities in the default
build aside from the two Servo advisories below. `serde_json` 1.0.151 →
1.0.157 closes RUSTSEC-2026-0659 (a `bool` map key could produce a
non-UTF-8 error), RUSTSEC-2026-0649 (`RawValue` taken from a map skipped
validation), and RUSTSEC-2026-0650 (parsing `Value` from untrusted input
could overflow the stack). Frihart parses profile JSON, addon manifests,
and the content-worker reply with this crate. `serde` 1.0.229 was
yanked; the lock is 1.0.230. `ed25519-dalek` 2.2.0 → 3.0.0 moves `curve25519-dalek` 4.1.3 →
5.1.0 (RUSTSEC-2026-0620, wrong AVX-512 scalar multiplication). The
license verifier still uses `verify_strict`. `url` 2.5.8 → 2.5.9
(RUSTSEC-2026-0592, `Url::origin` could
overflow the stack on a nested `blob:` URL) and Servo's `cookie` 0.18.2
→ 0.18.3 (RUSTSEC-2026-0594, private-cookie nonces can repeat after
`fork`). Two lockfile advisories were cleared on 2026-11-22: `zip`
9.0.4 → 9.8.1 (RUSTSEC-2026-0548) and `libz-sys` 1.1.31 → 1.1.33
(RUSTSEC-2026-0544). `libz-sys` is a Servo lockfile dependency and is
not compiled into the default build.

Two advisories remain and are listed in `.cargo/audit.toml` so the
command exits clean. `libsqlite3-sys` 0.36.0 (RUSTSEC-2026-0459) arrives
through Servo 0.7.0, which requires `rusqlite ^0.38`. That major does
not allow `libsqlite3-sys` 0.39. `cookie` 0.16.2 (RUSTSEC-2026-0594)
arrives through Servo's `webdriver` 0.54, which requires `cookie ^0.16`.
There is no patched 0.16 release. The default build leaves the `servo`
feature off, so neither library is linked until Compat is compiled.
Frihart's own cookie jar does not use the `cookie` crate. The Servo
adapter, only when the `servo` feature is compiled, talks to Servo's
embedder API through `cookie` 0.18.3, which is the patched release.
The ignores come off when a Servo release allows the upgrades.

Unmaintained-crate warnings (bincode, chrono, paste, rustybuzz,
ttf-parser, the `unic-*` crates) have no fixed upgrade. `rustix` 1.1.6
clears RUSTSEC-2026-0486.

## Update policy

Frihart does not auto-update itself in Phase 0–2. Distributions and the
user update the package. Any future updater must:

- Use TLS
- Verify signatures
- Transmit no more than the version the user is asking about
- Be off by default or distro-controlled
