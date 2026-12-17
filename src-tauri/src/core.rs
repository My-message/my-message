//! Everything the window talks to: identity, database, discovery and the
//! messenger, started once at launch.
//!
//! Discovery starts only after first-run onboarding (the user must have a
//! name before announcing). The messenger is created earlier with a
//! directory that gets its discovery later ([`LateDirectory`]).

use app_core::applock::Attempts;
use app_core::db::{Database, keychain_store};
use app_core::discovery::{
    Announcement, DEFAULT_PORT, Discovery, DiscoveryConfig, Presence, PresenceEvent,
};
use app_core::identity::{self, KeychainStore, PublicId};
use app_core::messaging::{Directory, Messenger, UiEvent};
use app_core::trust::{ContactId, TrustState};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, mpsc::Receiver};

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// The messenger's view of who is online, before and after discovery starts.
#[derive(Default)]
pub struct LateDirectory(Mutex<Option<Arc<Discovery>>>);

impl LateDirectory {
    pub fn get(&self) -> Option<Arc<Discovery>> {
        lock(&self.0).clone()
    }
}

impl Directory for LateDirectory {
    fn address(&self, key: &PublicId) -> Option<SocketAddr> {
        self.get().and_then(|d| Directory::address(d.as_ref(), key))
    }

    fn name(&self, key: &PublicId) -> Option<String> {
        self.get().and_then(|d| Directory::name(d.as_ref(), key))
    }
}

/// Setting keys in the database.
pub mod keys {
    pub const NAME: &str = "my.name";
    pub const DEPARTMENT: &str = "my.department";
    pub const VERSION: &str = "my.profile_version";
    pub const TONE: &str = "my.keyprint_tone";
    pub const AVATARS_VERIFIED_ONLY: &str = "ui.avatars_verified_only";
    pub const AUTO_ACCEPT: &str = "ui.auto_accept_verified";
    pub const DOWNLOAD_DIR: &str = "ui.download_dir";
    pub const HIDDEN: &str = "ui.hidden";
    pub const NOTIFY: &str = "ui.notifications";
    pub const PIN: &str = "ui.lock_pin";
    pub const LOCK_IDLE: &str = "ui.lock_idle";
    pub const SHARE_TYPING: &str = "ui.share_typing";
    pub const INTERFACE: &str = "net.interface";
    pub const TARGETS: &str = "net.targets";
    pub const AWAY: &str = "away.on";
    pub const AWAY_REPLY: &str = "away.reply_on";
    pub const AWAY_MESSAGE: &str = "away.message";
}

/// The auto-reply until the person writes their own.
pub const DEFAULT_AWAY_MESSAGE: &str = "ตอนนี้ไม่อยู่ที่เครื่อง จะตอบกลับเมื่อกลับมาครับ/ค่ะ";
/// Longest auto-reply, in characters.
pub const MAX_AWAY_MESSAGE: usize = 500;

pub struct Core {
    pub messenger: Messenger,
    pub dir: Arc<LateDirectory>,
    pub me: PublicId,
    pub data_dir: PathBuf,
    pub port: u16,
    /// The app is locked: no content on screen or in notifications.
    pub locked: AtomicBool,
    pub attempts: Mutex<Attempts>,
    /// Who sent the newest message: the quick-reply window answers them.
    pub last_sender: Mutex<Option<ContactId>>,
    events: Mutex<Option<Receiver<UiEvent>>>,
}

impl Core {
    /// Open (or create) everything. Errors are shown on the first screen.
    pub fn boot(data_dir: PathBuf) -> Result<Arc<Self>, String> {
        std::fs::create_dir_all(&data_dir).map_err(|e| format!("สร้างโฟลเดอร์ข้อมูลไม่ได้: {e}"))?;
        let store = KeychainStore::default();
        if !store.is_available() {
            return Err("ใช้ keychain ของระบบไม่ได้ จึงเก็บกุญแจอย่างปลอดภัยไม่ได้".into());
        }
        let (me, _created) =
            identity::load_or_create(&store).map_err(|e| format!("โหลดกุญแจไม่ได้: {e}"))?;
        let db = Database::open(&data_dir.join("history.db"), &keychain_store())
            .map_err(|e| format!("เปิดฐานข้อมูลไม่ได้: {e}"))?;
        let port = free_port().ok_or("ไม่มี port ว่างสำหรับแอป")?;
        let dir = Arc::new(LateDirectory::default());
        let key = me.public();
        let (messenger, events) =
            Messenger::start(me, db, dir.clone(), port, &data_dir.join("avatars"))
                .map_err(|e| format!("เริ่มระบบแชทไม่ได้: {e}"))?;
        let core = Arc::new(Self {
            messenger,
            dir,
            me: key,
            data_dir,
            port,
            locked: AtomicBool::new(false),
            attempts: Mutex::new(Attempts::default()),
            last_sender: Mutex::new(None),
            events: Mutex::new(Some(events)),
        });
        core.restore_profile();
        core.locked
            .store(core.setting(keys::PIN).is_some(), Ordering::SeqCst);
        core.apply_settings();
        core.apply_away();
        Ok(core)
    }

    pub fn take_events(&self) -> Option<Receiver<UiEvent>> {
        lock(&self.events).take()
    }

    pub fn setting(&self, key: &str) -> Option<String> {
        self.messenger.setting(key).ok().flatten()
    }

    /// A do-not-disturb or mute setting as it stands now.
    pub fn quiet(&self, key: &str) -> crate::quiet::Quiet {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64);
        crate::quiet::Quiet::parse(self.setting(key).as_deref(), now)
    }

    pub fn flag(&self, key: &str, default: bool) -> bool {
        self.setting(key).map_or(default, |v| v == "1")
    }

    pub fn onboarded(&self) -> bool {
        self.setting(keys::NAME).is_some_and(|n| !n.is_empty())
    }

    pub fn avatar_file(&self) -> PathBuf {
        self.data_dir.join("me").join("avatar.webp")
    }

    fn restore_profile(&self) {
        let Some(name) = self.setting(keys::NAME) else {
            return;
        };
        let dept = self.setting(keys::DEPARTMENT).unwrap_or_default();
        let version = self
            .setting(keys::VERSION)
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let avatar = std::fs::read(self.avatar_file()).ok();
        self.messenger
            .restore_my_profile(&name, &dept, avatar, version);
    }

    /// Save my current profile so the next run continues its version.
    pub fn save_profile(&self) -> Result<(), String> {
        let p = self.messenger.my_profile().profile;
        let m = &self.messenger;
        let err = |e: app_core::db::DbError| e.to_string();
        m.set_setting(keys::NAME, Some(&p.name)).map_err(err)?;
        m.set_setting(keys::DEPARTMENT, Some(&p.department))
            .map_err(err)?;
        m.set_setting(keys::VERSION, Some(&p.version.to_string()))
            .map_err(err)?;
        let file = self.avatar_file();
        match self.messenger.my_avatar_webp() {
            Some(webp) => {
                std::fs::create_dir_all(file.parent().expect("has parent"))
                    .and_then(|()| std::fs::write(&file, webp))
                    .map_err(|e| e.to_string())?;
            }
            None => {
                let _ = std::fs::remove_file(&file);
            }
        }
        Ok(())
    }

    fn announcement(&self) -> Announcement {
        let p = self.messenger.my_profile().profile;
        Announcement::new(
            self.me,
            &p.name,
            self.messenger.my_avatar_short_hash(),
            p.version,
        )
    }

    /// Settings that live in the messenger rather than in the UI.
    pub fn apply_settings(&self) {
        let auto = self.flag(keys::AUTO_ACCEPT, false);
        self.messenger
            .set_auto_accept(auto.then(|| self.download_dir()));
        let hidden = self.flag(keys::HIDDEN, false);
        self.messenger.set_hidden(hidden);
        self.messenger
            .set_share_typing(self.flag(keys::SHARE_TYPING, true));
        if let Some(d) = self.dir.get() {
            let _ = d.set_hidden(hidden);
            self.share_verified(&d);
        }
    }

    /// Away and its auto-reply, as stored.
    pub fn away(&self) -> (bool, bool, String) {
        (
            self.flag(keys::AWAY, false),
            self.flag(keys::AWAY_REPLY, true),
            self.setting(keys::AWAY_MESSAGE)
                .unwrap_or_else(|| DEFAULT_AWAY_MESSAGE.into()),
        )
    }

    /// Put the stored away state to work: the away bit in heartbeats and the
    /// auto-reply. Separate from `apply_settings` because it starts a new
    /// spell away (everyone gets the answer again), which those other
    /// settings changes must not do.
    pub fn apply_away(&self) {
        let (away, reply_on, message) = self.away();
        self.messenger
            .set_auto_reply((away && reply_on).then_some(message));
        if let Some(d) = self.dir.get() {
            d.set_away(away);
        }
    }

    pub fn download_dir(&self) -> PathBuf {
        self.setting(keys::DOWNLOAD_DIR)
            .map(PathBuf::from)
            .or_else(dirs_download)
            .unwrap_or_else(|| self.data_dir.join("received"))
    }

    fn share_verified(&self, d: &Discovery) {
        d.set_verified(
            self.messenger
                .contacts()
                .into_iter()
                .filter(|c| c.state == TrustState::Verified)
                .map(|c| c.key),
        );
    }

    /// After a profile change: announce it.
    pub fn announce(&self) {
        if let Some(d) = self.dir.get() {
            let _ = d.update_announcement(self.announcement());
        }
    }

    /// Start announcing and listening for peers. Calls `on_event` for every
    /// presence change, from a background thread.
    pub fn start_discovery(
        self: &Arc<Self>,
        on_event: impl Fn(&PresenceEvent, bool) + Send + 'static,
    ) -> Result<(), String> {
        if self.dir.get().is_some() {
            return Ok(());
        }
        let config = DiscoveryConfig {
            port: self.port,
            interface: self.setting(keys::INTERFACE),
            hidden: self.flag(keys::HIDDEN, false),
            ..DiscoveryConfig::default()
        };
        let d = Arc::new(
            Discovery::start(self.announcement(), config)
                .map_err(|e| format!("เริ่มค้นหาคนในวงไม่ได้: {e}"))?,
        );
        for t in self
            .setting(keys::TARGETS)
            .unwrap_or_default()
            .split(',')
            .filter(|s| !s.is_empty())
        {
            let _ = d.add_target(t);
        }
        self.share_verified(&d);
        d.set_away(self.flag(keys::AWAY, false));
        *lock(&self.dir.0) = Some(d.clone());
        let me = self.clone();
        std::thread::spawn(move || {
            let rx = d.events();
            while let Ok(e) = rx.recv() {
                let mut new_contact = false;
                match &e {
                    PresenceEvent::Up {
                        announcement: a, ..
                    }
                    | PresenceEvent::Changed {
                        announcement: a, ..
                    } => {
                        new_contact = !me.messenger.contacts().iter().any(|c| c.key == a.key);
                        me.messenger
                            .peer_announced(a.key, &a.name, a.profile_version);
                        me.messenger.presence_changed(&a.key);
                    }
                    PresenceEvent::Away { key, .. } | PresenceEvent::Down { key } => {
                        me.messenger.presence_changed(key);
                    }
                }
                on_event(&e, new_contact);
            }
        });
        Ok(())
    }

    pub fn presence(&self, key: &PublicId) -> Presence {
        self.dir
            .get()
            .map_or(Presence::Offline, |d| d.presence(key))
    }

    pub fn address(&self, key: &PublicId) -> Option<SocketAddr> {
        self.dir.get().and_then(|d| d.address(key))
    }

    pub fn is_locked(&self) -> bool {
        self.locked.load(Ordering::SeqCst)
    }

    pub fn unlocked(&self) -> Result<(), String> {
        if self.is_locked() {
            Err("locked".into())
        } else {
            Ok(())
        }
    }
}

/// The first port from the default whose TCP and UDP sides are both free,
/// so a second copy on the same machine (testing) still works.
fn free_port() -> Option<u16> {
    (DEFAULT_PORT..DEFAULT_PORT + 20).find(|p| {
        TcpListener::bind((Ipv4Addr::UNSPECIFIED, *p)).is_ok()
            && UdpSocket::bind((Ipv4Addr::UNSPECIFIED, *p)).is_ok()
    })
}

fn dirs_download() -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    let d = PathBuf::from(home).join("Downloads");
    d.is_dir().then_some(d)
}
