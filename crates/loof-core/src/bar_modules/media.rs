//! The Media Bar Module: the media session Windows shows for the playing app (Global System
//! Media Transport Controls), its track, artist, cover and playback controls.
//!
//! - Isolated: everything below runs in the Module's own process
//!   (`gloof-core.exe --module-host media`, [`crate::module_host`]), which the core starts only while
//!   a surface subscribes to the topic. `Windows.Media.MediaControl.dll` frees a `PlaybackInfo` it
//!   still hands out (a race inside Windows, 0xC0000374): such a crash now costs the Module, which
//!   the core starts again, and not the shell.
//! - Topic `media` ([`loof_ipc::media::MediaState`]): small, and event-driven. The provider holds
//!   the session manager and its handlers for as long as its process lives: `SessionsChanged` and
//!   `CurrentSessionChanged` on the manager, `MediaPropertiesChanged`, `PlaybackInfoChanged` and
//!   `TimelinePropertiesChanged` on each session. Those handlers only raise a flag and wake the
//!   provider, which never polls (it wakes once a second, and for an event). Publications are at
//!   least [`DEBOUNCE`] apart.
//! - The cover is read once per track (`Thumbnail`, decoded to a square PNG, see [`cover`]) into the
//!   icon cache; the topic carries its URL, never pixels.
//! - Detail ([`loof_ipc::media::MediaDetail`]): the sessions, the album and the position, read when
//!   the Flyout opens and whenever the topic's `rev` moves. The host interpolates the position; it
//!   is never polled.
//! - Session choice: Automatic follows the session Windows' media keys control; `select_session`
//!   follows one until it closes.
//! - Commands `module.media.<name>` ([`loof_ipc::media::command`]), relayed by the core to the
//!   Module's process; they only call the application's own transport controls.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use loof_ipc::media::{MediaDetail, MediaSession, MediaState, Playback, TOPIC, command as names};
use serde_json::{Value, json};
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::{
    CurrentSessionChangedEventArgs, GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    MediaPropertiesChangedEventArgs, PlaybackInfoChangedEventArgs, SessionsChangedEventArgs,
    TimelinePropertiesChangedEventArgs,
};
use windows::Storage::Streams::IRandomAccessStreamReference;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED};

use crate::service_supervisor::ComApartment;

mod cover;

/// How often the provider wakes without an event (a command that changed what is followed wakes it
/// at once too).
const TICK: Duration = Duration::from_secs(1);
/// Two publications of the topic are at least this far apart: a player that reports its timeline
/// every instant costs the Bar one frame per interval, not one per report.
const DEBOUNCE: Duration = Duration::from_millis(300);
/// Covers kept in the icon cache: the tracks of the last sessions, so that going back to one does
/// not decode it again.
const COVERS_KEPT: usize = 6;
/// A thumbnail that was not ready is asked for again this many times for the same track.
const COVER_TRIES: u8 = 3;

// ── Wake ─────────────────────────────────────────────────────────────────────────────────────

/// What wakes the provider: an event of Windows, a command, the end of the core.
struct Wake {
    raised: Mutex<bool>,
    ring: Condvar,
}

impl Wake {
    fn signal(&self) {
        *self.raised.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.ring.notify_one();
    }

    /// Sleeps until [`Wake::signal`] or `timeout`; whether it was signalled.
    fn wait(&self, timeout: Duration) -> bool {
        let raised = self.raised.lock().unwrap_or_else(|e| e.into_inner());
        let (mut raised, _) = self
            .ring
            .wait_timeout_while(raised, timeout, |raised| !*raised)
            .unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *raised)
    }
}

static WAKE: LazyLock<Arc<Wake>> = LazyLock::new(|| {
    Arc::new(Wake {
        raised: Mutex::new(false),
        ring: Condvar::new(),
    })
});

/// The session the user pinned (`select_session`), by id; `None` is Automatic.
static PIN: Mutex<Option<String>> = Mutex::new(None);
/// What the provider last published, for the Flyout's detail.
static LATEST: Mutex<Option<(MediaState, String)>> = Mutex::new(None);
/// A command changed what is followed: the provider reads it again.
static FORCE: AtomicBool = AtomicBool::new(false);

// ── Pure logic ───────────────────────────────────────────────────────────────────────────────

/// The session to follow among `ids`, and whether the pin is kept: the pinned one while it exists,
/// else (a pin only lasts until its session closes) the one Windows controls, else the first.
fn choose(ids: &[String], current: Option<&str>, pinned: Option<&str>) -> (Option<String>, bool) {
    if let Some(pinned) = pinned.filter(|pinned| ids.iter().any(|id| id == pinned)) {
        return (Some(pinned.to_owned()), true);
    }
    let followed = current
        .filter(|current| ids.iter().any(|id| id == current))
        .map(str::to_owned)
        .or_else(|| ids.first().cloned());
    (followed, false)
}

/// Whether the chip has something to say: a session with a title or an artist.
fn has_something_to_say(title: &str, artist: &str) -> bool {
    !(title.trim().is_empty() && artist.trim().is_empty())
}

/// The key of a track's cover: the same session and tags are the same track.
fn track_key(session: &str, title: &str, artist: &str, album: &str) -> String {
    format!("{session}\u{1}{title}\u{1}{artist}\u{1}{album}")
}

/// Whether an application user model id may reach `explorer` as `shell:AppsFolder\<id>`: only what
/// such an id is made of, and nothing that starts like an option.
fn valid_app_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'!' | b'-'))
}

/// An id the shell can launch from `AppsFolder`: a packaged application's (`Package!App`).
fn can_open(id: &str) -> bool {
    valid_app_id(id) && id.contains('!')
}

/// The name of an application, from its user model id (`SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify`,
/// `Spotify.exe`, `MSEdge`).
fn app_name(id: &str) -> String {
    let known = [
        ("msedge", "Microsoft Edge"),
        ("chrome", "Google Chrome"),
        ("firefox", "Firefox"),
        ("brave", "Brave"),
        ("opera", "Opera"),
        ("vlc", "VLC"),
        ("spotify", "Spotify"),
        ("microsoft.zunemusic", "Media Player"),
        ("microsoft.media.player", "Media Player"),
    ];
    let stem = id.rsplit_once('!').map_or(id, |(_, app)| app);
    let stem = stem.rsplit_once('_').map_or(stem, |(name, _)| name);
    let stem = stem
        .strip_suffix(".exe")
        .or_else(|| stem.strip_suffix(".EXE"))
        .unwrap_or(stem);
    let lower = stem.to_ascii_lowercase();
    if let Some((_, name)) = known.iter().find(|(key, _)| *key == lower) {
        return (*name).to_owned();
    }
    // An id that is only an opaque hash (a browser profile's: `F0DC299D809B9700`) names nothing.
    if stem.len() >= 8
        && !stem
            .bytes()
            .any(|byte| byte.is_ascii_lowercase() || byte == b'.')
    {
        return "Media player".to_owned();
    }
    // `Vendor.AppName`: the app; `AppName` in camel case: its words.
    let last = stem.rsplit('.').next().unwrap_or(stem);
    let mut name = String::new();
    for (index, character) in last.chars().enumerate() {
        if index > 0 && character.is_ascii_uppercase() && !name.ends_with(' ') {
            name.push(' ');
        }
        name.push(character);
    }
    if name.trim().is_empty() {
        "Media player".to_owned()
    } else {
        name
    }
}

/// Windows' `DateTime` (100 ns since 1601) as milliseconds since the Unix epoch.
fn unix_ms(universal_time: i64) -> i64 {
    (universal_time - 116_444_736_000_000_000) / 10_000
}

/// Position and length of a track in milliseconds, from the timeline Windows reports (`start`,
/// `end`, `position` in 100 ns, `updated` the Unix ms at which `position` was true), at `now`.
/// `None` for a live stream or an app without a timeline. While `playing` the position runs on at
/// `rate` since `updated`.
fn timeline_ms(
    (start, end, position): (i64, i64, i64),
    updated: i64,
    now: i64,
    playing: bool,
    rate: f64,
) -> Option<(u64, u64)> {
    let duration = (end - start) / 10_000;
    if duration <= 0 {
        return None;
    }
    let mut at = (position - start) / 10_000;
    if playing && rate.is_finite() && rate > 0. {
        at += ((now - updated).max(0) as f64 * rate) as i64;
    }
    Some((at.clamp(0, duration) as u64, duration as u64))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

// ── What Windows tells ───────────────────────────────────────────────────────────────────────

/// What one session says, read at one instant.
struct Snapshot {
    id: String,
    title: String,
    artist: String,
    album: String,
    thumbnail: Option<IRandomAccessStreamReference>,
    playback: Playback,
    can_play_pause: bool,
    can_previous: bool,
    can_next: bool,
}

fn playback_of(status: Status) -> Playback {
    match status {
        Status::Playing => Playback::Playing,
        Status::Paused => Playback::Paused,
        _ => Playback::Stopped,
    }
}

fn session_id(session: &Session) -> String {
    session
        .SourceAppUserModelId()
        .map(|id| id.to_string())
        .unwrap_or_default()
}

fn session_playback(session: &Session) -> Playback {
    session
        .GetPlaybackInfo()
        .and_then(|info| info.PlaybackStatus())
        .map_or(Playback::Stopped, playback_of)
}

fn snapshot(session: &Session) -> Snapshot {
    let properties = session
        .TryGetMediaPropertiesAsync()
        .and_then(|operation| operation.join())
        .ok();
    let (mut title, mut artist, mut album, mut thumbnail) =
        (String::new(), String::new(), String::new(), None);
    if let Some(properties) = &properties {
        title = properties
            .Title()
            .map(|text| text.to_string())
            .unwrap_or_default();
        artist = properties
            .Artist()
            .map(|text| text.to_string())
            .unwrap_or_default();
        album = properties
            .AlbumTitle()
            .map(|text| text.to_string())
            .unwrap_or_default();
        thumbnail = properties.Thumbnail().ok();
    }
    let info = session.GetPlaybackInfo().ok();
    let controls = info.as_ref().and_then(|info| info.Controls().ok());
    let enabled = |read: fn(
        &windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackControls,
    ) -> windows::core::Result<bool>| {
        controls
            .as_ref()
            .and_then(|controls| read(controls).ok())
            .unwrap_or(false)
    };
    Snapshot {
        id: session_id(session),
        title,
        artist,
        album,
        thumbnail,
        playback: info
            .as_ref()
            .and_then(|info| info.PlaybackStatus().ok())
            .map_or(Playback::Stopped, playback_of),
        can_play_pause: enabled(|controls| controls.IsPlayPauseToggleEnabled())
            || enabled(|controls| controls.IsPlayEnabled())
            || enabled(|controls| controls.IsPauseEnabled()),
        can_previous: enabled(|controls| controls.IsPreviousEnabled()),
        can_next: enabled(|controls| controls.IsNextEnabled()),
    }
}

fn sessions_of(manager: &Manager) -> Vec<Session> {
    manager
        .GetSessions()
        .map(|sessions| sessions.into_iter().collect())
        .unwrap_or_default()
}

/// The session followed among `sessions`, given what Windows controls and the pin; a pin whose
/// session is gone is dropped.
fn followed<'a>(manager: &Manager, sessions: &'a [Session]) -> Option<&'a Session> {
    let ids: Vec<String> = sessions.iter().map(session_id).collect();
    let current = manager
        .GetCurrentSession()
        .ok()
        .map(|session| session_id(&session));
    let mut pin = PIN.lock().unwrap_or_else(|e| e.into_inner());
    let (id, kept) = choose(&ids, current.as_deref(), pin.as_deref());
    if !kept {
        *pin = None;
    }
    let id = id?;
    sessions.iter().find(|session| session_id(session) == id)
}

// ── Applications ─────────────────────────────────────────────────────────────────────────────

#[derive(Clone)]
struct AppMeta {
    name: String,
    icon: Option<String>,
}

static APPS: LazyLock<Mutex<HashMap<String, AppMeta>>> = LazyLock::new(Mutex::default);

/// The name and the icon of the application of a session, found once per id. The icon is the
/// shell's own (`AppsFolder` by id), extracted on a short-lived single-threaded apartment as the
/// Dock does; many ids have none (`Spotify.exe`), and the Bar then draws a generic note.
fn app_meta(id: &str) -> AppMeta {
    if let Some(meta) = APPS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(id)
        .cloned()
    {
        return meta;
    }
    let owned = id.to_owned();
    let icon = std::thread::Builder::new()
        .name("loof-media-icon".into())
        .spawn(move || {
            let _com = ComApartment::initialize(COINIT_APARTMENTTHREADED).ok()?;
            crate::dock::extract_icon_url(
                &loof_winsys::AppIdentity::Aumid(owned),
                None,
                &crate::dock::icon_cache_dir(),
            )
        })
        .ok()
        .and_then(|worker| worker.join().ok())
        .flatten();
    let meta = AppMeta {
        name: app_name(id),
        icon,
    };
    APPS.lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id.to_owned(), meta.clone());
    meta
}

// ── Covers ───────────────────────────────────────────────────────────────────────────────────

struct CoverEntry {
    key: String,
    file: Option<String>,
    tries: u8,
}

/// The covers of the last tracks, in the icon cache.
struct Covers {
    entries: Vec<CoverEntry>,
    next: u64,
    cache: std::path::PathBuf,
}

impl Covers {
    fn new() -> Self {
        let cache = crate::dock::icon_cache_dir();
        let _ = std::fs::create_dir_all(&cache);
        cover::sweep(&cache);
        Self {
            entries: Vec::new(),
            next: 1,
            cache,
        }
    }

    /// The URL of the cover of the track `key`: read from `thumbnail` the first time, and again (a
    /// few times) while the application had not made it ready.
    fn url(
        &mut self,
        key: &str,
        thumbnail: Option<&IRandomAccessStreamReference>,
    ) -> Option<String> {
        let at = match self.entries.iter().position(|entry| entry.key == key) {
            Some(at) => at,
            None => {
                self.entries.push(CoverEntry {
                    key: key.to_owned(),
                    file: None,
                    tries: 0,
                });
                if self.entries.len() > COVERS_KEPT {
                    let old = self.entries.remove(0);
                    if let Some(file) = old.file {
                        let _ = std::fs::remove_file(self.cache.join(file));
                    }
                }
                self.entries.len() - 1
            }
        };
        let entry = &mut self.entries[at];
        if entry.file.is_none()
            && entry.tries < COVER_TRIES
            && let Some(thumbnail) = thumbnail
        {
            entry.tries += 1;
            let file = cover::file_name(self.next);
            if cover::save(thumbnail, &self.cache, &file).is_some() {
                self.next += 1;
                entry.file = Some(file);
            }
        }
        entry
            .file
            .as_ref()
            .map(|file| format!("https://loof.icons/{file}"))
    }
}

// ── The provider ─────────────────────────────────────────────────────────────────────────────

/// A session the provider listens to; its handlers are removed when it is dropped.
struct Tracked {
    id: String,
    session: Session,
    dirty: Arc<AtomicBool>,
    tokens: [i64; 3],
}

impl Tracked {
    fn new(session: Session, wake: &Arc<Wake>) -> Option<Self> {
        let dirty = Arc::new(AtomicBool::new(true));
        let raise = || {
            let (dirty, wake) = (dirty.clone(), wake.clone());
            move || {
                dirty.store(true, Ordering::Release);
                wake.signal();
            }
        };
        let (a, b, c) = (raise(), raise(), raise());
        let media = session
            .MediaPropertiesChanged(
                &TypedEventHandler::<Session, MediaPropertiesChangedEventArgs>::new(move |_, _| {
                    a();
                    Ok(())
                }),
            )
            .ok()?;
        let playback = session
            .PlaybackInfoChanged(
                &TypedEventHandler::<Session, PlaybackInfoChangedEventArgs>::new(move |_, _| {
                    b();
                    Ok(())
                }),
            )
            .ok();
        let timeline = session
            .TimelinePropertiesChanged(&TypedEventHandler::<
                Session,
                TimelinePropertiesChangedEventArgs,
            >::new(move |_, _| {
                c();
                Ok(())
            }))
            .ok();
        Some(Self {
            id: session_id(&session),
            session,
            dirty,
            tokens: [media, playback.unwrap_or(0), timeline.unwrap_or(0)],
        })
    }
}

impl Drop for Tracked {
    fn drop(&mut self) {
        let _ = self.session.RemoveMediaPropertiesChanged(self.tokens[0]);
        if self.tokens[1] != 0 {
            let _ = self.session.RemovePlaybackInfoChanged(self.tokens[1]);
        }
        if self.tokens[2] != 0 {
            let _ = self.session.RemoveTimelinePropertiesChanged(self.tokens[2]);
        }
    }
}

/// What the provider holds while a Bar declares the Module.
struct Watch {
    manager: Manager,
    tokens: [i64; 2],
    /// The manager says the sessions, or the one Windows controls, changed.
    manager_dirty: Arc<AtomicBool>,
    tracked: Vec<Tracked>,
    covers: Covers,
    rev: u64,
    last: Option<MediaState>,
}

impl Watch {
    fn start(wake: &Arc<Wake>) -> Result<Self, String> {
        let manager = request_manager()?;
        let manager_dirty = Arc::new(AtomicBool::new(true));
        let raise = || {
            let (dirty, wake) = (manager_dirty.clone(), wake.clone());
            move || {
                dirty.store(true, Ordering::Release);
                wake.signal();
            }
        };
        let (a, b) = (raise(), raise());
        let unavailable =
            |error: windows::core::Error| format!("media sessions unavailable: {error}");
        let current = manager
            .CurrentSessionChanged(
                &TypedEventHandler::<Manager, CurrentSessionChangedEventArgs>::new(move |_, _| {
                    a();
                    Ok(())
                }),
            )
            .map_err(unavailable)?;
        let sessions = manager
            .SessionsChanged(
                &TypedEventHandler::<Manager, SessionsChangedEventArgs>::new(move |_, _| {
                    b();
                    Ok(())
                }),
            )
            .map_err(unavailable)?;
        Ok(Self {
            manager,
            tokens: [current, sessions],
            manager_dirty,
            tracked: Vec::new(),
            covers: Covers::new(),
            rev: 0,
            last: None,
        })
    }

    /// Reads what changed; the state to publish, and the album, when something did.
    fn step(&mut self, wake: &Arc<Wake>, forced: bool) -> Option<(MediaState, String)> {
        let sessions_changed = self.manager_dirty.swap(false, Ordering::AcqRel);
        if sessions_changed {
            let sessions = sessions_of(&self.manager);
            self.tracked.retain(|tracked| {
                sessions
                    .iter()
                    .any(|session| session_id(session) == tracked.id)
            });
            for session in sessions {
                let id = session_id(&session);
                if !self.tracked.iter().any(|tracked| tracked.id == id)
                    && let Some(tracked) = Tracked::new(session, wake)
                {
                    self.tracked.push(tracked);
                }
            }
        }
        let touched: Vec<String> = self
            .tracked
            .iter()
            .filter(|tracked| tracked.dirty.swap(false, Ordering::AcqRel))
            .map(|tracked| tracked.id.clone())
            .collect();
        if !sessions_changed && !forced && touched.is_empty() {
            return None;
        }
        let sessions: Vec<Session> = self
            .tracked
            .iter()
            .map(|tracked| tracked.session.clone())
            .collect();
        let Some(session) = followed(&self.manager, &sessions) else {
            let state = MediaState::default();
            let changed = self.last.as_ref() != Some(&state);
            self.last = Some(state.clone());
            return changed.then(|| (state, String::new()));
        };
        let snapshot = snapshot(session);
        let present = has_something_to_say(&snapshot.title, &snapshot.artist);
        let state = if present {
            let meta = app_meta(&snapshot.id);
            let key = track_key(
                &snapshot.id,
                &snapshot.title,
                &snapshot.artist,
                &snapshot.album,
            );
            MediaState {
                present: true,
                rev: 0,
                session: snapshot.id.clone(),
                app: meta.name,
                title: snapshot.title.clone(),
                artist: snapshot.artist.clone(),
                playback: snapshot.playback,
                cover: self.covers.url(&key, snapshot.thumbnail.as_ref()),
                app_icon: meta.icon,
                can_play_pause: snapshot.can_play_pause,
                can_previous: snapshot.can_previous,
                can_next: snapshot.can_next,
                sessions: sessions.len() as u32,
            }
        } else {
            MediaState::default()
        };
        let followed_touched = touched.contains(&snapshot.id);
        let differs = self.last.as_ref().is_none_or(|last| {
            MediaState {
                rev: 0,
                ..last.clone()
            } != state
        });
        if !differs && !followed_touched && !forced {
            return None;
        }
        self.rev += 1;
        let state = MediaState {
            rev: self.rev,
            ..state
        };
        self.last = Some(state.clone());
        Some((state, snapshot.album))
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.tracked.clear();
        let _ = self.manager.RemoveCurrentSessionChanged(self.tokens[0]);
        let _ = self.manager.RemoveSessionsChanged(self.tokens[1]);
    }
}

/// The provider, in the Module's process ([`crate::module_host`]): it publishes through `publish`
/// until the process ends. An error (no media sessions on this Windows) ends the process, which the
/// core starts again later.
pub(super) fn serve(publish: &dyn Fn(Value)) -> Result<(), String> {
    let _com = ComApartment::initialize(COINIT_MULTITHREADED)?;
    let wake = WAKE.clone();
    // Declared after the apartment: released before it is left.
    let mut watch = Watch::start(&wake)?;
    let mut published = Instant::now() - DEBOUNCE;
    let mut held: Option<(MediaState, String)> = None;
    let mut first = true;
    loop {
        let forced = std::mem::take(&mut first) || FORCE.swap(false, Ordering::AcqRel);
        if let Some(next) = watch.step(&wake, forced) {
            held = Some(next);
        }
        let mut wait = TICK;
        if let Some((state, album)) = held.take() {
            let since = published.elapsed();
            if since >= DEBOUNCE {
                publish_state(publish, state, album);
                published = Instant::now();
            } else {
                held = Some((state, album));
                wait = DEBOUNCE - since;
            }
        }
        wake.wait(wait);
    }
}

/// What the topic says when nothing plays, or when the Module's process keeps dying.
pub(super) fn empty_state() -> Value {
    serde_json::to_value(MediaState::default()).unwrap_or_else(|_| json!({ "present": false }))
}

fn publish_state(publish: &dyn Fn(Value), state: MediaState, album: String) {
    publish(serde_json::to_value(&state).unwrap_or_else(|_| json!({ "present": false })));
    *LATEST.lock().unwrap_or_else(|e| e.into_inner()) = Some((state, album));
}

// ── Detail and commands (the Module process's request thread) ────────────────────────────────────────────────────────

thread_local! {
    /// The apartment of the detail lane's thread, joined on first use.
    static APARTMENT: std::cell::RefCell<Option<ComApartment>> =
        const { std::cell::RefCell::new(None) };
}

/// Joins the multithreaded apartment on this thread, once: Windows' asynchronous calls are waited
/// on from it.
fn in_apartment<T>(run: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    APARTMENT.with_borrow_mut(|apartment| {
        if apartment.is_none() {
            *apartment = Some(ComApartment::initialize(COINIT_MULTITHREADED)?);
        }
        Ok::<(), String>(())
    })?;
    run()
}

fn request_manager() -> Result<Manager, String> {
    Manager::RequestAsync()
        .and_then(|operation| operation.join())
        .map_err(|error| format!("media sessions unavailable: {error}"))
}

/// What the Flyout reads (module doc), in the Module's process.
pub(super) fn detail() -> Result<Value, String> {
    let detail = in_apartment(|| {
        let (state, album) = LATEST
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .unwrap_or_default();
        let mut detail = MediaDetail {
            state,
            album,
            at_ms: now_ms(),
            rate: 1.,
            ..MediaDetail::default()
        };
        if !detail.state.present {
            return Ok(detail);
        }
        let manager = request_manager()?;
        let sessions = sessions_of(&manager);
        detail.pinned = PIN
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_deref()
            .is_some_and(|pin| sessions.iter().any(|session| session_id(session) == pin));
        detail.sessions = sessions
            .iter()
            .map(|session| {
                let id = session_id(session);
                let meta = app_meta(&id);
                MediaSession {
                    playback: session_playback(session),
                    name: meta.name,
                    icon: meta.icon,
                    id,
                }
            })
            .collect();
        detail.can_open = can_open(&detail.state.session);
        if let Some(session) = sessions
            .iter()
            .find(|session| session_id(session) == detail.state.session)
        {
            let info = session.GetPlaybackInfo().ok();
            let rate = info
                .as_ref()
                .and_then(|info| info.PlaybackRate().ok())
                .and_then(|rate| rate.Value().ok())
                .unwrap_or(1.);
            detail.rate = rate;
            detail.state.playback = info
                .and_then(|info| info.PlaybackStatus().ok())
                .map_or(detail.state.playback, playback_of);
            if let Ok(timeline) = session.GetTimelineProperties() {
                let read = || -> windows::core::Result<_> {
                    Ok((
                        timeline.StartTime()?.Duration,
                        timeline.EndTime()?.Duration,
                        timeline.Position()?.Duration,
                        timeline.LastUpdatedTime()?.UniversalTime,
                    ))
                };
                if let Ok((start, end, position, updated)) = read()
                    && let Some((at, length)) = timeline_ms(
                        (start, end, position),
                        unix_ms(updated),
                        detail.at_ms as i64,
                        detail.state.playback == Playback::Playing,
                        rate,
                    )
                {
                    detail.position_ms = Some(at);
                    detail.duration_ms = Some(length);
                }
            }
        }
        Ok(detail)
    })?;
    serde_json::to_value(detail).map_err(|error| format!("media detail unreadable: {error}"))
}

/// `id` of `select_session`: `null` is Automatic, else a session id, which Windows' own list is
/// then asked about.
fn parse_session(params: &Value) -> Result<Option<String>, String> {
    match params.get("id") {
        Some(Value::Null) => Ok(None),
        Some(Value::String(id)) if !id.is_empty() && id.len() <= 512 => Ok(Some(id.clone())),
        _ => Err("media select_session: id must be a session id or null".to_owned()),
    }
}

/// Asks the followed session for a transport action; Windows answers whether the app took it.
fn transport(
    name: &'static str,
    act: impl FnOnce(&Session) -> windows::core::Result<bool>,
) -> Result<(), String> {
    in_apartment(|| {
        let manager = request_manager()?;
        let sessions = sessions_of(&manager);
        let session =
            followed(&manager, &sessions).ok_or_else(|| format!("media {name}: no session"))?;
        let accepted = act(session).map_err(|error| format!("media {name} refused: {error}"))?;
        if accepted {
            Ok(())
        } else {
            Err(format!("media {name}: the application did not accept it"))
        }
    })
}

/// The command `module.media.<name>`, in the Module's process.
pub(super) fn command(name: &str, params: &Value) -> Result<Value, String> {
    match name {
        names::PLAY_PAUSE => transport("play_pause", |session| {
            session.TryTogglePlayPauseAsync()?.join()
        })?,
        names::NEXT => transport("next", |session| session.TrySkipNextAsync()?.join())?,
        names::PREVIOUS => transport("previous", |session| session.TrySkipPreviousAsync()?.join())?,
        names::SELECT_SESSION => {
            let wanted = parse_session(params)?;
            in_apartment(|| {
                if let Some(id) = &wanted {
                    let sessions = sessions_of(&request_manager()?);
                    if !sessions.iter().any(|session| &session_id(session) == id) {
                        return Err("media select_session: not a session Windows has".to_owned());
                    }
                }
                *PIN.lock().unwrap_or_else(|e| e.into_inner()) = wanted;
                FORCE.store(true, Ordering::Release);
                WAKE.signal();
                Ok(())
            })?;
        }
        names::OPEN_APP => in_apartment(|| {
            let manager = request_manager()?;
            let sessions = sessions_of(&manager);
            let id = followed(&manager, &sessions)
                .map(session_id)
                .filter(|id| can_open(id))
                .ok_or_else(|| "media open_app: the application cannot be opened".to_owned())?;
            open_app(&id)
        })?,
        other => return Err(super::unknown_command(TOPIC, other)),
    }
    Ok(json!({}))
}

/// Opens (or brings up) a packaged application by its id, as the Start menu does.
fn open_app(id: &str) -> Result<(), String> {
    if !can_open(id) {
        return Err("media open_app: not an application id".to_owned());
    }
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    std::process::Command::new(std::path::Path::new(&root).join("explorer.exe"))
        .arg(format!("shell:AppsFolder\\{id}"))
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("media open_app refused: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|id| (*id).to_owned()).collect()
    }

    #[test]
    fn automatic_follows_windows_and_a_pin_lasts_until_its_session_closes() {
        let sessions = ids(&["spotify", "edge", "vlc"]);
        // Automatic: the one Windows controls.
        assert_eq!(
            choose(&sessions, Some("edge"), None),
            (Some("edge".into()), false)
        );
        // Pinned: that one, whatever Windows controls.
        assert_eq!(
            choose(&sessions, Some("edge"), Some("vlc")),
            (Some("vlc".into()), true)
        );
        // The pinned session closed: back to Windows' choice, and the pin is not kept.
        assert_eq!(
            choose(&ids(&["spotify", "edge"]), Some("edge"), Some("vlc")),
            (Some("edge".into()), false)
        );
        // Windows controls nothing known: the first session. No session: none.
        assert_eq!(
            choose(&sessions, Some("gone"), None),
            (Some("spotify".into()), false)
        );
        assert_eq!(choose(&[], None, Some("vlc")), (None, false));
    }

    #[test]
    fn an_empty_session_has_nothing_to_say() {
        assert!(has_something_to_say("Slow Tide", ""));
        assert!(has_something_to_say("", "Harbour Lights"));
        assert!(!has_something_to_say("", ""));
        assert!(!has_something_to_say("  ", "\t"));
    }

    #[test]
    fn a_track_is_its_session_and_its_tags() {
        let a = track_key("spotify", "Slow Tide", "Harbour Lights", "Low Season");
        assert_eq!(
            a,
            track_key("spotify", "Slow Tide", "Harbour Lights", "Low Season")
        );
        assert_ne!(
            a,
            track_key("edge", "Slow Tide", "Harbour Lights", "Low Season")
        );
        assert_ne!(a, track_key("spotify", "Slow Tide", "Harbour Lights", ""));
        // A tag cannot slide into its neighbour.
        assert_ne!(track_key("s", "ab", "c", ""), track_key("s", "a", "bc", ""));
    }

    #[test]
    fn only_a_packaged_id_is_opened_and_only_what_an_id_is_made_of() {
        assert!(can_open("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"));
        assert!(!can_open("Spotify.exe"));
        assert!(valid_app_id("Spotify.exe"));
        for refused in [
            "",
            "-Embedding",
            "a b!c",
            "a\\b!c",
            "a&b!c",
            "a\"b!c",
            "a;b!c",
        ] {
            assert!(!valid_app_id(refused), "{refused:?}");
            assert!(!can_open(refused), "{refused:?}");
        }
        assert!(!valid_app_id(&"a".repeat(257)));
    }

    #[test]
    fn an_application_is_named_from_its_id() {
        for (id, name) in [
            ("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify", "Spotify"),
            ("Spotify.exe", "Spotify"),
            ("MSEdge", "Microsoft Edge"),
            ("chrome.exe", "Google Chrome"),
            (
                "Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic",
                "Media Player",
            ),
            ("Vendor.CoolPlayer_abc!App", "App"),
            ("CoolPlayer.exe", "Cool Player"),
            ("", "Media player"),
            ("F0DC299D809B9700", "Media player"),
        ] {
            assert_eq!(app_name(id), name, "{id}");
        }
    }

    #[test]
    fn windows_time_is_converted_to_the_unix_epoch() {
        assert_eq!(unix_ms(116_444_736_000_000_000), 0);
        assert_eq!(unix_ms(116_444_736_000_000_000 + 10_000 * 1_500), 1_500);
    }

    #[test]
    fn the_position_runs_on_while_playing_and_stays_while_paused() {
        let ms = |n: i64| n * 10_000;
        let line = (ms(0), ms(240_000), ms(60_000));
        // Playing: 2 s since the report at the normal rate, and at twice that rate.
        assert_eq!(
            timeline_ms(line, 1_000, 3_000, true, 1.),
            Some((62_000, 240_000))
        );
        assert_eq!(
            timeline_ms(line, 1_000, 3_000, true, 2.),
            Some((64_000, 240_000))
        );
        // Paused: the reported position.
        assert_eq!(
            timeline_ms(line, 1_000, 3_000, false, 1.),
            Some((60_000, 240_000))
        );
        // Never past the end, never before the start, a report in the future counts for nothing.
        assert_eq!(
            timeline_ms(line, 0, 1_000_000, true, 1.),
            Some((240_000, 240_000))
        );
        assert_eq!(
            timeline_ms((ms(0), ms(10_000), ms(-5_000)), 0, 0, false, 1.),
            Some((0, 10_000))
        );
        assert_eq!(
            timeline_ms(line, 5_000, 3_000, true, 1.),
            Some((60_000, 240_000))
        );
        // A track that starts after zero (a chapter): the position is counted from its start.
        assert_eq!(
            timeline_ms((ms(30_000), ms(90_000), ms(40_000)), 0, 0, false, 1.),
            Some((10_000, 60_000))
        );
        // Live stream, or no timeline: none. A rate that is not a number does not move it.
        assert_eq!(timeline_ms((0, 0, 0), 0, 0, true, 1.), None);
        assert_eq!(
            timeline_ms(line, 0, 5_000, true, f64::NAN),
            Some((60_000, 240_000))
        );
    }

    #[test]
    fn a_session_is_named_by_a_valid_id_or_null() {
        assert_eq!(parse_session(&json!({ "id": null })), Ok(None));
        assert_eq!(
            parse_session(&json!({ "id": "Spotify.exe" })),
            Ok(Some("Spotify.exe".into()))
        );
        for refused in [
            json!({}),
            json!({ "id": 3 }),
            json!({ "id": "" }),
            json!({ "id": "x".repeat(513) }),
        ] {
            assert!(parse_session(&refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn a_malformed_command_is_refused_before_any_call() {
        let error = command("nothing_yet", &json!({})).unwrap_err();
        assert!(error.contains("media"), "{error}");
        assert!(command(names::SELECT_SESSION, &json!({ "id": 1 })).is_err());
        assert!(command(names::SELECT_SESSION, &json!({})).is_err());
    }

    #[test]
    fn the_wake_is_a_one_shot_signal() {
        let wake = Wake {
            raised: Mutex::new(false),
            ring: Condvar::new(),
        };
        assert!(!wake.wait(Duration::from_millis(5)));
        wake.signal();
        assert!(wake.wait(Duration::from_secs(5)));
        // Taken: the next wait sleeps again.
        assert!(!wake.wait(Duration::from_millis(5)));
    }

    /// One reading of the real sessions: what this machine answers (run once, by hand). It only
    /// reads: no transport command is sent, so nothing plays, pauses or skips.
    #[test]
    #[ignore = "requires the live Windows media sessions"]
    fn spike_real_sessions() {
        let _com = ComApartment::initialize(COINIT_MULTITHREADED).unwrap();
        let manager = request_manager().unwrap();
        let sessions = sessions_of(&manager);
        println!("sessions: {}", sessions.len());
        println!(
            "current: {:?}",
            manager
                .GetCurrentSession()
                .ok()
                .map(|session| session_id(&session))
        );
        let mut covers = Covers::new();
        for session in &sessions {
            let shot = snapshot(session);
            println!(
                "{:?}: title={:?} artist={:?} album={:?} {:?} controls(play_pause={}, prev={}, next={}) thumbnail={}",
                shot.id,
                shot.title,
                shot.artist,
                shot.album,
                shot.playback,
                shot.can_play_pause,
                shot.can_previous,
                shot.can_next,
                shot.thumbnail.is_some()
            );
            println!("  name: {}", app_name(&shot.id));
            let key = track_key(&shot.id, &shot.title, &shot.artist, &shot.album);
            println!("  cover: {:?}", covers.url(&key, shot.thumbnail.as_ref()));
            if let Ok(timeline) = session.GetTimelineProperties() {
                println!(
                    "  timeline: start={:?} end={:?} position={:?}",
                    timeline.StartTime().map(|time| time.Duration),
                    timeline.EndTime().map(|time| time.Duration),
                    timeline.Position().map(|time| time.Duration)
                );
            }
        }
        // The covers of the spike are not kept in the icon cache; one copy is left to look at.
        if let Some(entry) = covers.entries.iter().find_map(|entry| entry.file.as_ref()) {
            let target = std::env::temp_dir().join("loof-media-spike-cover.png");
            let _ = std::fs::copy(covers.cache.join(entry), &target);
            println!("  cover copy: {}", target.display());
        }
        cover::sweep(&covers.cache);
    }
}
