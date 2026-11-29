//! In-memory clearnet DNS cache. Nothing here is written to disk.
//!
//! Only a successful DoH answer made of public addresses is stored.
//! The key is the DoH URL plus the ASCII name, so Quad9 and a custom
//! resolver do not share an entry, and a system-resolver answer is
//! never a key. Tor and I2P tabs do not call this cache.
//!
//! A TTL of zero is not stored: that is how a rebinding name asks to
//! be looked up again. Freshness is the smallest address-record TTL,
//! capped at five minutes, so a year-long TTL cannot pin an address
//! in a process that stays open. NXDOMAIN, REFUSED, and transport
//! failures are not stored.
//!
//! Wipe, shred, a profile switch, and a change of DNS plan drop the
//! cache. `Debug` prints the entry count only, never a name.

use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, SystemTime};

use crate::{HostClass, classify_ip};

/// Five minutes. Longer than a typical short TTL, short enough that a
/// stale public address does not outlive a network change by a day.
const MAX_TTL: Duration = Duration::from_secs(5 * 60);
const MAX_ENTRIES: usize = 128;
const MAX_ADDRS: usize = 8;
const MAX_URL_LEN: usize = 2048;

struct Entry {
    doh_url: String,
    name: String,
    ips: Vec<IpAddr>,
    fresh_until: SystemTime,
}

/// Process-local DoH answers. Clone the handle; do not clone the
/// entries onto disk.
pub(crate) struct DnsCache {
    entries: Vec<Entry>,
    max_entries: usize,
}

impl std::fmt::Debug for DnsCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DnsCache")
            .field("entries", &self.entries.len())
            .finish()
    }
}

impl Default for DnsCache {
    fn default() -> Self {
        Self::new()
    }
}

impl DnsCache {
    pub(crate) fn new() -> Self {
        Self {
            entries: Vec::new(),
            max_entries: MAX_ENTRIES,
        }
    }

    #[cfg(test)]
    fn with_limit(max_entries: usize) -> Self {
        Self {
            entries: Vec::new(),
            max_entries,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }

    /// Fresh public sockets for this resolver and name, or nothing.
    /// An ineligible name does not disturb other entries. The port is
    /// applied here so one answer serves every port of that name.
    pub(crate) fn lookup(
        &mut self,
        doh_url: &str,
        name: &str,
        port: u16,
        now: SystemTime,
    ) -> Option<Vec<SocketAddr>> {
        if port == 0 || !cacheable_name(name) {
            return None;
        }
        self.drop_stale(now);
        let pos = self.entries.iter().position(|e| e.matches(doh_url, name))?;
        if self.entries[pos].ips.iter().any(|ip| !is_public(*ip)) {
            self.entries.remove(pos);
            return None;
        }
        let ips = self.entries[pos].ips.clone();
        let entry = self.entries.remove(pos);
        self.entries.push(entry);
        Some(
            ips.into_iter()
                .map(|ip| SocketAddr::new(ip, port))
                .collect(),
        )
    }

    /// Keep `ips` when every address is public and `ttl_secs` is at
    /// least one second. A refusal leaves any previous entry in place
    /// only when the new answer is not cacheable; a cacheable answer
    /// replaces the previous one for that key.
    pub(crate) fn store(
        &mut self,
        doh_url: &str,
        name: &str,
        ips: &[IpAddr],
        ttl_secs: u32,
        now: SystemTime,
    ) -> bool {
        if !cacheable_answer(doh_url, name, ips, ttl_secs) {
            return false;
        }
        let ttl = Duration::from_secs(u64::from(ttl_secs)).min(MAX_TTL);
        let Some(fresh_until) = now.checked_add(ttl) else {
            return false;
        };
        if fresh_until <= now {
            return false;
        }
        self.drop_stale(now);
        if let Some(pos) = self.entries.iter().position(|e| e.matches(doh_url, name)) {
            self.entries.remove(pos);
        }
        if self.max_entries == 0 {
            return false;
        }
        while self.entries.len() >= self.max_entries {
            self.entries.remove(0);
        }
        self.entries.push(Entry {
            doh_url: doh_url.to_string(),
            name: name.to_string(),
            ips: ips.to_vec(),
            fresh_until,
        });
        true
    }

    fn drop_stale(&mut self, now: SystemTime) {
        self.entries.retain(|entry| entry.fresh_until > now);
    }
}

impl Entry {
    fn matches(&self, doh_url: &str, name: &str) -> bool {
        self.doh_url == doh_url && self.name == name
    }
}

fn is_public(ip: IpAddr) -> bool {
    classify_ip(ip) == HostClass::Public
}

fn cacheable_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 253 || !name.is_ascii() {
        return false;
    }
    if frihart_core::hidden_net_host(name).is_some() {
        return false;
    }
    let h = name.trim_end_matches('.');
    ![
        ".local",
        ".localhost",
        ".internal",
        ".home.arpa",
        ".invalid",
    ]
    .iter()
    .any(|suffix| h.ends_with(suffix) || h == &suffix[1..])
}

fn cacheable_answer(doh_url: &str, name: &str, ips: &[IpAddr], ttl_secs: u32) -> bool {
    if ttl_secs == 0 || ips.is_empty() || ips.len() > MAX_ADDRS {
        return false;
    }
    if doh_url.len() > MAX_URL_LEN || !doh_url.starts_with("https://") {
        return false;
    }
    if !cacheable_name(name) {
        return false;
    }
    ips.iter().all(|ip| is_public(*ip))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn at(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
    }

    fn ip() -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))
    }

    const URL: &str = "https://dns.quad9.net/dns-query";

    #[test]
    fn hit_miss_and_expiry_follow_the_ttl_cap() {
        let mut cache = DnsCache::new();
        let t0 = at(1_700_000_000);
        assert!(cache.store(URL, "example.com", &[ip()], 60, t0));
        let hit = cache.lookup(URL, "example.com", 443, t0 + Duration::from_secs(59));
        assert_eq!(hit.unwrap(), vec!["93.184.216.34:443".parse().unwrap()]);
        assert!(
            cache
                .lookup(URL, "example.com", 443, t0 + Duration::from_secs(60))
                .is_none()
        );
        assert!(cache.store(URL, "example.com", &[ip()], 86_400, t0));
        assert!(
            cache
                .lookup(URL, "example.com", 80, t0 + Duration::from_secs(299))
                .unwrap()[0]
                .port()
                == 80
        );
        assert!(
            cache
                .lookup(URL, "example.com", 80, t0 + Duration::from_secs(300))
                .is_none()
        );
    }

    #[test]
    fn zero_ttl_private_hidden_and_cleartext_are_not_stored() {
        let mut cache = DnsCache::new();
        let t0 = at(1_700_000_000);
        assert!(!cache.store(URL, "example.com", &[ip()], 0, t0));
        assert!(!cache.store(
            URL,
            "example.com",
            &[IpAddr::V4(Ipv4Addr::new(10, 1, 2, 3))],
            60,
            t0,
        ));
        assert!(!cache.store(
            URL,
            "example.com",
            &[ip(), IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1))],
            60,
            t0,
        ));
        assert!(!cache.store(URL, "www.example.onion", &[ip()], 60, t0));
        assert!(!cache.store(URL, "zzz.i2p.", &[ip()], 60, t0));
        assert!(!cache.store(URL, "printer.local", &[ip()], 60, t0));
        assert!(!cache.store(
            "http://dns.example/dns-query",
            "example.com",
            &[ip()],
            60,
            t0
        ));
        assert_eq!(cache.len(), 0);
        assert!(cache.lookup(URL, "www.example.onion", 443, t0).is_none());
    }

    #[test]
    fn resolvers_do_not_share_an_entry() {
        let mut cache = DnsCache::new();
        let t0 = at(1_700_000_000);
        assert!(cache.store(URL, "example.com", &[ip()], 60, t0));
        assert!(
            cache
                .lookup("https://dns.example/dns-query", "example.com", 443, t0)
                .is_none()
        );
        assert!(cache.lookup(URL, "other.example", 443, t0).is_none());
        cache.clear();
        assert_eq!(cache.len(), 0);
    }

    #[test]
    fn the_oldest_entry_is_evicted() {
        let mut cache = DnsCache::with_limit(2);
        let t0 = at(1_700_000_000);
        assert!(cache.store(URL, "a.example", &[ip()], 60, t0));
        assert!(cache.store(URL, "b.example", &[ip()], 60, t0));
        assert!(cache.store(URL, "c.example", &[ip()], 60, t0));
        assert!(cache.lookup(URL, "a.example", 443, t0).is_none());
        assert!(cache.lookup(URL, "c.example", 443, t0).is_some());
        assert_eq!(cache.len(), 2);
    }
}
