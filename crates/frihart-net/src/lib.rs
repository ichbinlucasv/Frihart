//! rustls HTTP client, first-party cookie jar, no unsolicited I/O.

#![forbid(unsafe_code)]

mod addr;
/// Tor bridge lines: validation, torrc snippet, and the fail-closed "bridges took effect" check (shared design with HashChat).
pub mod bridges;
mod clean;
mod client;
pub mod compat_proxy;
mod cookie;
mod dns;
mod dns_cache;
mod download;
mod headers;
mod http2;
mod http_cache;
mod public_suffix;
pub mod socks_probe;
pub mod tor_control;

pub use addr::{HostClass, classify_host, classify_ip, is_sensitive, private_redirect};
pub use clean::{is_tracking_key, strip_tracking};
pub use client::{
    FetchMode, NetFail, RustlsClient, classify_error, content_type, decode_body, redirect_target,
    refuse_wrong_net,
};
pub use cookie::{
    CookieJar, CookieSend, ImportedCookie, ServoCookieSeed, SiteCookieJars, StoredCookie,
    servo_cookie_urls,
};
pub use dns::SharedClearnetDns;
pub use download::{DownloadLog, DownloadRecord, filename_for, save_download, should_save};
pub use headers::apply_identity_headers;
pub use http_cache::{CachePartition, HttpCache};
pub use public_suffix::{
    compat_site_key, cookie_partition_key, is_public_suffix, registrable_domain, same_site,
};
pub use socks_probe::{SocksGate, SocksProbeError, probe_socks, socks_reachability_line};

use std::path::PathBuf;

use url::Url;

#[derive(Clone, Debug)]
pub struct Request {
    pub url: Url,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    /// Host of the page that started this navigation. `None` is the
    /// address bar, a bookmark, or an `about:` page: the user asked for
    /// this URL, so the request is same-site for `SameSite`.
    pub initiator: Option<String>,
    /// Document navigation. A subresource sets this false so a `Lax`
    /// cookie is not attached to a cross-site image or script.
    pub top_level: bool,
}

impl Request {
    pub fn get(url: Url) -> Self {
        Self {
            url,
            method: "GET".into(),
            headers: Vec::new(),
            body: None,
            initiator: None,
            top_level: true,
        }
    }

    pub fn post(url: Url, body: impl Into<Vec<u8>>) -> Self {
        Self {
            url,
            method: "POST".into(),
            headers: vec![(
                "Content-Type".into(),
                "application/x-www-form-urlencoded".into(),
            )],
            body: Some(body.into()),
            initiator: None,
            top_level: true,
        }
    }
}

/// A download never runs itself.
#[derive(Clone, Debug)]
pub struct Download {
    pub url: Url,
    pub dest: PathBuf,
    pub bytes: u64,
}

impl Download {
    pub fn may_execute(&self) -> bool {
        let _ = (self.url.as_str(), &self.dest, self.bytes);
        false
    }
}

#[derive(Clone, Debug)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub final_url: Url,
}

pub trait HttpClient {
    fn send(
        &self,
        request: Request,
        policy: &frihart_privacy::Policy,
        jar: &mut CookieJar,
        blocker: &frihart_blocker::FilterEngine,
        mode: FetchMode,
        container: frihart_core::ContainerId,
    ) -> frihart_core::Result<Response>;
}

#[cfg(test)]
mod extra_tests {
    use super::*;

    #[test]
    fn download_never_executes() {
        let d = Download {
            url: Url::parse("https://ex.test/a.bin").unwrap(),
            dest: std::path::PathBuf::from("/tmp/a.bin"),
            bytes: 1,
        };
        assert!(!d.may_execute());
        assert_eq!(
            Request::post(d.url.clone(), b"q=1".as_slice()).method,
            "POST"
        );
    }
}
