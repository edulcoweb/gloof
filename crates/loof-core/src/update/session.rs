//! The update service of the running session: what Settings' *Updates* page asks.
//!
//! One shared state (phase, last check, its date) behind a `Mutex`; every change is pushed whole
//! to the Settings connection on [`UPDATE_TOPIC`] and every method answers with the same
//! [`UpdateStatus`]. Slow work runs on a worker thread so that no WebSocket handler waits for the
//! network or the disk:
//!
//! - `check` reads the feed (`Checking`, then `Idle` or `Failed`);
//! - `apply` runs [`prepare`] (`Downloading`, `Preparing`), then [`quiesce`] hands over to the
//!   guardian (`Restarting`), then it requests the normal shutdown of the session, the way the
//!   tray's Quit does. The guardian waits for this core to exit before it swaps.
//!
//! The public installation reads its releases on gloof.app ([`PUBLIC_FEED`]). `LOOF_UPDATE_FEED`
//! (a folder or an address) replaces it for tests; without either, as for the disposable identity,
//! the service reports why it is blocked and refuses to check or apply.
//!
//! Without waiting for Settings, an unblocked core also checks the feed on its own, a few minutes
//! after the start and then every few hours ([`Schedule`]), and tells the Bar: the first
//! Status bar of the primary monitor receives an [`OfferEvent`] whenever what it offers changes.
//! The user can hide that offer there until a more recent release comes (`update.offer.dismiss`);
//! Settings keeps showing the update.
//!
//! Every check reads the manifest of the channel the installation follows ([`channel`]), and
//! offers only a release strictly newer than the installed one. `set_channel` writes the user's
//! choice and checks the new channel at once: towards a less stable channel the newer release is
//! offered as any update (the whole transaction); towards a more stable one, gloof stays on
//! its version until that channel has a newer one, and the status says which version the channel
//! is at (`channel_latest`). The choice is refused while anything runs or a transaction is open,
//! so that a check, a download or a swap always belongs to one channel.
//!
//! *Check automatically* (`update\auto_check.json`, on by default) gates the autonomous
//! checks only: off, the scheduler skips its turns and nothing checks but the user. The status
//! also carries the recent transactions: `update\transaction.json` holds only the last one,
//! so the core keeps a record of each closed transaction in its own folder
//! (`update\<id>\transaction.json`) before a new one may replace it, and reads the history from
//! there; and the release notes of the installed release, read once from its package manifest.
//!
//! The same service runs *Repair gloof…* (`settings.system.repair.*`): the diagnostic,
//! read on demand with no effect, then the repair of the installed version on a worker thread
//! ([`super::repair::prepare`], then [`quiesce`] and the normal shutdown, like *Update and
//! restart*). Its phase is pushed on [`REPAIR_TOPIC`]. A repair and an update never run together,
//! and neither starts while a transaction is open. The repair needs no feed: without one, or
//! offline, it takes the package `packages\` keeps when its SHA-256 is known. A version the setup
//! installed gets that SHA-256 after the first check that reaches the feed: the check's
//! worker thread hashes the package once and records it when the feed's entry matches.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, RwLock};
use std::time::{Duration, Instant};

use loof_ipc::maintenance::{
    REPAIR_TOPIC, RepairDiagnosis, RepairPhase, RepairRequest, RepairStatus,
    method as maintenance_method,
};
use loof_ipc::update::{
    ApplyRequest, Attempt, Available, Channel, DismissRequest, HISTORY_LEN, LOG_TAIL_LINES,
    LastState, LastUpdate, OFFER_TOPIC, OfferDismiss, OfferEvent, Phase, SetAutoCheckRequest,
    SetChannelRequest, ThemeWaiting, ThemesDismiss, UPDATE_TOPIC, UpdateStatus, method,
};
use loof_ipc::{RpcError, SurfaceId, ToUi};
use loof_profile::install::update as files;
use loof_update::history::{History, InstalledPackage};
use loof_update::transaction::{State, Transaction};
use serde::de::DeserializeOwned;
use serde_json::Value;
use velopack::VelopackAsset;
use velopack::locator::VelopackLocatorConfig;

use super::offer::{BarSlot, Schedule, Sent, is_primary_monitor, plan, target_bar};
use super::repair::{self, Refused};
use super::{
    Feed, PUBLIC_FEED, Refusal, Step, channel, channel_has_release, eligible_root, feed_source,
    open_feed_located, prepare, quiesce,
};
use crate::publisher::Publisher;

/// The feed for tests: a folder or an address, in place of the public one.
const FEED_ENV: &str = "LOOF_UPDATE_FEED";
const NO_SOURCE: &str = "No update source for this installation.";
/// `settings.update.apply` refused: blocked, busy, nothing on offer, another version, or the
/// explicit choice missing. Also `settings.update.set_channel` refused.
const REFUSED: i32 = -32019;

static SERVICE: OnceLock<Arc<Service>> = OnceLock::new();

/// Starts the service of this session. `shutdown` is the flag the supervisor polls to stop the
/// shell (the tray's Quit sets it too). `bars` are the declared Bars, in order: the first one on
/// the primary monitor receives the offer.
pub fn install(publisher: Arc<Publisher>, shutdown: Arc<AtomicBool>, bars: Vec<BarSlot>) {
    let public = std::env::current_exe()
        .is_ok_and(|exe| loof_profile::install::public_install_root(&exe).is_some());
    let gate = Gate::new(eligible_root(), feed_of(std::env::var_os(FEED_ENV), public));
    let service = Service::new(
        gate,
        crate::settings::installed_app_version(),
        publisher,
        shutdown,
    )
    .with_bars(bars, is_primary_monitor)
    .with_installed_notes(installed_release_notes());
    let service = Arc::new(service);
    // A blocked core (candidate session, development build, no feed) has nothing to check.
    if service.gate.ready().is_some() {
        spawn_scheduler(service.clone(), Schedule::from_env());
    }
    if service.gate.root.is_some() {
        spawn_guardian_purge();
    }
    let _ = SERVICE.set(service);
}

/// Removes the guardian copies of the past transactions from `%TEMP%`, off the start path:
/// the temporary folder may be large.
fn spawn_guardian_purge() {
    let spawned = std::thread::Builder::new()
        .name("loof-update-purge".into())
        .spawn(|| {
            let temp = std::env::temp_dir();
            let removed =
                loof_update::guardian_copies::purge(&temp, loof_update::guardian_copies::MIN_AGE);
            if removed > 0 {
                eprintln!(
                    "[loof-core] {removed} old guardian copies removed from {}",
                    temp.display()
                );
            }
        });
    if let Err(error) = spawned {
        eprintln!("[loof-core] guardian copies not purged: {error}");
    }
}

/// Executes a `settings.update.*` command.
pub fn handle_command(method: &str, params: &Value) -> Result<Value, RpcError> {
    let Some(service) = SERVICE.get() else {
        return Err(RpcError {
            code: -32000,
            message: "Update service unavailable".into(),
        });
    };
    service.handle(method, params)
}

/// Executes a `settings.system.repair.*` command.
pub fn handle_repair_command(method: &str, params: &Value) -> Result<Value, RpcError> {
    let Some(service) = SERVICE.get() else {
        return Err(RpcError {
            code: -32000,
            message: "Repair service unavailable".into(),
        });
    };
    service.handle_repair(method, params)
}

/// The Theme updates the Bar's element shows, beside the update of gloof. The core's
/// Settings state provides them once it exists; the service reads them at each push.
pub trait ThemeSource: Send + Sync {
    /// The Theme updates to show now: none when the user hid every one still waiting.
    fn shown(&self) -> Vec<ThemeWaiting>;
    /// The user hid the element for `showed`.
    fn hide(&self, showed: &[ThemeWaiting]);
}

/// Gives the service its [`ThemeSource`] and pushes what the Bar must show. Once per session.
pub fn attach_themes(source: Arc<dyn ThemeSource>) {
    if let Some(service) = SERVICE.get() {
        let _ = service.themes.set(source);
        service.push_offer();
    }
}

/// Pushes the element again if what it shows changed: after a command of Settings, which may have
/// answered a Theme update.
pub fn refresh_offer() {
    if let Some(service) = SERVICE.get() {
        service.push_offer();
    }
}

/// The declared Bars changed without a restart of the core: a Save renamed, added, removed
/// one or moved it to another screen, and the host is relaunched with them. The new target Bar is
/// told at its handshake.
pub fn set_bars(bars: Vec<BarSlot>) {
    if let Some(service) = SERVICE.get()
        && let Ok(mut current) = service.bars.write()
    {
        *current = bars;
    }
}

/// Tells a Bar that has just said hello what it should show, `null` included. Nothing for any
/// Bar but the target, or before the service exists.
pub fn offer_at_handshake(conn_id: u64, surface: &SurfaceId) {
    if let Some(service) = SERVICE.get() {
        service.offer_at_handshake(conn_id, surface);
    }
}

/// The release notes of the installed release, as its package manifest (`current\sq.version`)
/// carries them (`vpk pack --releaseNotes`); empty outside an installation.
fn installed_release_notes() -> String {
    use velopack::locator::{LocationContext, auto_locate_app_manifest};
    auto_locate_app_manifest(LocationContext::FromCurrentExe)
        .map(|locator| locator.get_manifest().release_notes)
        .unwrap_or_default()
}

/// The autonomous checks: the first one after `schedule.first`, then one every `schedule.every`,
/// each skipped while *Check automatically* is off. A daemon thread, so it never holds the process;
/// it also stops by itself once the session is asked to end. `check` does nothing while another
/// operation runs.
fn spawn_scheduler(service: Arc<Service>, schedule: Schedule) {
    let spawned = std::thread::Builder::new()
        .name("loof-update-check".into())
        .spawn(move || {
            let mut done = 0;
            while sleep_unless_shutdown(&service.shutdown, schedule.delay(done)) {
                if service.lock().auto_check {
                    service.check_as(false);
                }
                done += 1;
            }
        });
    if let Err(error) = spawned {
        eprintln!("[loof-core] update checks not scheduled: {error}");
    }
}

/// Sleeps `length` in short steps; `false` when the shutdown was requested meanwhile.
fn sleep_unless_shutdown(shutdown: &AtomicBool, length: Duration) -> bool {
    const STEP: Duration = Duration::from_secs(1);
    let end = Instant::now() + length;
    loop {
        if shutdown.load(Ordering::Acquire) {
            return false;
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return true;
        }
        std::thread::sleep(left.min(STEP));
    }
}

/// Where this core may update from, or why it may not.
struct Gate {
    /// The install root, whenever the core is allowed to update at all.
    root: Option<PathBuf>,
    feed: Option<Feed>,
    blocked: Option<String>,
    /// Why this core cannot repair its installation, for the user; `None` with a root. A repair
    /// needs no feed.
    repair_blocked: Option<String>,
}

/// The feed of this installation: `LOOF_UPDATE_FEED` when set, else gloof.app for the public
/// installation, else none.
fn feed_of(env: Option<OsString>, public: bool) -> Result<Option<Feed>, String> {
    match env {
        Some(text) => Feed::parse(&text),
        None => Ok(public.then(|| Feed::Http(PUBLIC_FEED.to_owned()))),
    }
}

impl Gate {
    fn new(root: Result<PathBuf, Refusal>, feed: Result<Option<Feed>, String>) -> Self {
        match root {
            Err(refusal) => Self {
                root: None,
                feed: None,
                blocked: Some(refusal.for_user()),
                repair_blocked: Some(refusal.for_repair()),
            },
            Ok(root) => {
                let (feed, blocked) = match feed {
                    Ok(Some(feed)) => (Some(feed), None),
                    Ok(None) => (None, Some(NO_SOURCE.to_owned())),
                    Err(error) => (
                        None,
                        Some(format!("The update source is not usable: {error}")),
                    ),
                };
                Self {
                    blocked,
                    root: Some(root),
                    feed,
                    repair_blocked: None,
                }
            }
        }
    }

    /// The install root and the feed, when nothing blocks.
    fn ready(&self) -> Option<(&Path, &Feed)> {
        match (&self.root, &self.feed, &self.blocked) {
            (Some(root), Some(feed), None) => Some((root.as_path(), feed)),
            _ => None,
        }
    }
}

struct Shared {
    phase: Phase,
    available: Option<Available>,
    /// The followed channel's latest release when nothing newer is on offer.
    channel_latest: Option<String>,
    /// The public channels whose manifest held no release at the last check.
    empty_channels: Vec<Channel>,
    checked_unix_ms: Option<u64>,
    /// The channel this installation follows (`update\channel.json`, else the inscribed one);
    /// `None` outside an installation.
    channel: Option<String>,
    /// The version whose Bar element the user hid (`update\dismissed.json`).
    dismissed: Option<String>,
    /// *Check automatically* (`update\auto_check.json`).
    auto_check: bool,
    /// Where *Repair gloof…* stands.
    repair: RepairPhase,
}

struct Service {
    gate: Gate,
    current_version: String,
    /// The release notes of the installed release (Markdown), read once.
    installed_notes: String,
    publisher: Arc<Publisher>,
    shutdown: Arc<AtomicBool>,
    shared: Mutex<Shared>,
    /// The declared Bars, in order, and how to tell the primary monitor (a parameter for tests). A
    /// Save that changes the set of surfaces replaces them ([`set_bars`]).
    bars: RwLock<Vec<BarSlot>>,
    on_primary_monitor: fn(&str) -> bool,
    /// What the Bar was last told. Held while pushing, so that two threads cannot send an older
    /// offer after a newer one. Taken before `shared`, never the other way round.
    offer_sent: Mutex<Option<Sent>>,
    /// The Theme updates, once Settings' state exists.
    themes: OnceLock<Arc<dyn ThemeSource>>,
    /// Whether the digest of the installed package is settled for this session: known,
    /// recorded, or refused after hashing. The checks then stop looking at it.
    installed_digest_settled: AtomicBool,
    /// Held for writing by a test that must see a check still running: the check's worker waits
    /// for it before it ends.
    #[cfg(test)]
    checks_held: RwLock<()>,
}

impl Service {
    fn new(
        gate: Gate,
        current_version: String,
        publisher: Arc<Publisher>,
        shutdown: Arc<AtomicBool>,
    ) -> Self {
        let dismissed = gate
            .root
            .as_deref()
            .and_then(loof_update::offer::load_dismissed);
        let channel = gate
            .root
            .as_deref()
            .and_then(|root| match channel::followed(root) {
                Ok(channel) => Some(channel),
                Err(error) => {
                    eprintln!("[loof-core] no update channel: {error}");
                    None
                }
            });
        let auto_check = gate
            .root
            .as_deref()
            .is_none_or(loof_update::auto_check::load);
        // The transaction a guardian closed since the last session: recorded before a new one
        // may replace it.
        if let Some(root) = gate.root.as_deref() {
            remember(root);
        }
        Self {
            gate,
            current_version,
            installed_notes: String::new(),
            publisher,
            shutdown,
            shared: Mutex::new(Shared {
                phase: Phase::Idle,
                available: None,
                channel_latest: None,
                empty_channels: Vec::new(),
                checked_unix_ms: None,
                channel,
                dismissed,
                auto_check,
                repair: RepairPhase::Idle,
            }),
            bars: RwLock::new(Vec::new()),
            on_primary_monitor: |_| false,
            offer_sent: Mutex::new(None),
            themes: OnceLock::new(),
            installed_digest_settled: AtomicBool::new(false),
            #[cfg(test)]
            checks_held: RwLock::new(()),
        }
    }

    fn with_bars(mut self, bars: Vec<BarSlot>, on_primary_monitor: fn(&str) -> bool) -> Self {
        self.bars = RwLock::new(bars);
        self.on_primary_monitor = on_primary_monitor;
        self
    }

    fn with_installed_notes(mut self, notes: String) -> Self {
        self.installed_notes = notes;
        self
    }

    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn handle(self: &Arc<Self>, method_name: &str, params: &Value) -> Result<Value, RpcError> {
        let status = match method_name {
            method::STATUS => self.status(),
            method::CHECK => self.check(),
            method::APPLY => self.apply(parse(params)?)?,
            method::DISMISS => self.dismiss(parse(params)?)?,
            method::SET_CHANNEL => self.set_channel(parse(params)?)?,
            method::SET_AUTO_CHECK => self.set_auto_check(parse(params)?)?,
            method::OFFER_DISMISS => {
                self.dismiss_offer(&parse::<OfferDismiss>(params)?);
                return Ok(serde_json::json!({}));
            }
            method::THEMES_DISMISS => {
                self.dismiss_themes(&parse::<ThemesDismiss>(params)?);
                return Ok(serde_json::json!({}));
            }
            other => {
                return Err(RpcError {
                    code: -32601,
                    message: format!("unknown update method: {other}"),
                });
            }
        };
        serde_json::to_value(status).map_err(|error| RpcError {
            code: -32000,
            message: format!("update status not serializable: {error}"),
        })
    }

    /// Never touches the feed: the last check's result is the one kept in memory.
    fn status(&self) -> UpdateStatus {
        self.view(
            self.gate
                .root
                .as_deref()
                .map(history_on_disk)
                .unwrap_or_default(),
        )
    }

    /// The status with `history` given: the Bar's offer does not depend on the transactions, so
    /// it skips the disk.
    fn view(&self, history: Vec<LastUpdate>) -> UpdateStatus {
        let shared = self.lock();
        UpdateStatus {
            current_version: self.current_version.clone(),
            blocked: self.gate.blocked.clone(),
            phase: shared.phase.clone(),
            available: shared.available.clone(),
            checked_unix_ms: shared.checked_unix_ms,
            history,
            channel: shared.channel.as_deref().and_then(Channel::from_name),
            channel_latest: shared.channel_latest.clone(),
            empty_channels: shared.empty_channels.clone(),
            auto_check: shared.auto_check,
            installed_notes_markdown: self.installed_notes.clone(),
        }
    }

    /// Pushes the current status to Settings, and the offer to the Bar if it changed, and gives
    /// the status back.
    fn push(&self) -> UpdateStatus {
        let status = self.status();
        if let Ok(payload) = serde_json::to_value(&status) {
            self.publisher.broadcast_to_surface(
                &SurfaceId::internal_settings(),
                &ToUi::event(UPDATE_TOPIC, 0, payload),
            );
        }
        self.push_offer();
        status
    }

    /// What the Bar offers now: the signalled release, unless the user hid that very version, and
    /// the Theme updates the user did not hide.
    fn current_offer(&self) -> OfferEvent {
        let dismissed = self.lock().dismissed.clone();
        OfferEvent {
            offer: self.view(Vec::new()).bar_offer(dismissed.as_deref()),
            themes: self
                .themes
                .get()
                .map(|source| source.shown())
                .unwrap_or_default(),
        }
    }

    /// The Bar that receives the offer now, from the Bars' monitors as they resolve at this
    /// moment: a change of display topology is noticed at the next push or handshake.
    fn target(&self) -> Option<SurfaceId> {
        let bars = self.bars.read().unwrap_or_else(PoisonError::into_inner);
        target_bar(&bars, self.on_primary_monitor).cloned()
    }

    /// Sends the offer to the target Bar when it differs from what was last sent there.
    fn push_offer(&self) {
        if self
            .bars
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
        {
            return;
        }
        let mut sent = self
            .offer_sent
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (target, offer) = (self.target(), self.current_offer());
        for (surface, event) in plan(sent.as_ref(), target.as_ref(), offer.clone()) {
            self.send_offer(&surface, &event);
        }
        *sent = Sent::after(target.as_ref(), offer);
    }

    fn send_offer(&self, surface: &SurfaceId, event: &OfferEvent) {
        if let Ok(payload) = serde_json::to_value(event) {
            self.publisher
                .broadcast_to_surface(surface, &ToUi::event(OFFER_TOPIC, 0, payload));
        }
    }

    /// A Bar connected: it gets the offer whatever was sent before (it may be a new connection of
    /// the same surface), if it is the target.
    fn offer_at_handshake(&self, conn_id: u64, surface: &SurfaceId) {
        let mut sent = self
            .offer_sent
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (target, offer) = (self.target(), self.current_offer());
        if target.as_ref() != Some(surface) {
            return;
        }
        let next = Sent::after(target.as_ref(), offer);
        if let Some(next) = &next
            && let Ok(payload) = serde_json::to_value(&next.event)
        {
            self.publisher
                .send_to(conn_id, &ToUi::event(OFFER_TOPIC, 0, payload));
        }
        *sent = next;
    }

    /// The user hid the Bar's element for `request.version`. Only the version on offer is
    /// remembered: a stale request (the offer moved on) changes nothing.
    fn dismiss_offer(&self, request: &OfferDismiss) {
        // A download or a preparation under way is shown, not offered: nothing to hide.
        let on_offer = self
            .current_offer()
            .offer
            .is_some_and(|offer| offer.version == request.version && offer.state.calls());
        if !on_offer {
            return;
        }
        if let Some(root) = self.gate.root.as_deref()
            && let Err(error) = loof_update::offer::save_dismissed(root, &request.version)
        {
            // Hidden for this session at least; the next one shows it again.
            eprintln!("[loof-core] dismissed update offer not saved: {error}");
        }
        self.lock().dismissed = Some(request.version.clone());
        self.push_offer();
    }

    /// The user hid the Bar's element for the Theme updates it showed.
    fn dismiss_themes(&self, request: &ThemesDismiss) {
        if let Some(source) = self.themes.get() {
            source.hide(&request.themes);
            self.push_offer();
        }
    }

    /// Changes the shared state, then pushes it. The lock is released before the push, which
    /// reads the state again.
    fn change(&self, change: impl FnOnce(&mut Shared)) -> UpdateStatus {
        change(&mut self.lock());
        self.push()
    }

    /// A check the user asked for (Settings' *Check now*, or Settings connecting).
    fn check(self: &Arc<Self>) -> UpdateStatus {
        self.check_as(true)
    }

    /// `asked`: a failure is the user's to see. An autonomous check that fails (offline, feed
    /// unreachable) only logs and leaves the status as it was: nobody asked for it.
    fn check_as(self: &Arc<Self>, asked: bool) -> UpdateStatus {
        let Some((root, feed)) = self.gate.ready() else {
            return self.status();
        };
        let before = {
            let mut shared = self.lock();
            if busy(&shared.phase) {
                None
            } else {
                Some(std::mem::replace(&mut shared.phase, Phase::Checking))
            }
        };
        let Some(before) = before else {
            return self.status();
        };
        let status = self.push();
        let (service, root, feed) = (self.clone(), root.to_path_buf(), feed.clone());
        let quiet = (!asked).then_some(before);
        std::thread::spawn(move || service.run_check(&root, &feed, quiet));
        status
    }

    /// `quiet` holds the phase to restore when an autonomous check fails.
    fn run_check(&self, root: &Path, feed: &Feed, quiet: Option<Phase>) {
        #[cfg(test)]
        let _held = self
            .checks_held
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let outcome = check_feed(root, feed);
        if let Err(error) = &outcome {
            eprintln!("[loof-core] update check failed: {error}");
        }
        let reached = outcome.is_ok();
        self.change(|shared| match (outcome, quiet) {
            (Ok(checked), _) => {
                shared.checked_unix_ms = Some(loof_update::unix_ms());
                shared.available = checked.available;
                shared.channel_latest = checked.channel_latest;
                shared.empty_channels = checked.empty_channels;
                shared.phase = Phase::Idle;
            }
            (Err(_), Some(before)) => shared.phase = before,
            (Err(error), None) => {
                shared.checked_unix_ms = Some(loof_update::unix_ms());
                shared.phase = Phase::Failed {
                    message: cause(&error),
                    attempt: Attempt::Check,
                };
            }
        });
        // After the status is out: the first check that reaches the feed authenticates the
        // installed package, on this worker thread.
        if reached {
            self.record_installed_digest(root, feed);
        }
    }

    /// Records the digest of the installed package once the feed vouches for it, so that
    /// an installation the setup made can be repaired offline. Once per session at most it reads
    /// the package; a known digest costs a read of `update\history.json`, the check's own.
    fn record_installed_digest(&self, root: &Path, feed: &Feed) {
        if self.installed_digest_settled.load(Ordering::Acquire) {
            return;
        }
        let settled = match repair::record_installed_digest(root, feed) {
            Ok(InstalledPackage::Known) => true,
            Ok(InstalledPackage::Recorded(sha256)) => {
                eprintln!(
                    "[loof-core] package of the installed {} recorded: {sha256}",
                    self.current_version
                );
                true
            }
            Ok(InstalledPackage::Mismatch(why)) => {
                eprintln!("[loof-core] installed package not recorded, the feed refutes it: {why}");
                true
            }
            Ok(InstalledPackage::Unavailable(why)) => {
                eprintln!("[loof-core] installed package not recorded yet: {why}");
                false
            }
            Err(error) => {
                eprintln!("[loof-core] installed package not recorded yet: {error}");
                false
            }
        };
        if settled {
            self.installed_digest_settled.store(true, Ordering::Release);
        }
    }

    fn apply(self: &Arc<Self>, request: ApplyRequest) -> Result<UpdateStatus, RpcError> {
        let (root, feed) = {
            let mut shared = self.lock();
            if shared.repair.is_busy() {
                return Err(refused(
                    "gloof is being repaired: update it when the repair ends.".into(),
                ));
            }
            validate_apply(
                self.gate.blocked.as_deref(),
                &shared.phase,
                shared.available.as_ref(),
                &request,
            )
            .map_err(refused)?;
            let Some((root, feed)) = self.gate.ready() else {
                return Err(refused("Updates are not available.".into()));
            };
            shared.phase = Phase::Downloading { percent: 0 };
            (root.to_path_buf(), feed.clone())
        };
        // The transaction this attempt replaces stays in the history.
        remember(&root);
        let status = self.push();
        let service = self.clone();
        std::thread::spawn(move || service.run_apply(&root, &feed, &request));
        Ok(status)
    }

    fn run_apply(&self, root: &Path, feed: &Feed, request: &ApplyRequest) {
        let started = loof_update::unix_ms();
        if let Err(error) = self.hand_over(root, feed, request) {
            eprintln!("[loof-core] update to {} failed: {error}", request.version);
            // The user watched it fail live: its aborted transaction needs no banner later.
            acknowledge_attempt(root, started);
            remember(root);
            self.change(|shared| {
                shared.phase = Phase::Failed {
                    message: cause(&error),
                    attempt: Attempt::Update,
                };
            });
        }
    }

    /// N prepared, the guardian started, then the session stops. Past the guardian's start,
    /// nothing may fail: the transaction belongs to the guardian.
    fn hand_over(&self, root: &Path, feed: &Feed, request: &ApplyRequest) -> io::Result<()> {
        let last_percent = AtomicU8::new(0);
        let progress = |step: Step| match step {
            Step::Downloading(percent) => {
                // The SDK reports finer than the page shows: push whole-percent changes only.
                if last_percent.swap(percent, Ordering::Relaxed) != percent {
                    self.change(|shared| shared.phase = Phase::Downloading { percent });
                }
            }
            Step::Verifying => {
                self.change(|shared| shared.phase = Phase::Preparing);
            }
        };
        let mut transaction = prepare(
            root,
            feed,
            &request.version,
            request.accept_unproven,
            Some(&progress),
        )?;
        quiesce(&mut transaction, false)?;
        self.change(|shared| shared.phase = Phase::Restarting);
        crate::control_tray::request_shutdown(&self.shutdown);
        Ok(())
    }

    fn dismiss(&self, request: DismissRequest) -> Result<UpdateStatus, RpcError> {
        let root = self
            .gate
            .root
            .as_deref()
            .ok_or_else(|| refused("No update transaction on this core.".into()))?;
        acknowledge(root, &request.transaction_id).map_err(refused)?;
        remember(root);
        Ok(self.push())
    }

    /// *Check automatically*: written down, then honoured by the scheduler from its next turn. The
    /// same choice again changes nothing on disk.
    fn set_auto_check(&self, request: SetAutoCheckRequest) -> Result<UpdateStatus, RpcError> {
        if let Some(blocked) = &self.gate.blocked {
            return Err(refused(blocked.clone()));
        }
        let root = self
            .gate
            .root
            .as_deref()
            .ok_or_else(|| refused("Updates are not available.".into()))?;
        if self.lock().auto_check != request.enabled {
            loof_update::auto_check::save(root, request.enabled)
                .map_err(|error| refused(format!("The choice was not saved: {error}")))?;
            eprintln!(
                "[loof-core] update checks: {}",
                if request.enabled {
                    "automatic"
                } else {
                    "on demand"
                }
            );
        }
        Ok(self.change(|shared| shared.auto_check = request.enabled))
    }

    /// The user chose another channel: written down, the previous channel's offer forgotten, the
    /// new channel checked at once (a failure of that check is the user's to see). The same
    /// channel again changes nothing.
    fn set_channel(self: &Arc<Self>, request: SetChannelRequest) -> Result<UpdateStatus, RpcError> {
        let (root, feed) = {
            let mut shared = self.lock();
            let transaction = self.gate.root.as_deref().map(open_transaction);
            let changes = validate_set_channel(
                self.gate.blocked.as_deref(),
                &shared.phase,
                shared.channel.as_deref(),
                transaction.unwrap_or(Ok(false)),
                request.channel,
            )
            .map_err(refused)?;
            if !changes {
                drop(shared);
                return Ok(self.status());
            }
            let Some((root, feed)) = self.gate.ready() else {
                return Err(refused("Updates are not available.".into()));
            };
            channel::choose(root, request.channel)
                .map_err(|error| refused(format!("The channel was not saved: {error}")))?;
            eprintln!(
                "[loof-core] update channel: {} -> {}",
                shared.channel.as_deref().unwrap_or("?"),
                request.channel.as_str()
            );
            shared.channel = Some(request.channel.as_str().to_owned());
            shared.available = None;
            shared.channel_latest = None;
            shared.checked_unix_ms = None;
            shared.phase = Phase::Checking;
            (root.to_path_buf(), feed.clone())
        };
        let status = self.push();
        let service = self.clone();
        std::thread::spawn(move || service.run_check(&root, &feed, None));
        Ok(status)
    }
}

impl Service {
    fn handle_repair(
        self: &Arc<Self>,
        method_name: &str,
        params: &Value,
    ) -> Result<Value, RpcError> {
        let answer = match method_name {
            maintenance_method::REPAIR_DIAGNOSE => serde_json::to_value(self.repair_diagnosis()),
            maintenance_method::REPAIR_STATUS => serde_json::to_value(self.repair_status()),
            maintenance_method::REPAIR_START => {
                let request: RepairRequest = parse(params)?;
                serde_json::to_value(self.start_repair(request)?)
            }
            other => {
                return Err(RpcError {
                    code: -32601,
                    message: format!("unknown repair method: {other}"),
                });
            }
        };
        answer.map_err(|error| RpcError {
            code: -32000,
            message: format!("repair answer not serializable: {error}"),
        })
    }

    fn repair_status(&self) -> RepairStatus {
        RepairStatus {
            phase: self.lock().repair.clone(),
        }
    }

    /// Sets the repair's phase and pushes it to Settings.
    fn set_repair(&self, phase: RepairPhase) {
        self.lock().repair = phase;
        if let Ok(payload) = serde_json::to_value(self.repair_status()) {
            self.publisher.broadcast_to_surface(
                &SurfaceId::internal_settings(),
                &ToUi::event(REPAIR_TOPIC, 0, payload),
            );
        }
    }

    /// Why a repair cannot start now, as a sentence for the user.
    fn repair_refusal(&self) -> Option<String> {
        let Some(root) = self.gate.root.as_deref() else {
            return Some(
                self.gate
                    .repair_blocked
                    .clone()
                    .unwrap_or_else(|| "This copy of gloof cannot be repaired.".into()),
            );
        };
        {
            let shared = self.lock();
            if shared.repair.is_busy() {
                return Some("gloof is already being repaired.".into());
            }
            if busy(&shared.phase) {
                return Some("An update is in progress: repair gloof when it ends.".into());
            }
        }
        match open_transaction(root) {
            Ok(false) => None,
            Ok(true) => {
                Some("An update is still being completed: repair gloof after it ends.".into())
            }
            Err(error) => Some(error),
        }
    }

    /// The diagnostic of `current\`, with no effect; the reason a repair cannot start, if any.
    fn repair_diagnosis(&self) -> RepairDiagnosis {
        let Some(root) = self.gate.root.as_deref() else {
            return RepairDiagnosis {
                unavailable: self.repair_refusal(),
                version: self.current_version.clone(),
                ..RepairDiagnosis::default()
            };
        };
        match repair::diagnose(root) {
            Ok((version, diagnosis)) => RepairDiagnosis {
                unavailable: self.repair_refusal(),
                ..repair::for_settings(version, diagnosis)
            },
            Err(error) => RepairDiagnosis {
                unavailable: Some(format!(
                    "The installed release cannot be read ({error}): reinstall gloof with its setup."
                )),
                version: self.current_version.clone(),
                ..RepairDiagnosis::default()
            },
        }
    }

    /// Starts the repair on a worker thread; its progress follows on the topic.
    fn start_repair(self: &Arc<Self>, _request: RepairRequest) -> Result<RepairStatus, RpcError> {
        let root = {
            if let Some(refusal) = self.repair_refusal() {
                return Err(refused(refusal));
            }
            let Some(root) = self.gate.root.clone() else {
                return Err(refused("This copy of gloof cannot be repaired.".into()));
            };
            let mut shared = self.lock();
            // Checked again under the lock: two clicks start one repair.
            if shared.repair.is_busy() || busy(&shared.phase) {
                return Err(refused(
                    "gloof is already being repaired or updated.".into(),
                ));
            }
            shared.repair = RepairPhase::Downloading { percent: 0 };
            root
        };
        // The transaction this repair replaces stays in the history.
        remember(&root);
        self.set_repair(RepairPhase::Downloading { percent: 0 });
        let (service, feed) = (self.clone(), self.gate.feed.clone());
        std::thread::spawn(move || service.run_repair(&root, feed.as_ref()));
        Ok(self.repair_status())
    }

    fn run_repair(&self, root: &Path, feed: Option<&Feed>) {
        let started = loof_update::unix_ms();
        let last_percent = AtomicU8::new(u8::MAX);
        let progress = |step: Step| match step {
            Step::Downloading(percent) => {
                if last_percent.swap(percent, Ordering::Relaxed) != percent {
                    self.set_repair(RepairPhase::Downloading { percent });
                }
            }
            Step::Verifying => self.set_repair(RepairPhase::Verifying),
        };
        let handed = repair::prepare(root, feed, Some(&progress))
            .and_then(|mut transaction| quiesce(&mut transaction, false).map_err(Refused::Failed));
        match handed {
            Ok(()) => {
                self.set_repair(RepairPhase::Restarting);
                crate::control_tray::request_shutdown(&self.shutdown);
            }
            Err(refused) => {
                eprintln!("[loof-core] repair failed: {refused}");
                // The user watched it fail live: its aborted transaction needs no banner later.
                acknowledge_attempt(root, started);
                remember(root);
                self.set_repair(RepairPhase::Failed {
                    message: refused.for_user(|error| cause(error)),
                    needs_setup: matches!(refused, Refused::NoTrustedPackage(_)),
                });
            }
        }
    }
}

/// Whether a transaction of `root` is still open; an unreadable one counts as open, the safe side.
fn open_transaction(root: &Path) -> Result<bool, String> {
    Transaction::load(root)
        .map(|transaction| transaction.is_some_and(|transaction| !transaction.state.is_closed()))
        .map_err(|error| format!("The update transaction is unreadable: {error}"))
}

/// Whether `set_channel` to `requested` may proceed: `Ok(true)` when the channel changes,
/// `Ok(false)` when it is the one followed already, or why not, as a sentence for the user.
fn validate_set_channel(
    blocked: Option<&str>,
    phase: &Phase,
    followed: Option<&str>,
    transaction_open: Result<bool, String>,
    requested: Channel,
) -> Result<bool, String> {
    if let Some(blocked) = blocked {
        return Err(blocked.to_owned());
    }
    let Some(followed) = followed else {
        return Err("This installation follows no release channel.".into());
    };
    let Some(followed) = Channel::from_name(followed) else {
        return Err(format!(
            "This installation follows the test channel {followed}: its channel cannot be changed."
        ));
    };
    if followed == requested {
        return Ok(false);
    }
    if busy(phase) {
        return Err(
            "An update check or download is in progress: change the channel when it ends.".into(),
        );
    }
    if transaction_open? {
        return Err("An update is still being completed: change the channel after it ends.".into());
    }
    Ok(true)
}

fn refused(message: String) -> RpcError {
    RpcError {
        code: REFUSED,
        message,
    }
}

fn parse<T: DeserializeOwned>(params: &Value) -> Result<T, RpcError> {
    serde_json::from_value(params.clone()).map_err(|error| RpcError {
        code: -32602,
        message: format!("invalid update params: {error}"),
    })
}

/// A check, a download or a hand-over is under way: no other one starts.
fn busy(phase: &Phase) -> bool {
    !matches!(phase, Phase::Idle | Phase::Failed { .. })
}

/// Whether *Update and restart* may start for `request`, or why not, as a sentence for the user.
fn validate_apply(
    blocked: Option<&str>,
    phase: &Phase,
    available: Option<&Available>,
    request: &ApplyRequest,
) -> Result<(), String> {
    if let Some(blocked) = blocked {
        return Err(blocked.to_owned());
    }
    if busy(phase) {
        return Err("An update is already in progress.".into());
    }
    let Some(available) = available else {
        return Err("No update on offer: check for updates first.".into());
    };
    if available.manual_download {
        return Err(format!(
            "{} has a new signature: download its setup to install it.",
            available.version
        ));
    }
    if available.version != request.version {
        return Err(format!(
            "{} is not the release on offer ({}).",
            request.version, available.version
        ));
    }
    if available.needs_explicit_choice && !request.accept_unproven {
        return Err(format!(
            "{} was rolled back {} times: it applies only by explicit choice.",
            available.version, available.rollbacks
        ));
    }
    Ok(())
}

/// What a check found in the followed channel.
#[derive(Debug, PartialEq, Eq)]
struct Checked {
    /// A release strictly newer than the installed one.
    available: Option<Available>,
    /// Otherwise, the channel's latest release (equal or older), if it has any.
    channel_latest: Option<String>,
    /// The public channels whose manifest holds no release: the followed one from this
    /// very check, the others from a read of their own manifest, skipped when it fails.
    empty_channels: Vec<Channel>,
}

/// Reads the manifest of the channel `root` follows.
fn check_feed(root: &Path, feed: &Feed) -> io::Result<Checked> {
    let mut checked = check_feed_located(root, feed, None)?;
    if let Some(available) = &mut checked.available {
        let core = root.join("current").join(loof_profile::install::CORE_EXE);
        let installed = loof_update::trust::publisher_of(&core);
        mark_manual_download(available, installed.as_deref(), root, feed)?;
    }
    Ok(checked)
}

/// Marks a release signed by another publisher than `installed` as a manual download. The rule is
/// the guardian's: an unsigned installation takes any release. A manifest that names no publisher
/// leaves the decision to the guardian.
fn mark_manual_download(
    available: &mut Available,
    installed: Option<&str>,
    root: &Path,
    feed: &Feed,
) -> io::Result<()> {
    let Some(installed) = installed else {
        return Ok(());
    };
    let (source, _) = feed_source(feed)?;
    let offered = source
        .publisher_of(&channel::followed(root)?, &available.version)
        .map_err(io::Error::other)?;
    if offered.is_some_and(|offered| offered != installed) {
        available.manual_download = true;
        // Whatever happened to an automatic attempt says nothing of the setup.
        available.rollbacks = 0;
        available.needs_explicit_choice = false;
    }
    Ok(())
}

/// [`check_feed`] with an explicit Velopack locator (tests).
fn check_feed_located(
    root: &Path,
    feed: &Feed,
    locator: Option<VelopackLocatorConfig>,
) -> io::Result<Checked> {
    let channel = channel::followed(root)?;
    let (manager, _) = open_feed_located(feed, &channel, locator)?;
    let assets = manager.get_release_feed().map_err(io::Error::other)?.Assets;
    let mut checked = assess(
        &assets,
        &manager.get_current_version(),
        &History::load(root),
    );
    // Settings lists every public channel and says which have no release yet: the status
    // cannot tell that of a channel that is not followed, so the check reads their manifests too
    // (a bare `GET`, like the followed one). A test channel such as `b1` has no such list.
    if let Some(followed) = Channel::from_name(&channel) {
        let followed_is_empty = checked.available.is_none() && checked.channel_latest.is_none();
        checked.empty_channels = Channel::ALL
            .into_iter()
            .filter(|other| {
                if *other == followed {
                    followed_is_empty
                } else {
                    match channel_has_release(feed, other.as_str()) {
                        Ok(has) => !has,
                        Err(error) => {
                            eprintln!("[loof-core] channel {} not read: {error}", other.as_str());
                            false
                        }
                    }
                }
            })
            .collect();
    }
    Ok(checked)
}

/// Velopack's own rule (`check_for_updates`, which `prepare` applies): the highest full release
/// is offered when it is strictly newer than `installed`; never a downgrade, never the same
/// version from another channel. Otherwise its version is the channel's latest.
fn assess(assets: &[VelopackAsset], installed: &semver::Version, history: &History) -> Checked {
    let latest = assets
        .iter()
        .filter(|asset| asset.Type.eq_ignore_ascii_case("Full"))
        .filter_map(|asset| Some((semver::Version::parse(&asset.Version).ok()?, asset)))
        .max_by(|(left, _), (right, _)| left.cmp(right));
    match latest {
        Some((version, asset)) if version > *installed => Checked {
            available: Some(Available {
                version: asset.Version.clone(),
                notes_markdown: asset.NotesMarkdown.clone(),
                size_bytes: asset.Size,
                rollbacks: history.rollbacks(&asset.Version),
                needs_explicit_choice: !history.offers(&asset.Version),
                manual_download: false,
            }),
            channel_latest: None,
            empty_channels: Vec::new(),
        },
        Some((_, asset)) => Checked {
            available: None,
            channel_latest: Some(asset.Version.clone()),
            empty_channels: Vec::new(),
        },
        None => Checked {
            available: None,
            channel_latest: None,
            empty_channels: Vec::new(),
        },
    }
}

/// An error as the short cause Settings shows: its first letter capitalized, no final stop.
fn cause(error: &dyn std::fmt::Display) -> String {
    let text = error.to_string();
    let text = text.trim().trim_end_matches('.');
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => "Unknown error".to_owned(),
    }
}

/// The last transaction of `root` as Settings shows it, from `transaction.json` with the tail of
/// its guardian's log.
fn last_on_disk(root: &Path) -> Option<LastUpdate> {
    let transaction = Transaction::load(root).ok().flatten()?;
    Some(last_update(&transaction, || {
        let log = std::fs::read(transaction.dir().join(files::GUARDIAN_LOG)).unwrap_or_default();
        String::from_utf8_lossy(&log).into_owned()
    }))
}

/// The recent transactions of `root`, the most recent first, as Settings shows them: the last one
/// from `transaction.json`, the earlier ones from the core's ledger (`update\transactions.json`). A
/// damaged file is not worth an error there: the guardian and the next update deal with it.
fn history_on_disk(root: &Path) -> Vec<LastUpdate> {
    let last = last_on_disk(root);
    let mut history: Vec<LastUpdate> = last.iter().cloned().collect();
    history.extend(load_ledger(root).into_iter().filter(|entry| {
        last.as_ref()
            .is_none_or(|last| last.transaction_id != entry.transaction_id)
    }));
    history.truncate(HISTORY_LEN);
    history
}

/// The ledger of the closed transactions of `root`, the most recent first; empty when absent or
/// damaged.
fn load_ledger(root: &Path) -> Vec<LastUpdate> {
    std::fs::read_to_string(files::transactions_file(root))
        .ok()
        .and_then(|body| serde_json::from_str(&body).ok())
        .unwrap_or_default()
}

/// Writes the ledger through a temporary file, so that a reader never sees half of it.
fn save_ledger(root: &Path, ledger: &[LastUpdate]) -> io::Result<()> {
    let path = files::transactions_file(root);
    let body = serde_json::to_vec_pretty(ledger).map_err(io::Error::other)?;
    std::fs::create_dir_all(files::dir(root))?;
    let temporary = path.with_extension(format!("tmp.{}", std::process::id()));
    std::fs::write(&temporary, body)?;
    loof_winsys::fs::rename(&temporary, &path).inspect_err(|_| {
        let _ = std::fs::remove_file(&temporary);
    })
}

/// Enters the last transaction of `root` in the ledger once it closed, with the tail of its log,
/// so that the next transaction (which replaces `transaction.json` and removes the older folders)
/// does not erase it from the history. Nothing is written when the ledger already has it as it is;
/// a ledger that cannot be written only costs the history a line.
fn remember(root: &Path) {
    let Ok(Some(transaction)) = Transaction::load(root) else {
        return;
    };
    if !transaction.state.is_closed() {
        return;
    }
    let Some(entry) = last_on_disk(root) else {
        return;
    };
    let mut ledger = load_ledger(root);
    match ledger
        .iter_mut()
        .find(|known| known.transaction_id == entry.transaction_id)
    {
        Some(known) if *known == entry => return,
        Some(known) => *known = entry,
        None => ledger.insert(0, entry),
    }
    ledger.truncate(HISTORY_LEN);
    if let Err(error) = save_ledger(root, &ledger) {
        eprintln!(
            "[loof-core] update transaction {} not kept in the history: {error}",
            transaction.id
        );
    }
}

/// Maps a transaction to its Settings view. The guardian's log goes with anything but a commit,
/// for the diagnostic; `log` is only read then.
fn last_update(transaction: &Transaction, log: impl FnOnce() -> String) -> LastUpdate {
    let state = match transaction.state {
        State::Committed => LastState::Committed,
        State::RolledBack => LastState::RolledBack,
        State::Aborted => LastState::Aborted,
        State::Prepared
        | State::Quiescing
        | State::Swapped
        | State::Probing
        | State::RollingBack => LastState::InProgress,
    };
    LastUpdate {
        transaction_id: transaction.id.clone(),
        state,
        source_version: transaction.source_version.clone(),
        target_version: transaction.target_version.clone(),
        reason: transaction.reason.clone(),
        unproven: transaction.unproven,
        updated_unix_ms: transaction.updated_unix_ms,
        acknowledged: transaction.acknowledged,
        repair: transaction.is_repair(),
        log_tail: if state == LastState::Committed {
            Vec::new()
        } else {
            log_tail(&log())
        },
    }
}

/// The last [`LOG_TAIL_LINES`] lines of `log`.
fn log_tail(log: &str) -> Vec<String> {
    let lines: Vec<&str> = log.lines().collect();
    lines[lines.len().saturating_sub(LOG_TAIL_LINES)..]
        .iter()
        .map(|line| (*line).to_owned())
        .collect()
}

/// The user dismissed the outcome of transaction `id`: it no longer wants a banner.
fn acknowledge(root: &Path, id: &str) -> Result<(), String> {
    let mut transaction = Transaction::load(root)
        .map_err(|error| format!("The update transaction is unreadable: {error}"))?
        .filter(|transaction| transaction.id == id)
        .ok_or_else(|| "No such update transaction.".to_owned())?;
    if !transaction.state.is_closed() {
        return Err("That update is still running.".into());
    }
    if !transaction.acknowledged {
        transaction.acknowledged = true;
        transaction
            .save()
            .map_err(|error| format!("The update transaction was not saved: {error}"))?;
    }
    Ok(())
}

/// A failed attempt the user saw live: acknowledges the transaction it aborted, if it got as far
/// as opening one (`since_unix_ms` is when the attempt began).
fn acknowledge_attempt(root: &Path, since_unix_ms: u64) {
    if let Ok(Some(mut transaction)) = Transaction::load(root)
        && transaction.state == State::Aborted
        && transaction.created_unix_ms >= since_unix_ms
    {
        transaction.acknowledged = true;
        let _ = transaction.save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use loof_ipc::update::OfferState;
    use std::time::{Duration, Instant};

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "loof-core-update-session-{name}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn offer(version: &str, rollbacks: u32) -> Available {
        Available {
            version: version.into(),
            notes_markdown: String::new(),
            size_bytes: 1,
            rollbacks,
            needs_explicit_choice: rollbacks >= 2,
            manual_download: false,
        }
    }

    fn request(version: &str, accept_unproven: bool) -> ApplyRequest {
        ApplyRequest {
            version: version.into(),
            accept_unproven,
        }
    }

    fn service(root: &Path, feed: Option<&Path>) -> Arc<Service> {
        let gate = Gate::new(
            Ok(root.to_path_buf()),
            Ok(feed.map(|folder| Feed::Folder(folder.to_path_buf()))),
        );
        Arc::new(Service::new(
            gate,
            "0.1.0-test".into(),
            Arc::new(Publisher::new()),
            Arc::new(AtomicBool::new(false)),
        ))
    }

    fn wait_while(service: &Service, running: impl Fn(&Phase) -> bool) -> Phase {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let phase = service.lock().phase.clone();
            if !running(&phase) || Instant::now() > deadline {
                return phase;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn the_public_installation_reads_gloof_app_unless_a_test_feed_is_given() {
        let public = Feed::Http(PUBLIC_FEED.to_owned());
        assert_eq!(feed_of(None, true), Ok(Some(public)));
        assert_eq!(
            feed_of(None, false),
            Ok(None),
            "the disposable identity has none"
        );
        let local = Some(OsString::from("http://127.0.0.1:8123/feed"));
        assert_eq!(
            feed_of(local, true),
            Ok(Some(Feed::Http("http://127.0.0.1:8123/feed".into())))
        );
        assert_eq!(feed_of(Some(OsString::new()), true), Ok(None));
    }

    #[test]
    fn the_gate_says_why_a_core_does_not_update() {
        let root = PathBuf::from("C:\\gloof");
        let folder = Feed::Folder(PathBuf::from("D:\\feed"));
        let feed = || Ok(Some(folder.clone()));
        let ready = Gate::new(Ok(root.clone()), feed());
        assert_eq!(ready.blocked, None);
        assert_eq!(ready.ready(), Some((root.as_path(), &folder)));
        // No feed: the root is known (a transaction may be shown), updating is not possible.
        let gate = Gate::new(Ok(root.clone()), Ok(None));
        assert_eq!(gate.blocked.as_deref(), Some(NO_SOURCE));
        assert_eq!(gate.root, Some(root.clone()));
        assert!(gate.ready().is_none());
        // A feed nobody should trust blocks too, and says why.
        let unusable = Gate::new(Ok(root.clone()), Err("plain http".into()));
        assert_eq!(
            unusable.blocked.as_deref(),
            Some("The update source is not usable: plain http")
        );
        assert!(unusable.ready().is_none());
        for (refusal, sentence) in [
            (Refusal::Candidate, "A candidate session does not update."),
            (
                Refusal::NotInstalled,
                "Development build: only an installed release updates itself.",
            ),
            (
                Refusal::NonDefaultProfile,
                "On the public installation, only the default profile updates.",
            ),
        ] {
            let gate = Gate::new(Err(refusal), feed());
            assert_eq!(gate.blocked.as_deref(), Some(sentence));
            assert!(gate.root.is_none() && gate.ready().is_none());
        }
    }

    #[test]
    fn a_transaction_reads_as_settings_expects_it() {
        let scratch = Scratch::new("mapping");
        let mut transaction = Transaction::create(&scratch.0, "0.1.0-a", "0.1.0-b", None).unwrap();
        let log = || "one\ntwo".to_owned();

        let open = last_update(&transaction, log);
        assert_eq!(open.state, LastState::InProgress);
        assert_eq!(open.log_tail, ["one", "two"]);
        assert_eq!(open.transaction_id, transaction.id);
        assert!(!open.acknowledged && !open.unproven);

        transaction
            .fail(State::Aborted, "preparation failed: disk full")
            .unwrap();
        let aborted = last_update(&transaction, log);
        assert_eq!(aborted.state, LastState::Aborted);
        assert_eq!(
            aborted.reason.as_deref(),
            Some("preparation failed: disk full")
        );
        assert_eq!(aborted.source_version, "0.1.0-a");
        assert_eq!(aborted.target_version, "0.1.0-b");

        transaction.state = State::RolledBack;
        assert_eq!(last_update(&transaction, log).state, LastState::RolledBack);

        // A commit carries no log, and does not even read it.
        transaction.state = State::Committed;
        let committed = last_update(&transaction, || panic!("the log of a commit is not read"));
        assert_eq!(committed.state, LastState::Committed);
        assert!(committed.log_tail.is_empty());

        for state in [
            State::Prepared,
            State::Quiescing,
            State::Swapped,
            State::Probing,
            State::RollingBack,
        ] {
            transaction.state = state;
            assert_eq!(last_update(&transaction, log).state, LastState::InProgress);
        }
    }

    #[test]
    fn the_log_tail_keeps_the_last_lines() {
        assert!(log_tail("").is_empty());
        assert_eq!(log_tail("a\nb\n"), ["a", "b"]);
        let long: String = (0..LOG_TAIL_LINES + 5)
            .map(|n| format!("line {n}\n"))
            .collect();
        let tail = log_tail(&long);
        assert_eq!(tail.len(), LOG_TAIL_LINES);
        assert_eq!(tail[0], "line 5");
        assert_eq!(
            tail[LOG_TAIL_LINES - 1],
            format!("line {}", LOG_TAIL_LINES + 4)
        );
    }

    #[test]
    fn the_last_transaction_comes_from_disk_with_its_guardian_log() {
        let scratch = Scratch::new("disk");
        assert!(last_on_disk(&scratch.0).is_none());
        let mut transaction = Transaction::create(&scratch.0, "a", "b", None).unwrap();
        std::fs::create_dir_all(transaction.dir()).unwrap();
        std::fs::write(
            transaction.dir().join(files::GUARDIAN_LOG),
            "swap\nrolled back\n",
        )
        .unwrap();
        transaction.fail(State::Aborted, "locked").unwrap();
        let last = last_on_disk(&scratch.0).unwrap();
        assert_eq!(last.state, LastState::Aborted);
        assert_eq!(last.log_tail, ["swap", "rolled back"]);
        // A damaged file shows nothing rather than failing the status.
        std::fs::write(files::transaction_file(&scratch.0), "{ not json").unwrap();
        assert!(last_on_disk(&scratch.0).is_none());
    }

    #[test]
    fn closed_transactions_are_kept_and_read_back_the_most_recent_first() {
        let scratch = Scratch::new("history");
        assert!(history_on_disk(&scratch.0).is_empty());
        remember(&scratch.0);
        let made = std::cell::Cell::new(0);
        let close = |source: &str, target: &str, state: State| {
            let mut transaction = Transaction::create(&scratch.0, source, target, None).unwrap();
            // Two transactions of the same millisecond would share an id and a date.
            made.set(made.get() + 1);
            transaction.id = format!("t{}", made.get());
            transaction.created_unix_ms = made.get();
            transaction.state = state;
            if state != State::Committed {
                transaction.reason = Some("no health proof".into());
            }
            transaction.save().unwrap();
            std::fs::create_dir_all(transaction.dir()).unwrap();
            if state != State::Committed {
                std::fs::write(
                    transaction.dir().join(files::GUARDIAN_LOG),
                    "swap\nrolled back\n",
                )
                .unwrap();
            }
            // What a new session, or the next apply, does before a transaction replaces it.
            remember(&scratch.0);
            transaction
        };
        let first = close("0.1.0-a.6", "0.1.0-a.7", State::Committed);
        let second = close("0.1.0-a.7", "0.1.0-a.8", State::Committed);
        let third = close("0.1.0-a.8", "0.1.0-a.9", State::RolledBack);
        let history = history_on_disk(&scratch.0);
        let ids: Vec<&str> = history
            .iter()
            .map(|entry| entry.transaction_id.as_str())
            .collect();
        assert_eq!(ids, [&third.id, &second.id, &first.id]);
        assert_eq!(history[0].state, LastState::RolledBack);
        assert_eq!(history[0].log_tail, ["swap", "rolled back"]);
        assert!(history[1].log_tail.is_empty(), "a commit carries no log");
        assert_eq!(history[2].target_version, "0.1.0-a.7");
        // The last one is read from `transaction.json`: its acknowledgement shows at once, and
        // the ledger follows when the core remembers it again.
        acknowledge(&scratch.0, &third.id).unwrap();
        assert!(history_on_disk(&scratch.0)[0].acknowledged);
        remember(&scratch.0);
        assert!(load_ledger(&scratch.0)[0].acknowledged);
        assert_eq!(load_ledger(&scratch.0).len(), 3, "updated in place");
        // A new transaction replaces `transaction.json` and the older folders: the ledger keeps
        // the earlier ones, log included. An open transaction is not entered, but shows first.
        let open = Transaction::create(&scratch.0, "0.1.0-a.8", "0.1.0-a.9", None).unwrap();
        remember(&scratch.0);
        assert!(
            load_ledger(&scratch.0)
                .iter()
                .all(|entry| entry.transaction_id != open.id)
        );
        let history = history_on_disk(&scratch.0);
        assert_eq!(history.len(), 4);
        assert_eq!(history[0].state, LastState::InProgress);
        assert_eq!(history[1].transaction_id, third.id);
        assert_eq!(history[1].log_tail, ["swap", "rolled back"]);
        // A damaged ledger costs the earlier lines only.
        std::fs::write(files::transactions_file(&scratch.0), "{ no").unwrap();
        assert_eq!(history_on_disk(&scratch.0).len(), 1);
    }

    #[test]
    fn the_history_keeps_the_most_recent_transactions_only() {
        let scratch = Scratch::new("history-len");
        for n in 0..HISTORY_LEN + 3 {
            let mut transaction =
                Transaction::create(&scratch.0, "a", &format!("0.1.{n}"), None).unwrap();
            transaction.id = format!("t{n}");
            transaction.created_unix_ms = n as u64;
            transaction.state = State::Committed;
            transaction.save().unwrap();
            remember(&scratch.0);
        }
        let history = history_on_disk(&scratch.0);
        assert_eq!(history.len(), HISTORY_LEN);
        assert_eq!(
            history[0].target_version,
            format!("0.1.{}", HISTORY_LEN + 2)
        );
    }

    #[test]
    fn a_failure_is_told_as_its_cause() {
        assert_eq!(cause(&"connection reset."), "Connection reset");
        assert_eq!(cause(&" disk full "), "Disk full");
        assert_eq!(cause(&""), "Unknown error");
        assert_eq!(cause(&"élan"), "Élan");
    }

    #[test]
    fn check_automatically_is_kept_and_refused_when_blocked() {
        let scratch = Scratch::new("auto-check");
        let feed = scratch.0.join("no-such-feed");
        let service = service(&scratch.0, Some(&feed));
        assert!(service.status().auto_check, "on by default");
        let off = service
            .handle(
                method::SET_AUTO_CHECK,
                &serde_json::json!({ "enabled": false }),
            )
            .unwrap();
        assert_eq!(off["auto_check"], false);
        assert!(!loof_update::auto_check::load(&scratch.0));
        // A new session reads the choice back.
        assert!(!self::service(&scratch.0, Some(&feed)).status().auto_check);
        // The same choice again is no error.
        assert!(
            !service
                .set_auto_check(SetAutoCheckRequest { enabled: false })
                .unwrap()
                .auto_check
        );
        assert!(
            service
                .set_auto_check(SetAutoCheckRequest { enabled: true })
                .unwrap()
                .auto_check
        );
        assert!(loof_update::auto_check::load(&scratch.0));
        let blocked = self::service(&scratch.0, None);
        let error = blocked
            .set_auto_check(SetAutoCheckRequest { enabled: false })
            .unwrap_err();
        assert_eq!((error.code, error.message.as_str()), (REFUSED, NO_SOURCE));
        let malformed = service
            .handle(method::SET_AUTO_CHECK, &serde_json::json!({}))
            .unwrap_err();
        assert_eq!(malformed.code, -32602);
    }

    #[test]
    fn the_status_carries_the_installed_release_notes() {
        let scratch = Scratch::new("installed-notes");
        let service = Arc::new(
            Service::new(
                Gate::new(Ok(scratch.0.clone()), Ok(None)),
                "0.1.0-test".into(),
                Arc::new(Publisher::new()),
                Arc::new(AtomicBool::new(false)),
            )
            .with_installed_notes("- What changed".into()),
        );
        assert_eq!(service.status().installed_notes_markdown, "- What changed");
    }

    #[test]
    fn apply_is_validated_before_anything_starts() {
        let offered = offer("0.2.0", 0);
        assert_eq!(
            validate_apply(None, &Phase::Idle, Some(&offered), &request("0.2.0", false)),
            Ok(())
        );
        // A failed check or attempt does not stop the next one.
        let failed = Phase::Failed {
            message: "x".into(),
            attempt: Attempt::Update,
        };
        assert!(validate_apply(None, &failed, Some(&offered), &request("0.2.0", false)).is_ok());

        let blocked = validate_apply(
            Some(NO_SOURCE),
            &Phase::Idle,
            Some(&offered),
            &request("0.2.0", false),
        );
        assert_eq!(blocked, Err(NO_SOURCE.to_owned()));
        for phase in [
            Phase::Checking,
            Phase::Downloading { percent: 3 },
            Phase::Preparing,
            Phase::Restarting,
        ] {
            let error =
                validate_apply(None, &phase, Some(&offered), &request("0.2.0", false)).unwrap_err();
            assert!(error.contains("already in progress"), "{phase:?}");
        }
        let nothing = validate_apply(None, &Phase::Idle, None, &request("0.2.0", false));
        assert!(nothing.unwrap_err().contains("check for updates"));
        let other = validate_apply(None, &Phase::Idle, Some(&offered), &request("0.3.0", false));
        assert!(other.unwrap_err().contains("not the release on offer"));

        // After two rollbacks only the explicit choice applies it.
        let rolled_back = offer("0.2.0", 2);
        let error = validate_apply(
            None,
            &Phase::Idle,
            Some(&rolled_back),
            &request("0.2.0", false),
        )
        .unwrap_err();
        assert!(error.contains("rolled back 2 times"));
        assert!(
            validate_apply(
                None,
                &Phase::Idle,
                Some(&rolled_back),
                &request("0.2.0", true)
            )
            .is_ok()
        );
    }

    #[test]
    fn dismissing_closes_the_banner_of_a_closed_transaction_only() {
        let scratch = Scratch::new("dismiss");
        assert!(acknowledge(&scratch.0, "x").is_err());
        let mut transaction = Transaction::create(&scratch.0, "a", "b", None).unwrap();
        // Still open: the guardian is driving it.
        assert!(acknowledge(&scratch.0, &transaction.id).is_err());
        transaction.fail(State::Aborted, "locked").unwrap();
        assert!(acknowledge(&scratch.0, "another-id").is_err());
        assert!(!last_on_disk(&scratch.0).unwrap().acknowledged);
        acknowledge(&scratch.0, &transaction.id).unwrap();
        let last = last_on_disk(&scratch.0).unwrap();
        assert!(last.acknowledged && !last.wants_banner());
        // Dismissing twice is not an error.
        acknowledge(&scratch.0, &transaction.id).unwrap();
    }

    #[test]
    fn a_failed_attempt_acknowledges_only_the_transaction_it_opened() {
        let scratch = Scratch::new("attempt");
        let mut earlier = Transaction::create(&scratch.0, "a", "b", None).unwrap();
        earlier.fail(State::Aborted, "locked").unwrap();
        // No transaction opened by this attempt: the earlier outcome still wants its banner.
        acknowledge_attempt(&scratch.0, earlier.created_unix_ms + 1);
        assert!(!last_on_disk(&scratch.0).unwrap().acknowledged);
        acknowledge_attempt(&scratch.0, earlier.created_unix_ms);
        assert!(last_on_disk(&scratch.0).unwrap().acknowledged);
        // A rollback is never acknowledged on the user's behalf.
        let mut rolled = Transaction::create(&scratch.0, "a", "c", None).unwrap();
        rolled.state = State::RolledBack;
        rolled.save().unwrap();
        acknowledge_attempt(&scratch.0, 0);
        assert!(!last_on_disk(&scratch.0).unwrap().acknowledged);
    }

    #[test]
    fn the_status_answers_without_the_feed_and_a_blocked_core_refuses() {
        let scratch = Scratch::new("blocked");
        let service = service(&scratch.0, None);
        let report = service.status();
        let status = &report;
        assert_eq!(status.current_version, "0.1.0-test");
        assert_eq!(status.blocked.as_deref(), Some(NO_SOURCE));
        assert_eq!(status.phase, Phase::Idle);
        assert!(status.available.is_none() && status.checked_unix_ms.is_none());
        // A check changes nothing when blocked; an apply is an RPC error.
        assert_eq!(service.check(), report);
        service.lock().available = Some(offer("0.2.0", 0));
        let error = service.apply(request("0.2.0", false)).unwrap_err();
        assert_eq!((error.code, error.message.as_str()), (REFUSED, NO_SOURCE));
        assert_eq!(service.lock().phase, Phase::Idle);
        // The methods answer with the whole status, and refuse bad params.
        let answer = service.handle(method::STATUS, &Value::Null).unwrap();
        assert_eq!(
            serde_json::from_value::<UpdateStatus>(answer)
                .unwrap()
                .blocked
                .as_deref(),
            Some(NO_SOURCE)
        );
        let malformed = service
            .handle(method::APPLY, &serde_json::json!({}))
            .unwrap_err();
        assert_eq!(malformed.code, -32602);
        let unknown = service
            .handle("settings.update.nope", &Value::Null)
            .unwrap_err();
        assert_eq!(unknown.code, -32601);
    }

    /// An installed release of `version` in `root`: its manifest and the (unsigned) test binary as
    /// every product executable.
    fn install_release(root: &Path, version: &str) {
        let current = loof_profile::install::current_dir(root);
        std::fs::create_dir_all(&current).unwrap();
        std::fs::write(
            current.join("sq.version"),
            format!(
                "<?xml version=\"1.0\"?><package><metadata><id>gloof.velopack-probe</id>\
                 <version>{version}</version><title>t</title><mainExe>gloof-core.exe</mainExe>\
                 <channel>b1</channel></metadata></package>"
            ),
        )
        .unwrap();
        let exe = std::env::current_exe().unwrap();
        for name in loof_update::repair::PRODUCT_EXES {
            std::fs::copy(&exe, current.join(name)).unwrap();
        }
    }

    fn wait_for_repair(service: &Service) -> RepairPhase {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let phase = service.lock().repair.clone();
            if !phase.is_busy() || Instant::now() > deadline {
                return phase;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_core_that_cannot_repair_says_why_and_refuses_to_start() {
        let gate = Gate::new(Err(Refusal::NotInstalled), Ok(None));
        let service = Arc::new(Service::new(
            gate,
            "0.1.0-dev".into(),
            Arc::new(Publisher::new()),
            Arc::new(AtomicBool::new(false)),
        ));
        let diagnosis = service.repair_diagnosis();
        assert_eq!(
            diagnosis.unavailable.as_deref(),
            Some("Development build: only gloof installed by its setup can be repaired.")
        );
        assert!(diagnosis.findings.is_empty() && !diagnosis.repairable());
        let error = service
            .handle_repair(maintenance_method::REPAIR_START, &serde_json::json!({}))
            .unwrap_err();
        assert_eq!(error.code, REFUSED);
        assert_eq!(service.repair_status().phase, RepairPhase::Idle);
        // A request that names anything is malformed, an unknown method unknown.
        let malformed = service
            .handle_repair(
                maintenance_method::REPAIR_START,
                &serde_json::json!({ "version": "0.1.0" }),
            )
            .unwrap_err();
        assert_eq!(malformed.code, -32602);
        let unknown = service
            .handle_repair("settings.system.repair.nope", &Value::Null)
            .unwrap_err();
        assert_eq!(unknown.code, -32601);
    }

    #[test]
    fn the_diagnostic_is_read_without_a_feed_and_an_intact_release_is_not_repaired() {
        let scratch = Scratch::new("repair-intact");
        install_release(&scratch.0, "0.1.0-b1.95");
        // No feed: the update is blocked, the repair is not.
        let service = service(&scratch.0, None);
        assert_eq!(service.gate.blocked.as_deref(), Some(NO_SOURCE));
        let answer = service
            .handle_repair(maintenance_method::REPAIR_DIAGNOSE, &Value::Null)
            .unwrap();
        let diagnosis: RepairDiagnosis = serde_json::from_value(answer).unwrap();
        assert_eq!(diagnosis.version, "0.1.0-b1.95");
        assert_eq!(diagnosis.unavailable, None);
        assert!(diagnosis.findings.is_empty(), "{diagnosis:?}");
        assert_eq!(
            diagnosis.checked.len(),
            loof_update::repair::PRODUCT_EXES.len()
        );
        // Started anyway: refused by the core, nothing opened.
        let started = service.start_repair(RepairRequest {}).unwrap();
        assert_eq!(started.phase, RepairPhase::Downloading { percent: 0 });
        match wait_for_repair(&service) {
            RepairPhase::Failed {
                message,
                needs_setup,
            } => {
                assert_eq!(message, "The program files are intact: nothing to repair");
                assert!(!needs_setup);
            }
            other => panic!("{other:?}"),
        }
        assert!(Transaction::load(&scratch.0).unwrap().is_none());
    }

    #[test]
    fn a_damaged_release_without_a_trusted_package_needs_the_setup() {
        let scratch = Scratch::new("repair-setup");
        install_release(&scratch.0, "0.1.0-b1.96");
        std::fs::remove_file(
            loof_profile::install::current_dir(&scratch.0).join("gloof-settings.exe"),
        )
        .unwrap();
        let missing = scratch.0.join("no-such-feed");
        let service = service(&scratch.0, Some(&missing));
        let diagnosis = service.repair_diagnosis();
        assert!(diagnosis.repairable(), "{diagnosis:?}");
        assert_eq!(diagnosis.findings[0].file, "gloof-settings.exe");
        service.start_repair(RepairRequest {}).unwrap();
        // Busy: a second start and an update are refused meanwhile.
        if service.lock().repair.is_busy() {
            assert!(service.start_repair(RepairRequest {}).is_err());
        }
        match wait_for_repair(&service) {
            RepairPhase::Failed {
                message,
                needs_setup,
            } => {
                assert!(needs_setup, "{message}");
                assert!(message.contains("setup"), "{message}");
            }
            other => panic!("{other:?}"),
        }
        // The transaction it opened is closed, acknowledged (seen live) and in the history as a
        // repair.
        let aborted = Transaction::load(&scratch.0).unwrap().unwrap();
        assert_eq!(aborted.state, State::Aborted);
        assert!(aborted.is_repair() && aborted.acknowledged);
        let history = service.status().history;
        assert!(history[0].repair);
        assert!(!history[0].wants_banner());
    }

    #[test]
    fn a_repair_and_an_update_never_run_together() {
        let scratch = Scratch::new("repair-exclusive");
        install_release(&scratch.0, "0.1.0-b1.97");
        let feed = scratch.0.join("feed");
        let service = service(&scratch.0, Some(&feed));
        service.lock().available = Some(offer("0.2.0", 0));
        service.lock().repair = RepairPhase::Verifying;
        let error = service.apply(request("0.2.0", false)).unwrap_err();
        assert!(
            error.message.contains("being repaired"),
            "{}",
            error.message
        );
        assert!(service.repair_diagnosis().unavailable.is_some());
        service.lock().repair = RepairPhase::Idle;
        service.lock().phase = Phase::Downloading { percent: 5 };
        let diagnosis = service.repair_diagnosis();
        assert!(
            diagnosis
                .unavailable
                .as_deref()
                .is_some_and(|why| why.contains("update is in progress")),
            "{diagnosis:?}"
        );
        assert!(service.start_repair(RepairRequest {}).is_err());
        service.lock().phase = Phase::Idle;
        // An open transaction (an update the guardian still drives) blocks the repair too.
        let _open = Transaction::create(&scratch.0, "0.1.0-b1.97", "0.2.0", None).unwrap();
        let why = service.repair_diagnosis().unavailable.unwrap();
        assert!(why.contains("still being completed"), "{why}");
        assert!(service.start_repair(RepairRequest {}).is_err());
    }

    #[test]
    fn a_check_of_a_missing_feed_fails_and_the_next_one_is_allowed() {
        let scratch = Scratch::new("check");
        let missing = scratch.0.join("no-such-feed");
        let service = service(&scratch.0, Some(&missing));
        assert_eq!(service.check().phase, Phase::Checking);
        let phase = wait_while(&service, |phase| *phase == Phase::Checking);
        let Phase::Failed { message, attempt } = phase else {
            panic!("expected a failed check, got {phase:?}")
        };
        assert_eq!(attempt, Attempt::Check);
        // The cause alone, as a sentence start: Settings says what failed.
        assert!(!message.is_empty() && !message.ends_with('.'), "{message}");
        assert!(message.chars().next().unwrap().is_uppercase(), "{message}");
        let status = service.status();
        assert!(status.checked_unix_ms.is_some() && status.available.is_none());
        assert_eq!(service.check().phase, Phase::Checking);
        wait_while(&service, |phase| *phase == Phase::Checking);
    }

    #[test]
    fn an_autonomous_check_that_fails_leaves_the_status_as_it_was() {
        let scratch = Scratch::new("quiet");
        let missing = scratch.0.join("no-such-feed");
        let service = service(&scratch.0, Some(&missing));
        service.lock().available = Some(offer("0.2.0", 0));
        assert_eq!(service.check_as(false).phase, Phase::Checking);
        let phase = wait_while(&service, |phase| *phase == Phase::Checking);
        assert_eq!(phase, Phase::Idle, "nobody asked: no failure to show");
        let status = service.status();
        assert!(status.checked_unix_ms.is_none());
        assert!(status.available.is_some(), "the earlier offer stays");
    }

    #[test]
    fn a_failed_apply_ends_failed_and_leaves_the_session_running() {
        let scratch = Scratch::new("apply");
        let missing = scratch.0.join("no-such-feed");
        let service = service(&scratch.0, Some(&missing));
        service.lock().available = Some(offer("0.2.0", 0));
        let started = service.apply(request("0.2.0", false)).unwrap();
        assert_eq!(started.phase, Phase::Downloading { percent: 0 });
        // Busy until it ends: a second apply is refused.
        let phase = wait_while(&service, |phase| !matches!(phase, Phase::Failed { .. }));
        let Phase::Failed { message, attempt } = phase else {
            panic!("expected a failed update, got {phase:?}")
        };
        assert_eq!(attempt, Attempt::Update);
        assert!(!message.is_empty(), "{message}");
        assert!(!service.shutdown.load(Ordering::Acquire));
        assert!(
            service.status().available.is_some(),
            "the offer stays for a retry"
        );
        assert!(service.apply(request("0.2.0", false)).is_ok());
        wait_while(&service, |phase| !matches!(phase, Phase::Failed { .. }));
    }

    // --- The release channel ---

    use super::channel::tests::Root;

    fn asset(version: &str, kind: &str) -> VelopackAsset {
        VelopackAsset {
            PackageId: "gloof".into(),
            Version: version.into(),
            Type: kind.into(),
            FileName: format!("gloof-{version}-beta-full.nupkg"),
            SHA256: "ab".into(),
            Size: 3,
            NotesMarkdown: format!("- {version}"),
            ..VelopackAsset::default()
        }
    }

    fn version(text: &str) -> semver::Version {
        semver::Version::parse(text).unwrap()
    }

    #[test]
    fn only_a_strictly_newer_full_release_is_offered_otherwise_the_channel_latest_is_told() {
        let scratch = Scratch::new("assess");
        let history = History::load(&scratch.0);
        let assets = [
            asset("0.4.0", "Full"),
            asset("0.5.0", "Full"),
            asset("0.6.0", "Delta"),
            asset("not-a-version", "Full"),
            asset("0.5.0-beta.3", "Full"),
        ];
        let newer = assess(&assets, &version("0.4.2"), &history);
        let offered = newer.available.unwrap();
        assert_eq!((offered.version.as_str(), offered.size_bytes), ("0.5.0", 3));
        assert_eq!(offered.notes_markdown, "- 0.5.0");
        assert!(!offered.needs_explicit_choice);
        assert_eq!(newer.channel_latest, None);
        // The same version (a promotion of the installed release): nothing offered.
        let same = assess(&assets, &version("0.5.0"), &history);
        assert_eq!(
            same,
            Checked {
                available: None,
                channel_latest: Some("0.5.0".into()),
                empty_channels: Vec::new(),
            }
        );
        // A more stable channel behind the installed release: never a downgrade.
        let behind = assess(&assets, &version("0.7.0-alpha.1"), &history);
        assert_eq!(behind.available, None);
        assert_eq!(behind.channel_latest.as_deref(), Some("0.5.0"));
        // A pre-release is older than its release.
        assert_eq!(
            assess(&assets, &version("0.5.0-beta.3"), &history)
                .available
                .map(|available| available.version),
            Some("0.5.0".into())
        );
        let none = Checked {
            available: None,
            channel_latest: None,
            empty_channels: Vec::new(),
        };
        assert_eq!(assess(&[], &version("0.4.2"), &history), none);
    }

    #[test]
    fn a_channel_change_is_validated_before_anything_is_written() {
        let idle = Phase::Idle;
        let change = |blocked, phase: &Phase, followed, open, requested| {
            validate_set_channel(blocked, phase, followed, open, requested)
        };
        assert_eq!(
            change(None, &idle, Some("beta"), Ok(false), Channel::Stable),
            Ok(true)
        );
        assert_eq!(
            change(None, &idle, Some("stable"), Ok(false), Channel::Beta),
            Ok(true)
        );
        // A failed check or update does not stop it.
        let failed = Phase::Failed {
            message: "x".into(),
            attempt: Attempt::Update,
        };
        assert_eq!(
            change(None, &failed, Some("stable"), Ok(false), Channel::Beta),
            Ok(true)
        );
        assert_eq!(
            change(
                Some(NO_SOURCE),
                &idle,
                Some("beta"),
                Ok(false),
                Channel::Stable
            ),
            Err(NO_SOURCE.to_owned())
        );
        assert!(
            change(None, &idle, None, Ok(false), Channel::Stable)
                .unwrap_err()
                .contains("no release channel")
        );
        let probe = change(None, &idle, Some("b1"), Ok(false), Channel::Stable).unwrap_err();
        assert!(probe.contains("test channel b1"), "{probe}");
        // The channel already followed: nothing to do, whatever runs.
        for phase in [Phase::Idle, Phase::Checking, Phase::Restarting] {
            assert_eq!(
                change(None, &phase, Some("beta"), Ok(true), Channel::Beta),
                Ok(false)
            );
        }
        for phase in [
            Phase::Checking,
            Phase::Downloading { percent: 3 },
            Phase::Preparing,
            Phase::Restarting,
        ] {
            let error = change(None, &phase, Some("beta"), Ok(false), Channel::Stable).unwrap_err();
            assert!(error.contains("in progress"), "{phase:?}");
        }
        let open = change(None, &idle, Some("beta"), Ok(true), Channel::Stable).unwrap_err();
        assert!(open.contains("still being completed"), "{open}");
        let unreadable = change(
            None,
            &idle,
            Some("beta"),
            Err("The update transaction is unreadable: x".into()),
            Channel::Stable,
        );
        assert_eq!(
            unreadable,
            Err("The update transaction is unreadable: x".into())
        );
    }

    fn channel_service(root: &Root) -> Arc<Service> {
        // The feed is never reached in these tests: the test executable is no installation.
        service(&root.0, Some(&root.0))
    }

    #[test]
    fn choosing_a_channel_writes_it_forgets_the_offer_and_checks_again() {
        let root = Root::new("set-channel").with_package("0.4.2", "beta");
        let service = channel_service(&root);
        assert_eq!(service.status().channel, Some(Channel::Beta));
        {
            let mut shared = service.lock();
            shared.available = Some(offer("0.5.0", 0));
            shared.channel_latest = Some("0.4.0".into());
            shared.checked_unix_ms = Some(1);
        }
        // The same channel: nothing written, nothing forgotten.
        let same = service
            .handle(
                method::SET_CHANNEL,
                &serde_json::json!({ "channel": "beta" }),
            )
            .unwrap();
        let same: UpdateStatus = serde_json::from_value(same).unwrap();
        assert_eq!(same.phase, Phase::Idle);
        assert!(same.available.is_some());
        assert_eq!(root.choice(), None);

        // The check stays running until the refusal below is seen: the feed is never reached
        // here, and an unheld check could end before the second change.
        let held = service.checks_held.write().unwrap();
        let report = service
            .set_channel(SetChannelRequest {
                channel: Channel::Stable,
            })
            .unwrap();
        assert_eq!(report.channel, Some(Channel::Stable));
        assert_eq!(report.phase, Phase::Checking);
        assert!(report.available.is_none() && report.channel_latest.is_none());
        assert!(report.checked_unix_ms.is_none());
        assert_eq!(root.choice().as_deref(), Some("stable"));
        // Busy: another change waits for the check to end.
        let busy = service
            .set_channel(SetChannelRequest {
                channel: Channel::Beta,
            })
            .unwrap_err();
        assert_eq!(busy.code, REFUSED);
        drop(held);
        wait_while(&service, |phase| *phase == Phase::Checking);
        // A new session reads the choice back.
        assert_eq!(
            channel_service(&root).status().channel,
            Some(Channel::Stable)
        );
        // Nothing on offer any more: an apply of the old channel's release is refused.
        let error = service.apply(request("0.5.0", false)).unwrap_err();
        assert!(error.message.contains("No update on offer"), "{error:?}");
        let malformed = service
            .handle(method::SET_CHANNEL, &serde_json::json!({ "channel": "b1" }))
            .unwrap_err();
        assert_eq!(malformed.code, -32602);
    }

    #[test]
    fn the_channel_is_not_changed_during_a_transaction_or_on_a_test_channel() {
        let root = Root::new("set-channel-refused").with_package("0.4.2", "beta");
        let service = channel_service(&root);
        let mut transaction = Transaction::create(&root.0, "0.4.2", "0.5.0", None).unwrap();
        let stable = SetChannelRequest {
            channel: Channel::Stable,
        };
        let error = service.set_channel(stable).unwrap_err();
        assert!(error.message.contains("still being completed"), "{error:?}");
        assert_eq!(root.choice(), None);
        transaction.fail(State::Aborted, "locked").unwrap();
        service.set_channel(stable).unwrap();
        assert_eq!(root.choice().as_deref(), Some("stable"));
        wait_while(&service, |phase| *phase == Phase::Checking);

        let probe = Root::new("set-channel-probe").with_package("0.1.0-b1.51", "b1");
        let service = channel_service(&probe);
        assert_eq!(
            service.status().channel,
            None,
            "a test channel is not shown"
        );
        let error = service.set_channel(stable).unwrap_err();
        assert!(error.message.contains("test channel b1"), "{error:?}");
        assert_eq!(probe.choice(), None);

        // Development build: blocked, no channel.
        let blocked = Arc::new(Service::new(
            Gate::new(Err(Refusal::NotInstalled), Ok(None)),
            "0.1.0-test".into(),
            Arc::new(Publisher::new()),
            Arc::new(AtomicBool::new(false)),
        ));
        assert_eq!(blocked.status().channel, None);
        let error = blocked.set_channel(stable).unwrap_err();
        assert!(error.message.starts_with("Development build"), "{error:?}");
    }

    #[test]
    fn a_check_reads_the_channel_followed_whatever_the_package_names() {
        let root = Root::new("check-channel").with_package("0.4.2", "beta");
        let feed_dir = root.0.join("feed");
        std::fs::create_dir_all(&feed_dir).unwrap();
        let manifest = |channel: &str, versions: &[&str]| {
            let assets: Vec<VelopackAsset> = versions
                .iter()
                .map(|version| asset(version, "Full"))
                .collect();
            let feed = serde_json::json!({ "Assets": assets });
            std::fs::write(
                feed_dir.join(format!("releases.{channel}.json")),
                feed.to_string(),
            )
            .unwrap();
        };
        manifest("beta", &["0.5.0"]);
        manifest("stable", &["0.4.0"]);
        let feed = Feed::Folder(feed_dir.clone());
        let check = || check_feed_located(&root.0, &feed, Some(root.locator())).unwrap();
        let offered = |checked: Checked| checked.available.map(|available| available.version);

        // The inscribed channel by default.
        assert_eq!(offered(check()), Some("0.5.0".into()));
        // Every public channel has a release: none is listed as empty.
        assert_eq!(check().empty_channels, []);
        // Towards a more stable channel that is behind: gloof stays on 0.4.2.
        channel::choose(&root.0, Channel::Stable).unwrap();
        let behind = check();
        assert_eq!(behind.available, None);
        assert_eq!(behind.channel_latest.as_deref(), Some("0.4.0"));
        // Stable reaches the installed version (a promotion), then passes it.
        manifest("stable", &["0.4.0", "0.4.2"]);
        assert_eq!(check().channel_latest.as_deref(), Some("0.4.2"));
        manifest("stable", &["0.4.0", "0.4.2", "0.5.0"]);
        assert_eq!(offered(check()), Some("0.5.0".into()));
        // Towards a less stable channel: its newer release is offered.
        manifest("beta", &["0.5.0", "0.6.0-beta.1"]);
        channel::choose(&root.0, Channel::Beta).unwrap();
        assert_eq!(offered(check()), Some("0.6.0-beta.1".into()));
        // A channel without a manifest yet: nothing offered, no failure, listed as empty.
        std::fs::remove_file(feed_dir.join("releases.beta.json")).unwrap();
        let nothing = check();
        assert_eq!(nothing.empty_channels, [Channel::Beta]);
        assert_eq!((nothing.available, nothing.channel_latest), (None, None));
        // The channels that are not followed are read too: before the first stable release,
        // Settings says so; a manifest without a full release counts as no release.
        channel::choose(&root.0, Channel::Stable).unwrap();
        assert_eq!(check().empty_channels, [Channel::Beta]);
        std::fs::remove_file(feed_dir.join("releases.stable.json")).unwrap();
        assert_eq!(check().empty_channels, [Channel::Beta, Channel::Stable]);
        manifest("stable", &[]);
        assert_eq!(check().empty_channels, [Channel::Beta, Channel::Stable]);
        manifest("beta", &["0.6.0-beta.1"]);
        assert_eq!(check().empty_channels, [Channel::Stable]);
        // One that cannot be read is neither: not listed, and the check still succeeds.
        std::fs::write(feed_dir.join("releases.beta.json"), "{ not json").unwrap();
        assert_eq!(check().empty_channels, [Channel::Stable]);
        // A damaged manifest of the followed channel is a failure.
        channel::choose(&root.0, Channel::Beta).unwrap();
        assert!(check_feed_located(&root.0, &feed, Some(root.locator())).is_err());
    }

    #[test]
    fn a_release_of_another_publisher_is_a_manual_download_the_core_never_applies() {
        let root = Root::new("manual-download").with_package("0.4.2", "beta");
        let feed_dir = root.0.join("feed");
        std::fs::create_dir_all(&feed_dir).unwrap();
        let feed = Feed::Folder(feed_dir.clone());
        let publish = |publisher: Option<&str>| {
            let mut entry = serde_json::to_value(asset("0.5.0", "Full")).unwrap();
            if let Some(publisher) = publisher {
                entry["Publisher"] = publisher.into();
            }
            std::fs::write(
                feed_dir.join("releases.beta.json"),
                serde_json::json!({ "Assets": [entry] }).to_string(),
            )
            .unwrap();
        };
        // What a check gives an installation signed by `installed`; Velopack reads the same
        // manifest, with the field it does not know.
        let checked = |installed: Option<&str>| {
            let mut available = check_feed_located(&root.0, &feed, Some(root.locator()))
                .unwrap()
                .available
                .unwrap();
            mark_manual_download(&mut available, installed, &root.0, &feed).unwrap();
            available
        };
        publish(Some("New Publisher"));
        let manual = checked(Some("Old Publisher"));
        assert!(manual.manual_download);
        let refusal =
            validate_apply(None, &Phase::Idle, Some(&manual), &request("0.5.0", true)).unwrap_err();
        assert!(refusal.contains("download its setup"), "{refusal}");
        // The same publisher, an unsigned installation: automatic, as the guardian accepts it.
        assert!(!checked(Some("New Publisher")).manual_download);
        assert!(!checked(None).manual_download);
        // A manifest that names nobody: as before, the guardian decides.
        publish(None);
        assert!(!checked(Some("Old Publisher")).manual_download);
        // An automatic attempt that rolled back does not hide the manual download.
        publish(Some("New Publisher"));
        let mut refused = offer("0.5.0", 2);
        mark_manual_download(&mut refused, Some("Old Publisher"), &root.0, &feed).unwrap();
        assert!(refused.manual_download && !refused.needs_explicit_choice);
        assert_eq!(refused.rollbacks, 0);
    }

    // --- The Bar's offer and the autonomous checks ---

    fn bar_slot(name: &str, monitor: &str) -> BarSlot {
        BarSlot {
            surface: SurfaceId::new_public(name).unwrap(),
            monitor: monitor.into(),
        }
    }

    fn surface(name: &str) -> SurfaceId {
        SurfaceId::new_public(name).unwrap()
    }

    /// A ready service with `side` on another monitor, then two Bars on the primary one.
    fn bar_service(root: &Path) -> Arc<Service> {
        let missing = root.join("no-such-feed");
        let service = Service::new(
            Gate::new(Ok(root.to_path_buf()), Ok(Some(Feed::Folder(missing)))),
            "0.1.0-test".into(),
            Arc::new(Publisher::new()),
            Arc::new(AtomicBool::new(false)),
        )
        .with_bars(
            vec![
                bar_slot("side", "DISPLAY2"),
                bar_slot("top", "primary"),
                bar_slot("bottom", "primary"),
            ],
            |monitor| monitor == "primary",
        );
        Arc::new(service)
    }

    /// Connects a fake WebSocket to `surface` and gives its mailbox.
    fn connect(service: &Service, id: u64, surface: &SurfaceId) -> Arc<crate::publisher::Outbox> {
        let outbox = Arc::new(crate::publisher::Outbox::new());
        service.publisher.add_connection(id, outbox.clone());
        service.publisher.set_surface(id, surface);
        outbox
    }

    /// The `offer` of the next message in `outbox`, which must be an `update_offer` event.
    fn next_offer(outbox: &crate::publisher::Outbox) -> Option<Option<String>> {
        let message: Value = serde_json::from_str(&outbox.try_take()?).unwrap();
        assert_eq!(message["topic"], OFFER_TOPIC, "{message}");
        let event: OfferEvent = serde_json::from_value(message["payload"].clone()).unwrap();
        Some(event.offer.map(|offer| offer.version))
    }

    /// The state of the offer of the next `update_offer` event in `outbox`.
    fn next_state(outbox: &crate::publisher::Outbox) -> Option<Option<OfferState>> {
        let message: Value = serde_json::from_str(&outbox.try_take()?).unwrap();
        assert_eq!(message["topic"], OFFER_TOPIC, "{message}");
        let event: OfferEvent = serde_json::from_value(message["payload"].clone()).unwrap();
        Some(event.offer.map(|offer| offer.state))
    }

    #[test]
    fn only_the_first_bar_of_the_primary_monitor_is_told_and_only_on_a_change() {
        let scratch = Scratch::new("offer-push");
        let service = bar_service(&scratch.0);
        let side = connect(&service, 1, &surface("side"));
        let top = connect(&service, 2, &surface("top"));
        let bottom = connect(&service, 3, &surface("bottom"));
        let settings = connect(&service, 4, &SurfaceId::internal_settings());
        // Nothing on offer: the target learns it once.
        service.push();
        assert_eq!(next_offer(&top), Some(None));
        service.push();
        assert_eq!(next_offer(&top), None, "same payload, not sent again");

        service.lock().available = Some(offer("0.2.0", 0));
        service.push();
        assert_eq!(next_offer(&top), Some(Some("0.2.0".into())));
        // A check under way keeps the offer: nothing to send.
        service.change(|shared| shared.phase = Phase::Checking);
        service.change(|shared| shared.phase = Phase::Idle);
        assert_eq!(next_offer(&top), None);
        // The download and the preparation stay in the Bar with their progress, each step
        // once; the restart withdraws it; the end of a failed update offers it again, as failed.
        for (phase, state) in [
            (
                Phase::Downloading { percent: 0 },
                Some(OfferState::Downloading { percent: 0 }),
            ),
            (
                Phase::Downloading { percent: 40 },
                Some(OfferState::Downloading { percent: 40 }),
            ),
            (Phase::Preparing, Some(OfferState::Preparing)),
            (
                Phase::Failed {
                    message: "x".into(),
                    attempt: Attempt::Update,
                },
                Some(OfferState::Failed),
            ),
            (Phase::Restarting, None),
        ] {
            service.change(|shared| shared.phase = phase.clone());
            assert_eq!(next_state(&top), Some(state), "{phase:?}");
            service.change(|shared| shared.phase = phase.clone());
            assert_eq!(next_state(&top), None, "{phase:?} not sent twice");
        }
        service.change(|shared| shared.phase = Phase::Idle);
        assert_eq!(next_offer(&top), Some(Some("0.2.0".into())));

        // The other Bars never hear of it; Settings keeps its own topic.
        assert!(side.try_take().is_none() && bottom.try_take().is_none());
        let status: Value = serde_json::from_str(&settings.try_take().unwrap()).unwrap();
        assert_eq!(status["topic"], UPDATE_TOPIC);
    }

    /// Theme updates as Settings' state would give them, with the hiding of the real source.
    struct FakeThemes {
        waiting: Mutex<Vec<ThemeWaiting>>,
        hidden: Mutex<Vec<String>>,
    }

    impl ThemeSource for FakeThemes {
        fn shown(&self) -> Vec<ThemeWaiting> {
            let waiting = self.waiting.lock().unwrap().clone();
            crate::theme_update_notice::shown_in_bar(waiting, &self.hidden.lock().unwrap())
        }

        fn hide(&self, showed: &[ThemeWaiting]) {
            let waiting = self.waiting.lock().unwrap().clone();
            let mut hidden = self.hidden.lock().unwrap();
            *hidden = crate::theme_update_notice::hide_in_bar(&waiting, &hidden, showed);
        }
    }

    /// The names of the Theme updates of the next `update_offer` event in `outbox`.
    fn next_themes(outbox: &crate::publisher::Outbox) -> Option<Vec<String>> {
        let message: Value = serde_json::from_str(&outbox.try_take()?).unwrap();
        assert_eq!(message["topic"], OFFER_TOPIC, "{message}");
        let event: OfferEvent = serde_json::from_value(message["payload"].clone()).unwrap();
        Some(event.themes.into_iter().map(|theme| theme.name).collect())
    }

    #[test]
    fn the_bar_shows_the_theme_updates_beside_gloof_until_they_are_hidden() {
        let scratch = Scratch::new("offer-themes");
        let service = bar_service(&scratch.0);
        let top = connect(&service, 1, &surface("top"));
        service.push();
        assert_eq!(next_themes(&top), Some(Vec::new()));
        let daylight = ThemeWaiting {
            id: "daylight".into(),
            name: "Daylight".into(),
            version: "1.1.0".into(),
        };
        let themes = Arc::new(FakeThemes {
            waiting: Mutex::new(vec![daylight.clone()]),
            hidden: Mutex::new(Vec::new()),
        });
        let _ = service.themes.set(themes.clone());
        service.push_offer();
        assert_eq!(next_themes(&top), Some(vec!["Daylight".to_owned()]));
        // A version of gloof joins them in the same event.
        service.lock().available = Some(offer("0.2.0", 0));
        service.push();
        let message: Value = serde_json::from_str(&top.try_take().unwrap()).unwrap();
        let event: OfferEvent = serde_json::from_value(message["payload"].clone()).unwrap();
        assert_eq!(
            event.offer.map(|offer| offer.version).as_deref(),
            Some("0.2.0")
        );
        assert_eq!(event.themes, std::slice::from_ref(&daylight));
        // Hidden from the Bar: only gloof is left.
        service
            .handle(
                method::THEMES_DISMISS,
                &serde_json::to_value(ThemesDismiss {
                    themes: vec![daylight.clone()],
                })
                .unwrap(),
            )
            .unwrap();
        assert_eq!(next_themes(&top), Some(Vec::new()));
        // Answered in Settings: nothing changes for the Bar, nothing is sent.
        themes.waiting.lock().unwrap().clear();
        service.push_offer();
        assert!(top.try_take().is_none());
        // A newer Daylight comes back.
        *themes.waiting.lock().unwrap() = vec![ThemeWaiting {
            version: "1.2.0".into(),
            ..daylight
        }];
        service.push_offer();
        assert_eq!(next_themes(&top), Some(vec!["Daylight".to_owned()]));
    }

    #[test]
    fn a_bar_that_connects_gets_the_offer_even_when_it_is_null() {
        let scratch = Scratch::new("offer-handshake");
        let service = bar_service(&scratch.0);
        let top = connect(&service, 1, &surface("top"));
        let bottom = connect(&service, 2, &surface("bottom"));
        service.offer_at_handshake(1, &surface("top"));
        service.offer_at_handshake(2, &surface("bottom"));
        assert_eq!(next_offer(&top), Some(None));
        assert!(bottom.try_take().is_none());

        // The UI host restarts: the new connection of the same Bar is told again, in full.
        service.lock().available = Some(offer("0.2.0", 0));
        service.push();
        assert_eq!(next_offer(&top), Some(Some("0.2.0".into())));
        let again = connect(&service, 5, &surface("top"));
        service.offer_at_handshake(5, &surface("top"));
        assert_eq!(next_offer(&again), Some(Some("0.2.0".into())));
    }

    #[test]
    fn nothing_is_offered_by_a_blocked_core_or_to_a_core_without_a_bar_on_the_primary() {
        let scratch = Scratch::new("offer-blocked");
        // No feed: blocked, whatever an earlier check left in memory.
        let blocked = service(&scratch.0, None);
        blocked.lock().available = Some(offer("0.2.0", 0));
        assert_eq!(blocked.current_offer().offer, None);
        // Rolled back twice: only the explicit choice in Settings applies it.
        let rolled_back = bar_service(&scratch.0);
        rolled_back.lock().available = Some(offer("0.2.0", 2));
        assert_eq!(rolled_back.current_offer().offer, None);
        // No Bar on the primary monitor: nobody is addressed, nothing is sent.
        let missing = scratch.0.join("no-such-feed");
        let away = Service::new(
            Gate::new(Ok(scratch.0.clone()), Ok(Some(Feed::Folder(missing)))),
            "0.1.0-test".into(),
            Arc::new(Publisher::new()),
            Arc::new(AtomicBool::new(false)),
        )
        .with_bars(vec![bar_slot("side", "DISPLAY2")], |monitor| {
            monitor == "primary"
        });
        let side = connect(&away, 1, &surface("side"));
        away.lock().available = Some(offer("0.2.0", 0));
        away.push();
        away.offer_at_handshake(1, &surface("side"));
        assert!(side.try_take().is_none());
    }

    #[test]
    fn hiding_the_offer_keeps_to_that_version_and_survives_a_restart() {
        let scratch = Scratch::new("offer-dismiss");
        let service = bar_service(&scratch.0);
        let top = connect(&service, 1, &surface("top"));
        service.lock().available = Some(offer("0.2.0", 0));
        service.push();
        assert_eq!(next_offer(&top), Some(Some("0.2.0".into())));

        let dismiss = |service: &Arc<Service>, version: &str| {
            service
                .handle(
                    method::OFFER_DISMISS,
                    &serde_json::json!({ "version": version }),
                )
                .unwrap()
        };
        // A stale request (another version) changes nothing, and still answers `{}`.
        for stale in ["0.1.9", "0.3.0"] {
            assert_eq!(dismiss(&service, stale), serde_json::json!({}));
        }
        assert_eq!(next_offer(&top), None);
        assert_eq!(loof_update::offer::load_dismissed(&scratch.0), None);

        assert_eq!(dismiss(&service, "0.2.0"), serde_json::json!({}));
        assert_eq!(next_offer(&top), Some(None));
        assert_eq!(
            loof_update::offer::load_dismissed(&scratch.0).as_deref(),
            Some("0.2.0")
        );
        // Settings still signals it: only the Bar's view is hidden.
        assert!(service.view(Vec::new()).signalled().is_some());
        // Hiding it again, with nothing left on offer, is a no-op.
        dismiss(&service, "0.2.0");
        assert_eq!(next_offer(&top), None);

        // A more recent release shows again; the hidden one stays hidden in a new session.
        service.lock().available = Some(offer("0.3.0", 0));
        service.push();
        assert_eq!(next_offer(&top), Some(Some("0.3.0".into())));
        let restarted = bar_service(&scratch.0);
        restarted.lock().available = Some(offer("0.2.0", 0));
        assert_eq!(restarted.current_offer().offer, None);
        restarted.lock().available = Some(offer("0.3.0", 0));
        assert_eq!(restarted.current_offer().offer.unwrap().version, "0.3.0");

        let malformed = service
            .handle(method::OFFER_DISMISS, &serde_json::json!({}))
            .unwrap_err();
        assert_eq!(malformed.code, -32602);
    }

    #[test]
    fn the_scheduler_sleeps_in_steps_and_stops_with_the_session() {
        let stop = AtomicBool::new(false);
        let started = Instant::now();
        assert!(sleep_unless_shutdown(&stop, Duration::from_millis(30)));
        assert!(started.elapsed() >= Duration::from_millis(30));
        assert!(sleep_unless_shutdown(&stop, Duration::ZERO));
        stop.store(true, Ordering::Release);
        let started = Instant::now();
        assert!(!sleep_unless_shutdown(&stop, Duration::from_secs(3600)));
        assert!(started.elapsed() < Duration::from_secs(1));
    }
}
