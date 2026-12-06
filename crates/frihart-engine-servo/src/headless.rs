//! Off-screen Servo: one `Servo` and one CPU rendering surface per engine,
//! one short-lived `WebView` per render.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use frihart_engine::EngineError;

use servo::{
    EventLoopWaker, LoadStatus, Preferences, RenderingContext, RgbaImage, Servo, ServoBuilder,
    SoftwareRenderingContext, StorageType, WebResourceLoad, WebResourceResponse, WebView,
    WebViewBuilder, WebViewDelegate,
};

use cookie::Cookie;
use frihart_net::compat_proxy::{CompatPolicy, CompatProxy};
use frihart_net::{ImportedCookie, ServoCookieSeed, SharedClearnetDns, SiteCookieJars};

use crate::gate::GateStats;
use crate::prefs::HardenedPrefs;

/// Longest a single render may take before it is abandoned.
const RENDER_TIMEOUT: Duration = Duration::from_secs(30);

/// The one site whose cookies may enter Servo for a single render.
pub(crate) struct SiteCookies<'a> {
    pub document_host: &'a str,
    pub container: u32,
    pub jars: &'a mut SiteCookieJars,
}

pub(crate) struct Frame {
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Servo calls this from its threads; the caller polls, so nothing to do.
struct PollWaker;
impl EventLoopWaker for PollWaker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(PollWaker)
    }
    fn wake(&self) {}
}

struct Watch {
    complete: Cell<bool>,
    gate: Arc<GateStats>,
    /// Clearnet site this `data:` document belongs to. `None` refuses cookies.
    document_host: Option<String>,
}
impl WebViewDelegate for Watch {
    /// Every HTTP(S) load Servo makes passes here before it leaves Servo;
    /// loads that break policy are cancelled (a network error for the page).
    fn load_web_resource(&self, _: WebView, load: WebResourceLoad) {
        let req = load.request();
        let names: Vec<&str> = req.headers.keys().map(|k| k.as_str()).collect();
        let ua = req
            .headers
            .get("user-agent")
            .map(|v| v.to_str().unwrap_or("\u{fffd}"));
        let origin = req
            .headers
            .get("origin")
            .map(|v| v.to_str().unwrap_or("\u{fffd}"));
        // The document bytes are a data: URL (see `render`). The embedder
        // still names the clearnet site they belong to, when it has one.
        // Cookie and Authorization are allowed only for that site. Origin
        // may be `null`; any other origin needs that document host.
        // A `.onion` or `.i2p` request or origin host is refused here as
        // well, before the proxy. The decision is kept on the leak transcript.
        let verdict = self.gate.observe(
            req.url.scheme(),
            names,
            ua,
            self.document_host.as_deref(),
            req.url.host_str(),
            origin,
        );
        if verdict.is_err() {
            let url = req.url.clone();
            load.intercept(WebResourceResponse::new(url)).cancel();
        }
        // Allowed: dropping `load` lets Servo continue (through the proxy).
    }

    fn notify_load_status_changed(&self, _: WebView, status: LoadStatus) {
        if status == LoadStatus::Complete {
            self.complete.set(true);
        }
    }
    fn notify_new_frame_ready(&self, webview: WebView) {
        webview.paint();
    }
}

fn to_servo_prefs(p: &HardenedPrefs) -> Preferences {
    Preferences {
        user_agent: p.user_agent.clone(),
        network_http_proxy_uri: p.http_proxy.clone(),
        network_https_proxy_uri: p.https_proxy.clone(),
        devtools_server_enabled: p.devtools_server,
        dom_webrtc_enabled: p.webrtc,
        dom_geolocation_enabled: p.geolocation,
        dom_bluetooth_enabled: p.bluetooth,
        dom_gamepad_enabled: p.gamepad,
        dom_webgpu_enabled: p.webgpu,
        dom_notification_enabled: p.notifications,
        dom_serviceworker_enabled: p.service_workers,
        // Servo has no master "scripts off" switch; Wasm tracks our JS flag.
        js_wasm_enabled: p.javascript,
        ..Preferences::default()
    }
}

fn data_url(html: &str) -> Result<url::Url, EngineError> {
    let mut o = String::with_capacity(html.len() * 3 + 24);
    o.push_str("data:text/html;charset=utf-8,");
    for b in html.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    url::Url::parse(&o).map_err(|e| EngineError::Failed(format!("data URL: {e}")))
}

pub(crate) struct Headless {
    servo: Servo,
    ctx: Rc<SoftwareRenderingContext>,
    proxy: CompatProxy,
    gate: Arc<GateStats>,
}

impl Headless {
    pub fn new(w: u32, h: u32, dns: SharedClearnetDns) -> Result<Self, EngineError> {
        // One TLS provider for the whole process (ring, as frihart-net).
        // Err means one is already installed, which is fine.
        let _ = rustls::crypto::ring::default_provider().install_default();
        // HTTPS goes through Frihart's Compat proxy (policy + DNS in
        // Frihart). Clearnet names use the shared plan (Quad9 DoH unless
        // the user opted into the system resolver). Plain HTTP stays on
        // the dead proxy and fails closed.
        let proxy = CompatProxy::spawn(CompatPolicy::sharing_dns(
            frihart_blocker::FilterEngine::builtin(),
            dns,
        ))
        .map_err(|e| EngineError::Failed(format!("compat proxy: {e}")))?;
        // Baseline is JS-off (fail closed). Per-render script stripping
        // enforces the site override; leak surfaces stay locked here.
        let prefs = HardenedPrefs {
            https_proxy: proxy.uri(),
            javascript: false,
            ..HardenedPrefs::default()
        };
        if !prefs.leak_surfaces_locked() {
            return Err(EngineError::Refused(
                "Servo preferences are not locked down",
            ));
        }
        let ctx = SoftwareRenderingContext::new(dpi::PhysicalSize::new(w, h))
            .map_err(|e| EngineError::Failed(format!("software surface: {e:?}")))?;
        ctx.make_current()
            .map_err(|e| EngineError::Failed(format!("make current: {e:?}")))?;
        let servo = ServoBuilder::default()
            .preferences(to_servo_prefs(&prefs))
            .event_loop_waker(Box::new(PollWaker))
            .build();
        Ok(Self {
            servo,
            ctx: Rc::new(ctx),
            proxy,
            gate: Arc::default(),
        })
    }

    /// Requests the Compat proxy allowed and refused so far.
    pub fn proxy_counts(&self) -> (u64, u64) {
        use std::sync::atomic::Ordering;
        let s = self.proxy.stats();
        (
            s.allowed.load(Ordering::Relaxed),
            s.refused.load(Ordering::Relaxed),
        )
    }

    /// Requests the in-Servo gate allowed and refused so far.
    pub fn gate_counts(&self) -> (u64, u64) {
        self.gate.counts()
    }

    /// Loads the in-Servo gate has recorded, oldest first.
    pub fn gate_log(&self) -> Vec<crate::gate::ObservedLoad> {
        self.gate.observed()
    }

    /// Fail closed when the transcript is truncated or an allowed load
    /// breaks policy.
    pub fn gate_audit(&self) -> Result<(), crate::gate::AuditFail> {
        self.gate.audit()
    }

    /// Forget Servo's global jar, local and session storage, and its HTTP
    /// cache. The jar is not partitioned, so it must be empty between
    /// renders. Frihart's own [`SiteCookieJars`] is the per-site store.
    fn forget_site_state(&self) {
        let sdm = self.servo.site_data_manager();
        sdm.clear_cookies(None);
        let sites = sdm.site_data(StorageType::all());
        let names: Vec<String> = sites.iter().map(|s| s.name()).collect();
        if !names.is_empty() {
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            sdm.clear_site_data(&refs, StorageType::all());
        }
        self.servo.network_manager().clear_cache();
    }

    /// Put this site's cookies into Servo's empty global jar.
    fn install_cookies(&self, seeds: &[ServoCookieSeed]) {
        let sdm = self.servo.site_data_manager();
        for seed in seeds {
            let Ok(url) = url::Url::parse(&seed.url) else {
                continue;
            };
            sdm.set_cookie_for_url(url, servo_cookie(seed), None);
        }
    }

    /// Read back cookies Servo would send to this site, and store only
    /// those that still belong to it. Paths other than `/` are visible
    /// only when Frihart already knew that path (the gate does not keep
    /// URL paths). A third-party host is not queried.
    fn harvest_cookies(
        &self,
        host: &str,
        container: u32,
        jars: &mut SiteCookieJars,
        log_from: usize,
    ) {
        let allowed: Vec<String> = self
            .gate
            .observed()
            .into_iter()
            .skip(log_from)
            .filter(|load| load.verdict.is_ok())
            .filter_map(|load| load.host)
            .collect();
        let urls = frihart_net::servo_cookie_urls(host, allowed.iter().map(String::as_str));
        let sdm = self.servo.site_data_manager();
        let mut imported = Vec::new();
        for url in urls {
            let Ok(parsed) = url::Url::parse(&url) else {
                continue;
            };
            let url_host = parsed.host_str().unwrap_or("").to_string();
            if url_host.is_empty() {
                continue;
            }
            for cookie in sdm.cookies_for_url(parsed, servo::CookieSource::HTTP) {
                imported.push(imported_cookie(&cookie, &url_host));
            }
        }
        jars.accept_servo_cookies(host, container, &imported);
    }

    fn spin_until(&self, deadline: Instant, done: impl Fn() -> bool) -> bool {
        while !done() {
            if Instant::now() >= deadline {
                return false;
            }
            self.servo.spin_event_loop();
            std::thread::sleep(Duration::from_millis(5));
        }
        true
    }

    pub fn render(
        &mut self,
        html: &str,
        w: u32,
        h: u32,
        javascript: bool,
        mut site: Option<&mut SiteCookies<'_>>,
    ) -> Result<Frame, EngineError> {
        let document_host = site.as_ref().map(|site| site.document_host);
        if let Some(host) = document_host
            && crate::gate::hidden_network_host(host)
        {
            return Err(EngineError::Refused("servo does not render onion or i2p"));
        }
        if self.ctx.size() != dpi::PhysicalSize::new(w, h) {
            self.ctx.resize(dpi::PhysicalSize::new(w, h));
        }
        // Servo's jar, storage, and cache are global. Empty them, then
        // lend only this site's cookies for the render.
        let gate_host = document_host
            .filter(|host| frihart_net::compat_site_key(host).is_some())
            .map(str::to_string);
        let seeds = match (gate_host.as_deref(), site.as_mut()) {
            (Some(host), Some(site)) => site.jars.seeds_for_servo(host, site.container),
            _ => Vec::new(),
        };
        self.forget_site_state();
        self.install_cookies(&seeds);
        let html = if javascript {
            html.to_string()
        } else {
            crate::prefs::strip_scripts(html)
        };
        let log_from = self.gate.observed().len();
        let watch = Rc::new(Watch {
            complete: Cell::new(false),
            gate: self.gate.clone(),
            document_host: gate_host.clone(),
        });
        let url = match data_url(&html) {
            Ok(url) => url,
            Err(err) => {
                self.forget_site_state();
                return Err(err);
            }
        };
        let webview = WebViewBuilder::new(&self.servo, self.ctx.clone())
            .url(url)
            .delegate(watch.clone())
            .build();
        let deadline = Instant::now() + RENDER_TIMEOUT;
        if !self.spin_until(deadline, || watch.complete.get()) {
            self.forget_site_state();
            return Err(EngineError::Failed("Servo load timed out".into()));
        }
        let shot: Rc<RefCell<Option<Result<RgbaImage, String>>>> = Rc::default();
        let sink = shot.clone();
        webview.take_screenshot(None, move |r| {
            *sink.borrow_mut() = Some(r.map_err(|e| format!("{e:?}")));
        });
        if !self.spin_until(deadline, || shot.borrow().is_some()) {
            self.forget_site_state();
            return Err(EngineError::Failed("Servo screenshot timed out".into()));
        }
        let img = match shot.borrow_mut().take().expect("checked above") {
            Ok(img) => img,
            Err(err) => {
                self.forget_site_state();
                return Err(EngineError::Failed(err));
            }
        };
        let title = webview.page_title().unwrap_or_default();
        drop(webview);
        if let (Some(host), Some(site)) = (gate_host.as_deref(), site.as_mut()) {
            self.harvest_cookies(host, site.container, site.jars, log_from);
        }
        // The global jar is empty again. The site's cookies, if any, are
        // in `jars` and nowhere else.
        self.forget_site_state();
        Ok(Frame {
            title,
            width: img.width(),
            height: img.height(),
            rgba: img.into_raw(),
        })
    }
}

fn servo_cookie(seed: &ServoCookieSeed) -> Cookie<'static> {
    let mut built = Cookie::build((seed.name.clone(), seed.value.clone())).path(seed.path.clone());
    if let Some(domain) = &seed.domain {
        built = built.domain(domain.clone());
    }
    if seed.secure {
        built = built.secure(true);
    }
    if seed.http_only {
        built = built.http_only(true);
    }
    if let Some(exp) = seed.expires_at.and_then(|secs| i64::try_from(secs).ok())
        && let Ok(when) = cookie::time::OffsetDateTime::from_unix_timestamp(exp)
    {
        built = built.expires(cookie::Expiration::DateTime(when));
    } else {
        built = built.expires(cookie::Expiration::Session);
    }
    let site = match seed.same_site.as_str() {
        "strict" => cookie::SameSite::Strict,
        "none" => cookie::SameSite::None,
        _ => cookie::SameSite::Lax,
    };
    built = built.same_site(site);
    built.build()
}

fn imported_cookie(cookie: &Cookie<'_>, url_host: &str) -> ImportedCookie {
    let now = cookie::time::OffsetDateTime::now_utc();
    let (expired, persistent, expires_at) = match cookie.expires() {
        Some(cookie::Expiration::DateTime(when)) => {
            let exp = when.unix_timestamp();
            if exp <= now.unix_timestamp() {
                (true, true, None)
            } else {
                (false, true, u64::try_from(exp).ok())
            }
        }
        Some(cookie::Expiration::Session) | None => (false, false, None),
    };
    let same_site = match cookie.same_site() {
        Some(cookie::SameSite::Strict) => "strict",
        Some(cookie::SameSite::None) => "none",
        Some(cookie::SameSite::Lax) | None => "lax",
    };
    ImportedCookie {
        name: cookie.name().to_string(),
        value: cookie.value().to_string(),
        domain: cookie
            .domain()
            .map(|d| d.trim_start_matches('.').to_ascii_lowercase()),
        path: cookie.path().unwrap_or("/").to_string(),
        secure: cookie.secure().unwrap_or(false),
        http_only: cookie.http_only().unwrap_or(false),
        expired,
        url_host: url_host.to_string(),
        expires_at,
        same_site: same_site.to_string(),
        persistent,
    }
}
