//! Loopback SOCKS reachability. TCP connect only: no SOCKS handshake, no
//! destination name, no DNS.
//!
//! Tor and I2P tabs use this to see whether the local daemon is still
//! listening. A name as the SOCKS host is refused; the probe never asks a
//! resolver. The host must be loopback, matching the ControlPort rule.

use std::net::{IpAddr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use crate::client::socks_addr;

/// How long a reachable SOCKS answer is reused.
pub const SOCKS_PROBE_OK_SECS: u64 = 30;
/// How long an unreachable SOCKS answer is reused.
pub const SOCKS_PROBE_FAIL_SECS: u64 = 10;

const PROBE_TIMEOUT: Duration = Duration::from_millis(800);

/// Why a SOCKS probe stopped. Messages never include a destination name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SocksProbeError {
    /// Host was not an IP literal or `localhost`.
    NeedIp,
    /// Host resolved (as a literal) to something other than loopback.
    NotLoopback,
    /// Nothing accepted a TCP connection on that address.
    Unreachable,
}

impl SocksProbeError {
    pub fn message(self) -> &'static str {
        match self {
            Self::NeedIp => "SOCKS host must be an IP address",
            Self::NotLoopback => "SOCKS host is not loopback",
            Self::Unreachable => "SOCKS port unreachable",
        }
    }
}

impl std::fmt::Display for SocksProbeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for SocksProbeError {}

fn loopback_socks_addr(host: &str, port: u16) -> Result<SocketAddr, SocksProbeError> {
    let host = host.trim();
    if host.is_empty() || port == 0 {
        return Err(SocksProbeError::NeedIp);
    }
    let spec = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let addr = socks_addr(&spec).ok_or(SocksProbeError::NeedIp)?;
    let loopback = match addr.ip() {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => v6.is_loopback(),
    };
    if !loopback {
        return Err(SocksProbeError::NotLoopback);
    }
    Ok(addr)
}

/// Connect to the local SOCKS port and drop the socket. Does not speak
/// SOCKS and does not send a hostname.
pub fn probe_socks(host: &str, port: u16) -> Result<(), SocksProbeError> {
    let addr = loopback_socks_addr(host, port)?;
    TcpStream::connect_timeout(&addr, PROBE_TIMEOUT)
        .map(|_| ())
        .map_err(|_| SocksProbeError::Unreachable)
}

/// Cached fail-closed SOCKS check for hidden-network tabs.
#[derive(Debug, Default)]
pub struct SocksGate {
    last: Option<(Instant, Result<(), SocksProbeError>)>,
}

impl SocksGate {
    pub fn new() -> Self {
        Self::default()
    }

    /// Probe `host:port`. Cached briefly so a redraw does not connect
    /// on every frame.
    pub fn check(&mut self, host: &str, port: u16) -> Result<(), SocksProbeError> {
        self.check_with(Instant::now(), || probe_socks(host, port))
    }

    /// [`Self::check`] with an injected clock and probe (tests).
    pub fn check_with(
        &mut self,
        now: Instant,
        probe: impl FnOnce() -> Result<(), SocksProbeError>,
    ) -> Result<(), SocksProbeError> {
        let fresh = self.last.as_ref().is_some_and(|(at, res)| {
            let ttl = if res.is_ok() {
                SOCKS_PROBE_OK_SECS
            } else {
                SOCKS_PROBE_FAIL_SECS
            };
            now.saturating_duration_since(*at) < Duration::from_secs(ttl)
        });
        if !fresh {
            self.last = Some((now, probe()));
        }
        match self.last.as_ref().map(|(_, r)| *r) {
            Some(Ok(())) => Ok(()),
            Some(Err(e)) => Err(e),
            None => Err(SocksProbeError::Unreachable),
        }
    }

    /// Last probe result, if any.
    pub fn last_ok(&self) -> Option<bool> {
        self.last.as_ref().map(|(_, r)| r.is_ok())
    }

    pub fn invalidate(&mut self) {
        self.last = None;
    }
}

/// One line for `about:i2p` / `about:tor`. Does not use a cache.
pub fn socks_reachability_line(host: &str, port: u16) -> String {
    match probe_socks(host, port) {
        Ok(()) => format!("reachable ({host}:{port})"),
        Err(e) => format!("unreachable ({})", e.message()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn probe_refuses_a_name_without_dns() {
        assert_eq!(
            probe_socks("i2p.example", 4447),
            Err(SocksProbeError::NeedIp)
        );
        assert_eq!(
            probe_socks("router.i2p", 4447),
            Err(SocksProbeError::NeedIp)
        );
    }

    #[test]
    fn probe_refuses_a_non_loopback_literal() {
        assert_eq!(
            probe_socks("9.9.9.9", 9050),
            Err(SocksProbeError::NotLoopback)
        );
        assert_eq!(
            probe_socks("192.168.1.1", 4447),
            Err(SocksProbeError::NotLoopback)
        );
    }

    #[test]
    fn probe_succeeds_against_a_local_listener() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        // Keep the listener bound for both probes. A connect succeeds
        // while the socket is listening, even before accept.
        probe_socks("127.0.0.1", port).expect("local listener");
        probe_socks("localhost", port).expect("localhost maps to loopback");
        drop(listener);
    }

    #[test]
    fn probe_fails_when_nothing_listens() {
        // Port 1 is privileged; a normal process cannot bind it, so a
        // connect fails closed instead of racing another test for an
        // ephemeral port that was just released.
        assert_eq!(
            probe_socks("127.0.0.1", 1),
            Err(SocksProbeError::Unreachable)
        );
    }

    #[test]
    fn gate_caches_and_fail_closes() {
        let mut gate = SocksGate::new();
        let t0 = Instant::now();
        assert!(gate.check_with(t0, || Ok(())).is_ok());
        // Cached success: the probe is not called again.
        assert!(
            gate.check_with(t0 + Duration::from_secs(1), || {
                panic!("cached ok must not reprobe")
            })
            .is_ok()
        );
        gate.invalidate();
        assert_eq!(
            gate.check_with(t0, || Err(SocksProbeError::Unreachable)),
            Err(SocksProbeError::Unreachable)
        );
        assert_eq!(gate.last_ok(), Some(false));
    }
}
