//! The Windows Update Bar Module: whether Windows waits for a restart, when it plans it, and
//! the updates that wait.
//!
//! - Topic `windows_update` ([`loof_ipc::windows_update::WindowsUpdateState`]): event-driven. While
//!   a Bar subscribes, the provider sleeps on `RegNotifyChangeKeyValue` for the parents of the two
//!   keys Windows creates while it waits for a restart ([`keys`]); between two changes it does
//!   nothing. It wakes every [`TICK_MS`] only to look at [`Publisher::has_subscribers`] (the core
//!   has no notification of a subscription; two seconds is the cost the other providers pay too),
//!   and releases the registrations when nobody listens.
//! - The list of updates is NOT the state: the Windows Update Agent takes one to five seconds and
//!   runs a service of Windows ([`agent`]). It is searched, offline and on a thread of its own so
//!   that no lane of [`crate::system_worker`] waits behind it, when the Flyout opens and the last
//!   answer is older than [`LISTING_TTL`] or a key moved, and, only when a Bar asked to count the
//!   pending updates (`watch_pending`), every [`PENDING_EVERY`]. The answer moves the topic's
//!   `rev`, which is how the open Flyout asks for its detail again.
//! - The planned restart is read from the Task Scheduler when the restart becomes due and every
//!   [`SCHEDULE_EVERY`] while it is (the only poll of the Module: one task query, in a state that
//!   lasts hours at most). A standard user may not read that folder: then there is no time.
//! - Commands `module.windows_update.<name>` ([`loof_ipc::windows_update::command`]): `open`,
//!   `watch_pending`, and `restart_now`, which restarts only while Windows asks for it.

use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use loof_ipc::windows_update::{
    ActiveHours, LISTED, ListKind, LocalTime, TOPIC, UpdateItem, WindowsUpdateDetail,
    WindowsUpdateState, command as names,
};
use serde_json::{Value, json};
use windows::Win32::System::Com::COINIT_MULTITHREADED;

use crate::publisher::Publisher;
use crate::service_supervisor::{ComApartment, ServiceContext, ServiceSupervisor};

mod agent;
mod keys;

/// How long the provider sleeps between two looks at the subscribers, in milliseconds.
const TICK_MS: u32 = 2_000;
/// The same without a subscriber (the registrations are released).
const IDLE_TICK: Duration = Duration::from_secs(2);
/// How long a list of updates answers for the Flyout.
const LISTING_TTL: Duration = Duration::from_secs(60 * 60);
/// How long a failed search is not made again.
const FAILED_TTL: Duration = Duration::from_secs(5 * 60);
/// How often the pending updates are counted for a Bar that shows them.
const PENDING_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// How long after a Bar asks to count them the first search waits: the session is still starting.
const PENDING_FIRST: Duration = Duration::from_secs(30);
/// How often the planned restart is read again while a restart is due.
const SCHEDULE_EVERY: Duration = Duration::from_secs(5 * 60);

// ── Shared state ─────────────────────────────────────────────────────────────────────────────

/// One answer of the agent.
#[derive(Clone, Debug)]
struct Listing {
    kind: ListKind,
    at: Instant,
    /// The titles, `None` when the search failed.
    titles: Option<Vec<String>>,
    /// The count of key changes when the search began: a listing older than the keys is stale.
    seen: u64,
}

/// What the provider, the detail and the commands share.
#[derive(Default)]
struct Shared {
    state: WindowsUpdateState,
    listing: Option<Listing>,
    searching: bool,
    /// Key changes since the core started.
    changes: u64,
    /// When a Bar asked to count the pending updates; `None`: nobody did.
    watch_since: Option<Instant>,
    /// When a search of the pending updates was last made, successful or not.
    ready_tried: Option<Instant>,
    /// The pending updates the last search found.
    ready_count: u32,
    /// When the planned restart was last read.
    scheduled_at: Option<Instant>,
    publisher: Option<Arc<Publisher>>,
}

static SHARED: LazyLock<Mutex<Shared>> = LazyLock::new(|| Mutex::new(Shared::default()));

fn shared() -> std::sync::MutexGuard<'static, Shared> {
    SHARED.lock().unwrap_or_else(|poison| poison.into_inner())
}

// ── Pure logic ───────────────────────────────────────────────────────────────────────────────

/// The list a state asks for: what waits for the restart, or what waits to be installed.
fn wanted_kind(restart: bool) -> ListKind {
    if restart {
        ListKind::Waiting
    } else {
        ListKind::Ready
    }
}

/// Whether `listing` answers for `kind` at `now`, the keys having changed `changes` times.
fn listing_serves(listing: Option<&Listing>, kind: ListKind, changes: u64, now: Instant) -> bool {
    listing.is_some_and(|listing| {
        let ttl = if listing.titles.is_some() {
            LISTING_TTL
        } else {
            FAILED_TTL
        };
        listing.kind == kind
            && listing.seen == changes
            && now.saturating_duration_since(listing.at) < ttl
    })
}

/// Whether the pending updates are to be counted now for a Bar that asked: the session has had its
/// [`PENDING_FIRST`], and the last attempt is older than [`PENDING_EVERY`].
fn pending_due(watch_since: Option<Instant>, tried: Option<Instant>, now: Instant) -> bool {
    let Some(since) = watch_since else {
        return false;
    };
    now.saturating_duration_since(since) >= PENDING_FIRST
        && tried.is_none_or(|tried| now.saturating_duration_since(tried) >= PENDING_EVERY)
}

/// The titles as the Flyout lists them: trimmed, the blank ones dropped, [`LISTED`] at most, and
/// the count of all of them.
fn shape(titles: &[String]) -> (u32, Vec<UpdateItem>) {
    let named: Vec<&str> = titles
        .iter()
        .map(|title| title.trim())
        .filter(|title| !title.is_empty())
        .collect();
    let items = named
        .iter()
        .take(LISTED)
        .map(|title| UpdateItem {
            title: (*title).to_owned(),
        })
        .collect();
    (named.len() as u32, items)
}

/// Whether two states say the same, their `rev` aside.
fn same_but_rev(a: &WindowsUpdateState, b: &WindowsUpdateState) -> bool {
    WindowsUpdateState {
        rev: b.rev,
        ..a.clone()
    } == *b
}

/// The state the shared data and the keys describe now, its `rev` being the one published last.
fn described(shared: &Shared, restart: bool, scheduled: Option<LocalTime>) -> WindowsUpdateState {
    let watching = shared.watch_since.is_some();
    WindowsUpdateState {
        restart,
        pending: if watching { shared.ready_count } else { 0 },
        watching,
        scheduled: if restart { scheduled } else { None },
        rev: shared.state.rev,
    }
}

/// What the Flyout reads, and the search it must start to read more: `None` when the answer in
/// hand serves or a search is already running.
fn plan_detail(
    shared: &Shared,
    restart: bool,
    hours: Option<ActiveHours>,
    now: Instant,
) -> (WindowsUpdateDetail, Option<ListKind>) {
    let kind = wanted_kind(restart);
    let serves = listing_serves(shared.listing.as_ref(), kind, shared.changes, now);
    let search = (!serves && !shared.searching).then_some(kind);
    let (known, total, updates) = match shared.listing.as_ref().filter(|_| serves) {
        Some(Listing {
            titles: Some(titles),
            ..
        }) => {
            let (total, updates) = shape(titles);
            (true, total, updates)
        }
        _ => (false, 0, Vec::new()),
    };
    let mut state = shared.state.clone();
    state.restart = restart;
    (
        WindowsUpdateDetail {
            state,
            active_hours: hours,
            kind,
            known,
            searching: !serves && (shared.searching || search.is_some()),
            total,
            updates,
        },
        search,
    )
}

/// Whether `restart_now` may run: only while Windows asks for a restart, so that a stray command
/// never restarts a computer that did not need it.
fn restart_allowed(required: bool) -> Result<(), String> {
    if required {
        Ok(())
    } else {
        Err("windows_update restart_now: Windows does not ask for a restart".to_owned())
    }
}

// ── Provider ─────────────────────────────────────────────────────────────────────────────────

/// Starts what publishes the `windows_update` topic.
pub(super) fn register(supervisor: &mut ServiceSupervisor, publisher: &Arc<Publisher>) {
    shared().publisher = Some(publisher.clone());
    let publisher = publisher.clone();
    supervisor.spawn("provider-windows-update", move |context| {
        run(context, publisher.clone())
    });
}

/// Publishes `next` if it differs from the last state (or `force`), with the next `rev`.
fn commit(shared: &mut Shared, mut next: WindowsUpdateState, force: bool) {
    if !force && same_but_rev(&shared.state, &next) {
        return;
    }
    next.rev = shared.state.rev + 1;
    shared.state = next;
    publish(shared);
}

fn publish(shared: &Shared) {
    if let Some(publisher) = &shared.publisher {
        publisher.publish(
            TOPIC,
            serde_json::to_value(&shared.state).unwrap_or_else(|_| json!({})),
        );
    }
}

fn run(context: ServiceContext, publisher: Arc<Publisher>) -> Result<(), String> {
    let _com = ComApartment::initialize(COINIT_MULTITHREADED)?;
    // The stop of the core ends the wait on the registry events at once.
    let stop = keys::Event::new()?;
    {
        let stop = stop.clone();
        context.on_stop(move || stop.signal());
    }
    // Declared after the apartment: released before it is left.
    let mut live: Option<keys::Watches> = None;
    let mut warned = false;
    loop {
        context.heartbeat();
        if publisher.has_subscribers(TOPIC) {
            if live.is_none() {
                match keys::Watches::start(stop.clone()) {
                    Ok(watches) => {
                        live = Some(watches);
                        warned = false;
                        read_keys(true);
                    }
                    Err(error) if !warned => {
                        warned = true;
                        eprintln!("[windows_update] {error}");
                    }
                    Err(_) => {}
                }
            }
        } else if live.take().is_some() {
            // Nobody listens: the registrations are released, and a Bar that comes back asks
            // again to count the pending updates.
            shared().watch_since = None;
        }
        let woken = match &live {
            Some(watches) => watches.wait(TICK_MS),
            None => {
                if !context.wait(IDLE_TICK) {
                    return Ok(());
                }
                keys::Woken::Timeout
            }
        };
        match woken {
            keys::Woken::Stop => return Ok(()),
            keys::Woken::Changed => {
                shared().changes += 1;
                read_keys(false);
            }
            keys::Woken::Timeout if live.is_some() => duties(),
            keys::Woken::Timeout => {}
        }
    }
}

/// Reads the keys (and the planned restart) and publishes what changed. `start`: publishes even if
/// nothing did, for a Bar that has just subscribed and may hold an older value.
fn read_keys(start: bool) {
    let restart = keys::restart_required();
    let scheduled = if restart {
        agent::scheduled_restart()
    } else {
        None
    };
    let mut shared = shared();
    shared.scheduled_at = restart.then(Instant::now);
    let next = described(&shared, restart, scheduled);
    if start && same_but_rev(&shared.state, &next) {
        publish(&shared);
    } else {
        commit(&mut shared, next, false);
    }
}

/// The slow duties of a live provider, at each tick: they are almost always "not yet".
fn duties() {
    let now = Instant::now();
    let (reschedule, search) = {
        let shared = shared();
        (
            shared.state.restart
                && shared
                    .scheduled_at
                    .is_none_or(|at| now.saturating_duration_since(at) >= SCHEDULE_EVERY),
            !shared.searching && pending_due(shared.watch_since, shared.ready_tried, now),
        )
    };
    if reschedule {
        let scheduled = agent::scheduled_restart();
        let mut shared = shared();
        shared.scheduled_at = Some(now);
        let next = described(&shared, true, scheduled);
        commit(&mut shared, next, false);
    }
    if search {
        start_search(ListKind::Ready);
    }
}

/// Starts a search of the agent on a thread of its own, unless one runs. Its answer is kept and
/// moves the topic's `rev`.
fn start_search(kind: ListKind) {
    let seen = {
        let mut shared = shared();
        if shared.searching {
            return;
        }
        shared.searching = true;
        if kind == ListKind::Ready {
            shared.ready_tried = Some(Instant::now());
        }
        shared.changes
    };
    let started = std::thread::Builder::new()
        .name("loof-windows-update-search".to_owned())
        .spawn(move || {
            let outcome = match ComApartment::initialize(COINIT_MULTITHREADED) {
                Ok(_com) => agent::search(kind),
                Err(error) => Err(error),
            };
            finish_search(kind, seen, outcome);
        });
    if let Err(error) = started {
        eprintln!("[windows_update] search thread refused: {error}");
        shared().searching = false;
    }
}

fn finish_search(kind: ListKind, seen: u64, outcome: Result<Vec<String>, String>) {
    if let Err(error) = &outcome {
        eprintln!("[windows_update] search failed: {error}");
    }
    let mut shared = shared();
    shared.searching = false;
    let titles = outcome.ok();
    if kind == ListKind::Ready
        && let Some(titles) = &titles
    {
        shared.ready_count = shape(titles).0;
    }
    shared.listing = Some(Listing {
        kind,
        at: Instant::now(),
        titles,
        seen,
    });
    let next = described(&shared, shared.state.restart, shared.state.scheduled);
    commit(&mut shared, next, true);
}

// ── Detail ───────────────────────────────────────────────────────────────────────────────────

/// What the Flyout reads (module doc), on the detail lane: it answers at once with what is in
/// hand, and starts the search that completes it.
pub(super) fn detail() -> Result<Value, String> {
    let restart = keys::restart_required();
    let hours = keys::active_hours();
    let (detail, search) = plan_detail(&shared(), restart, hours, Instant::now());
    if let Some(kind) = search {
        start_search(kind);
    }
    serde_json::to_value(detail)
        .map_err(|error| format!("windows_update detail unreadable: {error}"))
}

// ── Commands ─────────────────────────────────────────────────────────────────────────────────

/// `pending` of `watch_pending`.
fn parse_watch(params: &Value) -> Result<bool, String> {
    params
        .get("pending")
        .and_then(Value::as_bool)
        .ok_or_else(|| "windows_update watch_pending: pending must be true or false".to_owned())
}

/// Sets whether the pending updates are counted, and publishes the echo the Bars read.
fn watch_pending(on: bool) {
    let mut shared = shared();
    if on == shared.watch_since.is_some() {
        return;
    }
    shared.watch_since = on.then(Instant::now);
    let next = described(&shared, shared.state.restart, shared.state.scheduled);
    commit(&mut shared, next, false);
}

/// The command `module.windows_update.<name>`, on the detail lane of [`crate::system_worker`].
pub(super) fn command(name: &str, params: &Value) -> Result<Value, String> {
    match name {
        names::OPEN => loof_winsys::shell::open_settings_uri("windows_update"),
        names::WATCH_PENDING => {
            watch_pending(parse_watch(params)?);
            Ok(())
        }
        names::RESTART_NOW => restart_now(keys::restart_required(), || {
            loof_winsys::shell::execute_system_action(loof_winsys::shell::SystemAction::Restart)
        }),
        other => return Err(super::unknown_command(TOPIC, other)),
    }
    .map(|()| json!({}))
}

/// Runs `restart` if Windows asks for one.
fn restart_now(required: bool, restart: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    restart_allowed(required)?;
    restart()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    fn listing(kind: ListKind, at: Instant, seen: u64, ok: bool) -> Listing {
        Listing {
            kind,
            at,
            titles: ok.then(|| titles(&["KB1"])),
            seen,
        }
    }

    #[test]
    fn a_restart_lists_what_waits_and_otherwise_what_is_ready() {
        assert_eq!(wanted_kind(true), ListKind::Waiting);
        assert_eq!(wanted_kind(false), ListKind::Ready);
    }

    #[test]
    fn a_listing_serves_for_its_kind_while_the_keys_stand_still_for_an_hour() {
        let at = Instant::now();
        let kept = listing(ListKind::Waiting, at, 3, true);
        let serves =
            |kind, changes, later: Duration| listing_serves(Some(&kept), kind, changes, at + later);
        assert!(serves(ListKind::Waiting, 3, Duration::from_secs(10)));
        assert!(!serves(ListKind::Ready, 3, Duration::from_secs(10)));
        // A key changed since: the list is no longer the one of this state.
        assert!(!serves(ListKind::Waiting, 4, Duration::from_secs(10)));
        assert!(!serves(ListKind::Waiting, 3, LISTING_TTL));
        assert!(!listing_serves(None, ListKind::Waiting, 0, at));
    }

    #[test]
    fn a_failed_search_is_not_made_again_for_a_few_minutes() {
        let at = Instant::now();
        let failed = listing(ListKind::Ready, at, 0, false);
        assert!(listing_serves(
            Some(&failed),
            ListKind::Ready,
            0,
            at + Duration::from_secs(60)
        ));
        assert!(!listing_serves(
            Some(&failed),
            ListKind::Ready,
            0,
            at + FAILED_TTL
        ));
    }

    #[test]
    fn the_pending_updates_are_counted_six_hours_apart_and_only_for_a_bar_that_asked() {
        let start = Instant::now();
        // Nobody asked.
        assert!(!pending_due(None, None, start + PENDING_EVERY));
        // Asked, but the session is still starting.
        assert!(!pending_due(
            Some(start),
            None,
            start + Duration::from_secs(10)
        ));
        assert!(pending_due(Some(start), None, start + PENDING_FIRST));
        // Counted a moment ago, successfully or not.
        let tried = start + Duration::from_secs(40);
        assert!(!pending_due(
            Some(start),
            Some(tried),
            tried + Duration::from_secs(3600)
        ));
        assert!(pending_due(Some(start), Some(tried), tried + PENDING_EVERY));
    }

    #[test]
    fn the_flyout_lists_three_updates_and_counts_all_of_them() {
        let (total, items) = shape(&titles(&["  A ", "", "B", "   ", "C", "D", "E"]));
        assert_eq!(total, 5);
        let names: Vec<&str> = items.iter().map(|item| item.title.as_str()).collect();
        assert_eq!(names, ["A", "B", "C"]);
        assert_eq!(shape(&[]), (0, Vec::new()));
    }

    #[test]
    fn a_state_is_published_only_when_it_changes() {
        let mut shared = Shared::default();
        let waiting = described(&shared, true, None);
        assert!(!same_but_rev(&shared.state, &waiting));
        commit(&mut shared, waiting, false);
        assert_eq!((shared.state.restart, shared.state.rev), (true, 1));
        // The same state again does not move the revision.
        let again = described(&shared, true, None);
        commit(&mut shared, again, false);
        assert_eq!(shared.state.rev, 1);
        // A forced commit (a list that arrived) does.
        let forced = described(&shared, true, None);
        commit(&mut shared, forced, true);
        assert_eq!(shared.state.rev, 2);
    }

    #[test]
    fn the_planned_restart_exists_only_while_a_restart_is_due() {
        let shared = Shared::default();
        let time = LocalTime {
            year: 2026,
            month: 10,
            day: 30,
            hour: 3,
            minute: 0,
        };
        assert_eq!(described(&shared, true, Some(time)).scheduled, Some(time));
        assert_eq!(described(&shared, false, Some(time)).scheduled, None);
    }

    #[test]
    fn the_pending_count_is_published_only_to_a_bar_that_asked() {
        let mut shared = Shared {
            ready_count: 3,
            ..Shared::default()
        };
        let quiet = described(&shared, false, None);
        assert_eq!((quiet.pending, quiet.watching), (0, false));
        shared.watch_since = Some(Instant::now());
        let counted = described(&shared, false, None);
        assert_eq!((counted.pending, counted.watching), (3, true));
    }

    #[test]
    fn the_detail_starts_the_search_it_lacks_once() {
        let now = Instant::now();
        let mut shared = Shared::default();
        let (detail, search) = plan_detail(&shared, true, None, now);
        assert_eq!(search, Some(ListKind::Waiting));
        assert!(detail.searching && !detail.known && detail.state.restart);
        assert_eq!(detail.kind, ListKind::Waiting);
        // A search in flight is not started again, and still says it runs.
        shared.searching = true;
        let (detail, search) = plan_detail(&shared, true, None, now);
        assert_eq!(search, None);
        assert!(detail.searching && !detail.known);
        // Its answer serves, shaped for the Flyout.
        shared.searching = false;
        shared.listing = Some(Listing {
            kind: ListKind::Waiting,
            at: now,
            titles: Some(titles(&["A", "B", "C", "D"])),
            seen: 0,
        });
        let (detail, search) = plan_detail(&shared, true, None, now);
        assert_eq!(search, None);
        assert!(detail.known && !detail.searching);
        assert_eq!((detail.total, detail.updates.len()), (4, 3));
        // The restart is over: that list is not the one of this state.
        let (detail, search) = plan_detail(&shared, false, None, now);
        assert_eq!(search, Some(ListKind::Ready));
        assert!(!detail.known && detail.kind == ListKind::Ready);
    }

    #[test]
    fn a_failed_search_leaves_the_list_unknown_without_a_new_search() {
        let now = Instant::now();
        let shared = Shared {
            listing: Some(listing(ListKind::Ready, now, 0, false)),
            ..Shared::default()
        };
        let (detail, search) = plan_detail(&shared, false, None, now);
        assert_eq!(search, None);
        assert!(!detail.known && !detail.searching);
    }

    #[test]
    fn a_restart_runs_only_while_windows_asks_for_one() {
        let mut ran = 0;
        let refused = restart_now(false, || {
            ran += 1;
            Ok(())
        });
        assert!(refused.unwrap_err().contains("does not ask"));
        assert_eq!(ran, 0);
        assert_eq!(
            restart_now(true, || {
                ran += 1;
                Ok(())
            }),
            Ok(())
        );
        assert_eq!(ran, 1);
        // The refusal of Windows is the command's.
        assert_eq!(
            restart_now(true, || Err("refused".to_owned())),
            Err("refused".to_owned())
        );
    }

    #[test]
    fn the_commands_are_validated_before_any_call() {
        assert_eq!(parse_watch(&json!({ "pending": true })), Ok(true));
        assert_eq!(parse_watch(&json!({ "pending": false })), Ok(false));
        assert!(parse_watch(&json!({})).is_err());
        assert!(parse_watch(&json!({ "pending": "yes" })).is_err());
        let error = command("nothing_yet", &json!({})).unwrap_err();
        assert!(error.contains("windows_update"), "{error}");
        assert!(command(names::WATCH_PENDING, &json!({ "pending": 1 })).is_err());
    }

    /// One reading of the real sources: what this machine answers (run once, by hand). Read only:
    /// no restart is asked for, no update is installed, and the agent searches OFFLINE.
    #[test]
    #[ignore = "reads the real registry, the Windows Update Agent and the Task Scheduler"]
    fn spike_real_sources() {
        let _com = ComApartment::initialize(COINIT_MULTITHREADED).unwrap();
        println!("restart required (registry): {}", keys::restart_required());
        println!("active hours: {:?}", keys::active_hours());
        let started = Instant::now();
        println!(
            "scheduled restart: {:?} ({:?})",
            agent::scheduled_restart(),
            started.elapsed()
        );
        for kind in [ListKind::Waiting, ListKind::Ready] {
            let started = Instant::now();
            let found = agent::search(kind);
            println!(
                "{kind:?} [{}]: {found:?} in {:?}",
                agent::criteria(kind),
                started.elapsed()
            );
        }
        // The registrations arm on the real parents and stay quiet.
        let stop = keys::Event::new().unwrap();
        let watches = keys::Watches::start(stop).unwrap();
        println!("quiet wait: {:?}", watches.wait(200));
    }
}
