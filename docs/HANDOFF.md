# Handoff — continue Frihart

Tag: **v0.1.0**. Head: `main` on Codeberg (primary) and GitHub (mirror).

Do **not** start H (Windows/macOS/Android) or I (media decode, i18n
depth, print/PDF, extension runtime). JS stays off. Do not write a JS
engine.

## Who / what

- **Frihart** — original Rust privacy browser. Not a Firefox/LibreWolf/
  Chromium fork. LibreWolf is the **stance**. Look: **black + yellow**.
- **Libertarian:** user owns the machine and the binary (`MIT OR
  Apache-2.0`). No telemetry, no account, no password vault.
- **Linux first:** Arch/CachyOS reference, then Fedora, Mint, Tails,
  Qubes. Same binary. Linux free; other OS via Supporter plan later, no license server.
- **Hybrid engine** (locked, 2026-10-13). Servo is the clearnet Compat
  engine. Frihart's own Rust engine handles reader mode and Tor/I2P
  tabs. Servo never handles Tor or I2P. Do not embed V8,
  JavaScriptCore, QuickJS, Gecko, Blink, WebKit, or CEF beside Servo.
  Campaign J (own JS) has not been started. Boa stays unwired.

Repos:

- Primary: `ssh://git@codeberg.org/ichbinlucasv/Frihart.git`
- Mirror: `git@github.com:ichbinlucasv/Frihart.git`
- Author: Lucas `<codeberg.ecx3s@passmail.com>`

## Closed (do not reopen unless a bug)

| ID | What “closed” means |
| --- | --- |
| A / Phase 0 | Constitution, workspace, crates, about: chrome |
| B / Phase 1 | Black/yellow shell, containers, blocker, wipe/shred, profiles, bookmarks |
| C / Phase 2 | rustls, partitioned cookies, HTTPS-only, Tor SOCKS fail-closed, downloads 0600 never exec |

Leftovers that did **not** block close: multi-window. HTTP/2 for
HTTPS landed on 2026-12-13. The partitioned HTTP cache is in
(`HttpCache`, memory only, 2026-11-22).

## Open

**D Engine (long pole)**  
HTML → CSS → style → layout → display list → chrome paint. Tables are
a column grid. `hr`, caption, definition lists (HTML5 `div` wrappers;
a `dt`/`dd` that is one link is that hit). `dfn`/`acronym`/`cite` stay
visible. CSS: `em`/`rem`/`vw`/
`vh`/`%`, `font-weight`, `font-family` (engine slots), `list-style`,
`white-space`, `border`, `:link`, sibling combinators (`+`, `~`),
structural pseudo-classes (`:nth-child(An+B)`, `:*-of-type`, `:not` of
one simple). Nested `<strong>` is its
own fragment. Forms GET/POST (secrets skipped). JS off. Img is a box.
UTF-8 text (not Latin-1 bytes). Heading with one destination (link-only
or link + extra title) is one hit. `svg`/`path`/`canvas` skipped.
`about:sites` claimed: **example.com**, **RFC 1918**, **suckless.org**,
**GNU philosophy**, **kernel.org**, **docs.kernel.org**, **ietf.org**,
**rfc-editor.org** (index), **w3.org** (landing), **w3.org/TR** (index),
**webarch**, **RFC 9110**, **WCAG 2.2**, **RFC 8446**, **RFC 5280**,
**RFC 8032** (Ed25519), **RFC 7748** (Curve25519 / X25519),
**RFC 5869** (HKDF), **openbsd.org**, **openssh.com**
(→ openssh.org), **libressl.org**, **openbsdfoundation.org**, **openbgpd.org**, **opensmtpd.org**, **openntpd.org**, **openiked.org**, **bearssl.org**, **wireguard.com**, **gnupg.org**, **noiseprotocol.org**, **curl.se**, **signal.org**, **c2sp.org/age**, **torproject.org**, **i2pd.website**, **mullvad.net**, **privacyguides.org**, **sequoia-pgp.org**, **grapheneos.org**, **openssl.org**, **libreboot.org**. Settings is
the LibreWolf-stance page (native prefs, black/yellow). CSS
`font-family` is engine slots only; `list-style` / `white-space` are in.
Letterboxing paint exists (pref off).

**E Isolation**  
One long-lived `--content-worker` per `IsolationKey`. Child applies
`no_new_privs` + landlock + seccomp-bpf + rlimits (256M / 128 fds /
nproc 0 / no core). The seccomp deny-list includes `socket`, `connect`,
and the three `io_uring` entry points (a ring can issue those calls
without `socket(2)`). Chrome never applies the sandbox. If the worker
stops, the `frihart` binary does not lay that page out in the browser
process. Audit test: a landlock child **cannot** `open()` a profile
`prefs.toml`, and a seccomp child **cannot** `socket()` or
`io_uring_setup()`. The isolation key and cookie jar include the
circuit (direct / tor / i2p). Do not split a network process yet.

**F Linux homes**  
Detect + Tails/Qubes-DVM ephemeral default + packaging notes. Packages
not published.

**G Script**  
Refuse-only. Pref flip is not a grant. `javascript:` refused.
**Locked:** no foreign JS engine. A future G is Frihart Rust only.

## Plan (do these, in this order)

1. **Bridges (OPSEC).** `about:bridges` + `tor.require_bridges` + `allow_tor_fetch` + ControlPort query are in. Already-open Tor tabs stop when required bridges drop or Tor SOCKS is down. I2P tabs stop when the router SOCKS is unreachable. The SOCKS check is a loopback TCP connect: no handshake, no name, no DNS.
2. **This / next session — D.** The named queue is empty. Pick one more
   static document (not Wikipedia / GitHub / mail) and claim it from live
   HTML. Forty-three public claims; CSS leftovers done. **libreboot.org**
   claimed 2026-12-22 (www 301 → apex; free BIOS/UEFI boot firmware).
   **openssl.org**
   claimed 2026-11-18 (apex and www same bytes; security and privacy tools).
   **grapheneos.org**
   claimed 2026-10-29 (www 301 → apex; private and secure mobile OS).
   **RFC 8439** claimed 2026-10-17 (ChaCha20-Poly1305, pre page).
   **sequoia-pgp.org** claimed 2026-10-16. **libsodium.org** Forbidden
   (apex→doc→gitbook.io) — unclaimed / NeedsJs. **age-encryption.org**
   Forbidden (apex → GitHub) — unclaimed / NeedsJs.
2. **Keep claiming static documents** one host/path per session until
   the named list feels like a daily driver for docs/RFCs/homepages.
   Do not claim Wikipedia, GitHub, mail, or any JS app.
3. **CSS first subset:** `list-style`, `white-space`, `font-family`
   slots, letterboxing paint, `th` bold — all in.
4. **E — isolation you can audit.** Landlock child cannot `open()`
   `prefs.toml` (test in). IsolationKey + cookie jar include the
   circuit (direct/tor/i2p). Do **not** split a network process yet.
5. **F — install on one Linux.** Build the Arch PKGBUILD locally on
   CachyOS/Arch. Fedora spec and Debian files exist; do not publish
   Tails/Qubes packages until a stranger can install from those files.
6. **v0.2.0** when: named static list is claimed (25 already), worker
   sandbox on, `cargo test --workspace` green, one reference distro
   package actually installs (`pacman -U` the `.pkg.tar.zst`).
7. **Then — and only then — discuss G.** Recommendation: stay refuse
   another year. If G starts, it is a tiny Frihart interpreter in Rust.
8. **H and I stay parked** until Linux is a daily driver.

## Recommendations

1. **One crate-visible slice per session.** Engine morning. Chrome only
   if something is unreadable.
2. **Claim sites by opening live HTML**, never by adding a URL to a
   list. Compatibility is per document, not “the web.”
3. **Do not start a JS engine.** Locked: Frihart Rust only. Starting G
   now eats a year and leaks. Pref flip is not a grant.
4. **Servo is Compat only.** Clearnet Compat may use Servo. Reader,
   Tor, and I2P stay on the own engine. Do not embed V8,
   JavaScriptCore, QuickJS, Gecko, Blink, WebKit, or CEF beside Servo.
   Do not execute Firefox add-ons. Do not point Servo at Tor or I2P.
5. **Do not split the network process** until the claim list is useful.
   Isolation theater is worse than documented in-process rustls.
6. **Do not publish Tails/Qubes packages** until Arch/Fedora/Debian
   install from the files we already have.
7. **Keep H and I parked.** Ports before Linux is useful waste the
   one-to-two-year commitment.
8. **Unsafe stays in `sandbox.rs` only.**
9. **Policy before I/O.** Tor fail-closed. Downloads never execute.
   Passwords never stored.
10. **Do not reopen** claimed sites unless they regress.

## Claimed (do not reopen unless they regress)

example.com, RFC 1918 HTML, suckless.org, GNU philosophy, kernel.org,
docs.kernel.org, ietf.org, rfc-editor.org index, w3.org landing,
w3.org/TR index, webarch, RFC 9110 HTML, WCAG 2.2, RFC 8446 HTML,
RFC 5280 HTML, RFC 8032 HTML (Ed25519), RFC 7748 HTML (Curve25519 /
X25519), RFC 5869 HTML (HKDF), openbsd.org, openssh.com
(→ openssh.org), libressl.org, openbsdfoundation.org, openbgpd.org, opensmtpd.org, openntpd.org, openiked.org, bearssl.org, wireguard.com, gnupg.org, noiseprotocol.org, curl.se, signal.org, c2sp.org/age, torproject.org, i2pd.website, mullvad.net, privacyguides.org, tails.net, sequoia-pgp.org, RFC 8439 HTML
(ChaCha20-Poly1305), grapheneos.org, openssl.org, libreboot.org.

## Next session — start here

**Own engine: one more static document.** Hidden-circuit hold is in
(2026-12-20): already-open Tor tabs stop when `tor.require_bridges` is
on and Tor no longer reports bridges Active, or when Tor SOCKS is
unreachable; already-open I2P tabs stop when I2P SOCKS is unreachable.
The probe is a loopback TCP connect to the SOCKS port. It does not
speak SOCKS, does not send a destination name, and does not use DNS.
A held tab keeps its URL; reload retries after the circuit is back.
`.onion` and `.i2p` still open only on Tor/I2P tabs. The partitioned HTTP cache is in: memory only, keyed by circuit + container + first party + URL, no
`Cookie` / `Set-Cookie` / `Authorization`, cleared on wipe and profile
switch. HTTP/2 for HTTPS is in (2026-12-13): the peer must select `h2`,
`h2c` is refused, push and early data and session tickets are off, and
a connection is reused only for the same circuit, SOCKS endpoint,
container, first-party host, and origin. That pool is dropped with the
HTTP cache. A certificate failure does not fall back to HTTP/1.1. Tor
and I2P still hand the name to SOCKS. DoH stays on HTTP/1.1. The
clearnet DoH cache is in
(2026-11-29): memory only, public addresses, keyed by DoH URL and
ASCII name, smallest TTL, five-minute cap. TTL zero, mixed answers,
and system-resolver answers are not stored. Tor and I2P do not read
it. Structural pseudo-classes are in
(`:first-child`, `:last-child`, `:only-child`, `:nth-child(An+B)` and the
`*-of-type` / `nth-last-*` forms, plus `:not` of one simple selector).
`:hover`, `:focus`, `:active`, `:empty`, `:is` and `:where` stay out.
Sibling combinators (`+`, `~`) are in, and `>` matches the parent only.
Not Wikipedia / GitHub / mail. Forty-three public sites (libreboot.org last Claimed).
Servo stays the Compat engine for clearnet speed and tests. Own engine
stays Reader, Tor, and I2P. The Servo request gate refuses `Referer`, a
`Cookie` or `Authorization` that is not same-site with the document,
every `Proxy-Authorization`, an `Origin` other than `null` or `https`
on the document host, a `.onion` or `.i2p` host, legacy client hints,
Network Information headers and prefetch (`Purpose` / `Sec-Purpose`).
The page Servo loads is still a `data:` URL. Chrome passes the page
host into the render, and the gate then allows `Cookie` and
`Authorization` only for the same registrable domain. `Origin` stays
the exact host. On 2026-11-01 the gate keeps a transcript and a
synthetic leak page passes `audit_loads` (local listener gets no
connection). That does **not** turn `content.compat_default` on: a
public page has not been audited the same way. On 2026-11-29 cookies
are keyed by the vendored Public Suffix List, and Frihart keeps a
per-site Compat jar in memory: Servo's global jar is wiped, that
site's cookies are copied in for the render, and same-site cookies
are copied back out. Servo's localStorage, sessionStorage, and HTTP
cache are still wiped every render. The Compat jar does not survive
a restart. On 2026-12-06 `Max-Age` and IMF-fixdate `Expires` are
enforced in both jars (400-day cap). A cookie with neither is a
session cookie and is left out of `cookies.json`. `SameSite` defaults
to `Lax`; `None` requires `Secure`; `__Host-` and `__Secure-` are
checked. The expiry and `SameSite` are copied into Servo and back.
Servo is the Compat engine for clearnet. It is not the engine
for reader, Tor, or I2P tabs.
**libsodium.org** Forbidden (apex/www 307 → doc.libsodium.org 302 →
libsodium.gitbook.io/doc) — NeedsJs, left unclaimed.
**age-encryption.org** Forbidden (apex → GitHub) — NeedsJs, left
unclaimed.
Arch package builds; install is
`sudo pacman -U`. Do not start a JS engine. G stays refuse.

## Commands

```bash
cargo test --workspace
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo run -- about:campaigns
cargo run -- about:sites
cargo run -- https://example.com/
cargo run -- --tor
cargo run -- --i2p
```

## Docs to read first

`PHILOSOPHY.md`, `docs/stance.md`, `ROADMAP.md`, `ARCHITECTURE.md`,
`docs/opsec.md`, `docs/distros.md`, `docs/engine.md`,
`docs/css-subset.md`, `docs/sites.md`, `docs/defaults.md`, `docs/stance.md`,
`docs/community.md`.

## Hard rules

- Policy before I/O (`frihart-privacy`).
- No telemetry crate, no phone-home.
- Tor never falls back to clearnet.
- I2P never falls back to clearnet.
- Downloads never execute (`0600`).
- Passwords never stored. Proton Pass / KeePassXC / etc. are external.
- Wipe = session like new (bookmarks stay). Reset = prefs default
  (bookmarks stay). Shred = this profile only.
- Capability ladder. No Electron/Chromium embed.
- `unsafe` only in `frihart-platform/src/sandbox.rs`.

## About pages that matter

`about:home`, `about:campaigns`, `about:engine`, `about:sites`,
`about:processes`, `about:linux`, `about:script`, `about:shred`,
`about:tor`, `about:i2p`, `about:dns`, `about:stack`.
