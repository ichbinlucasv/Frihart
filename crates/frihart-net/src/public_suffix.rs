//! Public suffix list for cookie domains and site keys.
//!
//! The list is the Mozilla Public Suffix List snapshot vendored in
//! `data/public_suffix_list.dat` (MPL-2.0, that file only). Frihart does
//! not download it at runtime. A name is a public suffix when the list
//! says so, including the implicit `*` rule: a single label such as `com`
//! is a suffix, and so are `co.uk` and `github.io`.
//!
//! Cookie `Domain` attributes that are public suffixes are refused. The
//! site key of a host is its registrable domain (the suffix plus one
//! label). `.onion` and `.i2p` never get a Compat site key, even when the
//! list would otherwise name one.

use std::collections::HashSet;
use std::net::IpAddr;
use std::sync::OnceLock;

use frihart_core::hidden_net_host;

/// Vendored list. Header in the file is the MPL-2.0 notice.
const LIST: &str = include_str!("../data/public_suffix_list.dat");

/// Official short conformance file (public domain).
#[cfg(test)]
const TESTS: &str = include_str!("../data/public_suffix_tests.txt");

struct Rules {
    exact: HashSet<String>,
    /// Body of a `*.rule` (the labels after the star).
    wild: HashSet<String>,
    /// Exception rules without the leading `!`.
    exception: HashSet<String>,
}

/// The list is UTF-8. Hosts are matched in ASCII (IDNA), so each rule is
/// stored the same way. A rule IDNA refuses is kept in lowercase ASCII
/// form when it has no other characters, and dropped only when it cannot
/// be named as a host at all.
fn rule_ascii(rule: &str) -> Option<String> {
    if rule.is_empty() || rule.contains('*') {
        return None;
    }
    if let Ok(converted) = idna::domain_to_ascii(rule)
        && !converted.is_empty()
        && converted.is_ascii()
        && converted.len() <= 253
    {
        return Some(converted.to_ascii_lowercase());
    }
    if rule.is_ascii() {
        let lower = rule.to_ascii_lowercase();
        if !lower.is_empty() && lower.len() <= 253 {
            return Some(lower);
        }
    }
    None
}

fn rules() -> &'static Rules {
    static RULES: OnceLock<Rules> = OnceLock::new();
    RULES.get_or_init(|| {
        let mut exact = HashSet::new();
        let mut wild = HashSet::new();
        let mut exception = HashSet::new();
        for line in LIST.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with("//") {
                continue;
            }
            if let Some(rest) = line.strip_prefix('!') {
                if let Some(ascii) = rule_ascii(rest) {
                    exception.insert(ascii);
                }
            } else if let Some(rest) = line.strip_prefix("*.") {
                if let Some(ascii) = rule_ascii(rest) {
                    wild.insert(ascii);
                }
            } else if let Some(ascii) = rule_ascii(line) {
                exact.insert(ascii);
            }
        }
        Rules {
            exact,
            wild,
            exception,
        }
    })
}

/// ASCII host, lowercase, one trailing dot removed. Empty labels, overlong
/// names, and characters that are not part of a host are refused.
fn ascii_host(host: &str) -> Option<String> {
    let trimmed = host.trim();
    let trimmed = trimmed
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(trimmed);
    let trimmed = trimmed.trim().trim_end_matches('.').trim();
    if trimmed.is_empty() || trimmed.len() > 253 {
        return None;
    }
    if trimmed
        .bytes()
        .any(|c| matches!(c, b'/' | b' ' | b'@' | b'\\' | b'?' | b'#' | b'[' | b']'))
    {
        return None;
    }
    let lower = if trimmed.is_ascii() {
        trimmed.to_ascii_lowercase()
    } else {
        let converted = idna::domain_to_ascii(trimmed).ok()?;
        if !converted.is_ascii() || converted.is_empty() || converted.len() > 253 {
            return None;
        }
        converted.to_ascii_lowercase()
    };
    if lower.parse::<IpAddr>().is_ok() {
        return Some(lower);
    }
    let labels: Vec<&str> = lower.split('.').collect();
    if labels.len() > 127 || labels.iter().any(|l| l.is_empty() || l.len() > 63) {
        return None;
    }
    Some(lower)
}

/// How many labels of `host` (already ASCII, not an IP) are the public suffix.
///
/// The prevailing rule is an exception if one matches, otherwise the longest
/// matching exact or wildcard rule, otherwise the implicit `*` (one label).
/// An exception's public suffix is that rule without its leftmost label.
fn public_suffix_labels(host: &str) -> usize {
    let rules = rules();
    let labels: Vec<&str> = host.split('.').collect();
    let n = labels.len();
    let mut best = 0usize;
    let mut best_exc = 0usize;
    for k in 1..=n {
        let slice = &labels[n - k..];
        let joined = slice.join(".");
        if rules.exception.contains(&joined) {
            best_exc = best_exc.max(k);
        }
        if rules.exact.contains(&joined) {
            best = best.max(k);
        }
        if k >= 2 {
            let wild_body = labels[n - k + 1..].join(".");
            if rules.wild.contains(&wild_body) {
                best = best.max(k);
            }
        }
    }
    if best_exc > 0 {
        best_exc.saturating_sub(1)
    } else if best > 0 {
        best
    } else {
        1
    }
}

/// The registrable domain (eTLD+1), ASCII and lowercase.
///
/// `None` for an empty host, an IP address, a public suffix (`com`,
/// `co.uk`, `github.io`), or a name that is not a host. `.onion` names
/// still have a registrable domain when the list says so; Compat uses
/// [`compat_site_key`], which refuses them.
pub fn registrable_domain(host: &str) -> Option<String> {
    let host = ascii_host(host)?;
    if host.parse::<IpAddr>().is_ok() {
        return None;
    }
    let labels: Vec<&str> = host.split('.').collect();
    let suffix = public_suffix_labels(&host);
    if suffix >= labels.len() {
        return None;
    }
    Some(labels[labels.len() - suffix - 1..].join("."))
}

/// True when `host` is itself a public suffix.
pub fn is_public_suffix(host: &str) -> bool {
    let Some(host) = ascii_host(host) else {
        return false;
    };
    if host.parse::<IpAddr>().is_ok() {
        return false;
    }
    public_suffix_labels(&host) >= host.split('.').count()
}

/// True when both hosts are the same site.
///
/// Same site means the same registrable domain. `www.example.com` and
/// `cdn.example.com` match. `bank.co.uk` and `other.co.uk` do not, and
/// neither do `foo.github.io` and `bar.github.io`. A public suffix shares
/// a site with nothing, including itself. An IP address matches only that
/// same address.
pub fn same_site(a: &str, b: &str) -> bool {
    let (Some(a), Some(b)) = (ascii_host(a), ascii_host(b)) else {
        return false;
    };
    let a_ip = a.parse::<IpAddr>().is_ok();
    let b_ip = b.parse::<IpAddr>().is_ok();
    if a_ip || b_ip {
        return a_ip && b_ip && a == b;
    }
    match (registrable_domain(&a), registrable_domain(&b)) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

/// Partition key for a cookie jar: the registrable domain, or the host
/// itself when it has none (an IP, a public suffix, or a name we refused
/// to split). Empty when `host` is not a host.
pub fn cookie_partition_key(host: &str) -> String {
    let Some(host) = ascii_host(host) else {
        return String::new();
    };
    if host.parse::<IpAddr>().is_ok() {
        return host;
    }
    registrable_domain(&host).unwrap_or(host)
}

/// Site key for a Compat / Servo jar.
///
/// `None` for `.onion`, `.i2p`, an IP, a public suffix, or a host we
/// cannot name. Servo never receives a jar for those.
pub fn compat_site_key(host: &str) -> Option<String> {
    let host = ascii_host(host)?;
    if hidden_net_host(&host).is_some() {
        return None;
    }
    if host.parse::<IpAddr>().is_ok() {
        return None;
    }
    registrable_domain(&host)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suffixes_and_sites_match_the_list() {
        assert!(is_public_suffix("com"));
        assert!(is_public_suffix("CO.UK"));
        assert!(is_public_suffix("github.io"));
        assert!(is_public_suffix("onion"));
        assert!(!is_public_suffix("example.com"));
        assert!(!is_public_suffix("bank.co.uk"));
        assert!(!is_public_suffix("foo.github.io"));
        assert_eq!(
            registrable_domain("WWW.Example.COM.").as_deref(),
            Some("example.com")
        );
        assert_eq!(
            registrable_domain("www.bank.co.uk").as_deref(),
            Some("bank.co.uk")
        );
        assert_eq!(
            registrable_domain("foo.github.io").as_deref(),
            Some("foo.github.io")
        );
        assert!(registrable_domain("co.uk").is_none());
        assert!(registrable_domain("github.io").is_none());
        assert!(registrable_domain("192.0.2.1").is_none());
        assert!(same_site("www.example.com", "cdn.example.com"));
        assert!(same_site("www.example.com", "example.com"));
        assert!(!same_site("notevil.com", "evil.com"));
        assert!(!same_site("www.bank.co.uk", "www.other.co.uk"));
        assert!(!same_site("foo.github.io", "bar.github.io"));
        assert!(!same_site("co.uk", "bank.co.uk"));
        assert!(!same_site("com", "com"));
        assert!(same_site("192.0.2.10", "192.0.2.10"));
        assert!(!same_site("192.0.2.10", "192.0.2.11"));
        assert_eq!(cookie_partition_key("www.bank.co.uk"), "bank.co.uk");
        assert_eq!(cookie_partition_key("192.0.2.10"), "192.0.2.10");
        assert_eq!(
            compat_site_key("cdn.example.com").as_deref(),
            Some("example.com")
        );
        assert!(compat_site_key("secret.onion").is_none());
        assert!(compat_site_key("secret.i2p").is_none());
        assert!(compat_site_key("co.uk").is_none());
        assert!(compat_site_key("10.1.2.3").is_none());
    }

    #[test]
    fn every_vendored_rule_is_loaded() {
        let mut expected = 0usize;
        for line in LIST.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with("//") {
                continue;
            }
            expected += 1;
        }
        let loaded = rules();
        assert_eq!(
            loaded.exact.len() + loaded.wild.len() + loaded.exception.len(),
            expected,
            "a public-suffix rule was dropped or duplicated"
        );
        assert!(loaded.exact.contains("xn--55qx5d.cn"));
        assert!(loaded.exact.contains("github.io"));
        assert!(loaded.wild.contains("ck"));
        assert!(loaded.exception.contains("www.ck"));
    }

    #[test]
    fn official_public_suffix_tests() {
        for (n, line) in TESTS.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with("//") {
                continue;
            }
            let mut parts = line.split_whitespace();
            let input = parts.next().unwrap_or("");
            let expected = parts.next().unwrap_or("");
            assert!(parts.next().is_none(), "line {}: {line}", n + 1);
            if input == "null" {
                assert!(registrable_domain("").is_none(), "line {}", n + 1);
                continue;
            }
            let got = registrable_domain(input);
            if expected == "null" {
                assert!(got.is_none(), "line {}: {input} -> {got:?}", n + 1);
            } else {
                let want = if expected.is_ascii() {
                    expected.to_ascii_lowercase()
                } else {
                    idna::domain_to_ascii(expected)
                        .unwrap_or_else(|_| panic!("line {}: expected {expected}", n + 1))
                        .to_ascii_lowercase()
                };
                assert_eq!(
                    got.as_deref(),
                    Some(want.as_str()),
                    "line {}: {input}",
                    n + 1
                );
            }
        }
    }
}
