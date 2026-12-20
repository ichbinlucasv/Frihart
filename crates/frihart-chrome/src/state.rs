//! Browser session state: tabs, URL bar, navigation.

use frihart_autofill::Identity;
use frihart_blocker::FilterEngine;
use frihart_config::ClearnetDns;
use frihart_content::{
    Block, Document, FetchRequest, InternalPage, PageItem, PrefToggle, SessionHistory, fetch, load,
};
use frihart_core::{
    CircuitKind, ContainerId, IsolationKey, TabId, WindowId, display_url, looks_like_destination,
    parse_user_input,
};
use frihart_engine::{EngineKind, TabMode, TabNetwork, default_tab_mode, select_engine};
use frihart_engine_servo::ServoEngine;
use frihart_gfx::DisplayList;
use frihart_ipc::Supervisor;
use frihart_net::{CookieJar, FetchMode, RustlsClient, SharedClearnetDns, SiteCookieJars};
use frihart_pipeline::LayoutJob;
use frihart_profile::Profile;
use frihart_search::{by_id, primary, resolve};
use url::Url;

/// How this tab talks to the network.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Circuit {
    Direct,
    Private,
    Tor,
    I2p,
}

impl Circuit {
    pub fn label(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Private => "private",
            Self::Tor => "tor",
            Self::I2p => "i2p",
        }
    }

    pub fn kind(self) -> CircuitKind {
        match self {
            Self::Direct | Self::Private => CircuitKind::Direct,
            Self::Tor => CircuitKind::Tor,
            Self::I2p => CircuitKind::I2p,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Hit {
    Tab(usize),
    CloseTab(usize),
    NewTab,
    Back,
    Forward,
    Reload,
    UrlBar,
    PrivacyBadge,
    /// Background of the open shields panel (swallows clicks; no action).
    ShieldsPanel,
    /// Per-site JavaScript override row in the shields panel (Campaign S M4).
    ShieldsSiteJs,
    ContainerBadge,
    FindBar,
    ContentLink(String),
    ContentToggle(PrefToggle),
    Field(usize),
    Autofill,
    PassLaunch,
}

pub struct Tab {
    /// Stable id for the future process model. Unused in the single-process chrome.
    #[allow(dead_code)]
    pub id: TabId,
    pub session: SessionHistory,
    pub document: Document,
    pub scroll_y: f32,
    pub container: ContainerId,
    pub circuit: Circuit,
    /// Reader (own engine) or Compat (Servo on clearnet when built).
    pub mode: TabMode,
    /// The user picked `mode` by hand (Shift+E). While false, each clearnet
    /// navigation re-applies the M5 default for the new site.
    pub mode_pinned: bool,
    pub frame: Option<DisplayList>,
    pub frame_w: f32,
    pub sandboxed: bool,
}

impl Tab {
    pub fn title(&self) -> String {
        let raw = self.document.title();
        if raw.is_empty() {
            "New tab".into()
        } else {
            raw.to_string()
        }
    }

    pub fn url(&self) -> Url {
        self.session.current().url.clone()
    }

    pub fn url_display(&self) -> String {
        display_url(&self.url())
    }
}

pub struct Browser {
    /// Stable id for the future multi-window chrome.
    #[allow(dead_code)]
    pub window_id: WindowId,
    pub profile: Profile,
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub url_focused: bool,
    pub url_text: String,
    pub url_cursor: usize,
    pub hover: Option<Hit>,
    pub cursor: (f64, f64),
    pub status: String,
    pub find_open: bool,
    /// Shields side panel, toggled by the privacy dot (display only).
    pub shields_open: bool,
    pub find_focused: bool,
    pub find_text: String,
    pub find_status: String,
    client: RustlsClient,
    jar: CookieJar,
    /// Per-site jars for Compat clearnet tabs (Campaign S M3); never shared with Reader/Tor.
    compat_jars: SiteCookieJars,
    /// Servo Compat engine (no-op / Unavailable unless built with `servo`).
    servo: ServoEngine,
    blocker: FilterEngine,
    pub field_focus: Option<usize>,
    identity: Identity,
    pub supervisor: Supervisor,
    workers: crate::worker::WorkerPool,
    /// Cached read-only ControlPort bridge check for `tor.require_bridges`.
    bridge_gate: frihart_net::tor_control::BridgeGate,
    /// Cached loopback SOCKS probe for Tor tabs.
    tor_socks: frihart_net::SocksGate,
    /// Cached loopback SOCKS probe for I2P tabs.
    i2p_socks: frihart_net::SocksGate,
    /// Already-open Tor tabs are held because bridges or SOCKS dropped.
    tor_held: bool,
    /// Already-open I2P tabs are held because the router SOCKS dropped.
    i2p_held: bool,
}

impl Browser {
    pub fn new(mut profile: Profile, initial: Option<String>, tor: bool, i2p: bool) -> Self {
        let start = initial.unwrap_or_else(|| {
            if profile.prefs().general.welcome_seen {
                profile.prefs().general.homepage.clone()
            } else {
                "about:welcome".into()
            }
        });
        let mut tab = open_tab(&mut profile, &start);
        if i2p {
            tab.circuit = Circuit::I2p;
            tab.mode = TabMode::Reader;
        } else if tor {
            tab.circuit = Circuit::Tor;
            tab.mode = TabMode::Reader;
        } else if profile.is_ephemeral() {
            tab.circuit = Circuit::Private;
        }
        let url_text = tab.url_display();
        let identity = Identity::load(&profile.root().join("autofill.toml")).unwrap_or_default();
        let enabled = profile.prefs().privacy.blocker;
        let dns = SharedClearnetDns::new(ClearnetDns::from_prefs(profile.prefs()));
        let mut servo = ServoEngine::default();
        servo.share_dns(dns.clone());
        let client = RustlsClient::sharing_plan(dns);
        let jar = if profile.is_ephemeral() || !profile.prefs().privacy.persist_cookies {
            CookieJar::default()
        } else {
            CookieJar::load(&profile.root().join("cookies.json")).unwrap_or_default()
        };
        Self {
            window_id: WindowId::new(),
            profile,
            tabs: vec![tab],
            active: 0,
            url_focused: false,
            url_text,
            url_cursor: 0,
            hover: None,
            cursor: (0.0, 0.0),
            status: String::new(),
            find_open: false,
            shields_open: false,
            find_focused: false,
            find_text: String::new(),
            find_status: String::new(),
            client,
            jar,
            compat_jars: SiteCookieJars::default(),
            servo,
            blocker: FilterEngine::new(enabled),
            field_focus: None,
            identity,
            supervisor: Supervisor::default(),
            workers: crate::worker::WorkerPool::default(),
            bridge_gate: frihart_net::tor_control::BridgeGate::new(),
            tor_socks: frihart_net::SocksGate::new(),
            i2p_socks: frihart_net::SocksGate::new(),
            tor_held: false,
            i2p_held: false,
        }
    }

    pub fn active_tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    pub fn active_tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    pub fn is_private(&self) -> bool {
        self.profile.is_ephemeral()
    }

    pub fn new_tab(&mut self) {
        let url = self.profile.prefs().general.new_tab_url.clone();
        let container = self.active_tab().container;
        let circuit = self.active_tab().circuit;
        let mut tab = open_tab(&mut self.profile, &url);
        let mode = self.active_tab().mode;
        tab.container = container;
        tab.circuit = match circuit {
            Circuit::Tor => Circuit::Tor,
            Circuit::I2p => Circuit::I2p,
            Circuit::Private => Circuit::Private,
            Circuit::Direct => Circuit::Direct,
        };
        // Tor/I2P never run Compat/Servo (fail closed).
        tab.mode = match tab.circuit {
            Circuit::Tor | Circuit::I2p => TabMode::Reader,
            _ => mode,
        };
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
        self.sync_url_bar();
        self.url_focused = false;
        self.status.clear();
    }

    pub fn close_tab(&mut self, index: usize) -> bool {
        if self.tabs.len() == 1 {
            return true;
        }
        if index >= self.tabs.len() {
            return false;
        }
        self.tabs.remove(index);
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len() - 1;
        } else if self.active > index {
            self.active -= 1;
        }
        self.sync_url_bar();
        self.reap_workers();
        false
    }

    fn reap_workers(&mut self) {
        let keep: Vec<IsolationKey> = self
            .tabs
            .iter()
            .map(|t| IsolationKey::from_url_on(&t.url(), t.container, t.circuit.kind()))
            .collect();
        self.workers.retain_keys(&keep);
    }

    pub fn activate(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active = index;
            self.sync_url_bar();
            self.url_focused = false;
        }
    }

    pub fn cycle(&mut self, backward: bool) {
        if self.tabs.is_empty() {
            return;
        }
        let n = self.tabs.len();
        self.active = if backward {
            (self.active + n - 1) % n
        } else {
            (self.active + 1) % n
        };
        self.sync_url_bar();
        self.url_focused = false;
    }

    pub fn focus_url(&mut self) {
        self.sync_url_bar();
        self.url_cursor = self.url_text.len();
        self.url_focused = true;
        self.status.clear();
    }

    pub fn blur_url(&mut self) {
        self.url_focused = false;
        self.sync_url_bar();
    }

    pub fn sync_url_bar(&mut self) {
        self.url_text = self.active_tab().url_display();
        self.url_cursor = self.url_text.len();
    }

    pub fn insert_url_text(&mut self, text: &str) {
        let insert_at = self.url_cursor.min(self.url_text.len());
        self.url_text.insert_str(insert_at, text);
        self.url_cursor = insert_at + text.len();
    }

    pub fn backspace_url(&mut self) {
        if self.url_cursor == 0 {
            return;
        }
        let prev = self.url_text[..self.url_cursor]
            .char_indices()
            .next_back()
            .map(|(i, _)| i)
            .unwrap_or(0);
        self.url_text.replace_range(prev..self.url_cursor, "");
        self.url_cursor = prev;
    }

    pub fn delete_url(&mut self) {
        if self.url_cursor >= self.url_text.len() {
            return;
        }
        let next = self.url_text[self.url_cursor..]
            .chars()
            .next()
            .map(|c| self.url_cursor + c.len_utf8())
            .unwrap_or(self.url_cursor);
        self.url_text.replace_range(self.url_cursor..next, "");
    }

    pub fn move_url_cursor(&mut self, delta: i32) {
        if delta < 0 {
            let left = self.url_text[..self.url_cursor]
                .char_indices()
                .next_back()
                .map(|(i, _)| i)
                .unwrap_or(0);
            self.url_cursor = left;
        } else {
            let right = self.url_text[self.url_cursor..]
                .chars()
                .next()
                .map(|c| self.url_cursor + c.len_utf8())
                .unwrap_or(self.url_text.len());
            self.url_cursor = right;
        }
    }

    pub fn commit_url(&mut self) {
        let raw = self.url_text.clone();
        if !looks_like_destination(&raw) {
            self.search(&raw);
            self.url_focused = false;
            return;
        }
        match parse_user_input(&raw) {
            Ok(url) => self.navigate(url),
            Err(_) => self.status = "err".into(),
        }
        self.url_focused = false;
    }

    pub fn search(&mut self, query: &str) {
        let id = if !self.profile.prefs().general.search_url.is_empty() {
            None
        } else {
            Some(self.profile.prefs().search.primary.clone())
        };
        let url = if let Some(ref override_url) = {
            let custom = self.profile.prefs().general.search_url.clone();
            if custom.is_empty() {
                None
            } else {
                Some(custom.replace("{q}", query).replace("%s", query))
            }
        } {
            parse_user_input(override_url).ok()
        } else {
            let engine = id.as_deref().and_then(by_id).unwrap_or_else(primary);
            if engine.id == "searxng" {
                let t = self.profile.prefs().search.searxng.clone();
                if t.is_empty() {
                    parse_user_input("about:search").ok()
                } else {
                    parse_user_input(&t.replace("{q}", query).replace("%s", query)).ok()
                }
            } else {
                resolve(engine, query)
            }
        };
        match url {
            Some(url) => {
                self.status.clear();
                self.navigate(url);
            }
            None => self.status = "err".into(),
        }
    }

    pub fn new_tor_tab(&mut self) {
        let url = self.profile.prefs().general.new_tab_url.clone();
        let container = self.active_tab().container;
        let mut tab = open_tab(&mut self.profile, &url);
        tab.container = container;
        tab.circuit = Circuit::Tor;
        tab.mode = TabMode::Reader;
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
        self.sync_url_bar();
        self.url_focused = false;
        self.status = "tor".into();
    }

    pub fn new_i2p_tab(&mut self) {
        let url = self.profile.prefs().general.new_tab_url.clone();
        let container = self.active_tab().container;
        let mut tab = open_tab(&mut self.profile, &url);
        tab.container = container;
        tab.circuit = Circuit::I2p;
        tab.mode = TabMode::Reader;
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
        self.sync_url_bar();
        self.url_focused = false;
        self.status = "i2p".into();
    }

    pub fn cycle_container(&mut self) {
        if !self.profile.prefs().privacy.containers {
            self.status = "off".into();
            return;
        }
        let next = self.profile.containers().cycle(self.active_tab().container);
        self.active_tab_mut().container = next;
        let name = self
            .profile
            .container(next)
            .map(|c| c.name.clone())
            .unwrap_or_else(|| next.slug().to_string());
        self.status = name;
    }

    pub fn assign_container(&mut self, slug: &str) {
        if let Some(id) = ContainerId::from_slug(slug) {
            self.active_tab_mut().container = id;
            self.status = id.slug().into();
        }
    }

    pub fn remove_bookmark(&mut self, url: &str) {
        if self.profile.bookmarks_mut().remove_url(url) {
            let _ = self.profile.save_bookmarks();
        }
        self.status.clear();
        if self
            .active_tab()
            .url_display()
            .starts_with("about:bookmarks")
        {
            self.reload();
        }
    }

    pub fn bookmark_current(&mut self) {
        let url = self.active_tab().url_display();
        let title = self.active_tab().title();
        self.profile.bookmarks_mut().add(title, url);
        if self.profile.save_bookmarks().is_err() {
            self.status = "err".into();
            return;
        }
        self.status.clear();
    }

    pub fn open_find(&mut self) {
        self.find_open = true;
        self.find_focused = true;
        self.url_focused = false;
        self.status.clear();
    }

    pub fn close_find(&mut self) {
        self.find_open = false;
        self.find_focused = false;
        self.find_status.clear();
    }

    pub fn insert_find_text(&mut self, text: &str) {
        self.find_text.push_str(text);
        self.run_find();
    }

    pub fn backspace_find(&mut self) {
        self.find_text.pop();
        self.run_find();
    }

    pub fn run_find(&mut self) {
        if self.find_text.is_empty() {
            self.find_status.clear();
            return;
        }
        let needle = self.find_text.clone();
        if let Some(frame) = &self.active_tab().frame
            && let Some(hit) = frame.find(&needle)
        {
            self.find_status = "ok".into();
            self.active_tab_mut().scroll_y = hit.y.max(0.0);
            return;
        }
        let hay = self.active_tab().document.searchable_text();
        let needle_l = needle.to_ascii_lowercase();
        let hay_l = hay.to_ascii_lowercase();
        if let Some(pos) = hay_l.find(&needle_l) {
            self.find_status = "ok".into();
            self.active_tab_mut().scroll_y = (pos as f32 * 0.15).min(2000.0);
        } else {
            self.find_status = "none".into();
        }
    }

    /// Layout HTML in a sandboxed worker when possible. Safe to call often.
    /// Compat clearnet tabs use Servo when the `servo` feature is built in
    /// (Campaign S M2); Tor/I2P and Reader always use the own engine.
    pub fn prepare_frame(&mut self, width: f32) {
        let width = width.max(80.0);
        let extra = self.profile.user_css();
        let html = match &self.active_tab().document {
            Document::Page(page) if !page.html.is_empty() => page.html.clone(),
            _ => {
                let tab = self.active_tab_mut();
                tab.frame = None;
                tab.sandboxed = false;
                return;
            }
        };
        let tab = self.active_tab();
        if tab.frame.is_some() && (tab.frame_w - width).abs() < 8.0 {
            return;
        }
        let net = match tab.circuit {
            Circuit::Tor => TabNetwork::Tor,
            Circuit::I2p => TabNetwork::I2p,
            Circuit::Direct | Circuit::Private => TabNetwork::Clearnet,
        };
        let kind = select_engine(net, tab.mode, frihart_engine_servo::AVAILABLE);
        if kind == EngineKind::Servo {
            let js = self.site_js_allowed();
            let host = self.active_host();
            let container = self.active_tab().container.0;
            match self.servo.render_html_for_site(
                &html,
                width,
                js,
                &host,
                container,
                &mut self.compat_jars,
            ) {
                Ok(rendered) => {
                    let tab = self.active_tab_mut();
                    tab.frame = Some(rendered.display);
                    tab.frame_w = width;
                    tab.sandboxed = false;
                    return;
                }
                Err(_) => {
                    // Fall back to the own engine rather than leave a blank pane.
                }
            }
        }
        let tab = self.active_tab();
        let key = IsolationKey::from_url_on(&tab.url(), tab.container, tab.circuit.kind());
        let out = self.workers.layout(
            key,
            &LayoutJob {
                html,
                extra_css: extra,
                viewport_w: width,
            },
        );
        let tab = self.active_tab_mut();
        tab.frame = Some(out.display);
        tab.frame_w = width;
        tab.sandboxed = out.sandboxed;
    }

    /// First-party host of the active tab, if any (empty for about:).
    pub fn active_host(&self) -> String {
        self.active_tab()
            .url()
            .host_str()
            .unwrap_or("")
            .to_ascii_lowercase()
    }

    /// Effective JS allow for the active tab's host (override or global).
    /// Tor/I2P are always false — Servo never runs on those circuits.
    pub fn site_js_allowed(&self) -> bool {
        let circuit = self.active_tab().circuit;
        if matches!(circuit, Circuit::Tor | Circuit::I2p) {
            return false;
        }
        let host = self.active_host();
        if host.is_empty() {
            return false;
        }
        let global = self.profile.prefs().privacy.javascript;
        self.profile.site_js().allowed(&host, global)
    }

    /// Toggle per-site JS for the active clearnet host. Tor/I2P refuse.
    pub fn toggle_site_js(&mut self) {
        let circuit = self.active_tab().circuit;
        if matches!(circuit, Circuit::Tor | Circuit::I2p) {
            self.status = "js locked off on tor/i2p".into();
            return;
        }
        let host = self.active_host();
        if host.is_empty() {
            self.status = "no site host".into();
            return;
        }
        let global = self.profile.prefs().privacy.javascript;
        let next = self.profile.site_js_mut().toggle(&host, global);
        if self.profile.save_site_js().is_err() {
            self.status = "err".into();
            return;
        }
        self.active_tab_mut().frame = None;
        let mode = self.active_tab().mode;
        self.status = if next {
            if mode == TabMode::Compat && frihart_engine_servo::AVAILABLE {
                format!("js on for {host} (compat)")
            } else if mode == TabMode::Compat {
                format!("js on for {host} (needs servo build)")
            } else {
                format!("js on for {host} (needs Compat / Boa)")
            }
        } else {
            format!("js off for {host}")
        };
        self.prepare_frame(self.active_tab().frame_w.max(960.0));
    }

    /// Cycle Reader ↔ Compat on the active clearnet tab (Campaign S M2).
    /// Tor/I2P tabs are forced to Reader; Servo is never offered there.
    pub fn cycle_engine_mode(&mut self) {
        let circuit = self.active_tab().circuit;
        if matches!(circuit, Circuit::Tor | Circuit::I2p) {
            self.active_tab_mut().mode = TabMode::Reader;
            self.status = "reader (tor/i2p)".into();
            return;
        }
        let next = match self.active_tab().mode {
            TabMode::Reader => TabMode::Compat,
            TabMode::Compat => TabMode::Reader,
        };
        self.active_tab_mut().mode = next;
        self.active_tab_mut().mode_pinned = true;
        self.active_tab_mut().frame = None;
        self.status = match next {
            TabMode::Compat => {
                if frihart_engine_servo::AVAILABLE {
                    "compat (servo)".into()
                } else {
                    "compat (servo not in this build)".into()
                }
            }
            TabMode::Reader => "reader".into(),
        };
        self.prepare_frame(self.active_tab().frame_w.max(960.0));
    }

    pub fn navigate(&mut self, url: Url) {
        let url = if (url.scheme() == "https" || url.scheme() == "http")
            && self.profile.prefs().privacy.strip_tracking
        {
            frihart_net::strip_tracking(&url)
        } else {
            url
        };
        if url.scheme() == "frihart" {
            let spec = url.as_str().trim_start_matches("frihart:");
            if let Some(slug) = spec.strip_prefix("container/") {
                self.assign_container(slug);
                return;
            }
            if spec == "wipe-history" || spec == "wipe" {
                self.wipe();
                return;
            }
            if spec == "reset" {
                self.reset_profile();
                return;
            }
            if spec == "shred" {
                self.shred();
                return;
            }
            if let Some(name) = spec.strip_prefix("profile-new/") {
                self.create_profile(name);
                return;
            }
            if let Some(name) = spec.strip_prefix("profile/") {
                self.switch_profile(name);
                return;
            }
            if spec == "pass" || spec.starts_with("pass/") {
                let id = spec.strip_prefix("pass/").unwrap_or("");
                self.launch_pass(id);
                return;
            }
            if let Some(id) = spec.strip_prefix("stack/") {
                self.launch_stack(id);
                return;
            }
            if let Some(target) = spec.strip_prefix("unbookmark/") {
                self.remove_bookmark(target);
                return;
            }
        }
        self.apply_default_mode(&url);
        let doc = self.open_url(&url);
        let title = doc.title().to_string();
        let container = self.active_tab().container;
        let key = IsolationKey::from_url_on(&url, container, self.active_tab().circuit.kind());
        if self.active_tab().circuit == Circuit::Direct {
            let _ = self.profile.record_visit(url.as_str(), &title);
        }
        {
            let tab = self.active_tab_mut();
            tab.session.push(url, title);
            tab.document = doc;
            tab.scroll_y = 0.0;
            tab.frame = None;
            tab.sandboxed = false;
        }
        self.sync_url_bar();
        self.persist_jar();
        self.field_focus = None;
        let _ = self.supervisor.slot_for(key);
        self.prepare_frame(self.active_tab().frame_w.max(960.0));
        self.status.clear();
    }

    /// Campaign S M5: an unpinned clearnet tab takes the default mode for
    /// the site it is about to open. Tor/I2P tabs stay Reader.
    fn apply_default_mode(&mut self, url: &Url) {
        let compat_default = self.profile.prefs().content.compat_default;
        let tab = self.active_tab_mut();
        if matches!(tab.circuit, Circuit::Tor | Circuit::I2p) {
            tab.mode = TabMode::Reader;
            return;
        }
        if tab.mode_pinned {
            return;
        }
        tab.mode = default_tab_mode(
            TabNetwork::Clearnet,
            compat_default,
            frihart_engine_servo::AVAILABLE,
            frihart_content::is_claimed_url(url),
        );
    }

    pub fn reload(&mut self) {
        let url = self.active_tab().url();
        let doc = self.open_url(&url);
        let title = doc.title().to_string();
        {
            let tab = self.active_tab_mut();
            tab.session.update_title(&title);
            tab.document = doc;
            tab.frame = None;
            tab.sandboxed = false;
        }
        self.sync_url_bar();
        self.persist_jar();
        self.prepare_frame(self.active_tab().frame_w.max(960.0));
        self.status.clear();
    }

    /// True when a Tor or I2P tab is open, so the chrome should keep polling.
    pub fn wants_hidden_circuit_poll(&self) -> bool {
        self.tabs
            .iter()
            .any(|tab| matches!(tab.circuit, Circuit::Tor | Circuit::I2p))
    }

    /// Recheck Tor bridges / SOCKS and I2P SOCKS. Holds already-open
    /// hidden-network tabs when the circuit drops. Returns true if a tab
    /// document changed.
    pub fn poll_hidden_circuits(&mut self) -> bool {
        let mut changed = false;
        if self.tabs.iter().any(|tab| tab.circuit == Circuit::Tor) {
            let tor = self.profile.prefs().tor.clone();
            let socks_ok = self
                .tor_socks
                .check(&tor.socks_host, tor.socks_port)
                .is_ok();
            let bridges_ok = self
                .bridge_gate
                .check(tor.require_bridges, &tor.socks_host, tor.control_port)
                .is_ok();
            let hold = !socks_ok || !bridges_ok;
            if hold != self.tor_held {
                self.tor_held = hold;
                changed = true;
            }
            if hold {
                let (title, subtitle, detail) = if !bridges_ok && tor.require_bridges {
                    (
                        "Bridges lost",
                        "Tor no longer reports bridges active.",
                        "tor.require_bridges is on. This Tor tab stopped. No clearnet fallback. Reload once Tor reports bridges active again.",
                    )
                } else {
                    (
                        "Tor down",
                        "Tor SOCKS is not reachable.",
                        "This Tor tab stopped. No clearnet fallback. Start the system tor daemon, then reload.",
                    )
                };
                changed |= self.hold_circuit_tabs(Circuit::Tor, title, subtitle, detail);
            }
        } else if self.tor_held {
            self.tor_held = false;
        }

        if self.tabs.iter().any(|tab| tab.circuit == Circuit::I2p) {
            let i2p = self.profile.prefs().i2p.clone();
            let hold = self
                .i2p_socks
                .check(&i2p.socks_host, i2p.socks_port)
                .is_err();
            if hold != self.i2p_held {
                self.i2p_held = hold;
                changed = true;
            }
            if hold {
                changed |= self.hold_circuit_tabs(
                    Circuit::I2p,
                    "I2P down",
                    "I2P SOCKS is not reachable.",
                    "This I2P tab stopped. No clearnet fallback. Start the system i2pd or I2P daemon, then reload.",
                );
            }
        } else if self.i2p_held {
            self.i2p_held = false;
        }
        changed
    }

    /// Status-bar note when the active hidden-network tab is held.
    pub fn hidden_circuit_hold_note(&self) -> Option<&'static str> {
        match self.active_tab().circuit {
            Circuit::Tor if self.tor_held => Some("held"),
            Circuit::I2p if self.i2p_held => Some("held"),
            _ => None,
        }
    }

    fn hold_circuit_tabs(
        &mut self,
        circuit: Circuit,
        title: &str,
        subtitle: &str,
        detail: &str,
    ) -> bool {
        let mut changed = false;
        for tab in &mut self.tabs {
            if tab.circuit != circuit {
                continue;
            }
            if tab.url().scheme() == "about" {
                continue;
            }
            if tab.document.title() == title {
                continue;
            }
            let url = tab.url();
            let help = if circuit == Circuit::Tor {
                "about:bridges"
            } else {
                "about:i2p"
            };
            tab.document = Document::internal(InternalPage {
                title: title.into(),
                url: url.clone(),
                blocks: vec![
                    Block::Hero {
                        title: title.into(),
                        subtitle: subtitle.into(),
                    },
                    Block::Paragraph(detail.into()),
                    Block::Link {
                        label: help.into(),
                        href: help.into(),
                    },
                ],
            });
            tab.session.update_title(title);
            tab.frame = None;
            tab.sandboxed = false;
            changed = true;
        }
        if changed && self.active_tab().circuit == circuit {
            self.status = title.to_ascii_lowercase();
            self.prepare_frame(self.active_tab().frame_w.max(960.0));
        }
        changed
    }

    fn open_url(&mut self, url: &Url) -> Document {
        let cleaned = if url.scheme() == "https" || url.scheme() == "http" {
            frihart_net::strip_tracking(url)
        } else {
            url.clone()
        };
        let (target, _view_source) = strip_view_source(&cleaned);
        if target.scheme() == "about" {
            return load(&target, &self.profile);
        }
        let mode = match self.active_tab().circuit {
            Circuit::Tor => {
                let tor = &self.profile.prefs().tor;
                // Fail-closed: when require_bridges is on, refuse until a live
                // read-only ControlPort check reports Active (cached briefly).
                // Unreachable ControlPort or failed SAFECOOKIE proof refuses.
                if let Err(why) =
                    self.bridge_gate
                        .check(tor.require_bridges, &tor.socks_host, tor.control_port)
                {
                    return Document::internal(InternalPage {
                        title: "Bridges required".into(),
                        url: target.clone(),
                        blocks: vec![
                            Block::Hero {
                                title: "Tor tab held".into(),
                                subtitle: why,
                            },
                            Block::Paragraph(format!(
                                "tor.require_bridges is on. Frihart will not fetch over Tor until Tor's ControlPort ({}:{}) reports bridges active. Reload once Tor has bootstrapped over your bridges, or turn the switch off on about:bridges.",
                                tor.socks_host, tor.control_port
                            )),
                            Block::Link {
                                label: "about:bridges".into(),
                                href: "about:bridges".into(),
                            },
                        ],
                    });
                }
                if let Err(why) = self.tor_socks.check(&tor.socks_host, tor.socks_port) {
                    return Document::internal(InternalPage {
                        title: "Tor down".into(),
                        url: target.clone(),
                        blocks: vec![
                            Block::Hero {
                                title: "Tor tab held".into(),
                                subtitle: why.message().into(),
                            },
                            Block::Paragraph(format!(
                                "The Tor SOCKS port ({}:{}) is not reachable. Frihart will not fetch, and it will not fall back to clearnet. Start the system tor daemon, then reload.",
                                tor.socks_host, tor.socks_port
                            )),
                            Block::Link {
                                label: "about:tor".into(),
                                href: "about:tor".into(),
                            },
                        ],
                    });
                }
                FetchMode::Tor {
                    socks: format!("{}:{}", tor.socks_host, tor.socks_port),
                }
            }
            Circuit::I2p => {
                let i2p = &self.profile.prefs().i2p;
                if let Err(why) = self.i2p_socks.check(&i2p.socks_host, i2p.socks_port) {
                    return Document::internal(InternalPage {
                        title: "I2P down".into(),
                        url: target.clone(),
                        blocks: vec![
                            Block::Hero {
                                title: "I2P tab held".into(),
                                subtitle: why.message().into(),
                            },
                            Block::Paragraph(format!(
                                "The I2P SOCKS port ({}:{}) is not reachable. Frihart will not fetch, and it will not fall back to clearnet. Start the system i2pd or I2P daemon, then reload.",
                                i2p.socks_host, i2p.socks_port
                            )),
                            Block::Link {
                                label: "about:i2p".into(),
                                href: "about:i2p".into(),
                            },
                        ],
                    });
                }
                FetchMode::I2p {
                    socks: format!("{}:{}", i2p.socks_host, i2p.socks_port),
                }
            }
            _ => FetchMode::Direct,
        };
        let container = self.active_tab().container;
        // The tab still shows the page being left. That host is the
        // SameSite initiator. An about: page has none.
        let initiator = self.active_tab().url().host_str().map(str::to_string);
        let use_compat_jar = self.active_tab().mode == TabMode::Compat
            && matches!(
                self.active_tab().circuit,
                Circuit::Direct | Circuit::Private
            );
        if use_compat_jar {
            let host = target.host_str().unwrap_or("").to_string();
            // A public suffix, an IP, or a hidden-network name gets no
            // jar. The fetch still runs, against a jar that is dropped,
            // so it cannot read or write another site's cookies.
            if let Some(jar) = self.compat_jars.for_site_mut(&host) {
                fetch(FetchRequest {
                    url: &target,
                    profile: &self.profile,
                    client: &self.client,
                    jar,
                    blocker: &self.blocker,
                    container,
                    mode,
                    initiator: initiator.as_deref(),
                })
            } else {
                let mut discarded = CookieJar::default();
                fetch(FetchRequest {
                    url: &target,
                    profile: &self.profile,
                    client: &self.client,
                    jar: &mut discarded,
                    blocker: &self.blocker,
                    container,
                    mode,
                    initiator: initiator.as_deref(),
                })
            }
        } else {
            fetch(FetchRequest {
                url: &target,
                profile: &self.profile,
                client: &self.client,
                jar: &mut self.jar,
                blocker: &self.blocker,
                container,
                mode,
                initiator: initiator.as_deref(),
            })
        }
    }

    pub fn wipe(&mut self) {
        self.jar.clear();
        self.compat_jars.clear();
        self.client.clear_cache();
        let _ = self.profile.wipe_session();
        self.persist_jar();
        self.workers.drop_all();
        self.reset_tabs();
        self.status = "wiped".into();
    }

    pub fn reset_profile(&mut self) {
        self.jar.clear();
        self.compat_jars.clear();
        self.client.clear_cache();
        let _ = self.profile.reset_like_new();
        self.blocker = FilterEngine::new(self.profile.prefs().privacy.blocker);
        self.persist_jar();
        self.reset_tabs();
        self.status = "reset".into();
    }

    pub fn shred(&mut self) {
        self.jar.clear();
        self.compat_jars.clear();
        self.client.clear_cache();
        let _ = self.profile.shred();
        self.workers.drop_all();
        self.reset_tabs();
        self.status = "shredded".into();
    }

    pub fn switch_profile(&mut self, name: &str) {
        if self.profile.is_ephemeral() {
            return;
        }
        let _ = self.profile.save_prefs();
        let _ = self.profile.save_bookmarks();
        self.persist_jar();
        let Ok(profile) = Profile::open_named(name) else {
            self.status = "err".into();
            return;
        };
        self.replace_profile(profile);
        self.status.clear();
    }

    pub fn create_profile(&mut self, name: &str) {
        if self.profile.is_ephemeral() {
            return;
        }
        let slug = frihart_profile::sanitize_name(name);
        let _ = Profile::open_named(&slug);
        self.switch_profile(&slug);
    }

    fn replace_profile(&mut self, profile: Profile) {
        // Compat cookies are not in cookies.json. Drop them with the
        // profile they belonged to, or the next profile would inherit them.
        self.compat_jars.clear();
        let persist = !profile.is_ephemeral() && profile.prefs().privacy.persist_cookies;
        let enabled = profile.prefs().privacy.blocker;
        let jar = if persist {
            CookieJar::load(&profile.root().join("cookies.json")).unwrap_or_default()
        } else {
            CookieJar::default()
        };
        self.profile = profile;
        self.jar = jar;
        self.client.clear_cache();
        self.blocker = FilterEngine::new(enabled);
        self.identity =
            Identity::load(&self.profile.root().join("autofill.toml")).unwrap_or_default();
        self.field_focus = None;
        self.supervisor = Supervisor::default();
        self.workers.drop_all();
        self.reset_tabs();
    }

    fn reset_tabs(&mut self) {
        let home = parse_user_input("about:home")
            .unwrap_or_else(|_| Url::parse("about:home").expect("about:home"));
        let doc = load(&home, &self.profile);
        let title = doc.title().to_string();
        self.tabs.truncate(1);
        self.active = 0;
        {
            let tab = self.active_tab_mut();
            tab.session = SessionHistory::new(home, title);
            tab.document = doc;
            tab.scroll_y = 0.0;
            tab.frame = None;
            tab.sandboxed = false;
        }
        self.sync_url_bar();
    }

    pub fn launch_pass(&mut self, id: &str) {
        let wanted = if id.is_empty() {
            self.profile.prefs().pass.manager.as_str()
        } else {
            id
        };
        let found = frihart_platform::detect_pass_managers();
        let target = found
            .iter()
            .find(|m| m.id == wanted)
            .or_else(|| found.first());
        if let Some(mgr) = target {
            let _ = frihart_platform::launch_local(&mgr.path);
        }
        self.status.clear();
    }

    pub fn launch_stack(&mut self, id: &str) {
        let found = frihart_platform::detect_community_stack();
        let Some(tool) = found.iter().find(|t| t.id == id) else {
            self.status = "not found".into();
            return;
        };
        if !tool.launchable {
            self.status = "not a launcher".into();
            return;
        }
        if let Some(path) = &tool.path {
            let _ = frihart_platform::launch_local(path);
            self.status.clear();
        } else {
            self.status = format!("{} not on PATH", tool.name);
        }
    }

    pub fn focus_field(&mut self, index: usize) {
        self.field_focus = Some(index);
        self.url_focused = false;
        self.find_focused = false;
    }

    pub fn insert_field_text(&mut self, text: &str) {
        let Some(i) = self.field_focus else {
            return;
        };
        let Document::Page(page) = &mut self.active_tab_mut().document else {
            return;
        };
        if let Some(PageItem::Field { value, secret, .. }) = page.items.get_mut(i) {
            if *secret {
                return;
            }
            value.push_str(text);
        }
    }

    pub fn backspace_field(&mut self) {
        let Some(i) = self.field_focus else {
            return;
        };
        let Document::Page(page) = &mut self.active_tab_mut().document else {
            return;
        };
        if let Some(PageItem::Field { value, secret, .. }) = page.items.get_mut(i) {
            if *secret {
                return;
            }
            value.pop();
        }
    }

    pub fn submit_form(&mut self) {
        let Document::Page(page) = &self.active_tab().document else {
            return;
        };
        let mut fields = Vec::new();
        for item in &page.items {
            if let PageItem::Field {
                label,
                value,
                secret,
                ..
            } = item
            {
                fields.push(frihart_forms::Field {
                    name: label.clone(),
                    value: value.clone(),
                    secret: *secret,
                });
            }
        }
        let submit = frihart_forms::Submit {
            action: page.form_action.clone(),
            method: page.form_method.clone(),
            fields,
        };
        let Some(next) = submit.get_url(&page.url) else {
            return;
        };
        self.navigate(next);
    }

    pub fn autofill(&mut self) {
        if !self.profile.prefs().autofill.enabled {
            return;
        }
        let identity = self.identity.clone();
        let Document::Page(page) = &mut self.active_tab_mut().document else {
            return;
        };
        for item in &mut page.items {
            if let PageItem::Field {
                kind,
                value,
                secret,
                ..
            } = item
            {
                if *secret {
                    continue;
                }
                if let Some(v) = identity.value_for(*kind) {
                    *value = v.to_string();
                }
            }
        }
    }

    fn persist_jar(&self) {
        if self.profile.is_ephemeral() || !self.profile.prefs().privacy.persist_cookies {
            return;
        }
        let _ = self.jar.save(&self.profile.root().join("cookies.json"));
    }

    pub fn go_back(&mut self) {
        let url = {
            let tab = self.active_tab_mut();
            tab.session.set_scroll(tab.scroll_y);
            match tab.session.back() {
                Some(entry) => entry.url.clone(),
                None => {
                    self.status.clear();
                    return;
                }
            }
        };
        self.restore(&url);
    }

    pub fn go_forward(&mut self) {
        let url = {
            let tab = self.active_tab_mut();
            tab.session.set_scroll(tab.scroll_y);
            match tab.session.forward() {
                Some(entry) => entry.url.clone(),
                None => {
                    self.status.clear();
                    return;
                }
            }
        };
        self.restore(&url);
    }

    fn restore(&mut self, url: &Url) {
        let doc = self.open_url(url);
        let scroll = self.active_tab().session.current().scroll_y;
        let tab = self.active_tab_mut();
        tab.document = doc;
        tab.scroll_y = scroll;
        self.sync_url_bar();
        self.status.clear();
    }

    pub fn apply_toggle(&mut self, toggle: PrefToggle) {
        toggle.apply(self.profile.prefs_mut());
        if self.profile.save_prefs().is_err() {
            self.status = "err".into();
            return;
        }
        self.blocker = FilterEngine::new(self.profile.prefs().privacy.blocker);
        self.sync_dns();
        self.reload();
        self.status.clear();
    }

    fn sync_dns(&mut self) {
        let mode = self.profile.prefs().network.doh_mode.clone();
        let url = self.profile.prefs().network.doh_url.clone();
        let fallback = self.profile.prefs().network.dns_system_fallback;
        self.client
            .set_plan(ClearnetDns::from_prefs(self.profile.prefs()));
        self.servo.set_clearnet_dns(&mode, &url, fallback);
    }

    pub fn scroll(&mut self, delta: f32) {
        let tab = self.active_tab_mut();
        tab.scroll_y = (tab.scroll_y + delta).max(0.0);
    }
}

fn strip_view_source(url: &Url) -> (Url, bool) {
    if url.scheme() != "view-source" {
        return (url.clone(), false);
    }
    let inner = url.as_str().trim_start_matches("view-source:");
    match Url::parse(inner) {
        Ok(u) => (u, true),
        Err(_) => (url.clone(), true),
    }
}

fn open_tab(profile: &mut Profile, input: &str) -> Tab {
    let url =
        parse_user_input(input).unwrap_or_else(|_| Url::parse("about:home").expect("about:home"));
    let document = load(&url, profile);
    let title = document.title().to_string();
    let _ = profile.record_visit(url.as_str(), &title);
    // Clearnet by default; Tor/I2P callers force Reader after this.
    let mode = default_tab_mode(
        TabNetwork::Clearnet,
        profile.prefs().content.compat_default,
        frihart_engine_servo::AVAILABLE,
        frihart_content::is_claimed_url(&url),
    );
    Tab {
        id: TabId::new(),
        session: SessionHistory::new(url, title),
        document,
        scroll_y: 0.0,
        container: ContainerId::PERSONAL,
        circuit: Circuit::Direct,
        mode,
        mode_pinned: false,
        frame: None,
        frame_w: 0.0,
        sandboxed: false,
    }
}

#[cfg(test)]
mod m5_tests {
    use super::*;

    fn browser(compat_default: bool) -> Browser {
        let mut profile = Profile::ephemeral().expect("ephemeral profile");
        profile.prefs_mut().content.compat_default = compat_default;
        Browser::new(profile, Some("about:home".into()), false, false)
    }

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn compat_default_off_keeps_reader() {
        let mut b = browser(false);
        b.navigate(url("https://example.invalid/"));
        assert_eq!(b.active_tab().mode, TabMode::Reader);
    }

    #[test]
    fn compat_default_on_follows_servo_and_claims() {
        let mut b = browser(true);
        // Internal pages are claimed: Reader.
        assert_eq!(b.active_tab().mode, TabMode::Reader);
        b.navigate(url("https://example.invalid/"));
        let expect = if frihart_engine_servo::AVAILABLE {
            TabMode::Compat
        } else {
            TabMode::Reader
        };
        assert_eq!(b.active_tab().mode, expect);
        // A site the own engine claims goes back to Reader.
        b.navigate(url("https://www.openbsd.org/"));
        assert_eq!(b.active_tab().mode, TabMode::Reader);
    }

    #[test]
    fn hand_picked_mode_is_kept_and_tor_is_reader() {
        let mut b = browser(true);
        b.cycle_engine_mode();
        assert_eq!(b.active_tab().mode, TabMode::Compat);
        assert!(b.active_tab().mode_pinned);
        b.navigate(url("about:newtab"));
        assert_eq!(b.active_tab().mode, TabMode::Compat);
        b.new_tor_tab();
        b.navigate(url("about:home"));
        assert_eq!(b.active_tab().mode, TabMode::Reader);
    }
}

#[cfg(test)]
mod hidden_circuit_tests {
    use super::*;
    use frihart_content::Document;

    fn browser() -> Browser {
        let profile = Profile::ephemeral().expect("ephemeral profile");
        Browser::new(profile, Some("about:home".into()), false, false)
    }

    fn plant_network_document(b: &mut Browser, url: &str) {
        let url = Url::parse(url).unwrap();
        let tab = b.active_tab_mut();
        tab.session = SessionHistory::new(url.clone(), "planted");
        tab.document = Document::unavailable(url, "planted");
        tab.frame = None;
    }

    #[test]
    fn about_pages_on_tor_tabs_are_not_held() {
        let mut b = browser();
        b.new_tor_tab();
        b.navigate(Url::parse("about:bridges").unwrap());
        b.profile.prefs_mut().tor.require_bridges = true;
        b.profile.prefs_mut().tor.control_port = 1;
        b.profile.prefs_mut().tor.socks_port = 1;
        let _ = b.poll_hidden_circuits();
        assert_eq!(b.active_tab().url().scheme(), "about");
        assert_ne!(b.active_tab().document.title(), "Bridges lost");
        assert_ne!(b.active_tab().document.title(), "Tor down");
    }

    #[test]
    fn tor_tab_holds_when_socks_drops() {
        let mut b = browser();
        b.new_tor_tab();
        plant_network_document(&mut b, "https://example.com/");
        b.profile.prefs_mut().tor.socks_port = 1;
        b.tor_socks.invalidate();
        assert!(b.poll_hidden_circuits());
        assert_eq!(b.active_tab().document.title(), "Tor down");
        assert_eq!(b.active_tab().url().as_str(), "https://example.com/");
        assert!(b.tor_held);
        assert_eq!(b.hidden_circuit_hold_note(), Some("held"));
    }

    #[test]
    fn tor_tab_holds_when_required_bridges_are_gone() {
        let mut b = browser();
        b.new_tor_tab();
        plant_network_document(&mut b, "https://example.com/");
        // SOCKS probe would fail on a closed port and report Tor down
        // first. Point SOCKS at a listener so the bridge check is the
        // one that holds the tab.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let socks_port = listener.local_addr().unwrap().port();
        b.profile.prefs_mut().tor.socks_port = socks_port;
        b.profile.prefs_mut().tor.require_bridges = true;
        b.profile.prefs_mut().tor.control_port = 1;
        b.tor_socks.invalidate();
        b.bridge_gate.invalidate();
        assert!(b.poll_hidden_circuits());
        assert_eq!(b.active_tab().document.title(), "Bridges lost");
        drop(listener);
    }

    #[test]
    fn i2p_tab_holds_when_router_socks_drops() {
        let mut b = browser();
        b.new_i2p_tab();
        plant_network_document(&mut b, "https://example.i2p/");
        b.profile.prefs_mut().i2p.socks_port = 1;
        b.i2p_socks.invalidate();
        assert!(b.poll_hidden_circuits());
        assert_eq!(b.active_tab().document.title(), "I2P down");
        assert_eq!(b.active_tab().url().host_str(), Some("example.i2p"));
        assert!(b.i2p_held);
    }

    #[test]
    fn i2p_navigate_refuses_when_socks_is_down() {
        let mut b = browser();
        b.new_i2p_tab();
        b.profile.prefs_mut().i2p.socks_port = 1;
        b.i2p_socks.invalidate();
        b.navigate(Url::parse("https://example.i2p/").unwrap());
        assert_eq!(b.active_tab().document.title(), "I2P down");
    }

    #[test]
    fn clearnet_tabs_are_not_held_by_hidden_circuit_poll() {
        let mut b = browser();
        plant_network_document(&mut b, "https://example.com/");
        b.profile.prefs_mut().tor.socks_port = 1;
        b.profile.prefs_mut().i2p.socks_port = 1;
        assert!(!b.wants_hidden_circuit_poll());
        assert!(!b.poll_hidden_circuits());
        assert_eq!(b.active_tab().document.title(), "Unavailable");
    }

    #[test]
    fn onion_and_i2p_names_stay_off_clearnet_tabs() {
        let mut b = browser();
        b.navigate(Url::parse("https://example.onion/").unwrap());
        let title = b.active_tab().document.title().to_string();
        let text = b.active_tab().document.searchable_text();
        assert!(
            title.to_ascii_lowercase().contains("wrong")
                || text.to_ascii_lowercase().contains("onion")
                || text.to_ascii_lowercase().contains("tor"),
            "clearnet must not open .onion: title={title} text={text}"
        );
        b.navigate(Url::parse("https://example.i2p/").unwrap());
        let title = b.active_tab().document.title().to_string();
        let text = b.active_tab().document.searchable_text();
        assert!(
            title.to_ascii_lowercase().contains("wrong")
                || text.to_ascii_lowercase().contains("i2p"),
            "clearnet must not open .i2p: title={title} text={text}"
        );
    }
}
