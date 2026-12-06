use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use url::Url;

use frihart_config::Prefs;
use frihart_core::{
    CircuitKind, ContainerId, Result, hidden_net_host, read_private, write_private_str,
};
use frihart_privacy::{Policy, ResourceKind};

use crate::public_suffix::{compat_site_key, cookie_partition_key, is_public_suffix, same_site};

/// Most cookies one partition (site + container + circuit) will keep.
/// A further `Set-Cookie` is dropped. Replacing an existing cookie is still
/// allowed, and `Max-Age=0` still deletes.
const MAX_COOKIES_PER_PARTITION: usize = 100;

/// Name plus value. RFC 6265's recommended limit; longer pairs are dropped.
const MAX_COOKIE_PAIR: usize = 4096;

/// Longest a cookie may live. Chrome and Firefox cap persistent cookies
/// at 400 days; a longer `Max-Age` or `Expires` is clamped, not kept.
const MAX_COOKIE_SECS: u64 = 400 * 24 * 60 * 60;

fn default_persistent() -> bool {
    true
}

fn default_same_site() -> String {
    "lax".into()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredCookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    pub partition_host: String,
    pub container: u32,
    /// `direct` / `tor` / `i2p`. Missing in old jars means direct.
    #[serde(default)]
    pub circuit: String,
    /// Set when the cookie had no `Domain` attribute. It is then sent only
    /// to the host that set it. Missing in old jars means the previous,
    /// wider match (the stored domain and its subdomains).
    #[serde(default)]
    pub host_only: bool,
    /// Unix seconds when the cookie stops being sent. `None` with
    /// `persistent: true` is a jar written before lifetimes existed: it
    /// stays until the site replaces it or the user wipes. `None` with
    /// `persistent: false` is a session cookie.
    #[serde(default)]
    pub expires_at: Option<u64>,
    /// Written to `cookies.json`. Session cookies are false and are left
    /// out of the file. Missing in old jars means true, so those cookies
    /// are not thrown away on the first load.
    #[serde(default = "default_persistent")]
    pub persistent: bool,
    /// `strict`, `lax`, or `none`. Missing means `lax` (the default when
    /// a site omits `SameSite`). Any other word is also `lax`.
    #[serde(default = "default_same_site")]
    pub same_site: String,
}

/// Whether a request may carry a cookie, for `SameSite`.
///
/// `cross_site` is the registrable domain of the page that started the
/// navigation compared with the host being requested. The address bar
/// has no page, so it is not cross-site. `safe_method` is GET or HEAD.
/// A cross-site POST or a cross-site subresource does not receive `Lax`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CookieSend {
    pub cross_site: bool,
    pub safe_method: bool,
    pub top_level: bool,
    pub now: SystemTime,
}

impl CookieSend {
    /// Classify one request. An empty initiator is the address bar.
    pub fn for_navigation(
        method: &str,
        top_level: bool,
        initiator_host: Option<&str>,
        request_host: &str,
        now: SystemTime,
    ) -> Self {
        let cross_site = match initiator_host.map(str::trim).filter(|h| !h.is_empty()) {
            Some(from) => !same_site(host_key(from), host_key(request_host)),
            None => false,
        };
        let safe_method = method.eq_ignore_ascii_case("get") || method.eq_ignore_ascii_case("head");
        Self {
            cross_site,
            safe_method,
            top_level,
            now,
        }
    }
}

fn host_key(host: &str) -> &str {
    host.trim().trim_end_matches('.')
}

#[derive(Debug, Clone, Default)]
pub struct CookieJar {
    cookies: Vec<StoredCookie>,
}

impl CookieJar {
    pub fn load(path: &Path) -> Result<Self> {
        let Some(text) = read_private(path)? else {
            return Ok(Self::default());
        };
        let mut cookies: Vec<StoredCookie> = serde_json::from_str(&text).unwrap_or_default();
        // Jars written when the partition was the exact host now key by
        // the registrable domain. A public suffix stays the raw host, so
        // `Domain=com` does not become a shared partition.
        let now = unix_secs(SystemTime::now());
        for cookie in &mut cookies {
            cookie.partition_host = cookie_partition_key(&cookie.partition_host);
            cookie.same_site = canonical_same_site(&cookie.same_site).to_string();
        }
        let mut jar = Self::default();
        for cookie in cookies {
            // Session cookies are not in the file. A `persistent: false`
            // line, an expiry that has passed, or a prefix the cookie
            // does not satisfy is dropped rather than sent.
            if !cookie.persistent || !cookie_current(&cookie, now) || !cookie_shape_ok(&cookie) {
                continue;
            }
            jar.cookies.retain(|kept| !same_slot(kept, &cookie));
            jar.cookies.push(cookie);
        }
        Ok(jar)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let now = unix_secs(SystemTime::now());
        let keep: Vec<&StoredCookie> = self
            .cookies
            .iter()
            .filter(|cookie| {
                cookie.persistent && cookie_current(cookie, now) && cookie_shape_ok(cookie)
            })
            .collect();
        let text = serde_json::to_string(&keep).unwrap_or_else(|_| "[]".into());
        write_private_str(path, &text)
    }

    pub fn len(&self) -> usize {
        self.cookies.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cookies.is_empty()
    }

    pub fn clear(&mut self) {
        self.cookies.clear();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn store(
        &mut self,
        set_cookie: &str,
        request_url: &Url,
        first_party: &str,
        container: ContainerId,
        circuit: CircuitKind,
        policy: &Policy,
        third_party: bool,
    ) -> bool {
        self.store_at(
            set_cookie,
            request_url,
            first_party,
            container,
            circuit,
            policy,
            third_party,
            SystemTime::now(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn store_at(
        &mut self,
        set_cookie: &str,
        request_url: &Url,
        first_party: &str,
        container: ContainerId,
        circuit: CircuitKind,
        policy: &Policy,
        third_party: bool,
        now: SystemTime,
    ) -> bool {
        self.evict_expired(now);
        if !policy
            .decide(ResourceKind::CookieWrite { third_party })
            .allowed()
        {
            return false;
        }
        let Some(parsed) = parse_set_cookie(set_cookie, request_url, now) else {
            return false;
        };
        if parsed.secure && request_url.scheme() != "https" {
            return false;
        }
        let stored = StoredCookie {
            name: parsed.name,
            value: parsed.value,
            domain: parsed.domain,
            path: parsed.path,
            secure: parsed.secure,
            http_only: parsed.http_only,
            host_only: parsed.host_only,
            partition_host: cookie_partition_key(first_party),
            container: container.0,
            circuit: circuit.slug().into(),
            expires_at: parsed.expires_at,
            persistent: parsed.persistent,
            same_site: parsed.same_site,
        };
        if parsed.delete {
            let before = self.cookies.len();
            self.cookies.retain(|c| !same_slot(c, &stored));
            return self.cookies.len() != before;
        }
        let replacing = self.cookies.iter().any(|c| same_slot(c, &stored));
        if !replacing {
            let n = self
                .cookies
                .iter()
                .filter(|c| {
                    c.container == stored.container
                        && c.partition_host == stored.partition_host
                        && CircuitKind::from_slug(&c.circuit) == circuit
                })
                .count();
            if n >= MAX_COOKIES_PER_PARTITION {
                return false;
            }
        }
        self.cookies.retain(|c| !same_slot(c, &stored));
        self.cookies.push(stored);
        true
    }

    #[allow(clippy::too_many_arguments)]
    pub fn header_for(
        &self,
        url: &Url,
        first_party: &str,
        container: ContainerId,
        circuit: CircuitKind,
        policy: &Policy,
        third_party: bool,
    ) -> Option<String> {
        let host = url.host_str().unwrap_or("");
        self.header_for_send(
            url,
            first_party,
            container,
            circuit,
            policy,
            third_party,
            CookieSend::for_navigation("GET", true, None, host, SystemTime::now()),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn header_for_send(
        &self,
        url: &Url,
        first_party: &str,
        container: ContainerId,
        circuit: CircuitKind,
        policy: &Policy,
        third_party: bool,
        send: CookieSend,
    ) -> Option<String> {
        if !policy
            .decide(ResourceKind::CookieRead { third_party })
            .allowed()
        {
            return None;
        }
        let host = url.host_str()?.to_ascii_lowercase();
        let path = url.path();
        let https = url.scheme() == "https";
        let part = cookie_partition_key(first_party);
        if part.is_empty() {
            return None;
        }
        let now = unix_secs(send.now);
        let mut pairs = Vec::new();
        for c in &self.cookies {
            if c.container != container.0 {
                continue;
            }
            if CircuitKind::from_slug(&c.circuit) != circuit {
                continue;
            }
            if c.partition_host != part {
                continue;
            }
            if !cookie_current(c, now) || !cookie_shape_ok(c) {
                continue;
            }
            if !same_site_allows(site_policy(&c.same_site), &send) {
                continue;
            }
            if c.secure && !https {
                continue;
            }
            let domain = c.domain.to_ascii_lowercase();
            if c.host_only {
                if host != domain {
                    continue;
                }
            } else if !domain_attribute_ok(&host, &domain) {
                continue;
            }
            if !path_matches(&c.path, path) {
                continue;
            }
            pairs.push(format!("{}={}", c.name, c.value));
        }
        if pairs.is_empty() {
            None
        } else {
            Some(pairs.join("; "))
        }
    }

    fn evict_expired(&mut self, now: SystemTime) {
        let now = unix_secs(now);
        self.cookies.retain(|cookie| cookie_current(cookie, now));
    }
}

fn same_slot(a: &StoredCookie, b: &StoredCookie) -> bool {
    a.name == b.name
        && a.domain == b.domain
        && a.path == b.path
        && a.host_only == b.host_only
        && a.container == b.container
        && a.partition_host == b.partition_host
        && CircuitKind::from_slug(&a.circuit) == CircuitKind::from_slug(&b.circuit)
}

struct ParsedCookie {
    name: String,
    value: String,
    domain: String,
    path: String,
    secure: bool,
    http_only: bool,
    host_only: bool,
    delete: bool,
    persistent: bool,
    expires_at: Option<u64>,
    same_site: String,
}

fn parse_set_cookie(header: &str, request_url: &Url, now: SystemTime) -> Option<ParsedCookie> {
    let mut parts = header.split(';');
    let nv = parts.next()?.trim();
    let (name, value) = nv.split_once('=')?;
    let name = name.trim();
    let value = value.trim();
    if !cookie_pair_ok(name, value) {
        return None;
    }
    let host = request_url.host_str()?.to_ascii_lowercase();
    let mut cookie = ParsedCookie {
        name: name.to_string(),
        value: value.to_string(),
        domain: host.clone(),
        path: "/".into(),
        secure: false,
        http_only: false,
        host_only: true,
        delete: false,
        persistent: false,
        expires_at: None,
        same_site: "lax".into(),
    };
    let mut max_age: Option<i64> = None;
    let mut expires_at: Option<u64> = None;
    for attr in parts {
        let attr = attr.trim();
        let (k, v) = match attr.split_once('=') {
            Some((k, v)) => (k.trim(), v.trim()),
            None => (attr, ""),
        };
        match k.to_ascii_lowercase().as_str() {
            "domain" => {
                let d = v.trim_start_matches('.').to_ascii_lowercase();
                if !domain_attribute_ok(&host, &d) {
                    return None;
                }
                cookie.domain = d;
                cookie.host_only = false;
            }
            "path" => {
                if v.starts_with('/') && !v.chars().any(|c| c.is_ascii_control()) {
                    cookie.path = v.to_string();
                }
            }
            "secure" => cookie.secure = true,
            "httponly" => cookie.http_only = true,
            "max-age" => {
                if let Some(n) = parse_max_age(v) {
                    max_age = Some(n);
                }
            }
            "expires" => {
                if let Some(date) = crate::http_cache::parse_http_date(v) {
                    expires_at = Some(unix_secs(date));
                }
            }
            "samesite" => match v.to_ascii_lowercase().as_str() {
                "strict" => cookie.same_site = "strict".into(),
                "none" => cookie.same_site = "none".into(),
                "lax" => cookie.same_site = "lax".into(),
                _ => {}
            },
            _ => {}
        }
    }
    let now_unix = unix_secs(now);
    if let Some(n) = max_age {
        if n <= 0 {
            cookie.delete = true;
        } else {
            cookie.persistent = true;
            let delta = u64::try_from(n).unwrap_or(u64::MAX);
            cookie.expires_at = Some(clamp_expiry(now_unix, now_unix.saturating_add(delta)));
        }
    } else if let Some(exp) = expires_at {
        if exp <= now_unix {
            cookie.delete = true;
        } else {
            cookie.persistent = true;
            cookie.expires_at = Some(clamp_expiry(now_unix, exp));
        }
    }
    if !cookie.delete && !cookie_shape_ok_parts(&cookie) {
        return None;
    }
    Some(cookie)
}

/// RFC 6265 delta-seconds. The first character must be a digit or `-`.
/// A non-digit anywhere else ignores the attribute (`+60`, `60abc`).
/// More than 18 digits is the extreme value, which the caller clamps.
fn parse_max_age(value: &str) -> Option<i64> {
    let bytes = value.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let (neg, digits) = if bytes[0] == b'-' {
        (true, &bytes[1..])
    } else {
        (false, bytes)
    };
    if digits.is_empty() || !digits.iter().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if digits.len() > 18 {
        return Some(if neg { -1 } else { i64::MAX });
    }
    let n: u64 = std::str::from_utf8(digits).ok()?.parse().ok()?;
    if neg {
        if n > i64::MAX as u64 {
            Some(-1)
        } else {
            Some(-(n as i64))
        }
    } else if n > i64::MAX as u64 {
        Some(i64::MAX)
    } else {
        Some(n as i64)
    }
}

fn clamp_expiry(now: u64, exp: u64) -> u64 {
    exp.min(now.saturating_add(MAX_COOKIE_SECS))
}

fn unix_secs(now: SystemTime) -> u64 {
    now.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn cookie_current(cookie: &StoredCookie, now: u64) -> bool {
    match cookie.expires_at {
        Some(exp) => exp > now,
        None => true,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SitePolicy {
    Strict,
    Lax,
    None,
}

fn site_policy(value: &str) -> SitePolicy {
    match canonical_same_site(value) {
        "strict" => SitePolicy::Strict,
        "none" => SitePolicy::None,
        _ => SitePolicy::Lax,
    }
}

fn canonical_same_site(value: &str) -> &'static str {
    let lower = value.trim().to_ascii_lowercase();
    if lower == "strict" {
        "strict"
    } else if lower == "none" {
        "none"
    } else {
        "lax"
    }
}

fn same_site_allows(policy: SitePolicy, send: &CookieSend) -> bool {
    match policy {
        SitePolicy::None => true,
        SitePolicy::Strict => !send.cross_site,
        SitePolicy::Lax => !send.cross_site || (send.top_level && send.safe_method),
    }
}

/// `__Host-` requires `Secure`, no `Domain`, and `Path=/`.
/// `__Secure-` requires `Secure`. `SameSite=None` requires `Secure`.
fn cookie_shape_ok(cookie: &StoredCookie) -> bool {
    if cookie.name.starts_with("__Host-")
        && (!cookie.secure || !cookie.host_only || cookie.path != "/")
    {
        return false;
    }
    if cookie.name.starts_with("__Secure-") && !cookie.secure {
        return false;
    }
    if site_policy(&cookie.same_site) == SitePolicy::None && !cookie.secure {
        return false;
    }
    cookie_pair_ok(&cookie.name, &cookie.value)
}

fn cookie_shape_ok_parts(cookie: &ParsedCookie) -> bool {
    if cookie.name.starts_with("__Host-")
        && (!cookie.secure || !cookie.host_only || cookie.path != "/")
    {
        return false;
    }
    if cookie.name.starts_with("__Secure-") && !cookie.secure {
        return false;
    }
    if cookie.same_site == "none" && !cookie.secure {
        return false;
    }
    true
}

/// `Domain` must be this host, or a dotted parent of it (`www.example.com`
/// may set `example.com`). A public suffix (`com`, `co.uk`, `github.io`)
/// is refused, including when the request host is that suffix. A single
/// label that the list does not name is still a suffix under the `*` rule.
fn domain_attribute_ok(host: &str, domain: &str) -> bool {
    if domain.is_empty() || domain.parse::<std::net::IpAddr>().is_ok() {
        return false;
    }
    if host.parse::<std::net::IpAddr>().is_ok() {
        return false;
    }
    if is_public_suffix(domain) {
        return false;
    }
    let parent = host == domain || host.ends_with(&format!(".{domain}"));
    parent && (domain.contains('.') || domain == host)
}

fn cookie_pair_ok(name: &str, value: &str) -> bool {
    !name.is_empty()
        && name.len() + value.len() <= MAX_COOKIE_PAIR
        && !name
            .chars()
            .any(|c| c.is_ascii_control() || matches!(c, ' ' | ';' | ',' | '='))
        && !value.chars().any(|c| c.is_ascii_control() || c == ';')
}

/// RFC 6265 path-match: `/foo` matches `/foo` and `/foo/bar`, not `/foobar`.
fn path_matches(cookie_path: &str, request_path: &str) -> bool {
    if cookie_path.is_empty() {
        return true;
    }
    if !request_path.starts_with(cookie_path) {
        return false;
    }
    request_path.len() == cookie_path.len()
        || cookie_path.ends_with('/')
        || request_path.as_bytes().get(cookie_path.len()) == Some(&b'/')
}

/// A cookie Frihart hands to Servo for one Compat render.
///
/// `domain` is `None` for a host-only cookie. `url` is an `https` URL on
/// the cookie's host, including its path, so Servo stores it against that
/// host and not against the `data:` document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServoCookieSeed {
    pub url: String,
    pub name: String,
    pub value: String,
    pub domain: Option<String>,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    /// `None` is a session cookie. A past time is not copied into Servo.
    pub expires_at: Option<u64>,
    /// `strict`, `lax`, or `none`.
    pub same_site: String,
}

/// A cookie Servo reported for one URL after a Compat render.
///
/// `domain` is `None` when Servo kept the cookie host-only. `expired` is
/// set when Servo already has a date in the past; those are not imported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedCookie {
    pub name: String,
    pub value: String,
    pub domain: Option<String>,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    pub expired: bool,
    pub url_host: String,
    /// `None` when Servo kept a session cookie, or when the date was past.
    pub expires_at: Option<u64>,
    /// `strict`, `lax`, or `none`.
    pub same_site: String,
    /// Set when Servo stored an absolute expiry still in the future.
    pub persistent: bool,
}

/// Per-site cookie jars for Compat clearnet tabs (Campaign S M3).
///
/// Kept separate from the profile [`CookieJar`] so a Compat site cannot
/// read cookies set in Reader, Tor, or I2P. The key is the registrable
/// domain, not the raw host: `www.example.com` and `cdn.example.com`
/// share a jar, `bank.co.uk` and `other.co.uk` do not. `.onion`, `.i2p`,
/// an IP, and a public suffix get no jar. Not written to `cookies.json`.
/// Wiped with the session (wipe, reset, shred, profile switch).
#[derive(Debug, Clone, Default)]
pub struct SiteCookieJars {
    jars: std::collections::HashMap<String, CookieJar>,
}

impl SiteCookieJars {
    /// The jar for this clearnet site, creating it if needed.
    ///
    /// `None` when the host is not a Compat site.
    pub fn for_site_mut(&mut self, host: &str) -> Option<&mut CookieJar> {
        let key = compat_site_key(host)?;
        Some(self.jars.entry(key).or_default())
    }

    pub fn for_site(&self, host: &str) -> Option<&CookieJar> {
        self.jars.get(&compat_site_key(host)?)
    }

    pub fn clear(&mut self) {
        self.jars.clear();
    }

    pub fn site_count(&self) -> usize {
        self.jars.len()
    }

    pub fn clear_site(&mut self, host: &str) -> bool {
        let Some(key) = compat_site_key(host) else {
            return false;
        };
        self.jars.remove(&key).is_some()
    }

    /// Cookies to place in Servo's global jar for one render of `host`.
    ///
    /// Empty when `host` is not a clearnet site. Only the Direct circuit
    /// and this container are included. Servo's jar is wiped again after
    /// the render; this list is what Frihart puts back next time.
    pub fn seeds_for_servo(&self, host: &str, container: u32) -> Vec<ServoCookieSeed> {
        let Some(site) = compat_site_key(host) else {
            return Vec::new();
        };
        let Some(jar) = self.for_site(host) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let now = unix_secs(SystemTime::now());
        for cookie in &jar.cookies {
            if out.len() >= MAX_COOKIES_PER_PARTITION {
                break;
            }
            if cookie.container != container {
                continue;
            }
            if CircuitKind::from_slug(&cookie.circuit) != CircuitKind::Direct {
                continue;
            }
            if cookie.partition_host != site && !same_site(&cookie.partition_host, host) {
                continue;
            }
            if !cookie_current(cookie, now) || !cookie_shape_ok(cookie) {
                continue;
            }
            if hidden_net_host(&cookie.domain).is_some() {
                continue;
            }
            if !cookie.host_only && is_public_suffix(&cookie.domain) {
                continue;
            }
            let path = if cookie.path.starts_with('/') {
                cookie.path.clone()
            } else {
                "/".into()
            };
            let (url_host, domain) = if cookie.host_only {
                (cookie.domain.clone(), None)
            } else {
                (cookie.domain.clone(), Some(cookie.domain.clone()))
            };
            let url = format!("https://{url_host}{path}");
            if Url::parse(&url).is_err() {
                continue;
            }
            out.push(ServoCookieSeed {
                url,
                name: cookie.name.clone(),
                value: cookie.value.clone(),
                domain,
                path,
                secure: cookie.secure,
                http_only: cookie.http_only,
                expires_at: cookie.expires_at,
                same_site: canonical_same_site(&cookie.same_site).to_string(),
            });
        }
        out
    }

    /// Keep cookies Servo stored for this site. Anything for another site,
    /// a public suffix, `.onion` / `.i2p`, or an already-expired cookie is
    /// dropped. Returns how many were stored or deleted.
    pub fn accept_servo_cookies(
        &mut self,
        document_host: &str,
        container: u32,
        cookies: &[ImportedCookie],
    ) -> usize {
        let Some(site) = compat_site_key(document_host) else {
            return 0;
        };
        let policy = Policy::new(Prefs::default());
        let mut accepted = 0usize;
        for cookie in cookies {
            if cookie.expired || !cookie_pair_ok(&cookie.name, &cookie.value) {
                continue;
            }
            if hidden_net_host(&cookie.url_host).is_some()
                || !same_site(&cookie.url_host, document_host)
            {
                continue;
            }
            if let Some(domain) = cookie.domain.as_deref()
                && (hidden_net_host(domain).is_some()
                    || is_public_suffix(domain)
                    || !same_site(domain, document_host))
            {
                continue;
            }
            let path = if cookie.path.starts_with('/') {
                cookie.path.as_str()
            } else {
                "/"
            };
            let mut line = format!("{}={}", cookie.name, cookie.value);
            if let Some(domain) = cookie.domain.as_deref() {
                line.push_str("; Domain=");
                line.push_str(domain.trim_start_matches('.'));
            }
            line.push_str("; Path=");
            line.push_str(path);
            if cookie.secure {
                line.push_str("; Secure");
            }
            if cookie.http_only {
                line.push_str("; HttpOnly");
            }
            let same_site = canonical_same_site(&cookie.same_site);
            if cookie.persistent {
                let Some(exp) = cookie.expires_at else {
                    continue;
                };
                let now = unix_secs(SystemTime::now());
                if exp <= now {
                    continue;
                }
                line.push_str("; Max-Age=");
                line.push_str(&(exp - now).to_string());
            } else if cookie.expires_at.is_some() {
                continue;
            }
            line.push_str("; SameSite=");
            line.push_str(match same_site {
                "strict" => "Strict",
                "none" => "None",
                _ => "Lax",
            });
            let Ok(url) = Url::parse(&format!(
                "https://{}/",
                cookie.url_host.trim_end_matches('.')
            )) else {
                continue;
            };
            let Some(jar) = self.for_site_mut(document_host) else {
                continue;
            };
            if jar.store(
                &line,
                &url,
                &site,
                ContainerId(container),
                CircuitKind::Direct,
                &policy,
                false,
            ) {
                accepted += 1;
            }
        }
        accepted
    }
}

/// `https` URLs whose cookies Frihart should read back from Servo.
///
/// The document host and its registrable domain are always included.
/// `allowed_hosts` are hosts the gate already allowed. A host that is not
/// this site is skipped, so a third-party `Set-Cookie` is never imported.
pub fn servo_cookie_urls<'a>(
    document_host: &str,
    allowed_hosts: impl IntoIterator<Item = &'a str>,
) -> Vec<String> {
    let Some(site) = compat_site_key(document_host) else {
        return Vec::new();
    };
    let mut urls = Vec::new();
    let mut push = |host: &str| {
        if hidden_net_host(host).is_some() || !same_site(host, document_host) {
            return;
        }
        let raw = host.trim().trim_end_matches('.').to_ascii_lowercase();
        if raw.is_empty() {
            return;
        }
        for candidate in [&raw, &site] {
            let url = format!("https://{candidate}/");
            if Url::parse(&url).is_ok() && !urls.contains(&url) {
                urls.push(url);
            }
        }
    };
    push(document_host);
    for host in allowed_hosts {
        push(host);
    }
    urls
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;
    use frihart_config::Prefs;
    use frihart_privacy::Policy;

    #[test]
    fn first_party_roundtrip() {
        let mut jar = CookieJar::default();
        let policy = Policy::new(Prefs::default());
        let url = Url::parse("https://a.example/x").unwrap();
        jar.store(
            "sid=1; Secure; HttpOnly; Path=/",
            &url,
            "a.example",
            ContainerId(1),
            CircuitKind::Direct,
            &policy,
            false,
        );
        let hdr = jar
            .header_for(
                &url,
                "a.example",
                ContainerId(1),
                CircuitKind::Direct,
                &policy,
                false,
            )
            .unwrap();
        assert_eq!(hdr, "sid=1");
    }

    #[test]
    fn third_party_write_blocked() {
        let mut jar = CookieJar::default();
        let policy = Policy::new(Prefs::default());
        let url = Url::parse("https://tracker.test/p").unwrap();
        jar.store(
            "t=1",
            &url,
            "news.test",
            ContainerId(1),
            CircuitKind::Direct,
            &policy,
            true,
        );
        assert!(jar.is_empty());
    }

    #[test]
    fn containers_do_not_share_cookies() {
        let mut jar = CookieJar::default();
        let policy = Policy::new(Prefs::default());
        let url = Url::parse("https://bank.example/").unwrap();
        jar.store(
            "sess=a",
            &url,
            "bank.example",
            ContainerId(3),
            CircuitKind::Direct,
            &policy,
            false,
        );
        assert!(
            jar.header_for(
                &url,
                "bank.example",
                ContainerId(4),
                CircuitKind::Direct,
                &policy,
                false,
            )
            .is_none()
        );
    }

    #[test]
    fn circuits_do_not_share_cookies() {
        let mut jar = CookieJar::default();
        let policy = Policy::new(Prefs::default());
        let url = Url::parse("https://a.example/").unwrap();
        jar.store(
            "sid=tor",
            &url,
            "a.example",
            ContainerId(1),
            CircuitKind::Tor,
            &policy,
            false,
        );
        assert!(
            jar.header_for(
                &url,
                "a.example",
                ContainerId(1),
                CircuitKind::Direct,
                &policy,
                false,
            )
            .is_none()
        );
        let hdr = jar
            .header_for(
                &url,
                "a.example",
                ContainerId(1),
                CircuitKind::Tor,
                &policy,
                false,
            )
            .unwrap();
        assert_eq!(hdr, "sid=tor");
    }
    #[test]
    fn site_jars_isolate_hosts() {
        let mut sites = SiteCookieJars::default();
        let policy = Policy::new(Prefs::default());
        let a = Url::parse("https://a.example/").unwrap();
        let b = Url::parse("https://b.example/").unwrap();
        sites.for_site_mut("a.example").unwrap().store(
            "id=1; Path=/",
            &a,
            "a.example",
            ContainerId(1),
            CircuitKind::Direct,
            &policy,
            false,
        );
        assert_eq!(sites.site_count(), 1);
        assert!(
            sites
                .for_site("b.example")
                .map(|j| j.is_empty())
                .unwrap_or(true)
        );
        assert!(!sites.for_site_mut("a.example").unwrap().is_empty());
        sites.for_site_mut("b.example").unwrap().store(
            "id=2; Path=/",
            &b,
            "b.example",
            ContainerId(1),
            CircuitKind::Direct,
            &policy,
            false,
        );
        assert_eq!(sites.site_count(), 2);
        sites.clear_site("a.example");
        assert_eq!(sites.site_count(), 1);
        sites.clear();
        assert_eq!(sites.site_count(), 0);
    }

    fn store_on<'a>(
        jar: &'a mut CookieJar,
        set: &str,
        url: &str,
        party: &str,
    ) -> &'a mut CookieJar {
        let policy = Policy::new(Prefs::default());
        jar.store(
            set,
            &Url::parse(url).unwrap(),
            party,
            ContainerId(1),
            CircuitKind::Direct,
            &policy,
            false,
        );
        jar
    }

    fn sent(jar: &CookieJar, url: &str, party: &str) -> Option<String> {
        let policy = Policy::new(Prefs::default());
        jar.header_for(
            &Url::parse(url).unwrap(),
            party,
            ContainerId(1),
            CircuitKind::Direct,
            &policy,
            false,
        )
    }

    #[test]
    fn domain_attribute_must_be_this_host() {
        let mut jar = CookieJar::default();
        store_on(
            &mut jar,
            "a=1; Domain=com",
            "https://evil.example/",
            "evil.example",
        );
        assert!(jar.is_empty(), "Domain=com is not a parent of this host");
        store_on(
            &mut jar,
            "a=1; Domain=bank.com",
            "https://evil.example/",
            "evil.example",
        );
        assert!(jar.is_empty(), "a foreign Domain is refused");
        store_on(
            &mut jar,
            "a=1; Domain=example.com",
            "https://www.example.com/",
            "www.example.com",
        );
        assert_eq!(
            sent(&jar, "https://example.com/", "www.example.com").as_deref(),
            Some("a=1")
        );
        assert_eq!(
            sent(&jar, "https://api.example.com/", "www.example.com").as_deref(),
            Some("a=1")
        );
        assert!(sent(&jar, "https://bank.com/", "www.example.com").is_none());
    }

    #[test]
    fn a_stored_public_suffix_domain_is_not_sent() {
        // A jar written before the Domain check, or edited on disk, must
        // not attach `Domain=com` to every host under `.com`.
        let path =
            std::env::temp_dir().join(format!("frihart-cookies-{}.json", std::process::id()));
        std::fs::write(
            &path,
            r#"[{"name":"a","value":"1","domain":"com","path":"/","secure":true,"http_only":false,"partition_host":"com","container":1,"circuit":"direct","host_only":false}]"#,
        )
        .unwrap();
        let jar = CookieJar::load(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert!(sent(&jar, "https://evil.example/", "com").is_none());
        assert!(sent(&jar, "https://bank.com/", "com").is_none());
        assert!(
            sent(&jar, "https://com/", "com").is_none(),
            "com is a public suffix, so the cookie is not sent even to that host"
        );
    }

    #[test]
    fn host_only_cookies_do_not_leak_to_siblings() {
        let mut jar = CookieJar::default();
        store_on(
            &mut jar,
            "sid=1",
            "https://www.example.com/",
            "www.example.com",
        );
        assert_eq!(
            sent(&jar, "https://www.example.com/app", "www.example.com").as_deref(),
            Some("sid=1")
        );
        assert!(sent(&jar, "https://example.com/", "www.example.com").is_none());
        assert!(sent(&jar, "https://other.example.com/", "www.example.com").is_none());
        store_on(
            &mut jar,
            "sid=bad\r\nX: 1",
            "https://www.example.com/",
            "www.example.com",
        );
        assert_eq!(
            sent(&jar, "https://www.example.com/", "www.example.com").as_deref(),
            Some("sid=1"),
            "a control character in the value is not stored"
        );
    }

    #[test]
    fn cookie_path_does_not_match_a_prefix_of_the_name() {
        let mut jar = CookieJar::default();
        store_on(
            &mut jar,
            "sid=1; Path=/foo",
            "https://example.com/foo",
            "example.com",
        );
        assert!(sent(&jar, "https://example.com/foobar", "example.com").is_none());
        assert_eq!(
            sent(&jar, "https://example.com/foo/bar", "example.com").as_deref(),
            Some("sid=1")
        );
    }

    #[test]
    fn public_suffix_domains_are_refused() {
        let mut jar = CookieJar::default();
        store_on(
            &mut jar,
            "a=1; Domain=co.uk",
            "https://www.bank.co.uk/",
            "www.bank.co.uk",
        );
        assert!(jar.is_empty(), "Domain=co.uk is a public suffix");
        store_on(
            &mut jar,
            "a=1; Domain=github.io",
            "https://foo.github.io/",
            "foo.github.io",
        );
        assert!(jar.is_empty(), "Domain=github.io is a public suffix");
        store_on(
            &mut jar,
            "a=1; Domain=bank.co.uk",
            "https://www.bank.co.uk/",
            "www.bank.co.uk",
        );
        assert_eq!(
            sent(&jar, "https://api.bank.co.uk/", "www.bank.co.uk").as_deref(),
            Some("a=1")
        );
        assert!(sent(&jar, "https://www.other.co.uk/", "www.bank.co.uk").is_none());
        store_on(
            &mut jar,
            "b=1; Domain=foo.github.io",
            "https://foo.github.io/",
            "foo.github.io",
        );
        assert_eq!(
            sent(&jar, "https://www.foo.github.io/", "foo.github.io").as_deref(),
            Some("b=1")
        );
        assert!(sent(&jar, "https://bar.github.io/", "foo.github.io").is_none());
    }

    #[test]
    fn max_age_zero_deletes_the_cookie() {
        let mut jar = CookieJar::default();
        store_on(
            &mut jar,
            "sid=1; Path=/",
            "https://example.com/",
            "example.com",
        );
        assert!(sent(&jar, "https://example.com/", "example.com").is_some());
        store_on(
            &mut jar,
            "sid=1; Path=/; Max-Age=0",
            "https://example.com/",
            "example.com",
        );
        assert!(sent(&jar, "https://example.com/", "example.com").is_none());
    }

    #[test]
    fn partition_cap_drops_further_cookies() {
        let mut jar = CookieJar::default();
        let policy = Policy::new(Prefs::default());
        let url = Url::parse("https://example.com/").unwrap();
        for i in 0..MAX_COOKIES_PER_PARTITION {
            assert!(jar.store(
                &format!("n{i}={i}"),
                &url,
                "example.com",
                ContainerId(1),
                CircuitKind::Direct,
                &policy,
                false,
            ));
        }
        assert!(!jar.store(
            "overflow=1",
            &url,
            "example.com",
            ContainerId(1),
            CircuitKind::Direct,
            &policy,
            false,
        ));
        assert_eq!(jar.len(), MAX_COOKIES_PER_PARTITION);
        assert!(jar.store(
            "n0=replaced",
            &url,
            "example.com",
            ContainerId(1),
            CircuitKind::Direct,
            &policy,
            false,
        ));
        assert_eq!(jar.len(), MAX_COOKIES_PER_PARTITION);
    }

    #[test]
    fn compat_jars_follow_the_registrable_domain() {
        let mut sites = SiteCookieJars::default();
        assert!(sites.for_site_mut("co.uk").is_none());
        assert!(sites.for_site_mut("secret.onion").is_none());
        assert!(sites.for_site_mut("secret.i2p").is_none());
        assert!(sites.for_site_mut("192.0.2.1").is_none());
        let policy = Policy::new(Prefs::default());
        let www = Url::parse("https://www.example.com/").unwrap();
        sites.for_site_mut("www.example.com").unwrap().store(
            "sid=1; Domain=example.com; Path=/",
            &www,
            "www.example.com",
            ContainerId(1),
            CircuitKind::Direct,
            &policy,
            false,
        );
        assert_eq!(sites.site_count(), 1);
        assert!(sites.for_site("cdn.example.com").is_some());
        let seeds = sites.seeds_for_servo("cdn.example.com", 1);
        assert_eq!(seeds.len(), 1);
        assert_eq!(seeds[0].name, "sid");
        assert_eq!(seeds[0].domain.as_deref(), Some("example.com"));
        assert!(sites.seeds_for_servo("cdn.example.com", 2).is_empty());
        assert!(sites.seeds_for_servo("other.co.uk", 1).is_empty());

        let imported = [
            ImportedCookie {
                name: "sid".into(),
                value: "2".into(),
                domain: Some("example.com".into()),
                path: "/".into(),
                secure: true,
                http_only: true,
                expired: false,
                url_host: "cdn.example.com".into(),
                expires_at: None,
                same_site: "lax".into(),
                persistent: false,
            },
            ImportedCookie {
                name: "track".into(),
                value: "1".into(),
                domain: Some("co.uk".into()),
                path: "/".into(),
                secure: true,
                http_only: false,
                expired: false,
                url_host: "www.bank.co.uk".into(),
                expires_at: None,
                same_site: "lax".into(),
                persistent: false,
            },
            ImportedCookie {
                name: "gone".into(),
                value: "1".into(),
                domain: None,
                path: "/".into(),
                secure: true,
                http_only: false,
                expired: true,
                url_host: "www.example.com".into(),
                expires_at: None,
                same_site: "lax".into(),
                persistent: false,
            },
        ];
        assert_eq!(
            sites.accept_servo_cookies("www.example.com", 1, &imported),
            1
        );
        let hdr = sites
            .for_site("example.com")
            .unwrap()
            .header_for(
                &www,
                "example.com",
                ContainerId(1),
                CircuitKind::Direct,
                &policy,
                false,
            )
            .unwrap();
        assert_eq!(hdr, "sid=2");
        assert_eq!(sites.site_count(), 1, "the co.uk cookie did not open a jar");

        let urls = servo_cookie_urls(
            "www.example.com",
            ["cdn.example.com", "tracker.test", "secret.onion"],
        );
        assert!(urls.contains(&"https://www.example.com/".to_string()));
        assert!(urls.contains(&"https://example.com/".to_string()));
        assert!(urls.contains(&"https://cdn.example.com/".to_string()));
        assert!(
            !urls
                .iter()
                .any(|u| u.contains("tracker") || u.contains("onion"))
        );
    }

    #[test]
    fn a_loaded_host_partition_becomes_the_site() {
        let path =
            std::env::temp_dir().join(format!("frihart-cookies-site-{}.json", std::process::id()));
        std::fs::write(
            &path,
            r#"[{"name":"a","value":"1","domain":"example.com","path":"/","secure":true,"http_only":false,"partition_host":"www.example.com","container":1,"circuit":"direct","host_only":false}]"#,
        )
        .unwrap();
        let jar = CookieJar::load(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(
            sent(&jar, "https://api.example.com/", "www.example.com").as_deref(),
            Some("a=1")
        );
        assert!(sent(&jar, "https://other.test/", "www.example.com").is_none());
    }

    fn at(secs: u64) -> SystemTime {
        UNIX_EPOCH + std::time::Duration::from_secs(secs)
    }

    fn store_at(jar: &mut CookieJar, set: &str, url: &str, party: &str, now: SystemTime) {
        let policy = Policy::new(Prefs::default());
        jar.store_at(
            set,
            &Url::parse(url).unwrap(),
            party,
            ContainerId(1),
            CircuitKind::Direct,
            &policy,
            false,
            now,
        );
    }

    fn sent_as(jar: &CookieJar, url: &str, party: &str, send: CookieSend) -> Option<String> {
        let policy = Policy::new(Prefs::default());
        jar.header_for_send(
            &Url::parse(url).unwrap(),
            party,
            ContainerId(1),
            CircuitKind::Direct,
            &policy,
            false,
            send,
        )
    }

    #[test]
    fn max_age_and_expires_bound_the_cookie() {
        let mut jar = CookieJar::default();
        let now = at(1_700_000_000);
        store_at(
            &mut jar,
            "sid=1; Max-Age=60",
            "https://example.com/",
            "example.com",
            now,
        );
        let fresh = CookieSend::for_navigation("GET", true, None, "example.com", at(1_700_000_030));
        assert_eq!(
            sent_as(&jar, "https://example.com/", "example.com", fresh).as_deref(),
            Some("sid=1")
        );
        let later = CookieSend::for_navigation("GET", true, None, "example.com", at(1_700_000_060));
        assert!(sent_as(&jar, "https://example.com/", "example.com", later).is_none());

        store_at(
            &mut jar,
            "sid=1; Max-Age=3600; Expires=Sun, 06 Nov 1994 08:49:37 GMT",
            "https://example.com/",
            "example.com",
            now,
        );
        assert!(
            sent_as(&jar, "https://example.com/", "example.com", fresh).is_some(),
            "Max-Age wins over an Expires date in the past"
        );

        store_at(
            &mut jar,
            "sid=1; Expires=Sun, 06 Nov 1994 08:49:37 GMT",
            "https://example.com/",
            "example.com",
            now,
        );
        assert!(sent_as(&jar, "https://example.com/", "example.com", fresh).is_none());

        store_at(
            &mut jar,
            "sid=1; Max-Age=+60",
            "https://example.com/",
            "example.com",
            now,
        );
        assert!(
            !jar.cookies[0].persistent,
            "a leading plus is not a Max-Age, so the cookie is a session cookie"
        );
        assert!(jar.cookies[0].expires_at.is_none());
    }

    #[test]
    fn a_long_max_age_is_clamped_to_400_days() {
        let mut jar = CookieJar::default();
        let now = 1_700_000_000u64;
        store_at(
            &mut jar,
            "a=1; Max-Age=9999999999",
            "https://example.com/",
            "example.com",
            at(now),
        );
        assert_eq!(jar.cookies[0].expires_at, Some(now + MAX_COOKIE_SECS));
    }

    #[test]
    fn session_cookies_are_not_written_and_expired_ones_are_not_loaded() {
        let mut jar = CookieJar::default();
        let now = SystemTime::now();
        store_on(&mut jar, "sid=1", "https://example.com/", "example.com");
        store_at(
            &mut jar,
            "day=1; Max-Age=3600",
            "https://example.com/",
            "example.com",
            now,
        );
        let dir = std::env::temp_dir().join(format!("frihart-cookies-life-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cookies.json");
        jar.save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("sid"), "a session cookie is not a file");
        assert!(text.contains("day"));
        assert!(text.contains("expires_at"));
        let _ = std::fs::remove_dir_all(&dir);

        let old =
            std::env::temp_dir().join(format!("frihart-cookies-dead-{}.json", std::process::id()));
        std::fs::write(
            &old,
            r#"[{"name":"old","value":"1","domain":"example.com","path":"/","secure":true,"http_only":false,"partition_host":"example.com","container":1,"circuit":"direct","host_only":true,"expires_at":1,"persistent":true,"same_site":"lax"},{"name":"keep","value":"1","domain":"example.com","path":"/","secure":true,"http_only":false,"partition_host":"example.com","container":1,"circuit":"direct","host_only":true,"persistent":true,"same_site":"nope"}]"#,
        )
        .unwrap();
        let loaded = CookieJar::load(&old).unwrap();
        let _ = std::fs::remove_file(&old);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded.cookies[0].name, "keep");
        assert_eq!(loaded.cookies[0].same_site, "lax");
    }

    #[test]
    fn same_site_defaults_to_lax_and_strict_stays_on_site() {
        let mut jar = CookieJar::default();
        let now = SystemTime::now();
        store_at(
            &mut jar,
            "a=1",
            "https://bank.example/",
            "bank.example",
            now,
        );
        let cross_get =
            CookieSend::for_navigation("GET", true, Some("evil.example"), "bank.example", now);
        assert_eq!(
            sent_as(&jar, "https://bank.example/", "bank.example", cross_get).as_deref(),
            Some("a=1"),
            "an omitted SameSite is Lax, and a top-level GET still sends it"
        );
        let cross_post =
            CookieSend::for_navigation("POST", true, Some("evil.example"), "bank.example", now);
        assert!(sent_as(&jar, "https://bank.example/", "bank.example", cross_post).is_none());
        let cross_image =
            CookieSend::for_navigation("GET", false, Some("evil.example"), "bank.example", now);
        assert!(sent_as(&jar, "https://bank.example/", "bank.example", cross_image).is_none());

        store_at(
            &mut jar,
            "a=1; SameSite=Strict",
            "https://bank.example/",
            "bank.example",
            now,
        );
        assert!(sent_as(&jar, "https://bank.example/", "bank.example", cross_get).is_none());
        let same =
            CookieSend::for_navigation("GET", true, Some("www.bank.example"), "bank.example", now);
        assert_eq!(
            sent_as(&jar, "https://bank.example/", "bank.example", same).as_deref(),
            Some("a=1")
        );
        let typed = CookieSend::for_navigation("GET", true, None, "bank.example", now);
        assert!(sent_as(&jar, "https://bank.example/", "bank.example", typed).is_some());

        let mut bare = CookieJar::default();
        store_at(
            &mut bare,
            "a=1; SameSite=None",
            "https://bank.example/",
            "bank.example",
            now,
        );
        assert!(bare.is_empty(), "SameSite=None without Secure is refused");
        store_at(
            &mut bare,
            "a=1; SameSite=None; Secure",
            "https://bank.example/",
            "bank.example",
            now,
        );
        assert_eq!(
            sent_as(&bare, "https://bank.example/", "bank.example", cross_post).as_deref(),
            Some("a=1")
        );
    }

    #[test]
    fn cookie_prefixes_are_refused_when_they_do_not_hold() {
        let mut jar = CookieJar::default();
        let now = SystemTime::now();
        store_at(
            &mut jar,
            "__Host-sid=1; Secure",
            "https://example.com/",
            "example.com",
            now,
        );
        assert_eq!(jar.len(), 1);
        assert!(jar.cookies[0].host_only);
        store_at(
            &mut jar,
            "__Host-sid=1; Secure; Domain=example.com",
            "https://example.com/",
            "example.com",
            now,
        );
        assert!(
            jar.cookies[0].host_only,
            "a Domain on __Host- is refused, so the previous cookie stays"
        );
        store_at(
            &mut jar,
            "__Host-sid=1; Secure; Path=/app",
            "https://example.com/",
            "example.com",
            now,
        );
        assert_eq!(jar.cookies[0].path, "/");
        store_at(
            &mut jar,
            "__Secure-sid=1",
            "https://example.com/",
            "example.com",
            now,
        );
        assert_eq!(jar.len(), 1, "__Secure- without Secure is refused");

        let path =
            std::env::temp_dir().join(format!("frihart-cookies-host-{}.json", std::process::id()));
        std::fs::write(
            &path,
            r#"[{"name":"__Host-sid","value":"1","domain":"example.com","path":"/","secure":true,"http_only":false,"partition_host":"example.com","container":1,"circuit":"direct","host_only":false,"persistent":true,"same_site":"lax"}]"#,
        )
        .unwrap();
        let loaded = CookieJar::load(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert!(
            loaded.is_empty(),
            "a __Host- cookie with a Domain is not loaded"
        );
    }

    #[test]
    fn compat_seeds_skip_an_expired_cookie_and_keep_its_lifetime() {
        let mut sites = SiteCookieJars::default();
        let policy = Policy::new(Prefs::default());
        let url = Url::parse("https://www.example.com/").unwrap();
        sites.for_site_mut("www.example.com").unwrap().store_at(
            "old=1; Max-Age=10; SameSite=Strict",
            &url,
            "www.example.com",
            ContainerId(1),
            CircuitKind::Direct,
            &policy,
            false,
            at(1_000),
        );
        assert!(sites.seeds_for_servo("www.example.com", 1).is_empty());

        let soon = unix_secs(SystemTime::now()) + 3600;
        let imported = [ImportedCookie {
            name: "sid".into(),
            value: "9".into(),
            domain: None,
            path: "/".into(),
            secure: true,
            http_only: false,
            expired: false,
            url_host: "www.example.com".into(),
            expires_at: Some(soon),
            same_site: "strict".into(),
            persistent: true,
        }];
        assert_eq!(
            sites.accept_servo_cookies("www.example.com", 1, &imported),
            1
        );
        let jar = sites.for_site("example.com").unwrap();
        let kept = jar.cookies.iter().find(|c| c.name == "sid").unwrap();
        assert!(kept.persistent);
        assert_eq!(kept.same_site, "strict");
        let exp = kept.expires_at.unwrap();
        assert!(exp > unix_secs(SystemTime::now()));
        assert!(exp <= unix_secs(SystemTime::now()) + 3600);
        let seeds = sites.seeds_for_servo("www.example.com", 1);
        assert_eq!(seeds.len(), 1);
        assert_eq!(seeds[0].same_site, "strict");
        assert!(seeds[0].expires_at.is_some());
    }
}
