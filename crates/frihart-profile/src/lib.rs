//! On-disk and ephemeral user profiles.

#![forbid(unsafe_code)]

mod bookmarks;
mod containers;
mod deadman;
mod history;
mod lock;
mod site_js;

use std::path::{Path, PathBuf};

use frihart_config::Prefs;
use frihart_core::{
    ContainerId, DEFAULT_PROFILE_NAME, Result, ensure_private_dir, shred_file, shred_tree,
    write_private_str,
};
use frihart_platform::profiles_dir;

pub use bookmarks::{Bookmark, BookmarkStore};
pub use containers::{Container, ContainerStore};
pub use deadman::{
    DeadmanConfig, MAX_DEADMAN_DAYS, MIN_DEADMAN_DAYS, clear_deadman, deadman_config, set_deadman,
    unix_now,
};
pub use frihart_extensions::{AddonStore, InstalledAddon};
pub use history::{HistoryEntry, HistoryStore};
pub use site_js::SiteJsStore;

use lock::ProfileLock;

/// A user profile: prefs, bookmarks, history, and a lock.
pub struct Profile {
    root: PathBuf,
    name: String,
    ephemeral: bool,
    prefs: Prefs,
    bookmarks: BookmarkStore,
    history: HistoryStore,
    containers: ContainerStore,
    addons: AddonStore,
    site_js: SiteJsStore,
    _lock: Option<ProfileLock>,
}

impl Profile {
    /// Open the named default profile under the XDG data directory.
    pub fn open_default() -> Result<Self> {
        Self::open_named(DEFAULT_PROFILE_NAME)
    }

    pub fn open_named(name: &str) -> Result<Self> {
        let root = profiles_dir().join(sanitize_name(name));
        Self::open_path(root, name, false)
    }

    /// Open a specific directory as a profile (CLI `--profile`).
    pub fn open_dir(path: impl AsRef<Path>) -> Result<Self> {
        let root = path.as_ref().to_path_buf();
        let name = root
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("custom")
            .to_string();
        Self::open_path(root, &name, false)
    }

    /// Private window: nothing is written to disk.
    pub fn ephemeral() -> Result<Self> {
        let mut profile = Self {
            root: PathBuf::from("/dev/null"),
            name: "private".into(),
            ephemeral: true,
            prefs: Prefs::default(),
            bookmarks: BookmarkStore::defaults(),
            history: HistoryStore::default(),
            containers: ContainerStore::defaults(),
            addons: AddonStore::default(),
            site_js: SiteJsStore::default(),
            _lock: None,
        };
        profile.prefs.privacy.persist_history = false;
        profile.prefs.privacy.persist_cookies = false;
        Ok(profile)
    }

    fn open_path(root: PathBuf, name: &str, ephemeral: bool) -> Result<Self> {
        if !ephemeral {
            frihart_core::ensure_private_dir(&root)?;
        }
        let lock = if ephemeral {
            None
        } else {
            Some(ProfileLock::acquire(root.join("lock"))?)
        };
        if !ephemeral && deadman::check_on_open(&root, deadman::unix_now()) {
            shred_files(&root);
        }
        let prefs = if ephemeral {
            Prefs::default()
        } else {
            Prefs::load(&root.join("prefs.toml"))?
        };
        let bookmarks = if ephemeral {
            BookmarkStore::defaults()
        } else {
            BookmarkStore::load(&root.join("bookmarks.toml"))?
        };
        let history = if ephemeral {
            HistoryStore::default()
        } else {
            HistoryStore::load(&root.join("history.jsonl"))?
        };
        let containers = if ephemeral {
            ContainerStore::defaults()
        } else {
            ContainerStore::load(&root.join("containers.toml"))?
        };
        let addons = if ephemeral {
            AddonStore::default()
        } else {
            AddonStore::load(&AddonStore::registry_path(&root))?
        };
        let site_js = if ephemeral {
            SiteJsStore::default()
        } else {
            SiteJsStore::load(&root.join("site_js.toml"))?
        };
        Ok(Self {
            root,
            name: name.to_string(),
            ephemeral,
            prefs,
            bookmarks,
            history,
            containers,
            addons,
            site_js,
            _lock: lock,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Profile `user.css`. Missing file is empty. Never created for you.
    pub fn user_css(&self) -> String {
        if self.ephemeral {
            return String::new();
        }
        frihart_core::read_private(&self.root.join("user.css"))
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn is_ephemeral(&self) -> bool {
        self.ephemeral
    }

    pub fn prefs(&self) -> &Prefs {
        &self.prefs
    }

    pub fn prefs_mut(&mut self) -> &mut Prefs {
        &mut self.prefs
    }

    pub fn save_prefs(&self) -> Result<()> {
        if self.ephemeral {
            return Ok(());
        }
        self.prefs.save(&self.root.join("prefs.toml"))
    }

    pub fn bookmarks(&self) -> &BookmarkStore {
        &self.bookmarks
    }

    pub fn bookmarks_mut(&mut self) -> &mut BookmarkStore {
        &mut self.bookmarks
    }

    pub fn save_bookmarks(&self) -> Result<()> {
        if self.ephemeral {
            return Ok(());
        }
        self.bookmarks.save(&self.root.join("bookmarks.toml"))
    }

    pub fn history(&self) -> &HistoryStore {
        &self.history
    }

    pub fn containers(&self) -> &ContainerStore {
        &self.containers
    }

    pub fn container(&self, id: ContainerId) -> Option<&Container> {
        self.containers.get(id)
    }

    pub fn addons(&self) -> &AddonStore {
        &self.addons
    }

    pub fn site_js(&self) -> &SiteJsStore {
        &self.site_js
    }

    pub fn site_js_mut(&mut self) -> &mut SiteJsStore {
        &mut self.site_js
    }

    pub fn save_site_js(&self) -> Result<()> {
        if self.ephemeral {
            return Ok(());
        }
        self.site_js.save(&self.root.join("site_js.toml"))
    }

    pub fn install_addon(&mut self, source: &Path) -> Result<frihart_extensions::InstalledAddon> {
        if self.ephemeral {
            return Err(frihart_core::FrihartError::profile(
                "private windows cannot install add-ons",
            ));
        }
        let ext_dir = AddonStore::dir(&self.root);
        let addon = self.addons.install(source, &ext_dir)?;
        self.addons.save(&AddonStore::registry_path(&self.root))?;
        Ok(addon)
    }

    pub fn record_visit(&mut self, url: &str, title: &str) -> Result<()> {
        if self.ephemeral || !self.prefs.privacy.persist_history {
            return Ok(());
        }
        self.history.record(url, title);
        self.history.save(&self.root.join("history.jsonl"))
    }

    pub fn clear_history(&mut self) -> Result<()> {
        self.history.clear();
        if self.ephemeral {
            return Ok(());
        }
        self.history.save(&self.root.join("history.jsonl"))
    }

    pub fn wipe_session(&mut self) -> Result<()> {
        self.history.clear();
        if self.ephemeral {
            return Ok(());
        }
        self.history.save(&self.root.join("history.jsonl"))?;
        let cookies = self.root.join("cookies.json");
        if std::fs::symlink_metadata(&cookies).is_ok() {
            write_private_str(&cookies, "[]")?;
        }
        Ok(())
    }

    /// Like new for this profile. Bookmarks stay. Support addresses stay.
    pub fn reset_like_new(&mut self) -> Result<()> {
        let bookmarks = self.bookmarks.clone();
        let support = self.prefs.support.clone();
        self.wipe_session()?;
        self.prefs = Prefs::default();
        self.prefs.support = support;
        self.prefs.general.welcome_seen = true;
        self.bookmarks = bookmarks;
        self.containers = ContainerStore::defaults();
        self.addons = AddonStore::default();
        self.site_js = SiteJsStore::default();
        if self.ephemeral {
            self.prefs.privacy.persist_history = false;
            self.prefs.privacy.persist_cookies = false;
            return Ok(());
        }
        self.save_prefs()?;
        self.save_bookmarks()?;
        self.save_site_js()?;
        Ok(())
    }

    pub fn shred(&mut self) -> Result<()> {
        if self.ephemeral {
            self.history.clear();
            return Ok(());
        }
        let root = self.root.clone();
        drop(self._lock.take());
        shred_files(&root);
        let _ = shred_file(&root.join("lock"));
        ensure_private_dir(&root)?;
        self.prefs = Prefs::default();
        self.bookmarks = BookmarkStore::defaults();
        self.history = HistoryStore::default();
        self.containers = ContainerStore::defaults();
        self.addons = AddonStore::default();
        self.site_js = SiteJsStore::default();
        self._lock = Some(ProfileLock::acquire(root.join("lock"))?);
        self.save_prefs()?;
        self.save_bookmarks()?;
        self.save_site_js()?;
        Ok(())
    }
}

/// Shred every profile file except the lock. The directory itself stays.
fn shred_files(root: &Path) {
    let names = [
        "prefs.toml",
        "bookmarks.toml",
        "history.jsonl",
        "containers.toml",
        "addons.toml",
        "cookies.json",
        "downloads.json",
        "autofill.toml",
        "site_js.toml",
        "user.css",
        deadman::DEADMAN_FILE,
    ];
    for name in names {
        let _ = shred_file(&root.join(name));
    }
    let _ = shred_tree(&root.join("extensions"));
    // Leftovers from an interrupted atomic save.
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            let path = entry.path();
            let ext = path.extension().and_then(|e| e.to_str());
            if ext == Some("tmp") || ext == Some("part") {
                let _ = shred_file(&path);
            }
        }
    }
}

pub fn list_profiles() -> Vec<String> {
    let mut names = Vec::new();
    let Ok(entries) = std::fs::read_dir(profiles_dir()) else {
        return names;
    };
    for entry in entries.flatten() {
        if !entry.path().is_dir() {
            continue;
        }
        if let Some(name) = entry.file_name().to_str()
            && !name.is_empty()
            && !name.starts_with('.')
        {
            names.push(name.to_string());
        }
    }
    names.sort();
    names
}

pub fn sanitize_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        DEFAULT_PROFILE_NAME.into()
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn ephemeral_does_not_persist() {
        let mut p = Profile::ephemeral().unwrap();
        assert!(p.is_ephemeral());
        p.prefs_mut().privacy.https_only = false;
        p.save_prefs().unwrap();
        p.record_visit("about:home", "Home").unwrap();
        assert!(p.history().is_empty());
    }

    #[test]
    fn disk_profile_roundtrip() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("frihart-test-profile-{stamp}"));
        {
            let mut p = Profile::open_dir(&root).unwrap();
            p.prefs_mut().privacy.javascript = true;
            p.save_prefs().unwrap();
            p.record_visit("about:home", "Home").unwrap();
        }
        {
            let p = Profile::open_dir(&root).unwrap();
            assert!(p.prefs().privacy.javascript);
            assert_eq!(p.history().len(), 1);
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn sanitize_rejects_path_escape() {
        assert_eq!(sanitize_name("../etc"), "___etc");
    }

    #[test]
    fn wipe_keeps_bookmarks_clears_history() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("frihart-wipe-{stamp}"));
        {
            let mut p = Profile::open_dir(&root).unwrap();
            p.bookmarks_mut().add("Keep", "https://keep.test/");
            p.save_bookmarks().unwrap();
            p.record_visit("about:privacy", "Privacy").unwrap();
            assert!(!p.history().is_empty());
            p.wipe_session().unwrap();
            assert!(p.history().is_empty());
            assert!(p.bookmarks().items.iter().any(|b| b.title == "Keep"));
        }
        {
            let p = Profile::open_dir(&root).unwrap();
            assert!(p.history().is_empty());
            assert!(p.bookmarks().items.iter().any(|b| b.title == "Keep"));
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reset_like_new_keeps_bookmarks() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("frihart-reset-{stamp}"));
        {
            let mut p = Profile::open_dir(&root).unwrap();
            p.bookmarks_mut().add("Keep", "https://keep.test/");
            p.save_bookmarks().unwrap();
            p.prefs_mut().privacy.javascript = true;
            p.save_prefs().unwrap();
            p.reset_like_new().unwrap();
            assert!(!p.prefs().privacy.javascript);
            assert!(p.bookmarks().items.iter().any(|b| b.title == "Keep"));
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn shred_removes_autofill_and_stale_temp_files() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("frihart-shred-{stamp}"));
        {
            let mut p = Profile::open_dir(&root).unwrap();
            fs::write(root.join("autofill.toml"), "name = \"x\"").unwrap();
            fs::write(root.join("history.jsonl.tmp"), "x").unwrap();
            fs::write(root.join("cookies.json.part"), "x").unwrap();
            fs::write(root.join("cookies.json"), "[{}]").unwrap();
            p.shred().unwrap();
            assert!(!root.join("autofill.toml").exists());
            assert!(!root.join("history.jsonl.tmp").exists());
            assert!(!root.join("cookies.json.part").exists());
            assert!(!root.join("cookies.json").exists());
            assert!(root.join("prefs.toml").exists(), "profile is usable again");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn overdue_deadman_shreds_on_open() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("frihart-deadman-open-{stamp}"));
        {
            let mut p = Profile::open_dir(&root).unwrap();
            p.bookmarks_mut().add("Secret", "https://secret.test/");
            p.save_bookmarks().unwrap();
            p.record_visit("https://secret.test/", "Secret").unwrap();
            fs::write(root.join("autofill.toml"), "name = \"x\"").unwrap();
            set_deadman(&root, 1, 0).unwrap();
        }
        {
            let p = Profile::open_dir(&root).unwrap();
            assert!(p.history().is_empty());
            assert!(!p.bookmarks().items.iter().any(|b| b.title == "Secret"));
            assert!(!root.join("autofill.toml").exists());
            assert!(
                deadman_config(&root).is_none(),
                "switch is off after firing"
            );
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn deadman_not_due_keeps_profile_and_restarts_timer() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("frihart-deadman-keep-{stamp}"));
        let before = unix_now().saturating_sub(3_600);
        {
            let mut p = Profile::open_dir(&root).unwrap();
            p.bookmarks_mut().add("Keep", "https://keep.test/");
            p.save_bookmarks().unwrap();
            set_deadman(&root, 7, before).unwrap();
        }
        {
            let p = Profile::open_dir(&root).unwrap();
            assert!(p.bookmarks().items.iter().any(|b| b.title == "Keep"));
            let cfg = deadman_config(&root).unwrap();
            assert_eq!(cfg.days, 7);
            assert!(cfg.last_open_unix > before);
        }
        let _ = fs::remove_dir_all(&root);
    }
}
