//! In-memory HTTP cache. Nothing here is written to disk.
//!
//! The key is the isolation partition plus the request URL and the
//! representation headers Frihart itself sends (User-Agent, Accept,
//! Accept-Language, Sec-GPC, DNT). The partition is the circuit, the
//! container, and the first-party host of the navigation. A Tor tab
//! cannot read a clearnet entry, a banking container cannot read a
//! personal one, and two first parties do not share a URL.
//!
//! Storage is fail-closed. A response is kept only when it is a GET
//! `200` with an explicit fresh lifetime (`max-age` or `Expires`), and
//! only when the request carried no `Cookie` or `Authorization` and the
//! response carried no `Set-Cookie`. `no-store`, `no-cache`, and any
//! `Vary` are not stored. There is no heuristic freshness and no
//! conditional revalidation: a stale entry is dropped. Freshness is
//! capped at one day so a long `max-age` cannot pin a document in a
//! process that stays open.
//!
//! Cleartext clearnet responses are not stored. `http` is stored only
//! for a `.onion` name on a Tor tab or a `.i2p` name on an I2P tab,
//! which is the same circuit rule as the client. Private, loopback, and
//! link-local hosts are not stored.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use frihart_core::{CircuitKind, ContainerId, HiddenNet, hidden_net_host};
use url::Url;

use crate::{HostClass, Request, Response, classify_host};

const MAX_ENTRIES: usize = 64;
const MAX_BODY: usize = 256 * 1024;
const MAX_TOTAL: usize = 4 * 1024 * 1024;
const MAX_HEADER_BYTES: usize = 8 * 1024;
const MAX_FRESH: u64 = 24 * 60 * 60;
const MAX_VARIANT: usize = 256;

/// Who may see an entry. Built from the navigation, not from a header
/// the page can choose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachePartition {
    pub circuit: CircuitKind,
    pub container: ContainerId,
    pub first_party: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Variant {
    user_agent: String,
    accept: String,
    accept_language: String,
    gpc: bool,
    dnt: bool,
}

struct Entry {
    partition: CachePartition,
    url_key: String,
    variant: Variant,
    response: Response,
    fresh_until: SystemTime,
    bytes: usize,
}

/// Process-local cache. Clone the handle in the client; do not clone
/// the entries onto disk. `Debug` prints the entry count only.
pub struct HttpCache {
    entries: Vec<Entry>,
    max_entries: usize,
    max_body: usize,
    max_total: usize,
}

impl std::fmt::Debug for HttpCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpCache")
            .field("entries", &self.entries.len())
            .finish()
    }
}

impl Default for HttpCache {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpCache {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            max_entries: MAX_ENTRIES,
            max_body: MAX_BODY,
            max_total: MAX_TOTAL,
        }
    }

    #[cfg(test)]
    fn with_limits(max_entries: usize, max_body: usize, max_total: usize) -> Self {
        Self {
            entries: Vec::new(),
            max_entries,
            max_body,
            max_total,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// A fresh entry for this partition and request, or nothing.
    /// An ineligible request does not disturb other entries.
    pub fn lookup(
        &mut self,
        partition: &CachePartition,
        request: &Request,
        now: SystemTime,
    ) -> Option<Response> {
        let key = cache_key(partition, request)?;
        self.drop_stale(now);
        let pos = self.entries.iter().position(|e| e.matches(&key))?;
        if self.entries[pos].fresh_until <= now {
            self.entries.remove(pos);
            return None;
        }
        let mut response = self.entries[pos].response.clone();
        response.final_url = request.url.clone();
        let entry = self.entries.remove(pos);
        self.entries.push(entry);
        Some(response)
    }

    /// Keep `response` when it is safe to replay inside `partition`.
    /// Returns whether an entry was stored. A refusal leaves any
    /// previous entry for that key in place.
    pub fn store(
        &mut self,
        partition: &CachePartition,
        request: &Request,
        response: &Response,
        now: SystemTime,
    ) -> bool {
        let Some(key) = cache_key(partition, request) else {
            return false;
        };
        let Some(fresh_for) = freshness(response, now) else {
            return false;
        };
        let bytes = response.body.len();
        if bytes > self.max_body
            || bytes > self.max_total
            || self.max_entries == 0
            || header_bytes(&response.headers) > MAX_HEADER_BYTES
        {
            return false;
        }
        let fresh_until = now.checked_add(fresh_for).unwrap_or(now);
        if fresh_until <= now {
            return false;
        }
        self.drop_stale(now);
        if let Some(pos) = self.entries.iter().position(|e| e.matches(&key)) {
            self.entries.remove(pos);
        }
        while !self.entries.is_empty()
            && (self.entries.len() >= self.max_entries
                || self.total_bytes().saturating_add(bytes) > self.max_total)
        {
            self.entries.remove(0);
        }
        if self.entries.len() >= self.max_entries
            || self.total_bytes().saturating_add(bytes) > self.max_total
        {
            return false;
        }
        self.entries.push(Entry {
            partition: key.partition,
            url_key: key.url_key,
            variant: key.variant,
            response: response.clone(),
            fresh_until,
            bytes,
        });
        true
    }

    fn total_bytes(&self) -> usize {
        self.entries.iter().map(|e| e.bytes).sum()
    }

    fn drop_stale(&mut self, now: SystemTime) {
        self.entries.retain(|e| e.fresh_until > now);
    }
}

struct Key {
    partition: CachePartition,
    url_key: String,
    variant: Variant,
}

impl Entry {
    fn matches(&self, key: &Key) -> bool {
        self.partition == key.partition
            && self.url_key == key.url_key
            && self.variant == key.variant
    }
}

fn cache_key(partition: &CachePartition, request: &Request) -> Option<Key> {
    if !request.method.eq_ignore_ascii_case("get") || request.body.is_some() {
        return None;
    }
    if sensitive_request(request) {
        return None;
    }
    let partition = normalize_partition(partition)?;
    let url_key = canonical_url(&request.url, partition.circuit)?;
    let variant = variant_of(request)?;
    Some(Key {
        partition,
        url_key,
        variant,
    })
}

fn freshness(response: &Response, now: SystemTime) -> Option<Duration> {
    if response.status != 200 {
        return None;
    }
    if !content_length_matches(response) {
        return None;
    }
    if blocked_response_header(response) {
        return None;
    }
    if response
        .headers
        .iter()
        .any(|(n, _)| n.eq_ignore_ascii_case("vary"))
    {
        return None;
    }
    let cc = cache_control(&response.headers);
    if cc.no_store || cc.no_cache || cc.max_age_bad || pragma_no_cache(&response.headers) {
        return None;
    }
    let age = age_seconds(&response.headers)?;
    let life = if let Some(max_age) = cc.max_age {
        max_age.min(MAX_FRESH).checked_sub(age)?
    } else {
        let expires = single_http_date(&response.headers, "expires")?;
        let remaining = expires.duration_since(now).ok()?.as_secs();
        remaining.checked_sub(age)?.min(MAX_FRESH)
    };
    if life == 0 {
        return None;
    }
    Some(Duration::from_secs(life))
}

fn sensitive_request(request: &Request) -> bool {
    request.headers.iter().any(|(n, _)| {
        let n = n.to_ascii_lowercase();
        n == "cookie" || n == "cookie2" || n == "authorization" || n == "proxy-authorization"
    })
}

fn blocked_response_header(response: &Response) -> bool {
    response.headers.iter().any(|(n, _)| {
        matches!(
            n.to_ascii_lowercase().as_str(),
            "set-cookie"
                | "set-cookie2"
                | "www-authenticate"
                | "proxy-authenticate"
                | "authentication-info"
                | "clear-site-data"
                | "transfer-encoding"
                | "trailer"
                | "upgrade"
                | "connection"
        )
    })
}

fn normalize_partition(partition: &CachePartition) -> Option<CachePartition> {
    let host = normalize_host(&partition.first_party)?;
    if !circuit_allows(&host, partition.circuit) || !cacheable_host(&host) {
        return None;
    }
    Some(CachePartition {
        circuit: partition.circuit,
        container: partition.container,
        first_party: host,
    })
}

fn canonical_url(url: &Url, circuit: CircuitKind) -> Option<String> {
    if !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let scheme = url.scheme();
    if scheme != "https" && scheme != "http" {
        return None;
    }
    let host = normalize_host(url.host_str()?)?;
    if !circuit_allows(&host, circuit) || !cacheable_host(&host) {
        return None;
    }
    let hidden = hidden_net_host(&host).is_some();
    if scheme == "http" && !hidden {
        return None;
    }
    if scheme == "https" && hidden && circuit == CircuitKind::Direct {
        return None;
    }
    let port = url.port_or_known_default()?;
    let path = if url.path().is_empty() {
        "/"
    } else {
        url.path()
    };
    let mut key = format!("{scheme}://{host}");
    let default_port = (scheme == "https" && port == 443) || (scheme == "http" && port == 80);
    if !default_port {
        key.push(':');
        key.push_str(&port.to_string());
    }
    key.push_str(path);
    if let Some(query) = url.query() {
        key.push('?');
        key.push_str(query);
    }
    Some(key)
}

fn circuit_allows(host: &str, circuit: CircuitKind) -> bool {
    match (circuit, hidden_net_host(host)) {
        (CircuitKind::Direct, Some(_)) => false,
        (CircuitKind::Tor, Some(HiddenNet::I2p)) => false,
        (CircuitKind::Tor, None | Some(HiddenNet::Onion)) => true,
        (CircuitKind::I2p, Some(HiddenNet::I2p)) => true,
        (CircuitKind::I2p, Some(HiddenNet::Onion) | None) => false,
        (CircuitKind::Direct, None) => true,
    }
}

fn cacheable_host(host: &str) -> bool {
    matches!(classify_host(host), HostClass::Name | HostClass::Public)
}

fn normalize_host(host: &str) -> Option<String> {
    let host = host
        .trim()
        .trim_end_matches('.')
        .trim_matches(|c| c == '[' || c == ']');
    if host.is_empty()
        || host.len() > 253
        || host.bytes().any(|b| {
            b.is_ascii_whitespace() || matches!(b, b'/' | b'?' | b'#' | b'@' | b'\\' | b'%')
        })
    {
        return None;
    }
    Some(host.to_ascii_lowercase())
}

fn variant_of(request: &Request) -> Option<Variant> {
    Some(Variant {
        user_agent: one_header(request, "user-agent")?,
        accept: one_header(request, "accept")?,
        accept_language: one_header(request, "accept-language")?,
        gpc: header_is(request, "sec-gpc", "1"),
        dnt: request
            .headers
            .iter()
            .any(|(n, _)| n.eq_ignore_ascii_case("dnt")),
    })
}

fn one_header(request: &Request, name: &str) -> Option<String> {
    let mut found = None;
    for (n, v) in &request.headers {
        if n.eq_ignore_ascii_case(name) {
            if found.is_some() || v.len() > MAX_VARIANT {
                return None;
            }
            found = Some(v.clone());
        }
    }
    found.or_else(|| Some(String::new()))
}

fn header_is(request: &Request, name: &str, want: &str) -> bool {
    request
        .headers
        .iter()
        .any(|(n, v)| n.eq_ignore_ascii_case(name) && v == want)
}

struct Cc {
    no_store: bool,
    no_cache: bool,
    max_age: Option<u64>,
    max_age_bad: bool,
}

fn cache_control(headers: &[(String, String)]) -> Cc {
    let mut cc = Cc {
        no_store: false,
        no_cache: false,
        max_age: None,
        max_age_bad: false,
    };
    for value in header_values(headers, "cache-control") {
        for raw in value.split(',') {
            let directive = raw.trim();
            if directive.is_empty() {
                continue;
            }
            let (name, arg) = match directive.split_once('=') {
                Some((name, arg)) => (name.trim(), Some(arg.trim().trim_matches('"'))),
                None => (directive, None),
            };
            if name.eq_ignore_ascii_case("no-store") {
                cc.no_store = true;
            } else if name.eq_ignore_ascii_case("no-cache") {
                cc.no_cache = true;
            } else if name.eq_ignore_ascii_case("max-age") {
                match arg.and_then(parse_delta) {
                    Some(n) if cc.max_age.is_none() => cc.max_age = Some(n),
                    _ => cc.max_age_bad = true,
                }
            }
        }
    }
    cc
}

fn pragma_no_cache(headers: &[(String, String)]) -> bool {
    header_values(headers, "pragma").any(|value| {
        value
            .split(',')
            .any(|part| part.trim().eq_ignore_ascii_case("no-cache"))
    })
}

fn age_seconds(headers: &[(String, String)]) -> Option<u64> {
    let mut age = None;
    for value in header_values(headers, "age") {
        if age.is_some() {
            return None;
        }
        age = Some(parse_delta(value.trim())?);
    }
    Some(age.unwrap_or(0))
}

fn content_length_matches(response: &Response) -> bool {
    let mut len = None;
    for value in header_values(&response.headers, "content-length") {
        if len.is_some() {
            return false;
        }
        let Some(n) = parse_delta(value.trim()) else {
            return false;
        };
        len = Some(n);
    }
    match len {
        None => true,
        Some(n) => n == response.body.len() as u64,
    }
}

fn single_http_date(headers: &[(String, String)], name: &str) -> Option<SystemTime> {
    let mut found = None;
    for value in header_values(headers, name) {
        if found.is_some() {
            return None;
        }
        found = Some(parse_http_date(value.trim())?);
    }
    found
}

fn header_values<'a>(
    headers: &'a [(String, String)],
    name: &'a str,
) -> impl Iterator<Item = &'a str> {
    headers
        .iter()
        .filter(move |(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

fn header_bytes(headers: &[(String, String)]) -> usize {
    headers
        .iter()
        .map(|(k, v)| k.len().saturating_add(v.len()))
        .sum()
}

fn parse_delta(value: &str) -> Option<u64> {
    if value.is_empty() || value.len() > 9 || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

/// IMF-fixdate only (`Sun, 06 Nov 1994 08:49:37 GMT`). Other shapes
/// are not a date. The HTTP cache treats that as already expired.
/// The cookie jar treats it as an absent `Expires` attribute.
pub(crate) fn parse_http_date(value: &str) -> Option<SystemTime> {
    let rest = value.split_once(',')?.1.trim();
    let mut parts = rest.split_whitespace();
    let day: u32 = parts.next()?.parse().ok()?;
    let month = month_index(parts.next()?)?;
    let year_text = parts.next()?;
    if year_text.len() != 4 {
        return None;
    }
    let year: i32 = year_text.parse().ok()?;
    let (hour, minute, second) = parse_hms(parts.next()?)?;
    let zone = parts.next()?;
    if !zone.eq_ignore_ascii_case("GMT") || parts.next().is_some() {
        return None;
    }
    if !(1970..=2099).contains(&year) {
        return None;
    }
    let days = days_from_civil(year, month, day)?;
    let secs = days
        .checked_mul(86_400)?
        .checked_add(i64::from(hour) * 3600)?
        .checked_add(i64::from(minute) * 60)?
        .checked_add(i64::from(second))?;
    if secs < 0 {
        return None;
    }
    UNIX_EPOCH.checked_add(Duration::from_secs(secs as u64))
}

fn parse_hms(value: &str) -> Option<(u32, u32, u32)> {
    let mut parts = value.split(':');
    let hour = parts.next()?;
    let minute = parts.next()?;
    let second = parts.next()?;
    if parts.next().is_some() || hour.len() != 2 || minute.len() != 2 || second.len() != 2 {
        return None;
    }
    let hour: u32 = hour.parse().ok()?;
    let minute: u32 = minute.parse().ok()?;
    let second: u32 = second.parse().ok()?;
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    Some((hour, minute, second.min(59)))
}

fn month_index(name: &str) -> Option<u32> {
    Some(match name {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    })
}

/// Howard Hinnant's `days_from_civil`. `None` when the calendar day
/// does not exist.
fn days_from_civil(year: i32, month: u32, day: u32) -> Option<i64> {
    if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
        return None;
    }
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = (year - era * 400) as u64;
    let month_prime = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * month_prime + 2) / 5 + day - 1;
    let day_of_era =
        year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + u64::from(day_of_year);
    Some(i64::from(era) * 146_097 + day_of_era as i64 - 719_468)
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        _ => 0,
    }
}

fn is_leap(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn at(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    fn part(circuit: CircuitKind, host: &str) -> CachePartition {
        CachePartition {
            circuit,
            container: ContainerId::PERSONAL,
            first_party: host.into(),
        }
    }

    fn get(url: &str) -> Request {
        let mut req = Request::get(Url::parse(url).unwrap());
        req.headers = vec![
            (
                "User-Agent".into(),
                "Mozilla/5.0 (compatible; Frihart/0.1)".into(),
            ),
            ("Accept".into(), "*/*".into()),
            ("Accept-Language".into(), "en".into()),
        ];
        req
    }

    fn ok(url: &str, body: &str, extra: Vec<(&str, &str)>) -> Response {
        let mut headers = vec![("content-type".into(), "text/html; charset=utf-8".into())];
        for (n, v) in extra {
            headers.push((n.into(), v.into()));
        }
        Response {
            status: 200,
            headers,
            body: body.as_bytes().to_vec(),
            final_url: Url::parse(url).unwrap(),
        }
    }

    fn fresh(url: &str, body: &str) -> Response {
        ok(url, body, vec![("cache-control", "max-age=60")])
    }

    #[test]
    fn stores_a_fresh_get_and_returns_it() {
        let mut cache = HttpCache::new();
        let p = part(CircuitKind::Direct, "example.com");
        let req = get("https://example.com/a");
        let resp = fresh("https://example.com/a", "<p>hi</p>");
        let now = at(1_700_000_000);
        assert!(cache.store(&p, &req, &resp, now));
        let hit = cache
            .lookup(&p, &req, now + Duration::from_secs(30))
            .unwrap();
        assert_eq!(hit.body, b"<p>hi</p>");
        assert_eq!(hit.final_url.as_str(), "https://example.com/a");
        assert!(
            cache
                .lookup(&p, &req, now + Duration::from_secs(61))
                .is_none()
        );
        assert!(cache.is_empty());
    }

    #[test]
    fn partitions_do_not_share_an_entry() {
        let mut cache = HttpCache::new();
        let now = at(1_700_000_000);
        let req = get("https://example.com/a");
        let resp = fresh("https://example.com/a", "direct");
        let direct = part(CircuitKind::Direct, "example.com");
        assert!(cache.store(&direct, &req, &resp, now));

        let tor = part(CircuitKind::Tor, "example.com");
        let i2p = part(CircuitKind::I2p, "zzz.i2p");
        assert!(cache.lookup(&tor, &req, now).is_none());
        assert!(cache.lookup(&i2p, &get("http://zzz.i2p/"), now).is_none());

        let mut banking = direct.clone();
        banking.container = ContainerId::BANKING;
        assert!(cache.lookup(&banking, &req, now).is_none());

        let other = part(CircuitKind::Direct, "other.example");
        assert!(cache.lookup(&other, &req, now).is_none());
        assert_eq!(cache.lookup(&direct, &req, now).unwrap().body, b"direct");
    }

    #[test]
    fn hidden_names_stay_on_their_circuit() {
        let mut cache = HttpCache::new();
        let now = at(1_700_000_000);
        let onion = get("http://www.example.onion/index.html");
        let page = ok(
            "http://www.example.onion/index.html",
            "onion",
            vec![("cache-control", "max-age=30")],
        );
        assert!(!cache.store(
            &part(CircuitKind::Direct, "www.example.onion"),
            &onion,
            &page,
            now
        ));
        assert!(!cache.store(
            &part(CircuitKind::I2p, "www.example.onion"),
            &onion,
            &page,
            now
        ));
        let tor = part(CircuitKind::Tor, "www.example.onion");
        assert!(cache.store(&tor, &onion, &page, now));
        assert_eq!(cache.lookup(&tor, &onion, now).unwrap().body, b"onion");
        assert!(
            cache
                .lookup(&part(CircuitKind::Direct, "example.com"), &onion, now)
                .is_none()
        );

        let eep = get("http://zzz.i2p/");
        let eep_page = ok(
            "http://zzz.i2p/",
            "i2p",
            vec![("cache-control", "max-age=30")],
        );
        assert!(!cache.store(&part(CircuitKind::Tor, "zzz.i2p"), &eep, &eep_page, now));
        assert!(cache.store(&part(CircuitKind::I2p, "zzz.i2p"), &eep, &eep_page, now));
        assert!(!cache.store(
            &part(CircuitKind::Tor, "example.com"),
            &get("http://example.com/"),
            &ok(
                "http://example.com/",
                "x",
                vec![("cache-control", "max-age=30")]
            ),
            now
        ));
    }

    #[test]
    fn refuses_personalized_and_uncacheable_responses() {
        let mut cache = HttpCache::new();
        let now = at(1_700_000_000);
        let p = part(CircuitKind::Direct, "example.com");
        let url = "https://example.com/a";
        let req = get(url);
        let cases = [
            ok(url, "a", vec![("cache-control", "no-store, max-age=60")]),
            ok(url, "a", vec![("cache-control", "no-cache, max-age=60")]),
            ok(url, "a", vec![("cache-control", "max-age=0")]),
            ok(url, "a", vec![]),
            ok(url, "a", vec![("cache-control", "s-maxage=60")]),
            ok(
                url,
                "a",
                vec![("cache-control", "max-age=60"), ("vary", "accept")],
            ),
            ok(
                url,
                "a",
                vec![("cache-control", "max-age=60"), ("set-cookie", "a=b")],
            ),
            ok(
                url,
                "a",
                vec![
                    ("cache-control", "private, max-age=60"),
                    ("www-authenticate", "Basic"),
                ],
            ),
            ok(
                url,
                "a",
                vec![("pragma", "no-cache"), ("cache-control", "max-age=60")],
            ),
            ok(url, "a", vec![("cache-control", "max-age=abc")]),
            ok(
                url,
                "a",
                vec![("cache-control", "max-age=60"), ("content-length", "9")],
            ),
        ];
        for resp in cases {
            assert!(!cache.store(&p, &req, &resp, now), "{:?}", resp.headers);
        }
        let mut denied = resp_status(url, 404);
        assert!(!cache.store(&p, &req, &denied, now));
        denied.status = 301;
        assert!(!cache.store(&p, &req, &denied, now));

        let mut posted = req.clone();
        posted.method = "POST".into();
        assert!(!cache.store(&p, &posted, &fresh(url, "a"), now));

        let mut authed = req.clone();
        authed
            .headers
            .push(("Authorization".into(), "Basic eA==".into()));
        assert!(!cache.store(&p, &authed, &fresh(url, "a"), now));
        let mut cooked = req.clone();
        cooked.headers.push(("Cookie".into(), "a=b".into()));
        assert!(!cache.store(&p, &cooked, &fresh(url, "a"), now));

        assert!(cache.store(&p, &req, &fresh(url, "anon"), now));
        assert!(cache.lookup(&p, &authed, now).is_none());
        assert!(cache.lookup(&p, &cooked, now).is_none());
        assert_eq!(cache.lookup(&p, &req, now).unwrap().body, b"anon");
    }

    fn resp_status(url: &str, status: u16) -> Response {
        let mut resp = fresh(url, "a");
        resp.status = status;
        resp
    }

    #[test]
    fn private_is_stored_and_max_age_wins() {
        let mut cache = HttpCache::new();
        let now = at(1_700_000_000);
        let p = part(CircuitKind::Direct, "example.com");
        let url = "https://example.com/p";
        let req = get(url);
        let resp = ok(
            url,
            "priv",
            vec![
                ("cache-control", "private, max-age=5"),
                ("expires", "Wed, 01 Jan 2031 00:00:00 GMT"),
            ],
        );
        assert!(cache.store(&p, &req, &resp, now));
        assert!(
            cache
                .lookup(&p, &req, now + Duration::from_secs(4))
                .is_some()
        );
        assert!(
            cache
                .lookup(&p, &req, now + Duration::from_secs(6))
                .is_none()
        );
    }

    #[test]
    fn expires_is_used_when_max_age_is_absent() {
        let mut cache = HttpCache::new();
        let now = at(784_111_777);
        let p = part(CircuitKind::Direct, "example.com");
        let url = "https://example.com/e";
        let req = get(url);
        let resp = ok(
            url,
            "exp",
            vec![("expires", "Sun, 06 Nov 1994 08:50:37 GMT")],
        );
        assert!(cache.store(&p, &req, &resp, now));
        assert!(
            cache
                .lookup(&p, &req, now + Duration::from_secs(30))
                .is_some()
        );
        assert!(
            cache
                .lookup(&p, &req, now + Duration::from_secs(61))
                .is_none()
        );
    }

    #[test]
    fn http_date_parses_the_rfc_example() {
        let parsed = parse_http_date("Sun, 06 Nov 1994 08:49:37 GMT").unwrap();
        assert_eq!(parsed, at(784_111_777));
        assert!(parse_http_date("Sunday, 06-Nov-94 08:49:37 GMT").is_none());
        assert!(parse_http_date("Sun, 06 Nov 1994 08:49:37 UTC").is_none());
        assert!(parse_http_date("Sun, 31 Feb 1994 08:49:37 GMT").is_none());
    }

    #[test]
    fn freshness_is_capped_at_one_day() {
        let mut cache = HttpCache::new();
        let now = at(1_700_000_000);
        let p = part(CircuitKind::Direct, "example.com");
        let url = "https://example.com/long";
        let req = get(url);
        let resp = ok(url, "long", vec![("cache-control", "max-age=10000000")]);
        assert!(cache.store(&p, &req, &resp, now));
        assert!(
            cache
                .lookup(&p, &req, now + Duration::from_secs(MAX_FRESH - 1))
                .is_some()
        );
        assert!(
            cache
                .lookup(&p, &req, now + Duration::from_secs(MAX_FRESH))
                .is_none()
        );
    }

    #[test]
    fn age_reduces_the_lifetime() {
        let mut cache = HttpCache::new();
        let now = at(1_700_000_000);
        let p = part(CircuitKind::Direct, "example.com");
        let url = "https://example.com/age";
        let req = get(url);
        let resp = ok(
            url,
            "old",
            vec![("cache-control", "max-age=60"), ("age", "50")],
        );
        assert!(cache.store(&p, &req, &resp, now));
        assert!(
            cache
                .lookup(&p, &req, now + Duration::from_secs(9))
                .is_some()
        );
        assert!(
            cache
                .lookup(&p, &req, now + Duration::from_secs(11))
                .is_none()
        );
        let stale = ok(
            url,
            "gone",
            vec![("cache-control", "max-age=10"), ("age", "10")],
        );
        assert!(!cache.store(&p, &req, &stale, now));
    }

    #[test]
    fn url_identity_ignores_case_fragment_and_default_port() {
        let mut cache = HttpCache::new();
        let now = at(1_700_000_000);
        let p = part(CircuitKind::Direct, "Example.COM.");
        let stored = get("https://example.com/a");
        assert!(cache.store(&p, &stored, &fresh("https://example.com/a", "one"), now));
        let alias = get("https://EXAMPLE.com:443/a#frag");
        assert_eq!(cache.lookup(&p, &alias, now).unwrap().body, b"one");
        let query = get("https://example.com/a?x=1");
        assert!(cache.lookup(&p, &query, now).is_none());
        let other_port = get("https://example.com:8443/a");
        assert!(cache.lookup(&p, &other_port, now).is_none());
        let slash = get("https://example.com/a/");
        assert!(cache.lookup(&p, &slash, now).is_none());
    }

    #[test]
    fn representation_headers_split_the_entry() {
        let mut cache = HttpCache::new();
        let now = at(1_700_000_000);
        let p = part(CircuitKind::Direct, "example.com");
        let url = "https://example.com/lang";
        let en = get(url);
        let mut de = get(url);
        de.headers
            .iter_mut()
            .find(|(n, _)| n == "Accept-Language")
            .unwrap()
            .1 = "de".into();
        assert!(cache.store(&p, &en, &fresh(url, "en"), now));
        assert!(cache.store(&p, &de, &fresh(url, "de"), now));
        assert_eq!(cache.lookup(&p, &en, now).unwrap().body, b"en");
        assert_eq!(cache.lookup(&p, &de, now).unwrap().body, b"de");
    }

    #[test]
    fn credentials_in_the_url_and_private_hosts_are_refused() {
        let mut cache = HttpCache::new();
        let now = at(1_700_000_000);
        let page = fresh("https://user:pw@example.com/", "x");
        assert!(!cache.store(
            &part(CircuitKind::Direct, "example.com"),
            &get("https://user:pw@example.com/"),
            &page,
            now
        ));
        for url in [
            "https://127.0.0.1/",
            "https://10.1.2.3/",
            "https://localhost/",
        ] {
            assert!(
                !cache.store(
                    &part(CircuitKind::Direct, "10.1.2.3"),
                    &get(url),
                    &fresh(url, "lan"),
                    now
                ),
                "{url}"
            );
        }
        assert!(cache.is_empty());
    }

    #[test]
    fn eviction_does_not_hand_another_partition_the_slot() {
        let mut cache = HttpCache::with_limits(2, 100, 1000);
        let now = at(1_700_000_000);
        let direct = part(CircuitKind::Direct, "example.com");
        let tor = part(CircuitKind::Tor, "example.com");
        assert!(cache.store(
            &direct,
            &get("https://example.com/a"),
            &fresh("https://example.com/a", "a"),
            now
        ));
        assert!(cache.store(
            &tor,
            &get("https://example.com/a"),
            &fresh("https://example.com/a", "tor"),
            now
        ));
        assert!(cache.store(
            &direct,
            &get("https://example.com/b"),
            &fresh("https://example.com/b", "b"),
            now
        ));
        assert_eq!(cache.len(), 2);
        assert!(
            cache
                .lookup(&direct, &get("https://example.com/a"), now)
                .is_none()
        );
        assert_eq!(
            cache
                .lookup(&tor, &get("https://example.com/a"), now)
                .unwrap()
                .body,
            b"tor"
        );
        let huge = fresh("https://example.com/big", &"x".repeat(101));
        assert!(!cache.store(&direct, &get("https://example.com/big"), &huge, now));
        assert_eq!(
            cache
                .lookup(&tor, &get("https://example.com/a"), now)
                .unwrap()
                .body,
            b"tor"
        );
    }

    #[test]
    fn clear_drops_every_circuit() {
        let mut cache = HttpCache::new();
        let now = at(1_700_000_000);
        assert!(cache.store(
            &part(CircuitKind::Tor, "example.com"),
            &get("https://example.com/"),
            &fresh("https://example.com/", "t"),
            now
        ));
        cache.clear();
        assert!(cache.is_empty());
        assert!(
            cache
                .lookup(
                    &part(CircuitKind::Tor, "example.com"),
                    &get("https://example.com/"),
                    now
                )
                .is_none()
        );
    }
}
