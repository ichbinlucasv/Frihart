# Frihart roadmap

This is the long-term plan for a **libertarian** Linux browser with a
LibreWolf stance and original Rust code. One to two years of foundation,
then years of engine depth. Dates move. The philosophy does not.

Read with [PHILOSOPHY.md](PHILOSOPHY.md), [ARCHITECTURE.md](ARCHITECTURE.md),
[docs/opsec.md](docs/opsec.md), and [docs/distros.md](docs/distros.md).

Crate numbers (0–15) stay. Humans use **campaigns A–I** (plus **S** Servo Compat, **B-JS** Boa light JS, and **J** own JS engine).

> **Update 2026-10-13:** Frihart is now **hybrid**. Servo is embedded as the
> clearnet *Compat* engine; Frihart's own engine keeps Tor, I2P and reader
> tabs. Same day: **Campaign B-JS** (Boa, opt-in per site on the own engine)
> and **Campaign J** (10-year own Rust JS engine) were approved. See
> [docs/ENGINE_HYBRID.md](docs/ENGINE_HYBRID.md).

## Why we do not fork Firefox

A Gecko or Blink fork inherits memory-unsafe RCEs, a release train we
do not control, and telemetry DNA. Frihart's bet is a smaller Rust
surface that fails closed. We will not match Chrome's site list. We
will be harder to own.

## Honest scale

A general-purpose engine that competes with Blink or Gecko is a
**decade-scale** project. Frihart does not hide that.

| Horizon | What "done" means |
| --- | --- |
| 3 months | Linux chrome you live in: prefs, tabs, bookmarks, wipe |
| 6–9 months | Fetch, isolate cookies, first real layout |
| 12–18 months | Simple documents (blogs, docs, homepages) without JS |
| 18–24 months | Process isolation, Linux sandbox, named daily-driver sites |
| Year 2 | Packages for Arch, CachyOS, Fedora, Mint; Tails + Qubes notes that are honest |
| Year 2–3 | Constrained scripting. Other OS only after Linux desktop is actually useful |
| Year 3–4 | Other OS + Android; alt phones (GrapheneOS / Jolla / Volla) prioritized to work great |
| Year 5+ | Compatibility, performance, engine completeness |

If a phase slips, we slip the date. We do not skip isolation to paint
more CSS, and we do not skip policy to fetch more pages.

## Platform order (fixed)

1. **Linux desktop** — must be good, stable, and fast before any other OS
   work. Same binary everywhere:
   1. Arch / CachyOS (reference)
   2. Fedora
   3. Linux Mint (Debian/Ubuntu family)
   4. Tails (amnesic, system Tor)
   5. Qubes OS (AppVM / DisposableVM)
   6. Every other Linux
2. **Then other OS + Android**, with **special priority** that GrapheneOS,
   Jolla (Sailfish), Volla Phone OS, and similar alternative /
   Linux-leaning phones work great (stable + fast) — not as an
   afterthought behind stock Google Android.
3. **Windows / macOS / stock Android** remain parked paid ports until
   Linux desktop clears the quality bar; when mobile work starts, the
   alt-phone targets above share that priority track.

A port starts only when Linux desktop is a daily driver for the sites
Frihart claims at that time. Desktop Linux is free; non-Linux builds
(including packaged mobile ports) need a **Supporter plan** (€4.99/month, €49/year, €149 lifetime) — see
[docs/pricing.md](docs/pricing.md).

## Campaigns (the new plan)

| Campaign | Crate phases | Status | Goal |
| --- | --- | --- | --- |
| **A Foundation** | 0 | **Closed** (tag v0.1.0) | Identity, license, crates, constitution |
| **B Chrome** | 1 | **Closed** | Black/yellow shell. Containers, blocker, wipe |
| **C Network OPSEC** | 2 | **Closed** | rustls, cookies, Tor fail-closed, safe downloads |
| **D Engine** | 3–5, 12 | **Open** | HTML/CSS/layout/forms. Documents, not webapps |
| **E Isolation** | 6 | **Open** | Worker per site key; nnp + landlock + seccomp |
| **F Linux homes** | packaging | **Open** | Arch, Cachy, Fedora, Mint, Tails, Qubes |
| **G Script** | 7 | **Open** (refuse-only) | Host-API refuse layer; superseded in practice by B-JS + J |
| **H Other OS** | 8–10 | **Parked** | Windows, macOS, Android; alt phones (GrapheneOS / Jolla / Volla) priority when mobile starts |
| **I Depth** | 11, 13–15 | **Parked** | Media, i18n, print, extension runtime |
| **S Servo Compat** | frihart-engine-servo | **Open** | Clearnet Compat tabs via Servo (see Campaign S) |
| **B-JS Boa light JS** | frihart-js + boa | **Open** | Opt-in per-site Boa on the *own* engine |
| **J Own JS engine** | frihart-js | **Open** (10-year) | 100% Rust JS engine; gradually replaces Boa, then Servo |

**Closed today:** A, B, C (crate phases 0–2). The leftover that does not block close is multi-window. The partitioned HTTP cache landed on 2026-11-22. HTTP/2 for HTTPS landed on 2026-12-13. Neither reopened Phase 2.

Next session: **D + E**. Standing OPSEC: [docs/opsec.md](docs/opsec.md).
Handoff: [docs/HANDOFF.md](docs/HANDOFF.md).

---

## Phase 0 — Identity and foundation

**Status: closed.** Tag `v0.1.0`.
**When:** weeks 1–4
**Goal:** a project that can be worked on for years without being rewritten.

### Technical tasks

- Name, license (`MIT OR Apache-2.0`), philosophy, architecture, roadmap
- Cargo workspace with crate boundaries that match the process model
- Typed prefs and privacy-first defaults
- Profile directory, lockfile, bookmarks and history stores
- Policy engine as a pure crate
- `about:` document model (no HTML engine)
- Linux window + original chrome (tabs, URL bar, internal pages)
- `cargo test` and a Linux CI workflow
- Git history that starts clean

### Architectural decisions (locked)

- Original code. Not a fork.
- Rust, edition 2024, stable toolchain
- Privacy policy is a crate, not a checklist in the HTTP client
- Single process now; crate seams as if IPC already existed
- Software-rendered chrome; GPU compositor later
- Permissive license so users can actually own the binary they run

### Success criteria

- `cargo test --workspace` is green
- `cargo run` opens Frihart on Linux
- Tabs, URL bar, and `about:` pages work
- Prefs persist in the profile
- No network traffic on startup
- A stranger can read ARCHITECTURE.md and know where new code goes

---

## Phase 1 — Linux browser shell

**Status: closed.** Multi-window is leftover polish, not a close blocker.
**When:** months 1–3
**Goal:** the chrome is a real home. You change settings here. You keep
bookmarks here. You are not waiting on an engine to have a browser.

### Technical tasks

- Polish tab strip, keyboard, focus, scrolling, HiDPI
- Black / yellow dark chrome as the product look
- First-class **containers** (tab assignment, isolation keys)
- Native **uBlock-class blocker** (host engine + built-in seed)
- Built-in **translator** chrome (`about:translate`, no default cloud)
- Multiple windows
- Bookmarks manager as `about:bookmarks` (create, delete, persist)
- History viewer as `about:history` with wipe / disable
- Find-in-page for internal documents
- Session restore (off by default, implemented correctly)
- Private window: in-memory profile, distinct chrome cue
- `about:config` that is typed, not a string soup
- Arch/CachyOS packaging notes and a `PKGBUILD`
- Accessibility start: keyboard-only use must work
- Screenshot and visual checklist for the chrome

### Architectural decisions

- Chrome owns pixels of the frame; content owns the viewport document
- Internal pages stay structured data until the HTML engine can replace
  them *without* changing prefs or policy
- No GUI toolkit takeover. We keep the widget set small and ours.
- Containers are a profile object, not an extension.
- The blocker is a crate (`frihart-blocker`), not a WebExtension host.
- LibreWolf is inspiration. Gecko is not a dependency.

### Success criteria

- Daily usable as a "home base" even though the web is not rendered yet
- Keyboard-only navigation of chrome and `about:` pages
- Profile survives crash (lock released, files consistent)
- `PKGBUILD` builds a clean package on Arch

---

## Phase 2 — Sovereign network stack

**Status: closed.** Multi-window is the leftover. HTTP/2 for HTTPS landed on 2026-12-13. The HTTP cache is in memory and partitioned by circuit, container, and first party (2026-11-22).
**When:** months 3–6
**Goal:** Frihart can talk to the network the way a privacy browser must,
before it can paint a page.

### Technical tasks

- TLS via rustls, system or mozilla-backed roots (documented)
- HTTP/1.1 client, then HTTP/2. Done 2026-12-13: `network.http2` (default on) speaks HTTP/2 when the TLS peer selects `h2`. Cleartext `h2c` is refused. Server push, TLS early data, and session tickets are off. A connection is reused only for the same circuit, SOCKS endpoint, container, first-party host, and origin. The pool is memory only, idle 30 seconds, at most eight slots, and dropped with the HTTP cache on wipe, shred, and profile switch. A certificate or circuit failure does not retry on HTTP/1.1. A peer that does not select `h2` does, and that attempt sent no request. Tor and I2P still hand the name to SOCKS and do not use local DNS. DoH stays on HTTP/1.1. Connections are not coalesced across hosts or containers.
- Redirect handling, size limits, timeouts
- Cookie jar: first-party, partitioned, `HttpOnly` / `Secure` / `SameSite`. Lifetimes landed 2026-12-06: `Max-Age` and IMF-fixdate `Expires`, 400-day cap, session cookies not written to disk, `SameSite` default `Lax`, `None` requires `Secure`, `__Host-` / `__Secure-` checked.
- Cache with explicit keys that include the isolation partition. Done 2026-11-22: `frihart_net::HttpCache` is in memory only (nothing on disk). The key is circuit + container + first-party host + the canonical URL + the representation headers Frihart sends. A response is stored only for a GET `200` with `max-age` or `Expires` (capped at one day). `Cookie`, `Authorization`, `Set-Cookie`, `no-store`, `no-cache`, and any `Vary` are not stored. There is no heuristic freshness. Cleartext clearnet is not stored. `.onion` is stored only on a Tor tab and `.i2p` only on an I2P tab. Private and loopback hosts are not stored. Wipe, shred, and a profile switch drop the cache. Servo's own cache is a different store and is still wiped every Compat render.
- HTTPS-only upgrade and a visible exception UI
- Downloads to a user-chosen directory, no execute-on-download
- Referrer policy implementation matching prefs
- User-Agent frozen; no Client Hints
- Clearnet DNS-over-HTTPS. Quad9 is the default (2026-10-23); a custom URL or the system resolver is opt-in. Successful DoH answers are cached in memory only (2026-11-29): public addresses, smallest TTL, five-minute cap, not across a DNS plan change. System-resolver answers are not cached. Tor and I2P do not read the cache.
- Certificate error pages that are honest
- Local integration tests against a test listener (no live web in CI)

### Architectural decisions

- `frihart-net` never imports chrome
- Every request is a `privacy::RequestContext`
- No HTTP/3 until fingerprinting and middlebox behavior are reviewed
- No Frihart DNS server. Clearnet default is Quad9 DoH (2026-10-23); system DNS is opt-in. Tor and I2P stay off local DNS
- Cookies and cache are not world-readable files

### Success criteria

- `frihart https://example.com` fetches and can display **source**
- Third-party cookies cannot be set in tests
- Startup still makes zero unsolicited connections
- HTTPS-only blocks cleartext without a user exception
- A download cannot run itself

---

## Phase 3 — HTML and DOM

**When:** months 6–12
**Goal:** a correct, tested parser and a real DOM. Not a layout engine.

### Technical tasks

- Create `frihart-html`: WHATWG tokenizer + tree builder
- Create `frihart-dom`: nodes, attributes, ids, parent/child
- Parse fixtures from the html5lib test suite where we claim support
- Character encoding: UTF-8 first, then a documented decoder list
- `Document::Html` wired through navigation
- View-source as a first-class document
- Error recovery that matches the spec for the subset we implement
- Streaming parse (do not require the whole body in memory forever)

### Architectural decisions

- Write the parser. Do not vendor another engine's parser as the product.
- DOM is engine-owned. Chrome does not mutate it.
- No JS bindings in this phase. The tree is static after parse.
- Unknown tags stay in the tree; they do not crash the parser.

### Success criteria

- html5lib tokenizer tests we claim pass, pass in CI
- A set of hand-written documents round-trip through parse → serialize
- View-source works for any fetched document
- Malformed HTML cannot panic the content path

---

## Phase 4 — CSS, layout, and paint

**When:** months 10–18 (overlaps late Phase 3)
**Goal:** paint a useful subset of the web: documents, not web apps.

### Technical tasks

- `frihart-css`: tokenizer, parser, stylesheet OM
- `frihart-style`: cascade, inheritance, specified → computed
- `frihart-layout`: box generation, normal flow, inline, block
- Flexbox after flow is trustworthy
- Grid later, not in the first layout year
- Text with `cosmic-text`: wrapping, bidi later
- Replaced content: PNG, JPEG, then WebP; SVG is its own project
- `frihart-gfx`: display list, software paint first, GPU when measured
- Stylesheet origin: user agent, user, author
- User stylesheet file in the profile (`user.css`)
- Incremental layout later; correctness first

### Architectural decisions

- Subset is documented (`docs/css-subset.md` when the crate is born)
- Unimplemented properties are ignored, never guessed into a broken layout
- Software paint remains correct even after a GPU path exists
- Color, writing-mode, and fonts are designed for fingerprint resistance
  (engine fonts, not system enumeration)

### First CSS subset (must)

- Selectors: type, class, id, descendant, child, sibling (`+`, `~`),
  `:root`, `:link`, `:visited` (same color; no history leak),
  structural (`:first-child`, `:last-child`, `:only-child`,
  `:nth-child(An+B)`, `:nth-last-child`, `:first-of-type`,
  `:last-of-type`, `:only-of-type`, `:nth-of-type`, `:nth-last-of-type`),
  `:not` of one simple selector
- Properties: `display`, `margin`, `padding`, `border`, `width`, `height`,
  `color`, `background-color`, `font-size`, `font-weight`, `font-family`
  (mapped to engine fonts), `text-align`, `line-height`, `list-style`,
  `max-width`, `white-space`
- Units: `px`, `em`, `rem`, `%`, `vh`/`vw` (careful with fingerprinting)

### Success criteria

- A fixture suite of static articles paints recognizably
- Images from the same origin display
- User `user.css` applies
- No font or canvas API leaks the system inventory
- Layout of the subset is deterministic in tests

---

## Phase 5 — First daily-driver loop

**When:** months 16–22
**Goal:** Frihart is the browser you use for a *named* list of simple sites.

### Technical tasks

- Forms: input, textarea, checkbox, radio, select, submit (no JS)
- GET/POST forms, `application/x-www-form-urlencoded`
- Cookies on form POST, same-site rules
- Basic auth only if we can do it without a password manager phone-home
  (we will not)
- Bookmarks from the toolbar
- Find in page for HTML
- Readable error pages, certificate pages, HTTPS-only interstitial
- Reader-like UA stylesheet that makes unstyled documents pleasant
- Performance: first paint under a second for a 100 KB article on modest hardware
- A public "sites we claim" list, updated honestly

### Architectural decisions

- Compatibility is claimed per site, not "the web"
- A broken layout is a bug; a missing JS app is expected
- No site-specific hacks in the engine. If example.com needs a hack,
  the subset is wrong or the site needs JS we do not have.

### Success criteria

- 20+ named static or mostly-static sites work without JS
- Forms can search a user-configured search URL
- You can read documentation, blogs, and news text daily
- The "sites we claim" list is tested in CI where licenses allow

---

## Phase 6 — Process isolation and sandbox

**When:** months 18–24
**Goal:** a hostile page cannot read the profile or own the OS user.

### Technical tasks

- Create `frihart-ipc` with a small typed protocol
- Split network into its own process
- Split content: one process per site isolation key
- Chrome process is the only process that touches the full profile
- Linux sandbox: `seccomp-bpf`, landlock, no_new_privs, optional user
  namespace + chroot/pivot
- Crash of a content process reloads that tab, not the browser
- Resource limits (fds, memory) per content process
- Audit: content process cannot open a raw socket
- Fuzz IPC and the HTML parser

### Architectural decisions

- Site isolation is scheme + registrable domain
- No shared memory of DOM across sites
- GPU later: if a GPU process exists, it is not trusted with cookies
- Sandbox is default-on for content. A pref may weaken it; it may not
  disappear from the product.

### Success criteria

- Killing a content process does not lose other tabs' documents
- A test content process cannot read `prefs.toml`
- A test content process cannot connect to an address the network
  process did not proxy
- `about:processes` shows the tree

---

## Phase 7 — Scripting, carefully

**When:** year 2–3
**Goal:** enough script to make *some* real sites work, without becoming
a generic exploit runtime.

### Technical tasks

- **Own engine JS path:** Campaign **B-JS** embeds Boa (Rust) behind a
  feature flag, off by default, enabled per site in the shields panel.
  Campaign **J** is the 10-year goal: Frihart's own 100% Rust JS engine
  in `crates/frihart-js`, which gradually replaces Boa and then Servo.
  Real-site JS on clearnet Compat tabs still comes from Servo
  (Campaign S) until J catches up.
- WebExtensions host: execute sideloaded Firefox add-ons against the
  subset of `browser.*` we have implemented (see docs/extensions.md)
- No JIT in the first interpreter. JIT is an opt-in later, still ours.
- Bindings: DOM read, simple mutation, events (`click`, `submit`,
  `DOMContentLoaded`)
- `fetch` / `XMLHttpRequest` go through `frihart-net` + policy
- Timers, `console` (local only)
- Per-origin JS permission: default deny or default allow *per user pref*,
  shipped default remains conservative
- No `eval` until we have a reason and a sandbox story
- No WebAssembly in the first scripting year
- Fingerprint APIs (`canvas.toDataURL`, `WebGL`, `AudioContext`) stay
  denied or farbling

### Architectural decisions

- Script is last because it is the largest attack surface
- Chrome is not scriptable by web content
- Extensions, if they ever exist, are not web-origin JS with full chrome
  access
- We would rather refuse a site than add a rotten API

### Success criteria

- A documented list of progressive-enhancement sites work with JS on
- Hostile tests cannot read cookies of another origin
- Hostile tests cannot reach `file://` or the profile
- JS can be flipped off globally and per site, immediately

---

## Campaign F — Linux homes (before any other OS)

**When:** overlaps late Phase 5–6. **Before Phase 8.**
**Goal:** the binary is excellent on the machines we actually love.

### Technical tasks

- Arch / CachyOS: AUR package, reproducible `PKGBUILD`
- Fedora: COPR or a clean `.spec` people can rebuild
- Linux Mint / Debian: `.deb` that installs `/usr/bin/frihart` only
- Tails: ephemeral default; use Tails Tor at `127.0.0.1:9050`; write
  only to Persistent if the user said so; honest "not Tor Browser"
- Qubes: Fedora + Debian template packages; DisposableVM = private
  profile; Whonix SOCKS fail-closed; no qrexec holes
- Desktop file, man page, no extra network on first launch
- Document each home in [docs/distros.md](docs/distros.md)

### Success criteria

- `makepkg` / `rpmbuild` / `dpkg-buildpackage` produce a silent binary
- Tails notes are testable on a stick, not theoretical
- A Qubes DisposableVM leaves nothing on the template
- Mint and Fedora users get the same chrome as Arch

---

## Phase 8 — Windows

**When:** after Linux (including Tails and Qubes notes) is a daily driver
**Estimate:** 2–4 months for chrome + platform, longer for sandbox parity

### Technical tasks

- `frihart-platform` Win32/Win64 implementation
- Windowing through winit's Windows backend
- Profile under `%LOCALAPPDATA%\Frihart`
- Code signing story the user can verify (not a store lock-in)
- Sandbox: Job objects, restricted tokens — honest about the gap vs. Linux
- Installer: `msiexec` or a simple signed archive. No bundleware.

### Success criteria

- Same fixtures render
- Same prefs file format
- No extra network on startup
- Update path does not install other software

---

## Phase 9 — macOS

**When:** after Windows is usable
**Estimate:** 2–3 months for chrome + platform

### Technical tasks

- App bundle, notarization *only if* we can do it without Apple-only
  distribution becoming a choke point
- Profile under `~/Library/Application Support/Frihart`
- Sandbox: Seatbelt profiles
- Retina chrome already required by Linux HiDPI work

### Success criteria

- Feature parity with the Windows build of that month
- Gatekeeper is documented; sideloading remains possible

---

## Phase 10 — Android (and alt phones)

**When:** after Linux desktop is real
**Estimate:** 4–8 months for a first cut
**Priority:** GrapheneOS, Jolla (Sailfish), Volla Phone OS, and similar
Linux-leaning phones must work great (stable + fast) — not behind stock
Google Android. Packaged mobile builds need a Supporter plan (see pricing).

### Technical tasks

- Reuse engine crates; do not reuse desktop chrome
- Thin Android / mobile chrome (Rust + a small JNI layer, or a Rust activity)
- Profiles in app-private storage
- No Play-services dependency
- F-Droid / sideload packaging is the goal, not a Play-only listing
- Target GrapheneOS and similar hardened / alt phone OS builds explicitly
- Mobile navigation: one tab strip model that does not ape Chrome

### Success criteria

- Same engine fixtures
- No Google libraries in the dependency tree
- Background network is user-visible and stoppable

---

## Phase 11 — Maturity

**When:** ongoing after Phase 5
**Goal:** depth, not novelty.

### Technical tasks (ordered by need, not excitement)

- Flexbox completeness, then grid
- Tables that match real documents
- SVG (its own mini-engine)
- Audio/video with system decoders, autoplay off
- Print to PDF
- User styles and later a *local* extension model (no remote gallery)
- Translations of chrome
- Performance: parallel style/layout, better cache
- Full bidi, CJK, complex scripts (Linux font stack we already have)
- Automated compatibility dashboard against *our* fixture corpus

### Success criteria

- The "sites we claim" list grows every quarter
- Security advisories have a process (see SECURITY.md)
- Distro packages exist for Arch and at least one other Linux

---

## Phase 12 — Engine pipeline

**Goal:** one function from HTML bytes to a display list.

Crate: `frihart-pipeline`. Tests exist. Chrome still paints its own way until layout is trusted.

---

## Phase 13 — Chrome language

**Goal:** every chrome string goes through `frihart-i18n`. Default English.

---

## Phase 14 — Print

**Goal:** display list → PDF/PS. Crate: `frihart-print`. Local only.

---

## Phase 15 — Extension runtime

**Goal:** execute sideloaded WebExtensions against the `browser.*` subset we have. Host crate already installs and audits. Runtime waits on Phase 6–7.

---

## What we will not schedule

- "Electron mode" or embedding Chromium to look finished
- A rewrite in another language
- A token, a foundation coin, a DAO
- Telemetry "just for the launch"
- Default-search revenue as a milestone
- Feature parity with Chrome as a Phase N exit criterion

Chrome parity is not a destination on this map. A sovereign, understandable
browser that renders an expanding, honest subset of the web is.

## Planned features, in order

These are the privacy and OPSEC features we intend to add alongside the engine work. They do not displace the engine and isolation campaigns above. Standing rules: no phone number, email, real name or identity check anywhere, including the website and licence flow; no telemetry; Tor and I2P stay fail-closed with no silent fallback; the project holds no user data, which is how GDPR and LGPD are met (see PRIVACY.md); security comes before interface polish, and higher security value before lower effort. First release scope for the privacy side stays small: the wipe family, an encrypted profile, Tor with bridges, and reproducible signed builds.

1. **Wipe family.** Done: wipe, reset and shred of a profile, a panic chord (Ctrl+Shift+Backspace) that shreds and quits without a prompt, `frihart --wipe` for use from outside the browser, a shred that no longer follows symlinks and now covers `autofill.toml` and leftover temp files, and a dead-man switch matching HashChat's (`frihart --deadman DAYS`, checked when the profile opens; a damaged switch file counts as due). Still to do: a duress passphrase and a wipe passphrase, which only make sense once the profile is encrypted and has an unlock prompt (item 3); moving the dead-man timer from profile open to unlock at the same point; a wipe after N failed unlocks. Same behaviour and wording as HashChat, including the SSD and copy-on-write caveat and the note that a wipe after an investigation has started can be read as destroying evidence.
2. **Metadata minimisation.** Done: every request carries the same headers in the same order (User-Agent, Accept, Accept-Language, then Sec-GPC or DNT when enabled, then Cookie), anything else a caller adds is dropped except Content-Type on a request with a body, and a redirect hop rebuilds the list instead of appending to it. On Tor and I2P tabs the values are pinned as well (frozen User-Agent, `Accept-Language: en`, Sec-GPC, never DNT), whatever the profile prefs say. Tor and I2P tabs never use the local resolver: host names go to the SOCKS proxy, the proxy address itself must be an IP literal (or `localhost`), and any name that reaches the resolver on those tabs is refused. Every redirect hop is checked against the tab's circuit, not only the first URL: a clearnet page cannot bounce a normal tab to a `.onion` or `.i2p` name, and an `.i2p` site cannot bounce an I2P tab to clearnet through an outproxy. Letterboxing is on by default: the content pane rounds down to 200×100 buckets and new windows open at one fixed size. Safe link handling shared with HashChat: links opened from HashChat arrive here without scripts, over Tor, with tracking parameters stripped.
3. **Encrypted profile, then deniable storage.** Profile encrypted at rest under a passphrase first; this is what makes the duress and wipe passphrases meaningful. A hidden second profile in a padded container only after a written design has been reviewed, with its limits stated and no claim of being undetectable.
4. **Tor bridges and I2P.** Bridge and pluggable-transport configuration (obfs4, Snowflake) next to the existing Tor and I2P switches, with a clear state in the chrome when the circuit is down. Both stay fail-closed. Done: `frihart_net::bridges` validates obfs4, Snowflake, webtunnel and plain bridge lines, prints the torrc lines to add, and decides from Tor's own report whether bridges took effect. Done: `about:bridges`, pref `tor.require_bridges` (default off), and `allow_tor_fetch` fail-closed gate that holds Tor tabs when require is on. Done: live read-only ControlPort query (`frihart_net::tor_control`: loopback only, SAFECOOKIE with the server proof checked before ours, cookie path allow-list, bounded replies; only `GETCONF`/`GETINFO`), cached 30 s when passing and 10 s when failing, so require=on reopens Tor tabs once Tor reports bridges Active and holds them otherwise; `about:bridges` shows Tor's answer when require is on (pref `tor.control_port`, default 9051). Done 2026-12-20: already-open Tor tabs stop when required bridges drop or Tor SOCKS goes away, and already-open I2P tabs stop when the router SOCKS is unreachable. The check is a loopback TCP connect to the SOCKS port (no handshake, no destination name, no DNS). `about:tor` and `about:i2p` show whether that port is reachable. About pages on those tabs stay open so the user can read the state. There is still no clearnet fallback.
5. **Reproducible, signed builds and updates.** Bit-for-bit Linux packages built by more than one independent builder, signed with an offline key, a documented verification procedure, and updates that are signed, verifiable offline and never silent. Shared with HashChat.
6. **Self-hosted services.** Let search, update checks and any relay-style helper point at endpoints the user runs, with nothing contacted by default.
7. **Offline mode.** Saved pages, a plain offline reader, and moving bundles by USB or QR with no network code active.
8. **Payments for non-Linux builds.** Monero and Bitcoin by default, Lightning welcome, no account and no licence server. A fresh address per order and a one-time key that the build verifies offline and that is tied to nothing about the buyer. The flow records only what the chain shows. A donation page takes XMR, BTC and Lightning. Shared with HashChat.
9. **Honest documents.** PRIVACY.md is in place. Still to write: a limits page in the app and the docs, a plain-language safe-use guide, a short founder statement shared with HashChat, and translations (Portuguese, French, German, Spanish).
10. **Community.** A way for users to propose and review site claims and filter lists in public.

**No sales to governments.** Non-Linux builds are sold under purchase terms that exclude governments and government bodies. Frihart's source is MIT or Apache-2.0, which cannot restrict who uses it, so the exclusion covers our sales and support only. Governments can still build the source or use the free Linux build, and a buyer can misstate who they are; we do not collect identity data to check.

## Suggested working cadence

A sustainable rhythm for a long project:

- **One crate-visible improvement per week** (a pref, a parser rule, a
  chrome fix), not a monthly hero branch
- **Policy tests never red**
- **Friday is delete-code day** when the design got ahead of the tests
- **Engine work in the morning, chrome polish when tired** — chrome bugs
  are user-visible and tempting; the engine is the long pole
- **Tag 0.1.0** when Phase 1 success criteria are met — done. Next tag is 0.2.0 when campaign D can paint a named list of simple sites.

## Near-term checklist (the only items that matter this month)

- [x] Repository, license, philosophy, architecture, roadmap
- [x] Workspace and Phase 0/1 crates
- [x] Linux window and `about:` chrome
- [x] Black / yellow dark chrome
- [x] Native containers + about:containers
- [x] Native blocker seed + about:blocker
- [x] Translator prefs + about:translate
- [x] Find in page, bookmark shortcut, PKGBUILD
- [x] HiDPI scale (winit scale_factor → Metrics)
- [ ] Multi-window (WindowId exists; one window still)
- [x] Bookmarks / history as about: pages
- [x] rustls fetch + view-source (Phase 2)
- [x] First-party partitioned cookies, 0600 profile files. A `Domain` that is not this host or a dotted parent is refused on store and again on send (2026-11-15). A public suffix is refused too (`com`, `co.uk`, `github.io`), including a suffix written into the jar on disk. The partition is the registrable domain from the vendored Public Suffix List (2026-11-29): `www.example.com` and `cdn.example.com` share a site, `bank.co.uk` and `other.co.uk` do not, and a host-only cookie still stays on the host that set it. Lifetimes and `SameSite` (2026-12-06): `Max-Age` and IMF-fixdate `Expires` are kept and capped at 400 days; a cookie with neither is a session cookie and is not written to `cookies.json`. `SameSite` defaults to `Lax`. `Strict` is not sent on a cross-site navigation. `Lax` is not sent on a cross-site POST or a cross-site subresource. `SameSite=None` requires `Secure`. `__Host-` requires `Secure`, no `Domain`, and `Path=/`; `__Secure-` requires `Secure`. The same rules apply to the in-memory Compat jars.
- [x] Partitioned in-memory HTTP cache (circuit + container + first party + URL). No disk. No `Cookie` / `Authorization` / `Set-Cookie` / `no-store`. Tor, I2P, and clearnet do not share entries. Cleared on wipe, shred, and profile switch (2026-11-22)
- [x] HTTP/2 on HTTPS when the peer selects `h2` (2026-12-13). `h2c`, server push, early data, and session tickets are off. Reuse stays inside one circuit, SOCKS endpoint, container, first-party host, and origin. A certificate failure does not fall back to HTTP/1.1. Tor and I2P still send the name to SOCKS.
- [x] Tor tabs refuse clearnet (no silent fallback)
- [x] I2P tabs refuse clearnet (system i2pd/I2P, SOCKS 4447)
- [x] Clearnet DNS defaults to Quad9 DoH (`https://dns.quad9.net/dns-query`); system resolver is opt-in (`network.doh_mode = system` or `network.dns_system_fallback`). Tor and I2P tabs still use no local DNS. `.onion` / `.i2p` never reach the clearnet resolver. A private or link-local DoH answer is refused, and the same filter applies when DoH fails and system fallback is on (2026-11-15). `doh_mode = system` can still return a LAN address. Done 2026-11-29: an in-memory DoH cache (`frihart_net` DNS cache). Public answers only, keyed by DoH URL and ASCII name, smallest TTL, capped at five minutes, TTL zero and mixed or private answers not stored, system-resolver answers not stored, dropped on wipe, shred, profile switch, and a DNS plan change. Not partitioned by container (the resolver inside the HTTP agent does not see the container; entries are public addresses only). Still open: DNS-over-TLS as a second transport, and a decision on whether Tails and Whonix clearnet tabs should force the system resolver so they stay inside Tor. A custom DoH URL is `network.doh_mode = custom` in prefs.toml (no text field in the chrome yet).
- [x] `.onion` / `.i2p` fail closed on the wrong circuit (no clearnet DNS)
- [x] `about:stack` detects local Tor/I2P/GPG/SimpleX/Session/Meshtastic/XMR
- [x] HTML subset + arena DOM + CSS/layout/gfx pipeline
- [x] Identity autofill (no password store)
- [x] Lists, pre/code, quote, br, img boxes
- [x] class/id/descendant CSS, max-width, line-height, user.css
- [x] cosmic-text wrap + display-list link hits
- [x] Tor SOCKS5 (fail closed) + Downloads 0600 never execute
- [x] Chrome paints only the pipeline (fields on the display list)
- [x] Table grid (cells in columns)
- [x] Content sandbox: no_new_privs + landlock (child only)
- [x] Landlock child cannot `open()` profile `prefs.toml`
- [x] IsolationKey + cookie jar partitioned by circuit (direct/tor/i2p)
- [x] seccomp-bpf deny-list on the content worker, including `io_uring_setup`, `io_uring_enter`, and `io_uring_register` (2026-11-29). A ring can issue `socket` and `connect` without those syscalls; the three entry points return EPERM.
- [x] Find-in-page on the display list
- [x] `frihart --content-worker` sandboxed layout process. If that worker stops, the frihart binary does not lay the page out in the browser process (2026-11-29). A test executable that is not named `frihart` still lays out in process, because it has no browser child to sandbox.
- [x] One long-lived worker per isolation key
- [x] Form fields on the display list (no second paint path)
- [x] Tails / Qubes-DVM default to private profile
- [x] `hr`, caption, definition lists
- [x] Honest `about:sites` claim list
- [x] CSS `em`/`rem`, `font-weight`, `border`, `height`
- [x] Nested `<strong>` fragments + inline line boxes
- [x] `:link` / `vw`/`vh` / body column; example.com claimed
- [x] RFC 1918 claimed (`pre` pages, `span.h1` title, 5120×1440)
- [x] suckless.org claimed (`//` hrefs → https)
- [x] GNU philosophy claimed (entities, `@media` skip)
- [x] kernel.org claimed (releases table, list-item links)
- [x] docs.kernel.org claimed (Sphinx toctree, display:none, no ¶)
- [x] ietf.org claimed (heading-links, card list items)
- [x] rfc-editor.org index claimed (SSR, UTF-8 text, heading-link+title, skip svg)
- [x] w3.org claimed (Making the web work, TPAC 2026, ARIA news link)
- [x] w3.org/TR claimed (1236 reports / 288 families, heading-links, HTML5 `dl` `div`)
- [x] w3.org/TR/webarch claimed (REC 2004, Abstract, Identification/Interaction)
- [x] RFC 9110 claimed (HTTP Semantics, Abstract, Methods, pre ABNF)
- [x] WCAG 2.2 claimed (REC 2024, Perceivable/Operable, Guideline 1.1)
- [x] RFC 8446 claimed (TLS 1.3, Abstract, Handshake, pre pages)
- [x] RFC 5280 claimed (X.509 PKI, Abstract, Certificate/CRL, pre pages)
- [x] RFC 8032 claimed (EdDSA / Ed25519, Abstract, edwards25519, pre pages)
- [x] RFC 7748 claimed (Curve25519 / X25519, Abstract, Elliptic Curves, pre pages)
- [x] RFC 5869 claimed (HKDF, Abstract, Extract-and-Expand / HKDF-Extract, pre pages)
- [x] openbsd.org claimed (About/Project Goals/Security, FREE, OpenSSH, remote holes / 7.9)
- [x] openssh.com claimed (→ openssh.org; About/Project Goals/Security, OpenSSH 10.5, ssh/scp/sftp)
- [x] libressl.org claimed (→ www; About/Project Goals, LibreSSL 4.3.2, libcrypto/libssl/libtls)
- [x] openbsdfoundation.org claimed (→ www; Funding for OpenBSD, Bylaws/Donations, 2026 Campaign)
- [x] openbgpd.org claimed (About/Project Goals/Manual Pages, FREE BGP / Border Gateway Protocol)
- [x] opensmtpd.org claimed (About/Project Goals/Manual Pages, FREE SMTP / RFC 5321, OpenSMTPD 7.8)
- [x] openntpd.org claimed (About/Project Goals/Manual Pages, FREE Network Time Protocol, OpenNTPD 7.9p1)
- [x] openiked.org claimed (About/Project Goals/Manual Pages, FREE IKEv2 / Internet Key Exchange, OpenIKED 7.4)
- [x] bearssl.org claimed (Overview/Status/Download, SSL/TLS in C, constant-time, BearSSL 0.6)
- [x] wireguard.com claimed (Installation/Quick Start/Protocol, Cryptokey Routing, VPN tunnel)
- [x] gnupg.org claimed (Software/Download/Documentation, OpenPGP / GnuPG, Privacy Guard)
- [x] noiseprotocol.org claimed (Resources/Specs/Code, Noise Protocol Framework, WireGuard adopter)
- [x] curl.se claimed (Download/Documentation/libcurl, command line tool and library, Protocols)
- [x] signal.org claimed (Get Signal/Blog/Developers/Donate, Speak Freely, Signal Protocol)
- [x] c2sp.org/age claimed (/age→/age@v1.1.0 same host; age|C2SP, file encryption format, recipients)
- [x] age-encryption.org Forbidden / NeedsJs (apex 302 → GitHub; left unclaimed)
- [x] libsodium.org Forbidden / NeedsJs (apex→doc→libsodium.gitbook.io; left unclaimed)
- [x] torproject.org claimed (Browse Privately/Explore Freely, Download Tor Browser, Anonymity Online; apex→www)
- [x] i2pd.website claimed (Network without borders, Invisible Internet Protocol Daemon, full-featured C++ I2P; GitHub Pages same host)
- [x] mullvad.net claimed (Privacy is for the people, Mullvad VPN/Browser, EUR5/month no logging; apex→/en same host SvelteKit SSR)
- [x] privacyguides.org claimed (Privacy Guides, Knowledge Base/Articles/Videos/About; apex→www MkDocs Material SSR)
- [x] tails.net claimed (Tails - Home, portable operating system, How Tails works / Install Tails / Who uses Tails)
- [x] RFC 8439 claimed (ChaCha20 and Poly1305 for IETF Protocols, Abstract, AEAD, pre page)
- [x] grapheneos.org claimed (GrapheneOS, private and secure mobile OS, Android app compatibility; www 301→apex; external CSS unused)
- [x] CSS `font-family` engine slots (sans/serif/mono; no web fonts)
- [x] CSS `list-style` / `list-style-type` (none/disc/circle/square/decimal)
- [x] CSS `white-space` (normal/nowrap/pre/pre-wrap/pre-line)
- [x] Letterboxing paint (200×100 buckets, on by default)
- [x] Arch PKGBUILD builds locally (`FRIHART_LOCAL=1 makepkg --nocheck`)
- [x] Settings = LibreWolf-stance prefs (native, black/yellow)
- [x] Native ClearURLs + private-redirect refuse + ultrawide content width
- [x] Content-worker rlimits (as / nofile / nproc / core)
- [x] CSS `@media` evaluation (viewport width/height/orientation; fixed preference answers)
- [x] CSS `@supports` evaluation (honest answers from the applied declaration list; `selector()`) (2026-10-18)
- [x] CSS attribute selectors (`[attr]`, `=`, `~=`, `|=`, `^=`, `$=`, `*=`, `i`/`s` flags) (2026-10-21)
- [x] CSS sibling combinators (`+`, `~`); `>` matches the parent only (2026-11-08)
- [x] CSS structural pseudo-classes: `:first-child`, `:last-child`, `:only-child`, `:nth-child(An+B)` and the of-type / nth-last forms, plus `:not()` of one simple selector. A node with no sibling position matches none of them, including `:not(:first-child)`. `:hover`, `:focus`, `:active`, `:empty`, `:is`, `:where` stay out (2026-11-15)
- [ ] Distro packages for Tails/Qubes beyond the notes
- [ ] Fedora + Mint packages published (spec/debian exist)

## Front end: elegant chrome (approved by Lucas, 2026-10-12)

Implement [docs/DESIGN.md](docs/DESIGN.md) in the real chrome (`frihart-chrome`, winit + softbuffer), in Rust, step by step:

1. Add Tor / I2P pill colors to `theme.rs`; draw a network pill on each tab and in the URL field.
2. Fail-closed banner on Tor/I2P tabs when the circuit is down.
3. Shields panel (blocked count + existing prefs as toggles).
4. Letterbox frame outline and status bar items.
5. Restyle `about:newtab` and `about:settings` to match the concepts.
6. Add real screenshots to the README and retire concepts as each piece lands.

## Sustainability: free + paid model (approved by Lucas, 2026-10-12)

Principle: **privacy and anonymity are always free; paying never unlocks
privacy, only comfort features.** Free mode is the default.

- Free: full browser on linux, tor and i2p tabs, blocker, all privacy defaults.
- Supporter (paid): builds for other operating systems (see stance.md), themes, advanced profiles and containers, extra filter lists, priority support.
- Draft prices: €4.99/month, €49/year, €149 lifetime. Bundle with
  HashChat: €7.99/month or €229 lifetime. Launch offer: €99 lifetime for the
  first 500 supporters. Pay-what-you-want, any amount.
- Payments: crypto only. Monero preferred, plus Bitcoin and Lightning, via
  self-hosted BTCPay Server (Monero plugin) or MoneroPay. Fresh address per
  invoice, no account, no license server. Prepaid 3/6/12-month packs with a
  local expiry reminder.
- Done: offline Ed25519 license module (`crates/frihart-license`), `about:support` page,
  [docs/SUPPORT.md](docs/SUPPORT.md), [docs/HOW_TO_PAY.md](docs/HOW_TO_PAY.md),
  [docs/PAYMENTS_SETUP.md](docs/PAYMENTS_SETUP.md).
- Next: Lucas provides receiving addresses (or an xpub / view-only wallet)
  and a server for BTCPay; generate the offline signing key and set
  `MAINTAINER_PUBKEY`; wire each comfort feature to `Entitlement::allows`
  as it ships.

## Campaign S — Servo Compat engine (approved by Lucas, 2026-10-13)

Hybrid engine. Decision record: [docs/ENGINE_HYBRID.md](docs/ENGINE_HYBRID.md).
Own engine keeps Tor, I2P and reader tabs; Servo renders clearnet
*Compat* tabs. Servo never handles Tor/I2P until a leak audit passes.

- [x] **M1 — Feasibility spike:** `servo` (crates.io 0.7.0) builds on
  Linux behind cargo feature `servo`, off by default; build time and size
  recorded in docs/ENGINE_HYBRID.md (cold dev build ~3 min with prebuilt
  SpiderMonkey, release binary 113 MB stripped). Off-screen render to a
  `DisplayOp::Image`, CSS grid and JS verified in tests (2026-10-14).
- [ ] **M2 — Render a clearnet tab via Servo** in the Frihart chrome.
  *Done so far (2026-10-15):* `DisplayOp::Image` / `blit_rgba`;
  `ServoEngine::render_html`; per-tab `TabMode` (Reader/Compat) in
  `frihart-chrome`; `select_engine` in `prepare_frame` (Servo only for
  clearnet Compat when `servo` is built; Tor/I2P forced to Reader);
  Shift+E cycles mode; toolbar R/C badge (2026-10-16). Still open:
  input/events into Servo, default Compat for clearnet (M5).
- [ ] **M3 — Route all Servo networking through Frihart's proxy / net**
  (blocker, frozen UA, no telemetry, DNS policy). *Done so far:* frozen
  UA and leak-surface prefs locked; HTTPS through
  `frihart_net::compat_proxy` (port 443 only, no special-use names, no
  private IPs or rebinding, blocker enforced, DNS in Frihart); plain HTTP
  to a dead proxy. *2026-10-15:* expanded tracking-parameter strip list
  (Matomo/TikTok/etc.); chrome already strips on navigate; Compat clearnet
  fetches use per-site `SiteCookieJars` isolated from the profile jar.
  *2026-10-17:* in-process request gate in Servo's `load_web_resource`
  (`frihart_engine_servo::gate`): non-HTTPS network loads, Client Hints
  (`Sec-CH-*`), `X-Client-Data`, `X-Requested-With`, a foreign UA and
  header floods are cancelled before they leave Servo; Servo cookies,
  site storage and HTTP cache are wiped before and after every render
  (Servo's jar is global, not per site). *2026-10-17:* the in-process
  gate also refuses `Referer` / `Ping-From` / `Ping-To`, and a `Cookie`
  unless the document host and the request host are the same site. The
  Compat document is still a `data:` URL, so it has no host and `Cookie`
  is refused.   *2026-10-22:* the gate also refuses a `.onion` or `.i2p`
  host on the document or the request (trailing dot included), so Servo
  never starts a hidden-network load. Other special-use names and private
  addresses still reach the proxy, which refuses them. *2026-10-24:* the
  gate refuses `Authorization` unless the document and the request share
  a site (same rule as `Cookie`; a `data:` document has no host, so it is
  refused), refuses `Proxy-Authorization` always, and refuses `Origin`
  unless it is `null` or `https` on the document host itself (port 443 or
  omitted). An `.onion` or `.i2p` origin is refused too. *2026-11-01:*
  the gate also refuses legacy client hints (`DPR`, `Device-Memory`,
  `Viewport-Width`), Network Information headers (`Downlink`, `RTT`,
  `ECT`, `Save-Data`) and prefetch (`Sec-Purpose`, `Purpose`). It keeps
  a transcript of each decision (no header values, no URL path) and
  `audit_loads` fails closed if an allowed load breaks that policy or
  the log is truncated. The Servo feature test drives a synthetic page
  at a local listener, a special-use name, a private address, `.onion`
  and `.i2p`: nothing connects locally, and no allowed load carries a
  cookie or a foreign User-Agent. That is not a public-site soak.
  *2026-11-29:* Frihart keeps one Compat cookie jar per registrable
  domain (`SiteCookieJars`, memory only, not `cookies.json`, separate
  from the profile jar). Around each Compat render it wipes Servo's
  global jar, copies that site's Direct cookies in, and copies back
  only the same-site cookies Servo would send to `https://<host>/`.
  `.onion`, `.i2p`, an IP, and a public suffix get no Compat jar.
  Servo's localStorage, sessionStorage, and HTTP cache are still wiped
  every render. The page Servo loads is still a `data:` URL, so
  `document.cookie` is not that site's origin. `Cookie` and
  `Authorization` are allowed when the page host and the request host
  are the same registrable domain; `Origin` stays the exact host.
  *2026-12-06:* positive `Max-Age` and IMF-fixdate `Expires` are
  enforced (400-day cap) and `SameSite` is stored, in the profile jar
  and in the Compat jars. A session cookie is not written to
  `cookies.json`. `SameSite` defaults to `Lax`. `None` requires
  `Secure`. `__Host-` and `__Secure-` are checked on store, load, and
  send. A `Path` other than `/` is read back only when Frihart
  already knew that path. Still open: the same audit against a public
  page before M5 turns the default on.
- [x] **M4 — Per-site JS toggle** in the protections panel (2026-10-16).
  `SiteJsStore` (profile `site_js.toml`, 0600) maps first-party host →
  allow; inherits global `privacy.javascript` (default false). Shields
  row "JavaScript (this site)" toggles the override; Tor/I2P locked off.
  Compat+Servo uses the flag via `HardenedPrefs.javascript` + script
  stripping (Servo 0.7 has no master scripts-off pref). Reader stores
  intent only ("needs Compat / Boa").
- [ ] **M5 — Compat is the default for clearnet tabs.** *Done so far
  (2026-10-18):* the switch exists and stays off. Pref
  `content.compat_default` (default false); `frihart_engine::default_tab_mode`
  picks Compat only for clearnet, with the pref on, Servo compiled in, and a
  site the own engine does not claim (`frihart_content::is_claimed_url`).
  Each clearnet navigation re-applies it unless the user picked the mode
  with Shift+E (`Tab::mode_pinned`); Tor/I2P stay Reader. *2026-11-01:*
  the in-process leak audit of a synthetic page passes (see M3). The
  per-site cookie jar landed on 2026-11-29. Servo's storage and HTTP
  cache are still wiped every render, and the public-page check is
  still open, so the default stays off.

## Campaign B-JS — Boa light JS (opt-in, per site)

**Approved by Lucas, 2026-10-13.**

Integrate the **Boa** JavaScript engine (Rust, MIT/Apache) into Frihart's
**own** engine as a light, opt-in runtime. Off by default. Enabled per
site from the protections / shields panel. Never the default on Tor or
I2P tabs. Cargo feature `boa` (or equivalent), off in the default build
until M1 is green.

Boa is the bridge while Campaign J matures: 100% Rust today, good enough
for progressive-enhancement sites, not a Chrome-speed engine. Fingerprint
APIs stay denied (same refuse list as `frihart-js::HostApi`). Network from
script goes only through `frihart-net`.

### Milestones

- [ ] **M1 — Sandboxed inline scripts, no network.** Boa runs
  `<script>` bodies (and maybe `javascript:` URLs if policy allows) in a
  sandbox with no `fetch`, no WebSocket, no timers that touch the
  network. Feature-gated; all HostApi still refuse.
- [ ] **M2 — Minimal DOM bindings.** `document.querySelector`,
  `textContent`, basic events (`click`, `DOMContentLoaded`, `submit`).
  Enough for progressive enhancement on claimed sites.
- [ ] **M3 — Timers and fetch through Frihart's net.** `setTimeout` /
  `setInterval`, and `fetch` / XHR routed exclusively through
  `frihart-net` + policy (blocker, circuit checks, frozen UA). No raw
  sockets from Boa.
- [ ] **M4 — Enable on claimed sites.** Shields panel per-site toggle;
  turn Boa on for sites on the `about:sites` claim list that need light
  JS. Document which sites gain what.

### Success criteria

- Default build still refuses all untrusted JS (Campaign G refuse layer).
- Enabling Boa for one origin never opens fingerprint, storage, or
  WebRTC surfaces.
- Tor / I2P tabs cannot enable Boa until a dedicated leak audit (same bar
  as Servo).
- Replaced over time by Campaign J; Boa is deleted from the tree when J
  covers the same milestones.

## Campaign J — Frihart's own JS engine (10-year goal, 100% Rust)

**Approved by Lucas, 2026-10-13.**

Lucas's long-term goal: Frihart's **own** engine (HTML, CSS **and** JS),
written in Rust from this tree, fast enough for modern and old sites
within about **10 years**. No SpiderMonkey, no V8, no Boa in the end
state. Crate home: [`crates/frihart-js`](crates/frihart-js) (types and
refuse layer today; the real engine grows here — no separate
`frihart-js-engine` crate).

Runs **in parallel** with Campaign S (Servo Compat) and Campaign B-JS
(Boa). Per-tab selection evolves as J matures:

| Stage | Clearnet Compat | Own engine (Tor / I2P / reader / opted-in clearnet) |
| --- | --- | --- |
| Now | Servo (SpiderMonkey) | no JS / refuse |
| After B-JS | Servo | Boa (opt-in per site) |
| Mid J | Servo | Frihart JS replaces Boa on claimed sites |
| Late J | Frihart JS where it wins | Frihart JS everywhere own engine runs |
| End state | Frihart JS | Frihart JS; Servo and Boa removed |

### Phased plan

1. **Parser / AST + test262 harness** — lexer, parser, AST; CI runs a
   growing slice of [test262](https://github.com/tc39/test262).
2. **Bytecode interpreter + GC** — stack or register VM, precise GC,
   no JIT yet.
3. **Full ES2015+ conformance** — modules, promises, async/await,
   proxies, classes; climb test262 %.
4. **JIT / baseline compiler** — baseline tier first; optimizing tier
   only when metrics justify it.
5. **Web APIs / DOM** — bindings to Frihart's DOM, events, timers,
   `fetch` through `frihart-net`; fingerprint APIs stay denied or farbled.
6. **Performance parity targets** — match or beat Boa, then approach
   SpiderMonkey/V8 on a published bench set for the sites Frihart claims.

### Yearly checkpoints (years 1–10)

| Year | Checkpoint |
| --- | --- |
| 1 | Parser + AST; test262 harness in CI; ≥5% of core language tests green |
| 2 | Bytecode interpreter + GC; ≥25% test262 core; runs trivial scripts in the own engine behind a flag |
| 3 | ES2015 subset solid; ≥40% test262; replaces Boa M1/M2 for claimed sites |
| 4 | Promises / async; ≥55% test262; fetch + timers through frihart-net |
| 5 | Modules + most ES2020; ≥70% test262; Boa removed from default path |
| 6 | Baseline JIT; DOM bindings cover claimed-site needs; first modern news sites without Servo |
| 7 | ≥85% test262; Reddit / HN / major news usable on own JS for clearnet opted-in tabs |
| 8 | Optimizing tier or proven baseline; social / gov progressive sites on own engine |
| 9 | Performance within 2× of SpiderMonkey on Frihart's bench suite; Servo optional |
| 10 | Own HTML + CSS + JS daily-driver for claimed modern and old sites; Servo and Boa retired |

Dates move. Checkpoints do not: each year publishes the three metrics
below. If a year slips, we slip the date, not the bar.

### Measurable metrics (published each year)

1. **test262 %** — percentage of the tracked test262 subset that passes
   (core language first; annex B and optional features called out).
2. **Sites rendering correctly** — growing list on `about:sites` (and
   `docs/sites.md`) that load and work with Frihart JS on the own
   engine (no Servo, no Boa). Start with docs/blogs; add news, HN,
   Reddit, gov portals as J advances.
3. **Benchmark speed** — wall time and peak RSS on a fixed suite
   (e.g. Richards, Crypto, RayTrace, a small DOM mutation loop, and
   one real claimed page). Compare to Boa and to Servo/SpiderMonkey
   on the same machine.

### Relation to other campaigns

- **Campaign G** stays the refuse-first host-API policy layer.
- **Campaign B-JS** is the short bridge; J deletes Boa when it covers
  B-JS M1–M4.
- **Campaign S** stays for heavy clearnet until J's yearly metrics say
  Frihart JS wins per tab; Tor / I2P never leave the own engine.
