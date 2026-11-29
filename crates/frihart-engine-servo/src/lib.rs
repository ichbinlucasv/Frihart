//! Servo Compat engine adapter (docs/ENGINE_HYBRID.md, campaign S).
//!
//! Without the `servo` feature this crate links no Servo code and
//! [`ServoEngine::render_html`] reports `Unavailable`. With it, Servo 0.7
//! renders the page off screen (CPU, no window) and the frame comes back as
//! one [`frihart_gfx::DisplayOp::Image`], which the chrome blits like any
//! other display list.
//!
//! In every build this engine refuses Tor and I2P tabs.

#![forbid(unsafe_code)]

pub mod gate;
pub mod prefs;

#[cfg(feature = "servo")]
mod headless;

use frihart_engine::{Engine, EngineError, EngineKind, Rendered, TabNetwork};

/// True when this build was compiled with the `servo` feature.
pub const AVAILABLE: bool = cfg!(feature = "servo");

/// Default off-screen viewport height for a Compat render, in pixels.
pub const DEFAULT_VIEWPORT_H: u32 = 768;

/// Largest viewport side accepted, in pixels (bounds the frame buffer).
pub const MAX_VIEWPORT_SIDE: u32 = 8192;

#[cfg_attr(not(feature = "servo"), derive(Default))]
pub struct ServoEngine {
    #[cfg(feature = "servo")]
    inner: Option<headless::Headless>,
    #[cfg(feature = "servo")]
    dns: frihart_net::SharedClearnetDns,
}

#[cfg(feature = "servo")]
impl Default for ServoEngine {
    fn default() -> Self {
        Self {
            inner: None,
            dns: frihart_net::SharedClearnetDns::quad9(),
        }
    }
}

impl ServoEngine {
    /// HTTPS requests Frihart's Compat proxy (allowed, refused) for this
    /// engine so far; `(0, 0)` before the first render or without Servo.
    pub fn proxy_counts(&self) -> (u64, u64) {
        #[cfg(feature = "servo")]
        if let Some(h) = &self.inner {
            return h.proxy_counts();
        }
        (0, 0)
    }

    /// Servo loads the request gate (allowed, refused) for this engine so
    /// far; `(0, 0)` before the first render or without Servo.
    pub fn gate_counts(&self) -> (u64, u64) {
        #[cfg(feature = "servo")]
        if let Some(h) = &self.inner {
            return h.gate_counts();
        }
        (0, 0)
    }

    /// Leak transcript for this engine (empty before the first render or
    /// without Servo). Header values are not included.
    pub fn gate_log(&self) -> Vec<gate::ObservedLoad> {
        #[cfg(feature = "servo")]
        if let Some(h) = &self.inner {
            return h.gate_log();
        }
        Vec::new()
    }

    /// Audit the leak transcript. `Ok` before the first render: nothing
    /// was allowed. A truncated log fails closed.
    pub fn gate_audit(&self) -> Result<(), gate::AuditFail> {
        #[cfg(feature = "servo")]
        if let Some(h) = &self.inner {
            return h.gate_audit();
        }
        Ok(())
    }

    /// Clearnet DNS for the Compat proxy. No effect until this build
    /// includes Servo, and no effect after the proxy has already been
    /// started on a different handle. Tor and I2P tabs never reach that
    /// proxy.
    pub fn set_clearnet_dns(&mut self, mode: &str, url: &str, system_fallback: bool) {
        #[cfg(feature = "servo")]
        {
            let mut prefs = frihart_config::Prefs::default();
            prefs.network.doh_mode = mode.to_string();
            prefs.network.doh_url = url.to_string();
            prefs.network.dns_system_fallback = system_fallback;
            self.dns
                .set(frihart_config::ClearnetDns::from_prefs(&prefs));
        }
        #[cfg(not(feature = "servo"))]
        {
            let _ = (mode, url, system_fallback);
        }
    }

    /// Use the browser's clearnet DNS handle, so the Compat proxy and
    /// the own-engine client share one in-memory cache and one plan.
    /// Call this before the first Compat render.
    pub fn share_dns(&mut self, dns: frihart_net::SharedClearnetDns) {
        #[cfg(feature = "servo")]
        {
            self.dns = dns;
        }
        #[cfg(not(feature = "servo"))]
        {
            let _ = dns;
        }
    }

    /// Clamp a requested viewport to what the adapter accepts.
    pub fn clamp_viewport(w: f32, h: u32) -> (u32, u32) {
        let w = if w.is_finite() { w.round() as i64 } else { 0 };
        let w = w.clamp(1, MAX_VIEWPORT_SIDE as i64) as u32;
        (w, h.clamp(1, MAX_VIEWPORT_SIDE))
    }
}

impl ServoEngine {
    /// Compat render with an explicit per-site JavaScript allow (Campaign S M4).
    /// When `javascript` is false, `<script>` is stripped before Servo sees the
    /// HTML (fail closed). Tor/I2P must never call this path.
    #[cfg(not(feature = "servo"))]
    pub fn render_html_with_js(
        &mut self,
        html: &str,
        viewport_w: f32,
        javascript: bool,
    ) -> Result<Rendered, EngineError> {
        let _ = (html, viewport_w, javascript);
        Err(EngineError::Unavailable(
            "this build has no Servo Compat engine (cargo feature `servo`)",
        ))
    }

    /// Compat render for one clearnet site.
    ///
    /// `document_host` is the page's host. Cookies for that registrable
    /// domain are copied into Servo for the render and copied back out
    /// afterwards. Servo's own jar is wiped on the way in and on the way
    /// out, so two sites never share it. `.onion` and `.i2p` are refused.
    /// Tor and I2P must never call this path.
    #[cfg(not(feature = "servo"))]
    pub fn render_html_for_site(
        &mut self,
        html: &str,
        viewport_w: f32,
        javascript: bool,
        document_host: &str,
        container: u32,
        jars: &mut frihart_net::SiteCookieJars,
    ) -> Result<Rendered, EngineError> {
        let _ = (html, viewport_w, javascript, document_host, container, jars);
        Err(EngineError::Unavailable(
            "this build has no Servo Compat engine (cargo feature `servo`)",
        ))
    }

    #[cfg(feature = "servo")]
    pub fn render_html_with_js(
        &mut self,
        html: &str,
        viewport_w: f32,
        javascript: bool,
    ) -> Result<Rendered, EngineError> {
        let (w, h) = Self::clamp_viewport(viewport_w, DEFAULT_VIEWPORT_H);
        if self.inner.is_none() {
            self.inner = Some(headless::Headless::new(w, h, self.dns.clone())?);
        }
        let frame = self
            .inner
            .as_mut()
            .expect("just set")
            .render(html, w, h, javascript, None)?;
        let mut display = frihart_gfx::DisplayList::default();
        display.ops.push(frihart_gfx::DisplayOp::Image {
            x: 0.0,
            y: 0.0,
            width: frame.width,
            height: frame.height,
            rgba: frame.rgba,
        });
        Ok(Rendered {
            title: frame.title,
            display,
        })
    }

    #[cfg(feature = "servo")]
    pub fn render_html_for_site(
        &mut self,
        html: &str,
        viewport_w: f32,
        javascript: bool,
        document_host: &str,
        container: u32,
        jars: &mut frihart_net::SiteCookieJars,
    ) -> Result<Rendered, EngineError> {
        let (w, h) = Self::clamp_viewport(viewport_w, DEFAULT_VIEWPORT_H);
        if self.inner.is_none() {
            self.inner = Some(headless::Headless::new(w, h, self.dns.clone())?);
        }
        let mut site = headless::SiteCookies {
            document_host,
            container,
            jars,
        };
        let frame = self.inner.as_mut().expect("just set").render(
            html,
            w,
            h,
            javascript,
            Some(&mut site),
        )?;
        let mut display = frihart_gfx::DisplayList::default();
        display.ops.push(frihart_gfx::DisplayOp::Image {
            x: 0.0,
            y: 0.0,
            width: frame.width,
            height: frame.height,
            rgba: frame.rgba,
        });
        Ok(Rendered {
            title: frame.title,
            display,
        })
    }
}

impl Engine for ServoEngine {
    fn kind(&self) -> EngineKind {
        EngineKind::Servo
    }
    fn allowed_on(&self, net: TabNetwork) -> bool {
        // Servo must never handle Tor/I2P until proven not to leak.
        net == TabNetwork::Clearnet
    }
    fn render_html(&mut self, html: &str, viewport_w: f32) -> Result<Rendered, EngineError> {
        // Trait path is fail-closed: JS off.
        self.render_html_with_js(html, viewport_w, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_tor_and_i2p() {
        let e = ServoEngine::default();
        assert!(!e.allowed_on(TabNetwork::Tor));
        assert!(!e.allowed_on(TabNetwork::I2p));
        assert!(e.allowed_on(TabNetwork::Clearnet));
    }

    #[test]
    fn viewport_is_clamped() {
        assert_eq!(ServoEngine::clamp_viewport(800.4, 600), (800, 600));
        assert_eq!(ServoEngine::clamp_viewport(f32::NAN, 0), (1, 1));
        assert_eq!(
            ServoEngine::clamp_viewport(1e9, u32::MAX),
            (MAX_VIEWPORT_SIDE, MAX_VIEWPORT_SIDE)
        );
    }

    #[cfg(not(feature = "servo"))]
    #[test]
    fn default_build_reports_unavailable() {
        let mut e = ServoEngine::default();
        assert!(matches!(
            e.render_html("<p>x</p>", 800.0),
            Err(EngineError::Unavailable(_))
        ));
        const { assert!(!AVAILABLE) };
    }

    /// One test drives Servo end to end: Servo keeps per-process state
    /// (SpiderMonkey), so a single engine renders twice.
    #[cfg(feature = "servo")]
    #[test]
    fn servo_renders_grid_and_runs_js_twice() {
        let mut e = ServoEngine::default();
        let html = "<!doctype html><title>Compat</title><style>body{margin:0;background:#000}\
            main{display:grid;grid-template-columns:1fr 1fr}div{height:40px;background:#ffd700}\
            </style><main><div></div><div id=b></div></main>\
            <script>document.title='JS '+(6*7);document.getElementById('b').style.background='#00f'</script>";
        let r = e.render_html_with_js(html, 200.0, true).unwrap();
        assert_eq!(r.title, "JS 42");
        let frihart_gfx::DisplayOp::Image {
            width,
            height,
            rgba,
            ..
        } = &r.display.ops[0]
        else {
            panic!("expected an image op");
        };
        assert_eq!((*width, *height), (200, DEFAULT_VIEWPORT_H));
        assert!(r.display.ops[0].image_is_well_formed());
        let px = |x: usize, y: usize| {
            let i = (y * *width as usize + x) * 4;
            (rgba[i], rgba[i + 1], rgba[i + 2])
        };
        assert_eq!(px(10, 10), (0xff, 0xd7, 0x00), "left grid cell is gold");
        assert_eq!(px(150, 10), (0, 0, 0xff), "JS turned the right cell blue");
        assert_eq!(px(10, 100), (0, 0, 0), "below the grid is the body");

        // JS off: script must not run (title stays as authored).
        let blocked = e
            .render_html_with_js(
                "<title>blocked</title><script>document.title='pwned'</script>",
                120.0,
                false,
            )
            .unwrap();
        assert_eq!(blocked.title, "blocked");

        let r2 = e
            .render_html_with_js(
                "<title>second</title><body style=background:#fff>",
                120.0,
                false,
            )
            .unwrap();
        assert_eq!(r2.title, "second");

        // A plain-HTTP subresource is cancelled by the in-Servo gate and
        // never reaches its host (nor the dead proxy behind it).
        let (_, gate_refused_before) = e.gate_counts();
        let target = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        target.set_nonblocking(true).unwrap();
        let port = target.local_addr().unwrap().port();
        let html = format!("<title>leak</title><img src=\"http://127.0.0.1:{port}/x.png\">");
        let r3 = e.render_html_with_js(&html, 120.0, false).unwrap();
        assert_eq!(r3.title, "leak");
        assert!(
            target.accept().is_err(),
            "Servo connected to the image host directly"
        );
        assert!(
            e.gate_counts().1 > gate_refused_before,
            "the gate did not see the plain-HTTP load"
        );

        // HTTPS subresources reach Frihart's proxy, which refuses a
        // special-use name and a private address without any DNS lookup.
        // `.onion` / `.i2p` never get this far: the gate cancels them.
        // `.invalid` is what shows the proxy is still on the path.
        let (_, refused_before) = e.proxy_counts();
        let (gate_allowed_before, _) = e.gate_counts();
        let html = "<title>proxied</title>\
            <img src=\"https://frihart-test.invalid/a.png\">\
            <img src=\"https://10.1.2.3/b.png\">";
        let r4 = e.render_html_with_js(html, 120.0, false).unwrap();
        assert_eq!(r4.title, "proxied");
        let (allowed, refused) = e.proxy_counts();
        assert_eq!(allowed, 0);
        assert!(
            refused >= refused_before + 2,
            "Servo did not use the Compat proxy ({refused_before} -> {refused})"
        );
        // Those HTTPS loads passed the in-tunnel audit first: frozen UA, no
        // client hints or other identifying headers in what Servo sends.
        assert!(
            e.gate_counts().0 >= gate_allowed_before + 2,
            "Servo's HTTPS requests failed the header audit"
        );
        assert_eq!(e.gate_audit(), Ok(()), "earlier loads leaked");

        // Synthetic leak page: plain HTTP (must not connect), a special-use
        // name, a private address, and hidden-network hosts. The document
        // is still a data: URL, so a cookie set by script must not leave
        // on an allowed load. This is not a public-site soak; M5 stays off.
        let log_before = e.gate_log().len();
        let (_, gate_refused_mid) = e.gate_counts();
        let html = format!(
            "<title>leak2</title><script>document.cookie='sid=1'</script>\
            <img src=\"http://127.0.0.1:{port}/x.png\">\
            <img src=\"https://frihart-test.invalid/a.png\">\
            <img src=\"https://10.1.2.3/b.png\">\
            <img src=\"https://example.onion/c.png\">\
            <img src=\"https://secret.i2p/d.png\">"
        );
        let r5 = e.render_html_with_js(&html, 120.0, true).unwrap();
        assert_eq!(r5.title, "leak2");
        assert!(
            target.accept().is_err(),
            "the leak page connected to the local listener"
        );
        let fresh = e.gate_log().split_off(log_before);
        assert!(
            fresh.len() >= 4,
            "the gate did not see the leak page ({})",
            fresh.len()
        );
        assert!(
            fresh
                .iter()
                .any(|l| l.verdict == Err(gate::Refusal::NotHttps)),
            "plain HTTP was not refused"
        );
        assert!(
            fresh
                .iter()
                .any(|l| l.verdict == Err(gate::Refusal::HiddenNetwork)),
            "onion or i2p was not refused"
        );
        assert!(
            fresh.iter().any(|l| {
                l.verdict.is_ok() && l.host.as_deref() == Some("frihart-test.invalid")
            }),
            "the special-use name did not reach the gate as an allowed https load"
        );
        assert!(
            fresh
                .iter()
                .filter(|l| l.verdict.is_ok())
                .all(|l| l.user_agent != gate::UaCheck::Foreign),
            "an allowed load carried a foreign user agent"
        );
        assert!(
            fresh.iter().filter(|l| l.verdict.is_ok()).all(|l| {
                !l.header_names
                    .iter()
                    .any(|n| n.eq_ignore_ascii_case("cookie"))
            }),
            "an allowed load carried a cookie"
        );
        assert_eq!(e.gate_audit(), Ok(()));
        assert!(
            e.gate_counts().1 > gate_refused_mid,
            "the leak page did not refuse anything"
        );
    }
}
