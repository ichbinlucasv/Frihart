//! HTTP/2 for one HTTPS request.
//!
//! Cleartext HTTP/2 (`h2c`) is refused. The peer must select `h2` during
//! the TLS handshake; otherwise the caller stays on HTTP/1.1 and this
//! module has not written a request. Server push is off. A pushed URL
//! would skip the blocker and the circuit check, so a server that pushes
//! anyway does not get a stream.
//!
//! Connections are reused only for the same circuit, SOCKS endpoint,
//! container, first-party host, and origin. Thirty seconds idle, at most
//! eight kept. Nothing is written to disk. [`Pool::clear`] drops them on
//! wipe, shred, and profile switch. TLS session tickets and early data
//! are off, so a later dial cannot present a ticket from another
//! container. Tor and I2P hand the name to SOCKS and do not resolve it.

use std::io::{Read, Write};
use std::net::{IpAddr, TcpStream};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use frihart_core::{ContainerId, FrihartError, Result};
use rustls::ClientConfig;
use tokio_rustls::TlsConnector;

use crate::client::{FetchMode, MAX_BODY, TRANSFER_TIMEOUT};
use crate::dns::{LiveExchange, SharedClearnetDns};
use crate::refuse_wrong_net;

const IDLE: Duration = Duration::from_secs(30);
const MAX_SLOTS: usize = 8;
const MAX_REQUEST_HEADERS: usize = 32;
const MAX_RESPONSE_HEADERS: usize = 128;
const MAX_HEADER_LIST: usize = 32 * 1024;
/// RFC 9113 default. Pinned so every Frihart process advertises the same value.
const WINDOW: u32 = 65_535;
const MAX_FRAME: u32 = 16_384;

const HOP_BY_HOP: &[&str] = &[
    "connection",
    "keep-alive",
    "proxy-connection",
    "transfer-encoding",
    "upgrade",
    "host",
    "te",
    "proxy-authorization",
    "content-length",
];

pub(crate) struct ResponseParts {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

pub(crate) enum Attempt {
    Response(ResponseParts),
    /// Handshake finished and the peer did not select `h2`. No request was sent.
    NotH2,
}

pub(crate) struct Exchange<'a> {
    pub mode: &'a FetchMode,
    pub plan: &'a SharedClearnetDns,
    pub url: &'a url::Url,
    pub method: &'a str,
    pub headers: &'a [(String, String)],
    pub body: Option<&'a [u8]>,
    pub tls: &'a Arc<ClientConfig>,
    pub container: ContainerId,
    pub first_party: &'a str,
}

enum Fail {
    /// The kept connection is dead. The request was not written.
    Stale,
    Fatal(FrihartError),
}

struct Prepared {
    method: String,
    uri: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    has_body: bool,
}

struct Parts {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    reuse: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    circuit: &'static str,
    proxy: String,
    container: u32,
    first_party: String,
    origin: String,
}

struct Slot {
    key: Key,
    sender: h2::client::SendRequest<bytes::Bytes>,
    last_used: Instant,
}

struct Inner {
    slots: Vec<Slot>,
    rt: tokio::runtime::Runtime,
}

pub(crate) struct Pool {
    inner: Mutex<Option<Inner>>,
}

impl std::fmt::Debug for Pool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("h2 pool")
    }
}

impl Pool {
    pub(crate) fn new() -> Self {
        Self {
            inner: Mutex::new(None),
        }
    }

    pub(crate) fn clear(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|err| err.into_inner());
        if let Some(inner) = guard.as_mut() {
            inner.slots.clear();
        }
    }

    pub(crate) fn execute(&self, exchange: Exchange<'_>) -> Result<Attempt> {
        refuse_wrong_net(exchange.mode, exchange.url)?;
        let prepared = prepare(
            exchange.url,
            exchange.method,
            exchange.headers,
            exchange.body,
        )?;
        let key = pool_key(
            exchange.mode,
            exchange.container,
            exchange.first_party,
            exchange.url,
        )?;
        let deadline = Instant::now() + TRANSFER_TIMEOUT;

        let mut guard = self.inner.lock().unwrap_or_else(|err| err.into_inner());
        if guard.is_none() {
            *guard = Some(Inner::start()?);
        }
        let Some(inner) = guard.as_mut() else {
            return Err(FrihartError::network("http2 failed"));
        };

        if let Some(index) = inner.slots.iter().position(|slot| slot.key == key) {
            if idle_fresh(inner.slots[index].last_used, Instant::now()) {
                let sender = inner.slots.remove(index).sender;
                match drive(&inner.rt, deadline, read_one(sender, &prepared)) {
                    Ok(Ok((parts, sender))) => {
                        let reuse = parts.reuse;
                        let response = parts_response(parts);
                        if reuse {
                            remember(&mut inner.slots, key.clone(), sender);
                        }
                        return Ok(Attempt::Response(response));
                    }
                    Ok(Err(Fail::Stale)) => {}
                    Ok(Err(Fail::Fatal(err))) | Err(err) => return Err(err),
                }
            } else {
                inner.slots.remove(index);
            }
        }

        let stream = dial(exchange.mode, exchange.plan, exchange.url, deadline)?;
        let host = sni_host(exchange.url)?;
        let tls = Arc::clone(exchange.tls);
        let started = drive(
            &inner.rt,
            deadline,
            open_and_read(stream, host, tls, &prepared),
        )??;
        match started {
            Started::NotH2 => Ok(Attempt::NotH2),
            Started::Ready(parts, sender) => {
                let reuse = parts.reuse;
                let response = parts_response(parts);
                if reuse {
                    remember(&mut inner.slots, key, sender);
                }
                Ok(Attempt::Response(response))
            }
        }
    }
}

enum Started {
    NotH2,
    Ready(Parts, h2::client::SendRequest<bytes::Bytes>),
}

impl Inner {
    fn start() -> Result<Self> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_io()
            .enable_time()
            .thread_name("frihart-h2")
            .build()
            .map_err(|_| FrihartError::network("http2 failed"))?;
        Ok(Self {
            slots: Vec::new(),
            rt,
        })
    }
}

fn parts_response(parts: Parts) -> ResponseParts {
    ResponseParts {
        status: parts.status,
        headers: parts.headers,
        body: parts.body,
    }
}

fn remember(slots: &mut Vec<Slot>, key: Key, sender: h2::client::SendRequest<bytes::Bytes>) {
    if slots.len() >= MAX_SLOTS {
        slots.remove(0);
    }
    slots.push(Slot {
        key,
        sender,
        last_used: Instant::now(),
    });
}

fn drive<F>(rt: &tokio::runtime::Runtime, deadline: Instant, future: F) -> Result<F::Output>
where
    F: std::future::Future,
{
    let left = time_left(deadline)?;
    match rt.block_on(async move { tokio::time::timeout(left, future).await }) {
        Ok(value) => Ok(value),
        Err(_) => Err(FrihartError::network("timed out")),
    }
}

fn time_left(deadline: Instant) -> Result<Duration> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        Err(FrihartError::network("timed out"))
    } else {
        Ok(left)
    }
}

pub(crate) fn production_config() -> Arc<ClientConfig> {
    static CONFIG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    Arc::clone(CONFIG.get_or_init(|| {
        Arc::new(build_config(|builder| {
            let mut roots = rustls::RootCertStore::empty();
            roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            builder.with_root_certificates(roots).with_no_client_auth()
        }))
    }))
}

fn build_config(
    finish: impl FnOnce(rustls::ConfigBuilder<ClientConfig, rustls::WantsVerifier>) -> ClientConfig,
) -> ClientConfig {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let builder = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("ring offers TLS 1.2 and 1.3");
    let mut config = finish(builder);
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    config.enable_early_data = false;
    config.enable_sni = true;
    config.resumption = rustls::client::Resumption::disabled();
    config
}

fn prepare(
    url: &url::Url,
    method: &str,
    headers: &[(String, String)],
    body: Option<&[u8]>,
) -> Result<Prepared> {
    if url.scheme() != "https" {
        return Err(FrihartError::network("http2 failed"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(FrihartError::network("url userinfo is refused"));
    }
    let method = method_token(method)?;
    let authority = authority(url)?;
    let path = origin_form(url)?;
    let uri = format!("https://{authority}{path}");
    http::Uri::try_from(uri.as_str()).map_err(|_| FrihartError::network("bad url"))?;
    let headers = filter_headers(headers)?;
    let has_body = method == "POST" && body.is_some_and(|bytes| !bytes.is_empty());
    Ok(Prepared {
        method,
        uri,
        headers,
        body: if has_body {
            body.unwrap_or_default().to_vec()
        } else {
            Vec::new()
        },
        has_body,
    })
}

fn method_token(method: &str) -> Result<String> {
    if method.is_empty()
        || method.len() > 16
        || !method.bytes().all(|byte| byte.is_ascii_alphabetic())
    {
        return Err(FrihartError::network("bad method"));
    }
    Ok(method.to_ascii_uppercase())
}

fn authority(url: &url::Url) -> Result<String> {
    let host = sni_host(url)?;
    let port = url
        .port_or_known_default()
        .ok_or_else(|| FrihartError::network("bad port"))?;
    let shown = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host
    };
    if port == 443 {
        Ok(shown)
    } else {
        Ok(format!("{shown}:{port}"))
    }
}

fn sni_host(url: &url::Url) -> Result<String> {
    let host = url
        .host_str()
        .filter(|host| !host.is_empty() && host.len() <= 253)
        .ok_or_else(|| FrihartError::network("missing host"))?;
    if host
        .bytes()
        .any(|byte| byte == 0 || byte == b'\r' || byte == b'\n' || byte == b' ')
    {
        return Err(FrihartError::network("bad host"));
    }
    Ok(host.to_string())
}

fn origin_form(url: &url::Url) -> Result<String> {
    let path = url.path();
    let path = if path.is_empty() { "/" } else { path };
    if path.starts_with("//")
        || path
            .bytes()
            .any(|byte| byte == 0 || byte == b'\r' || byte == b'\n')
    {
        return Err(FrihartError::network("bad path"));
    }
    match url.query() {
        Some(query)
            if query
                .bytes()
                .any(|byte| byte == 0 || byte == b'\r' || byte == b'\n' || byte == b' ') =>
        {
            Err(FrihartError::network("bad query"))
        }
        Some(query) => Ok(format!("{path}?{query}")),
        None => Ok(path.to_string()),
    }
}

fn filter_headers(headers: &[(String, String)]) -> Result<Vec<(String, String)>> {
    if headers.len() > MAX_REQUEST_HEADERS {
        return Err(FrihartError::network("headers refused"));
    }
    let mut out = Vec::with_capacity(headers.len());
    let mut bytes = 0usize;
    for (name, value) in headers {
        let name = name.trim().to_ascii_lowercase();
        if name.is_empty()
            || name.len() > 64
            || name.starts_with(':')
            || !name
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'z' | b'!' | b'#' | b'$' | b'%' | b'&' | b'\'' | b'*' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'))
        {
            return Err(FrihartError::network("bad header"));
        }
        if HOP_BY_HOP.contains(&name.as_str()) {
            continue;
        }
        if value.len() > 8 * 1024
            || value
                .bytes()
                .any(|byte| byte == 0 || byte == b'\r' || byte == b'\n')
        {
            return Err(FrihartError::network("bad header"));
        }
        bytes = bytes.saturating_add(name.len()).saturating_add(value.len());
        if bytes > MAX_HEADER_LIST {
            return Err(FrihartError::network("headers refused"));
        }
        out.push((name, value.clone()));
    }
    Ok(out)
}

fn pool_key(
    mode: &FetchMode,
    container: ContainerId,
    first_party: &str,
    url: &url::Url,
) -> Result<Key> {
    let host = sni_host(url)?.to_ascii_lowercase();
    let port = url
        .port_or_known_default()
        .ok_or_else(|| FrihartError::network("bad port"))?;
    let (circuit, proxy) = match mode {
        FetchMode::Direct => ("direct", String::new()),
        FetchMode::Tor { socks } => ("tor", socks.trim().to_string()),
        FetchMode::I2p { socks } => ("i2p", socks.trim().to_string()),
    };
    Ok(Key {
        circuit,
        proxy,
        container: container.0,
        first_party: first_party
            .trim()
            .trim_end_matches('.')
            .to_ascii_lowercase(),
        origin: format!("{host}:{port}"),
    })
}

fn idle_fresh(last_used: Instant, now: Instant) -> bool {
    now.saturating_duration_since(last_used) <= IDLE
}

fn dial(
    mode: &FetchMode,
    plan: &SharedClearnetDns,
    url: &url::Url,
    deadline: Instant,
) -> Result<TcpStream> {
    match mode {
        FetchMode::Direct => dial_direct(plan, url, deadline),
        FetchMode::Tor { socks } | FetchMode::I2p { socks } => {
            dial_socks(mode, socks, url, deadline)
        }
    }
}

fn dial_direct(plan: &SharedClearnetDns, url: &url::Url, deadline: Instant) -> Result<TcpStream> {
    let host = sni_host(url)?;
    let port = url
        .port_or_known_default()
        .ok_or_else(|| FrihartError::network("bad port"))?;
    let addrs = plan
        .resolve(&host, port, &LiveExchange::new())
        .map_err(|err| FrihartError::network(err.as_str()))?;
    if addrs.is_empty() {
        return Err(FrihartError::network("resolver returned no address"));
    }
    let mut timed_out = false;
    for addr in addrs {
        let left = time_left(deadline)?;
        match TcpStream::connect_timeout(&addr, left) {
            Ok(stream) => {
                let _ = stream.set_nodelay(true);
                return Ok(stream);
            }
            Err(err) if err.kind() == std::io::ErrorKind::TimedOut => timed_out = true,
            Err(_) => {}
        }
    }
    Err(FrihartError::network(if timed_out {
        "timed out"
    } else {
        "http2 failed"
    }))
}

fn dial_socks(
    mode: &FetchMode,
    socks: &str,
    url: &url::Url,
    deadline: Instant,
) -> Result<TcpStream> {
    let refused = match mode {
        FetchMode::Tor { .. } => "tor refused",
        FetchMode::I2p { .. } => "i2p refused",
        FetchMode::Direct => "http2 failed",
    };
    let addr = crate::client::socks_addr(socks).ok_or_else(|| FrihartError::network(refused))?;
    let left = time_left(deadline)?;
    let mut stream =
        TcpStream::connect_timeout(&addr, left).map_err(|_| FrihartError::network(refused))?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(left));
    let _ = stream.set_write_timeout(Some(left));
    let host = sni_host(url)?;
    let port = url
        .port_or_known_default()
        .ok_or_else(|| FrihartError::network("bad port"))?;
    if socks_handshake(&mut stream, &host, port).is_err() {
        return Err(FrihartError::network(refused));
    }
    Ok(stream)
}

fn socks_handshake(stream: &mut TcpStream, host: &str, port: u16) -> std::io::Result<()> {
    stream.write_all(&[5, 1, 0])?;
    let mut chosen = [0u8; 2];
    stream.read_exact(&mut chosen)?;
    if chosen != [5, 0] {
        return Err(std::io::Error::other("socks auth refused"));
    }
    stream.write_all(
        &socks_connect_message(host, port)
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "socks host"))?,
    )?;
    let mut head = [0u8; 4];
    stream.read_exact(&mut head)?;
    if head[0] != 5 || head[1] != 0 {
        return Err(std::io::Error::other("socks connect refused"));
    }
    let addr_len: usize = match head[3] {
        1 => 4,
        4 => 16,
        3 => {
            let mut len = [0u8; 1];
            stream.read_exact(&mut len)?;
            usize::from(len[0])
        }
        _ => {
            return Err(std::io::Error::other("socks reply"));
        }
    };
    let mut rest = vec![0u8; addr_len + 2];
    stream.read_exact(&mut rest)?;
    Ok(())
}

fn socks_connect_message(host: &str, port: u16) -> Result<Vec<u8>> {
    let mut req = vec![5, 1, 0];
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => {
            req.push(1);
            req.extend_from_slice(&ip.octets());
        }
        Ok(IpAddr::V6(ip)) => {
            req.push(4);
            req.extend_from_slice(&ip.octets());
        }
        Err(_) => {
            if host.is_empty() || host.len() > 255 || !host.is_ascii() {
                return Err(FrihartError::network("bad host"));
            }
            req.push(3);
            req.push(u8::try_from(host.len()).map_err(|_| FrihartError::network("bad host"))?);
            req.extend_from_slice(host.as_bytes());
        }
    }
    req.extend_from_slice(&port.to_be_bytes());
    Ok(req)
}

async fn open_and_read(
    stream: TcpStream,
    host: String,
    tls: Arc<ClientConfig>,
    prepared: &Prepared,
) -> Result<Started> {
    stream
        .set_nonblocking(true)
        .map_err(|_| FrihartError::network("http2 failed"))?;
    let tcp = tokio::net::TcpStream::from_std(stream)
        .map_err(|_| FrihartError::network("http2 failed"))?;
    let name = rustls::pki_types::ServerName::try_from(host)
        .map_err(|_| FrihartError::network("bad host"))?;
    let connector = TlsConnector::from(tls);
    let tls_stream = connector
        .connect(name, tcp)
        .await
        .map_err(|err| FrihartError::network(tls_failure(&err)))?;
    if tls_stream.get_ref().1.alpn_protocol() != Some(b"h2".as_slice()) {
        return Ok(Started::NotH2);
    }
    let mut builder = h2::client::Builder::new();
    builder
        .enable_push(false)
        .initial_window_size(WINDOW)
        .initial_connection_window_size(WINDOW)
        .max_frame_size(MAX_FRAME)
        .max_header_list_size(u32::try_from(MAX_HEADER_LIST).unwrap_or(32 * 1024))
        .max_concurrent_streams(1)
        .max_concurrent_reset_streams(8);
    let (sender, connection) = builder
        .handshake::<_, bytes::Bytes>(tls_stream)
        .await
        .map_err(|_| FrihartError::network("http2 failed"))?;
    tokio::spawn(async move {
        let _ = connection.await;
    });
    let (parts, sender) = match read_one(sender, prepared).await {
        Ok(ready) => ready,
        Err(Fail::Stale) | Err(Fail::Fatal(_)) => {
            return Err(FrihartError::network("http2 failed"));
        }
    };
    Ok(Started::Ready(parts, sender))
}

/// RFC 9113 forbids connection-specific fields on an HTTP/2 message.
fn response_connection_header(name: &str) -> bool {
    matches!(
        name,
        "connection"
            | "keep-alive"
            | "proxy-connection"
            | "transfer-encoding"
            | "upgrade"
            | "proxy-authenticate"
            | "proxy-authorization"
            | "te"
    )
}

fn tls_failure(err: &impl std::fmt::Display) -> &'static str {
    let text = err.to_string().to_ascii_lowercase();
    if text.contains("certificate") || text.contains("cert") || text.contains("unknownissuer") {
        "certificate rejected"
    } else if text.contains("timed out") || text.contains("timeout") {
        "timed out"
    } else {
        "tls failed"
    }
}

async fn read_one(
    sender: h2::client::SendRequest<bytes::Bytes>,
    prepared: &Prepared,
) -> std::result::Result<(Parts, h2::client::SendRequest<bytes::Bytes>), Fail> {
    // `ready` gives the handle back. A dead connection errors before any bytes are sent.
    let mut sender = sender.ready().await.map_err(|_| Fail::Stale)?;
    let mut builder = http::Request::builder()
        .version(http::Version::HTTP_2)
        .method(prepared.method.as_str())
        .uri(prepared.uri.as_str());
    for (name, value) in &prepared.headers {
        builder = builder.header(name.as_str(), value.as_str());
    }
    if prepared.has_body {
        builder = builder.header("content-length", prepared.body.len().to_string());
    }
    let request = builder
        .body(())
        .map_err(|_| Fail::Fatal(FrihartError::network("bad header")))?;
    let (future, mut outbound) = sender
        .send_request(request, !prepared.has_body)
        .map_err(|_| Fail::Stale)?;
    if prepared.has_body {
        outbound
            .send_data(bytes::Bytes::copy_from_slice(&prepared.body), true)
            .map_err(|_| Fail::Fatal(FrihartError::network("http2 failed")))?;
    }
    let response = future
        .await
        .map_err(|_| Fail::Fatal(FrihartError::network("http2 failed")))?;
    let status = response.status().as_u16();
    if !(200..600).contains(&status) {
        return Err(Fail::Fatal(FrihartError::network("http2 failed")));
    }
    let mut headers = Vec::new();
    let mut header_bytes = 0usize;
    for (name, value) in response.headers() {
        if headers.len() >= MAX_RESPONSE_HEADERS {
            return Err(Fail::Fatal(FrihartError::network("headers refused")));
        }
        if name.as_str().starts_with(':') || response_connection_header(name.as_str()) {
            return Err(Fail::Fatal(FrihartError::network("bad header")));
        }
        let raw = value.as_bytes();
        if raw.contains(&0) || raw.contains(&b'\r') || raw.contains(&b'\n') {
            return Err(Fail::Fatal(FrihartError::network("bad header")));
        }
        let text = std::str::from_utf8(raw)
            .map_err(|_| Fail::Fatal(FrihartError::network("bad header")))?;
        header_bytes = header_bytes
            .saturating_add(name.as_str().len())
            .saturating_add(text.len());
        if header_bytes > MAX_HEADER_LIST {
            return Err(Fail::Fatal(FrihartError::network("headers refused")));
        }
        headers.push((name.as_str().to_string(), text.to_string()));
    }
    let mut body = Vec::new();
    let mut incoming = response.into_body();
    let mut truncated = false;
    while let Some(chunk) = incoming.data().await {
        let chunk = chunk.map_err(|_| Fail::Fatal(FrihartError::network("http2 failed")))?;
        if body.len() < MAX_BODY {
            let room = MAX_BODY - body.len();
            let take = room.min(chunk.len());
            body.extend_from_slice(&chunk[..take]);
            if take < chunk.len() {
                truncated = true;
            }
        } else {
            truncated = true;
        }
        let _ = incoming.flow_control().release_capacity(chunk.len());
        if truncated {
            break;
        }
    }
    if truncated {
        headers.retain(|(name, _)| !name.eq_ignore_ascii_case("content-length"));
    }
    Ok((
        Parts {
            status,
            headers,
            body,
            reuse: !truncated,
        },
        sender,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::HttpClient;
    use crate::client::RustlsClient;
    use crate::cookie::CookieJar;
    use frihart_blocker::FilterEngine;
    use frihart_config::Prefs;
    use frihart_core::{ContainerId, FROZEN_USER_AGENT};
    use frihart_privacy::Policy;
    use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
    use rustls::pki_types::{
        CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime,
    };
    use rustls::{DigitallySignedStruct, Error, SignatureScheme};
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn authority_omits_the_default_port_and_the_fragment() {
        let url = url::Url::parse("https://Example.com:443/a/b?x=1#frag").unwrap();
        assert_eq!(authority(&url).unwrap(), "example.com");
        assert_eq!(origin_form(&url).unwrap(), "/a/b?x=1");
        let custom = url::Url::parse("https://example.com:8443/").unwrap();
        assert_eq!(authority(&custom).unwrap(), "example.com:8443");
        let v6 = url::Url::parse("https://[2001:db8::2]/x").unwrap();
        assert_eq!(authority(&v6).unwrap(), "[2001:db8::2]");
        assert_eq!(origin_form(&v6).unwrap(), "/x");
    }

    #[test]
    fn method_and_headers_fail_closed() {
        assert_eq!(method_token("get").unwrap(), "GET");
        assert!(method_token("GET / HTTP/1.1").is_err());
        assert!(method_token("").is_err());
        let kept = filter_headers(&[
            ("User-Agent".into(), "Frihart".into()),
            ("Connection".into(), "close".into()),
            ("Host".into(), "evil.test".into()),
            ("Proxy-Authorization".into(), "Basic eQ==".into()),
        ])
        .unwrap();
        assert_eq!(kept, vec![("user-agent".into(), "Frihart".into())]);
        assert!(filter_headers(&[("X-Ok".into(), "a\r\nInjected: 1".into())]).is_err());
        assert!(filter_headers(&[("bad name".into(), "x".into())]).is_err());
        let secret = url::Url::parse("https://user:secret@example.com/a").unwrap();
        let err = match prepare(&secret, "GET", &[], None) {
            Err(err) => err,
            Ok(_) => panic!("userinfo was accepted"),
        };
        let text = err.to_string();
        assert!(text.contains("userinfo"));
        assert!(!text.contains("secret"));
        assert!(response_connection_header("transfer-encoding"));
        assert!(response_connection_header("connection"));
        assert!(!response_connection_header("set-cookie"));
        assert!(!response_connection_header("content-length"));
    }

    #[test]
    fn pool_key_tracks_the_isolation_boundary() {
        let url = url::Url::parse("https://Example.com/a").unwrap();
        let other = url::Url::parse("https://cdn.example.com/a").unwrap();
        let direct = pool_key(
            &FetchMode::Direct,
            ContainerId::PERSONAL,
            "example.com",
            &url,
        )
        .unwrap();
        let work = pool_key(&FetchMode::Direct, ContainerId::WORK, "example.com", &url).unwrap();
        let party = pool_key(
            &FetchMode::Direct,
            ContainerId::PERSONAL,
            "other.test",
            &url,
        )
        .unwrap();
        let cdn = pool_key(
            &FetchMode::Direct,
            ContainerId::PERSONAL,
            "example.com",
            &other,
        )
        .unwrap();
        let tor = pool_key(
            &FetchMode::Tor {
                socks: "127.0.0.1:9050".into(),
            },
            ContainerId::PERSONAL,
            "example.com",
            &url,
        )
        .unwrap();
        let tor_other = pool_key(
            &FetchMode::Tor {
                socks: "127.0.0.1:9051".into(),
            },
            ContainerId::PERSONAL,
            "example.com",
            &url,
        )
        .unwrap();
        assert_ne!(direct, work);
        assert_ne!(direct, party);
        assert_ne!(direct, cdn);
        assert_ne!(direct, tor);
        assert_ne!(tor, tor_other);
        assert_eq!(direct.circuit, "direct");
        assert_eq!(tor.circuit, "tor");
        assert_eq!(direct.origin, "example.com:443");
    }

    #[test]
    fn idle_connection_expires() {
        let now = Instant::now();
        assert!(idle_fresh(now, now));
        assert!(idle_fresh(now, now + Duration::from_secs(30)));
        assert!(!idle_fresh(now, now + Duration::from_secs(31)));
    }

    #[test]
    fn socks_connect_carries_the_domain() {
        let msg = socks_connect_message("www.example.onion", 443).unwrap();
        assert_eq!(&msg[..4], &[5, 1, 0, 3]);
        assert_eq!(msg[4] as usize, b"www.example.onion".len());
        assert_eq!(&msg[5..5 + 17], b"www.example.onion");
        assert_eq!(&msg[5 + 17..], &443u16.to_be_bytes());
        let v4 = socks_connect_message("127.0.0.1", 443).unwrap();
        assert_eq!(v4[3], 1);
        assert_eq!(&v4[4..8], &[127, 0, 0, 1]);
    }

    #[test]
    fn tls_offers_h2_and_refuses_early_data() {
        let config = production_config();
        assert_eq!(
            config.alpn_protocols,
            vec![b"h2".to_vec(), b"http/1.1".to_vec()]
        );
        assert!(!config.enable_early_data);
        assert!(config.enable_sni);
    }

    #[derive(Debug)]
    struct OneCert {
        der: Vec<u8>,
        schemes: rustls::crypto::WebPkiSupportedAlgorithms,
    }

    impl ServerCertVerifier for OneCert {
        fn verify_server_cert(
            &self,
            end_entity: &CertificateDer<'_>,
            _intermediates: &[CertificateDer<'_>],
            _server_name: &ServerName<'_>,
            _ocsp_response: &[u8],
            _now: UnixTime,
        ) -> std::result::Result<ServerCertVerified, Error> {
            if end_entity.as_ref() == self.der.as_slice() {
                Ok(ServerCertVerified::assertion())
            } else {
                Err(Error::General("test certificate mismatch".into()))
            }
        }

        fn verify_tls12_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> std::result::Result<HandshakeSignatureValid, Error> {
            rustls::crypto::verify_tls12_signature(message, cert, dss, &self.schemes)
        }

        fn verify_tls13_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> std::result::Result<HandshakeSignatureValid, Error> {
            rustls::crypto::verify_tls13_signature(message, cert, dss, &self.schemes)
        }

        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            self.schemes.supported_schemes()
        }
    }

    struct LocalTls {
        port: u16,
        client: Arc<ClientConfig>,
        stop: Arc<AtomicBool>,
        seen: Arc<Mutex<Seen>>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    struct Seen {
        tcp: usize,
        paths: Vec<String>,
        headers: Vec<Vec<(String, String)>>,
        bodies: Vec<Vec<u8>>,
        push_rejected: bool,
    }

    impl LocalTls {
        fn spawn() -> Self {
            let _ = rustls::crypto::ring::default_provider().install_default();
            let certified = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
            let cert_der = CertificateDer::from(certified.cert.der().to_vec());
            let key_der =
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(certified.key_pair.serialize_der()));
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let schemes = provider.signature_verification_algorithms;
            let mut server = rustls::ServerConfig::builder_with_provider(Arc::clone(&provider))
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(vec![cert_der.clone()], key_der)
                .unwrap();
            server.alpn_protocols = vec![b"h2".to_vec()];
            let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server));
            let verifier = Arc::new(OneCert {
                der: cert_der.as_ref().to_vec(),
                schemes,
            });
            let client = Arc::new(build_config(|builder| {
                builder
                    .dangerous()
                    .with_custom_certificate_verifier(verifier)
                    .with_no_client_auth()
            }));
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            listener.set_nonblocking(true).unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let seen = Arc::new(Mutex::new(Seen {
                tcp: 0,
                paths: Vec::new(),
                headers: Vec::new(),
                bodies: Vec::new(),
                push_rejected: false,
            }));
            let stop_thread = Arc::clone(&stop);
            let seen_thread = Arc::clone(&seen);
            let thread = std::thread::spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_io()
                    .enable_time()
                    .build()
                    .unwrap();
                rt.block_on(async move {
                    let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                    loop {
                        if stop_thread.load(Ordering::Relaxed) {
                            break;
                        }
                        let accepted =
                            tokio::time::timeout(Duration::from_millis(50), listener.accept())
                                .await;
                        let Ok(Ok((tcp, _))) = accepted else {
                            continue;
                        };
                        let acceptor = acceptor.clone();
                        let seen_conn = Arc::clone(&seen_thread);
                        tokio::spawn(async move {
                            {
                                let mut guard = seen_conn.lock().unwrap();
                                guard.tcp += 1;
                            }
                            let Ok(tls) = acceptor.accept(tcp).await else {
                                return;
                            };
                            let Ok(mut connection) = h2::server::handshake(tls).await else {
                                return;
                            };
                            while let Some(incoming) = connection.accept().await {
                                let Ok((request, mut respond)) = incoming else {
                                    break;
                                };
                                let (head, mut recv) = request.into_parts();
                                let mut body = Vec::new();
                                while let Some(chunk) = recv.data().await {
                                    let Ok(chunk) = chunk else { break };
                                    body.extend_from_slice(&chunk);
                                    let _ = recv.flow_control().release_capacity(chunk.len());
                                }
                                let mut guard = seen_conn.lock().unwrap();
                                if guard.paths.is_empty() {
                                    let push = http::Request::builder()
                                        .method("GET")
                                        .uri("/pushed")
                                        .body(())
                                        .unwrap();
                                    guard.push_rejected = respond.push_request(push).is_err();
                                }
                                let path = head.uri.path().to_string();
                                let headers = head
                                    .headers
                                    .iter()
                                    .map(|(name, value)| {
                                        (
                                            name.as_str().to_string(),
                                            String::from_utf8_lossy(value.as_bytes()).into_owned(),
                                        )
                                    })
                                    .collect();
                                guard.paths.push(path.clone());
                                guard.headers.push(headers);
                                guard.bodies.push(body);
                                drop(guard);
                                let mut response = http::Response::builder().status(200);
                                if path == "/one" {
                                    response = response
                                        .header("set-cookie", "sid=one; Secure; Path=/; HttpOnly");
                                }
                                let response = response.body(()).unwrap();
                                let Ok(mut send) = respond.send_response(response, false) else {
                                    break;
                                };
                                if send
                                    .send_data(bytes::Bytes::from_static(b"ok"), true)
                                    .is_err()
                                {
                                    break;
                                }
                            }
                        });
                    }
                });
            });
            Self {
                port,
                client,
                stop,
                seen,
                thread: Some(thread),
            }
        }
    }

    impl Drop for LocalTls {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    fn send_path(
        client: &RustlsClient,
        jar: &mut CookieJar,
        port: u16,
        path: &str,
        container: ContainerId,
    ) -> crate::Response {
        let policy = Policy::new(Prefs::default());
        let blocker = FilterEngine::new(false);
        let url = url::Url::parse(&format!("https://127.0.0.1:{port}{path}")).unwrap();
        client
            .send(
                crate::Request::get(url),
                &policy,
                jar,
                &blocker,
                FetchMode::Direct,
                container,
            )
            .unwrap_or_else(|err| panic!("fetch {path}: {err}"))
    }

    #[test]
    fn https_reuses_one_connection_inside_one_partition() {
        let local = LocalTls::spawn();
        let mut client = RustlsClient::new();
        client.set_h2_tls(Arc::clone(&local.client));
        let mut jar = CookieJar::default();
        let first = send_path(&client, &mut jar, local.port, "/one", ContainerId::PERSONAL);
        assert_eq!(first.status, 200);
        assert_eq!(first.body, b"ok");
        let second = send_path(&client, &mut jar, local.port, "/two", ContainerId::PERSONAL);
        assert_eq!(second.body, b"ok");
        {
            let seen = local.seen.lock().unwrap();
            assert_eq!(
                seen.tcp, 1,
                "the second request stays on the first connection"
            );
            assert_eq!(seen.paths, ["/one", "/two"]);
            assert!(seen.push_rejected, "server push is refused");
            let names: Vec<&str> = seen.headers[0]
                .iter()
                .map(|(name, _)| name.as_str())
                .collect();
            assert_eq!(
                &names[..4],
                ["user-agent", "accept", "accept-language", "sec-gpc"]
            );
            assert_eq!(seen.headers[0][0].1, FROZEN_USER_AGENT);
            assert!(
                !names
                    .iter()
                    .any(|name| *name == "referer" || name.starts_with("sec-ch-"))
            );
            assert!(
                seen.headers[1]
                    .iter()
                    .any(|(name, value)| { name == "cookie" && value.contains("sid=one") })
            );
        }
        client.clear_cache();
        let _ = send_path(
            &client,
            &mut jar,
            local.port,
            "/three",
            ContainerId::PERSONAL,
        );
        assert_eq!(
            local.seen.lock().unwrap().tcp,
            2,
            "wipe drops the connection"
        );
        let _ = send_path(&client, &mut jar, local.port, "/four", ContainerId::WORK);
        assert_eq!(
            local.seen.lock().unwrap().tcp,
            3,
            "another container does not share the connection"
        );
        let before = local.seen.lock().unwrap().tcp;
        let policy = Policy::new(Prefs::default());
        let bare = RustlsClient::new();
        let err = bare
            .send(
                crate::Request::get(
                    url::Url::parse(&format!("https://127.0.0.1:{}/five", local.port)).unwrap(),
                ),
                &policy,
                &mut CookieJar::default(),
                &FilterEngine::new(false),
                FetchMode::Direct,
                ContainerId::PERSONAL,
            )
            .unwrap_err();
        let text = err.to_string();
        assert!(
            text.contains("certificate") || text.contains("tls"),
            "{text}"
        );
        assert!(!text.contains("sid=one"));
        assert_eq!(
            local.seen.lock().unwrap().tcp,
            before + 1,
            "a bad certificate is not retried on HTTP/1.1"
        );
    }
}
