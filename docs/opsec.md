# OPSEC

Standing rules. They do not wait for a phase number.

LibreWolf's stance is the ethic. Frihart's job is to make that ethic
**hard to accidentally break**.

## Fail closed

| Situation | What happens |
| --- | --- |
| Tor tab, no SOCKS / dead daemon | Error. No clearnet. Already-open Tor tabs stop. |
| Tor tab, `tor.require_bridges` on, bridges not Active | Held. Already-open Tor tabs stop. No clearnet. |
| I2P tab, no SOCKS / dead daemon | Error. No clearnet. Already-open I2P tabs stop. |
| HTTP while HTTPS-only | Interstitial. No fetch. |
| Download | Written `0600`. Never `+x`. Never executed. |
| Password field | Not stored. External manager only. |
| Unknown scheme | Refused. |
| JS / WebRTC / canvas / WebGL | Off until reviewed. Default stays conservative. |

## Disk

- Profile files `0600`, directories `0700`.
- A symlink is not a profile file. Reads refuse it. Writes replace the
  link and do not follow it, including the `.part` file used for an
  atomic replace. A profile directory that is itself a symlink is not
  chmodded, so relocating the directory does not change the target's mode.
- No world-readable cookies or history.
- Wipe = this session like new; bookmarks stay.
- Reset = prefs default; bookmarks stay.
- Shred = this profile only; other named profiles stay.
- Private window = memory only.

## Network

- Tracking query keys (`utm_*`, `gclid`, `fbclid`, …) stripped on
  every http(s) URL. Native ClearURLs. No list server.
- A public-name page that redirects to loopback, link-local, or
  RFC1918 / ULA is refused (no IMDS, no LAN scan).
- Dual-stack: IPv4 and IPv6 literals and names. Clearnet names use
  Quad9 DoH (A and AAAA). No IPv4-only force. The system resolver is
  opt-in. A DoH answer that is not a public address is refused. If DoH
  fails and `network.dns_system_fallback` is on, the OS answer is held
  to that same filter. `doh_mode = system` is the explicit OS resolver
  and can still return a LAN address. Successful DoH answers are cached
  in memory only, for the smallest TTL and at most five minutes. A TTL
  of zero is not cached. System-resolver answers are not cached. Wipe,
  shred, a profile switch, and a DNS plan change drop the cache. Tor
  and I2P never read it.
- Zero connections on startup.
- rustls only. No system CA surprises as the product default.
- Frozen User-Agent. No Client Hints.
- No `Referer` path. No DNT bit. GPC may be sent.
- HTTP responses are cached in memory only, partitioned by circuit,
  container, and first-party host. The cache is not a file. A Tor tab
  cannot read a clearnet entry. `Cookie`, `Authorization`, and
  `Set-Cookie` are not stored. Wipe, shred, and a profile switch drop it.
- HTTPS may use HTTP/2 when the peer selects `h2` (`network.http2`,
  default on). Cleartext `h2c` is refused. Server push, TLS early data,
  and session tickets are off. A connection is kept only for the same
  circuit, SOCKS endpoint, container, first-party host, and origin, in
  memory, and it is dropped with the HTTP cache. A certificate failure
  does not retry on HTTP/1.1. Tor and I2P still send the name to SOCKS.
- First-party cookies, partitioned by isolation key (scheme + host +
  container + circuit). Tor and I2P never share the clearnet jar.
  A `Domain` attribute that is not this host, or a single label such as
  `com`, is refused. The same rule is applied when the cookie is sent,
  so a jar edited on disk cannot widen it to every host under that
  label.   A cookie with no `Domain` stays on the host that
  set it. `Path=/foo` does not match `/foobar`.
  `Max-Age` and `Expires` (IMF-fixdate) are kept, capped at 400 days.
  A cookie with neither is a session cookie and is not written to
  `cookies.json`. `SameSite` defaults to `Lax`. `Strict` is not sent
  on a cross-site navigation. `Lax` is not sent on a cross-site POST
  or a cross-site subresource. `SameSite=None` without `Secure` is
  refused. `__Host-` requires `Secure`, no `Domain`, and `Path=/`.
  `__Secure-` requires `Secure`. A jar edited on disk is held to the
  same rules when it is loaded and again when it is sent.
- Blocker on at install. Lists are local. No Frihart list server.

## Memory and process

Rust removes a class of RCEs that still ship in Gecko and Blink. It
does not remove logic bugs.

Target (Phase 6 / campaign E):

- Chrome is the only process that touches the full profile.
- One content process per isolation key.
- Network process has no DOM.
- Linux sandbox on **content children**: `no_new_privs` + landlock
  (read `/usr` `/lib` `/bin` `/etc`) + **seccomp-bpf** deny-list
  (`socket`, `connect`, `io_uring`, `clone`, `exec`, `ptrace`, `mount`
  → EPERM) +
  **rlimits** (256M address space, 128 fds, nproc 0, no core dump).
  Not applied in chrome. Apply only after the worker has started
  (seccomp denies `execve`). `io_uring` is denied because a ring can
  issue `socket` and `connect` without those syscalls.
- Audit: a landlock child cannot `open()` the profile `prefs.toml`
  (`sandbox::tests::landlock_cannot_open_prefs_toml`). A seccomp child
  cannot `socket()` or `io_uring_setup()`.
- If the content worker stops, the `frihart` binary does not lay that
  page out in the browser process. The tab says the content process
  stopped.

Tails and Qubes DisposableVMs open a private (memory-only) profile
unless `--profile` is set.

Until then, crate seams are written as if IPC already existed.

## What we will not do "for security"

- Phone home to refresh a blocklist.
- Send clearnet DNS to the system resolver unless the user opted in.
  Quad9 DoH is the default. Tor and I2P never use local DNS. A SOCKS
  reachability probe is a loopback TCP connect to the configured port.
  It refuses a name and a non-loopback address, and it does not send a
  destination host.
- Ship DRM or any closed module.
- Hide prefs that weaken protection. Document them instead.
- Impersonate Chrome's fingerprint to "blend in."

## Tails and Qubes

See [distros.md](distros.md). Short version: on Tails we must not fight
amnesia; on Qubes we must not assume we can see the wire.
