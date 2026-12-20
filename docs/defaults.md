# Frihart defaults

Every shipped default lives here. If you change a default, change this
file in the same commit and say why.

The implementing type is `frihart_config::Prefs`.

## General

| Pref | Default | Why |
| --- | --- | --- |
| `general.homepage` | `about:home` | No third-party start page. No sponsored tiles. |
| `general.restore_session` | `false` | The user opens what they open. Session restore is opt-in. |
| `general.new_tab_url` | `about:newtab` | Same reason as homepage. |
| `general.search_url` | empty | Optional override. Empty means use `search.primary`. |
| `general.show_status_bar` | `true` | Destinations should be visible before click. |
| `general.welcome_seen` | `false` | First run opens about:welcome once. |

## Privacy

| Pref | Default | Why |
| --- | --- | --- |
| `privacy.https_only` | `true` | Cleartext HTTP is the exception, not the web. |
| `privacy.resist_fingerprinting` | `true` | Identity is not a site entitlement. |
| `privacy.third_party_cookies` | `false` | Cross-site cookies are tracking. |
| `privacy.partition_first_party_state` | `true` | Embedded first-party state is still a tracking vector. |
| `privacy.send_referrer` | `origin-only` | Path-bearing referrers leak URLs. Cross-site referrers are dropped. |
| `privacy.send_dnt` | `false` | DNT is a fingerprint with no legal force. |
| `privacy.send_gpc` | `true` | GPC is meaningful in some jurisdictions and is a single bit. |
| `privacy.persist_history` | `true` | Local history is the user's. It never leaves the disk. Easy to disable or wipe. |
| `privacy.persist_cookies` | `true` | First-party persistent cookies only. A session cookie (no `Max-Age` or `Expires`) is never written, even when this is on. |
| `privacy.webrtc` | `false` | IP-leak surface. Stays off until implemented and reviewed. |
| `privacy.javascript` | `false` | No engine yet. Remains a permission after an engine exists. |
| `privacy.timezone` | `utc` | System timezone is identifying. |
| `privacy.language` | `en` | A single language; not the full system list. Direct tabs only: Tor and I2P tabs always send `en`, the frozen User-Agent, Sec-GPC and no DNT, so nobody stands out on a hidden circuit. |
| `privacy.containers` | `true` | Identity isolation is a default, not an add-on. |
| `privacy.blocker` | `true` | uBlock-class host blocking is on at install. |
| `privacy.store_logins` | `false` | Forced. Frihart does not collect passwords or logins. |
| `privacy.strip_tracking` | `true` | ClearURLs-style query strip. |
| `privacy.search_suggestions` | `false` | Keystrokes stay local (LibreWolf). |
| `privacy.prefetch` | `false` | No link prefetch. |
| `privacy.speculative_connect` | `false` | URL bar does not pre-connect. |
| `privacy.send_pings` | `false` | No `<a ping>`. |
| `privacy.geolocation` | `false` | No location API. |
| `privacy.wasm` | `false` | No WASM until reviewed. |
| `privacy.drm` | `false` | Forced. No EME. |
| `privacy.telemetry` | `false` | Forced. No section. |
| `privacy.safe_browsing` | `false` | Forced. No Google list. |
| `privacy.clear_on_shutdown` | `false` | Optional session-only jar. |
| `privacy.punycode_hosts` | `true` | IDN shown as xn--. |
| `privacy.letterboxing` | `true` | On by default. Content pane rounds down to 200×100 buckets (Tor-style), so the page sees one of a few sizes whatever the window is. Chrome is full-width. New windows open at a fixed 1600×900 logical size. |
| `content.autoplay` | `false` | Nothing plays until asked. |
| `network.captive_portal` | `false` | No connectivity probe. |
| `network.connectivity_check` | `false` | Same. |
| `network.tls_0rtt` | `false` | No 0-RTT until reviewed. |
| `pass.manager` | empty | External only: Proton Pass, KeePassXC, Bitwarden, pass. |
| `autofill.enabled` | `true` | Fills identity you saved. Never passwords. |

## Translate

| Pref | Default | Why |
| --- | --- | --- |
| `translate.enabled` | `true` | The UI exists. Network calls wait for a key and a user action. |
| `translate.provider` | `deepl` | Product default. LibreTranslate remains an option. |
| `translate.endpoint` | DeepL free API | Official DeepL. No Google. |
| `translate.api_key` | empty | You paste your key. It never leaves the profile except to DeepL. |
| `translate.source` | `auto` | Detect when a backend exists. |
| `translate.target` | `en` | User-changeable. |

## Search

| Pref | Default | Why |
| --- | --- | --- |
| `search.primary` | `swisscows` | Swiss, no-tracking search. Chosen as the product default. |
| `search.secondary` | `duckduckgo` | Fallback. Also privacy-focused. |
| `search.searxng` | empty | Your SearXNG URL with `{q}`. We do not ship a public instance. |

Also shipped, selectable: Startpage, Mojeek, Qwant, MetaGer, Brave Search.

## Tor

| Pref | Default | Why |
| --- | --- | --- |
| `tor.enabled` | `true` | Tor tabs are available. They need a system `tor` daemon. |
| `tor.socks_host` | `127.0.0.1` | Local daemon only. |
| `tor.socks_port` | `9050` | Standard Tor SOCKS. |
| `tor.require_bridges` | `false` | When on, Tor tabs stay closed until Tor reports bridges active. If bridges drop, already-open Tor tabs stop. |

## I2P

| Pref | Default | Why |
| --- | --- | --- |
| `i2p.enabled` | `true` | I2P tabs are available. They need a system `i2pd` / Java I2P daemon. |
| `i2p.socks_host` | `127.0.0.1` | Local daemon only. |
| `i2p.socks_port` | `4447` | Common i2pd SOCKS. Fail closed; no clearnet fallback. |

## VPN

| Pref | Default | Why |
| --- | --- | --- |
| `vpn.provider` | `none` | We do not connect a VPN until you pick Proton or Mullvad. |

## Extensions

| Pref | Default | Why |
| --- | --- | --- |
| `extensions.enabled` | `true` | Sideload and list Firefox-style add-ons. They do not execute yet. |

## Network

| Pref | Default | Why |
| --- | --- | --- |
| `network.user_agent` | frozen Frihart UA | No OS micro-version, no engine version salad. |
| `network.client_hints` | `false` | Client hints exist to fingerprint. |
| `network.doh_mode` | `quad9` | Clearnet DNS is Quad9 over HTTPS. `custom` uses `doh_url`. `system` is the operating-system resolver and is opt-in. |
| `network.doh_url` | `https://dns.quad9.net/dns-query` | Quad9 DoH. Frihart connects to Quad9's published addresses (`9.9.9.9` and the others), so this name is not resolved on the system. |
| `network.dns_system_fallback` | `false` | A failed encrypted lookup does not ask the OS. Turn this on to opt in. A block or NXDOMAIN still fails. Tor and I2P tabs ignore it. |
| `network.http2` | `true` | HTTPS uses HTTP/2 when the peer selects `h2`, and HTTP/1.1 otherwise. `h2c`, server push, early data, and session tickets stay off. The connection pool is partitioned and memory-only. |
| `network.http3` | `false` until reviewed | QUIC exposes a different fingerprint; later. |

## Content

| Pref | Default | Why |
| --- | --- | --- |
| `content.images` | `true` | Needed for a usable web; still first-party by policy. |
| `content.media` | `false` until implemented | No silent decoder attack surface. |
| `content.webgl` | `false` | GPU fingerprinting. |
| `content.canvas` | `false` until implemented | Classic fingerprint surface. |
| `content.dark_mode` | `true` | Black and yellow is the product, not a theme pack. |

## What is intentionally absent

There is no pref for telemetry, crash-report upload, usage ping, or
"help improve Frihart." Adding one is a philosophy violation, not a
product question.
