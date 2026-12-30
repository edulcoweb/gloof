//! The applications that are starting, as the Docks are told (Dock app response).
//!
//! Two things make the core know an application is on its way before its window is listed:
//!
//! - **the Launcher** launched it (`launcher.activate`): the core knows at once, before the process
//!   exists ([`StartSource::Launcher`]);
//! - **its first window showed up**, the window of a process that has just begun: see
//!   `loof_winsys::attention::Created` ([`StartSource::FirstWindow`]). The core lists none of the
//!   application's windows yet (a UWP frame, a window the tracking does not list for now), or has
//!   just listed the first one: the shell hook and the window tracking run on threads of their own
//!   and either may see the window first, so a first window listed less than [`JUST_LISTED`] ago
//!   still counts. The tracking cannot be earlier than the showing of a window without hooking
//!   window creation system-wide, which it deliberately does not.
//!
//! The core tells the Docks in the `windows` snapshot (`starting`), each start once, with a counter
//! that tells a surface whether it has played it. Nothing runs for this: no timer, no poll; a start
//! is dropped when the application's window is listed, when [`TTL`] has gone by at the next
//! publication, or when the list is full.
//!
//! This module holds the rules, which are pure; `dock.rs` holds the state and the glue.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use loof_ipc::dock::{StartSource, Starting};

/// How long a start is told: the Effect's timeout is ten seconds by default, and a surface ends the
/// animation by itself.
pub const TTL: Duration = Duration::from_secs(15);

/// Starts told at once, at most; the oldest are dropped.
const CAPACITY: usize = 16;

/// A first window listed less than this long ago is still the first of its application for the
/// start that reaches the core just after it.
pub const JUST_LISTED: Duration = Duration::from_millis(500);

/// The windows the core lists for one application.
#[derive(Debug, Clone, Copy)]
struct Open {
    count: usize,
    /// When the first of them was listed; `None` for the windows there already were when the core
    /// began, whose application did not start now.
    first: Option<Instant>,
}

/// The starts under way, and how many windows of each application the core lists.
#[derive(Debug, Default)]
pub struct Starts {
    /// Counter of the last start told; the first is 1.
    last: u64,
    list: Vec<(Starting, Instant)>,
    open: HashMap<String, Open>,
}

impl Starts {
    /// The windows listed at the start of the core: how many each application has.
    pub fn seed<'a>(&mut self, keys: impl IntoIterator<Item = &'a str>) {
        self.open.clear();
        for key in keys {
            self.open
                .entry(key.to_owned())
                .or_insert(Open {
                    count: 0,
                    first: None,
                })
                .count += 1;
        }
    }

    /// Does the core list a window of `key`?
    pub fn is_open(&self, key: &str) -> bool {
        self.open.contains_key(key)
    }

    /// Was the first window of `key` listed less than [`JUST_LISTED`] before `now`, and is it the
    /// only one?
    fn just_opened(&self, key: &str, now: Instant) -> bool {
        self.open.get(key).is_some_and(|open| {
            open.count == 1
                && open
                    .first
                    .is_some_and(|first| now.saturating_duration_since(first) < JUST_LISTED)
        })
    }

    /// A window of `key` is listed at `now`. Its application started: the start, if any, is over.
    /// Returns whether one was.
    pub fn opened(&mut self, key: &str, now: Instant) -> bool {
        let open = self.open.entry(key.to_owned()).or_insert(Open {
            count: 0,
            first: Some(now),
        });
        open.count += 1;
        let before = self.list.len();
        self.list.retain(|(start, _)| start.app_key != key);
        self.list.len() != before
    }

    /// A window of `key` is not listed any more.
    pub fn closed(&mut self, key: &str) {
        if let Some(open) = self.open.get_mut(key) {
            open.count = open.count.saturating_sub(1);
            if open.count == 0 {
                self.open.remove(key);
            }
        }
    }

    /// `key` starts, for `source`, at `now`. Returns whether the Docks have something new to be
    /// told: not when the application is already said to be starting, nor when windows of it have
    /// been listed for a while (then the window is not its first).
    pub fn announce(&mut self, key: String, source: StartSource, now: Instant) -> bool {
        self.expire(now);
        if self.list.iter().any(|(start, _)| start.app_key == key) {
            return false;
        }
        if source == StartSource::FirstWindow && self.is_open(&key) && !self.just_opened(&key, now)
        {
            return false;
        }
        self.last += 1;
        if self.list.len() >= CAPACITY {
            self.list.remove(0);
        }
        self.list.push((
            Starting {
                app_key: key,
                source,
                seq: self.last,
            },
            now,
        ));
        true
    }

    fn expire(&mut self, now: Instant) {
        self.list
            .retain(|(_, at)| now.saturating_duration_since(*at) < TTL);
    }

    /// The starts to tell, oldest first.
    pub fn snapshot(&mut self, now: Instant) -> Vec<Starting> {
        self.expire(now);
        self.list.iter().map(|(start, _)| start.clone()).collect()
    }
}

/// The key under which the Docks know the application whose first window was just seen: the pinned
/// item it stands for if there is one (under the key its window shows, or under its executable), the
/// key its windows were seen under before if its executable is known, else the key it shows.
///
/// A window may not tell its AUMID yet when it appears, so the key it shows may be its executable
/// while the pinned item stands under the AUMID: the core has seen that application's windows
/// before (`known`: key and lowercase executable of every application seen).
pub fn window_key(
    key: &str,
    exe_key: Option<&str>,
    pinned: &HashSet<String>,
    known: &[(String, Option<String>)],
) -> String {
    if pinned.contains(key) {
        return key.to_owned();
    }
    if let Some(exe) = exe_key {
        if pinned.contains(exe) {
            return exe.to_owned();
        }
        if let Some((known_key, _)) = known.iter().find(|(known_key, known_exe)| {
            known_exe.as_deref() == Some(exe) && pinned.contains(known_key)
        }) {
            return known_key.clone();
        }
    }
    key.to_owned()
}

/// The keys of the Docks' items an application the Launcher launches stands for: its AppsFolder name
/// and its executable, the keys a pin made from it carries, when a Dock pins it; else the keys its
/// windows were seen under (`known`); else the one its windows will most likely carry (`identity`).
pub fn launcher_keys(
    app_id: &str,
    exe: Option<&str>,
    identity: String,
    pinned: &HashSet<String>,
    known: &[(String, Option<String>)],
) -> Vec<String> {
    fn add(keys: &mut Vec<String>, key: &str) {
        if !keys.iter().any(|known| known == key) {
            keys.push(key.to_owned());
        }
    }
    let app_id = app_id.to_lowercase();
    let exe = exe.map(str::to_lowercase);
    let mut keys: Vec<String> = Vec::new();
    for key in std::iter::once(&app_id).chain(exe.as_ref()) {
        if pinned.contains(key) {
            add(&mut keys, key);
        }
    }
    if keys.is_empty() {
        for (key, known_exe) in known {
            if *key == app_id || (exe.is_some() && *known_exe == exe) {
                add(&mut keys, key);
            }
        }
    }
    if keys.is_empty() {
        add(&mut keys, &identity);
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(list: &[&str]) -> HashSet<String> {
        list.iter().map(|key| (*key).to_owned()).collect()
    }

    fn at(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    #[test]
    fn a_start_is_told_once_with_a_counter_that_only_grows() {
        let now = Instant::now();
        let mut starts = Starts::default();
        assert!(starts.announce("a".into(), StartSource::Launcher, now));
        assert!(
            !starts.announce("a".into(), StartSource::FirstWindow, at(now, 50)),
            "already starting: nothing new for the Docks"
        );
        assert!(starts.announce("b".into(), StartSource::FirstWindow, at(now, 60)));
        let told = starts.snapshot(at(now, 100));
        let told: Vec<(&str, StartSource, u64)> = told
            .iter()
            .map(|start| (start.app_key.as_str(), start.source, start.seq))
            .collect();
        assert_eq!(
            told,
            [
                ("a", StartSource::Launcher, 1),
                ("b", StartSource::FirstWindow, 2)
            ]
        );
    }

    #[test]
    fn the_first_window_listed_ends_the_start_and_a_later_start_is_a_new_one() {
        let now = Instant::now();
        let mut starts = Starts::default();
        starts.announce("a".into(), StartSource::FirstWindow, now);
        assert!(
            starts.opened("a", at(now, 5)),
            "its window is listed: the start is over"
        );
        assert!(starts.snapshot(at(now, 10)).is_empty());
        assert!(
            !starts.opened("a", at(now, 20)),
            "a second window ends nothing"
        );
        // Two windows are listed: a first window cannot show up, but the Launcher may start
        // another instance of it.
        assert!(!starts.announce("a".into(), StartSource::FirstWindow, at(now, 700)));
        assert!(starts.announce("a".into(), StartSource::Launcher, at(now, 710)));
        assert_eq!(
            starts.snapshot(at(now, 720))[0].seq,
            2,
            "a new start, a new counter"
        );
        // Its windows all closed: its next first window is a first window again.
        starts.opened("b", at(now, 730));
        starts.closed("b");
        assert!(starts.announce("b".into(), StartSource::FirstWindow, at(now, 740)));
    }

    #[test]
    fn a_first_window_listed_a_moment_ago_is_still_the_first_when_the_shell_hook_tells() {
        // The shell hook and the window tracking race: either sees the window first.
        let now = Instant::now();
        let mut starts = Starts::default();
        starts.opened("a", now);
        assert!(
            starts.announce("a".into(), StartSource::FirstWindow, at(now, 499)),
            "the window was listed 499 ms ago, and it is the only one"
        );
        // The same start is not told again.
        assert!(!starts.announce("a".into(), StartSource::FirstWindow, at(now, 500)));

        // Half a second later, it is just a window of a running application.
        let mut starts = Starts::default();
        starts.opened("b", now);
        assert!(!starts.announce("b".into(), StartSource::FirstWindow, at(now, 500)));
        // A second window: the first is not the only one any more.
        let mut starts = Starts::default();
        starts.opened("c", now);
        starts.opened("c", at(now, 100));
        assert!(!starts.announce("c".into(), StartSource::FirstWindow, at(now, 200)));
    }

    #[test]
    fn the_windows_listed_at_the_start_of_the_core_are_not_first_windows() {
        let now = Instant::now();
        let mut starts = Starts::default();
        starts.seed(["a", "a", "b"]);
        assert!(starts.is_open("a") && starts.is_open("b") && !starts.is_open("c"));
        assert!(!starts.announce("a".into(), StartSource::FirstWindow, now));
        assert!(
            !starts.announce("b".into(), StartSource::FirstWindow, now),
            "a window of the first moment of the core is not a first window, however recent"
        );
        starts.closed("a");
        assert!(starts.is_open("a"), "one of its two windows is left");
        starts.closed("a");
        assert!(!starts.is_open("a"));
        starts.closed("a");
        assert!(!starts.is_open("a"), "never below nothing");
        assert!(starts.announce("a".into(), StartSource::FirstWindow, now));
    }

    #[test]
    fn a_start_is_dropped_after_its_time_and_the_list_is_bounded() {
        let now = Instant::now();
        let mut starts = Starts::default();
        starts.announce("a".into(), StartSource::Launcher, now);
        assert_eq!(starts.snapshot(at(now, 14_999)).len(), 1);
        assert!(starts.snapshot(at(now, 15_000)).is_empty());
        // Expired, it can start again.
        assert!(starts.announce("a".into(), StartSource::Launcher, at(now, 15_001)));

        let mut starts = Starts::default();
        for n in 0..CAPACITY + 4 {
            starts.announce(format!("k{n}"), StartSource::Launcher, now);
        }
        let told = starts.snapshot(now);
        assert_eq!(told.len(), CAPACITY);
        assert_eq!(told[0].app_key, "k4", "the oldest were dropped");
        assert_eq!(told.last().unwrap().seq, (CAPACITY + 4) as u64);
    }

    #[test]
    fn a_first_window_stands_for_the_pinned_item_whatever_key_it_shows() {
        let pinned = keys(&["aumid.of.app", "c:\\tools\\other.exe"]);
        let known = [
            (
                "aumid.of.app".to_owned(),
                Some("c:\\apps\\app.exe".to_owned()),
            ),
            (
                "seen.unpinned".to_owned(),
                Some("c:\\apps\\seen.exe".to_owned()),
            ),
        ];
        // It shows the key of the pin.
        assert_eq!(
            window_key("aumid.of.app", None, &pinned, &known),
            "aumid.of.app"
        );
        // It shows its executable, and the pin stands under it.
        assert_eq!(
            window_key(
                "c:\\tools\\other.exe",
                Some("c:\\tools\\other.exe"),
                &pinned,
                &known
            ),
            "c:\\tools\\other.exe"
        );
        // It shows its executable, which the core saw under the AUMID of a pin.
        assert_eq!(
            window_key(
                "c:\\apps\\app.exe",
                Some("c:\\apps\\app.exe"),
                &pinned,
                &known
            ),
            "aumid.of.app"
        );
        // Not pinned: its own key, even if its executable was seen under another unpinned key.
        assert_eq!(
            window_key(
                "c:\\apps\\seen.exe",
                Some("c:\\apps\\seen.exe"),
                &pinned,
                &known
            ),
            "c:\\apps\\seen.exe"
        );
        assert_eq!(window_key("x", None, &pinned, &known), "x");
    }

    #[test]
    fn the_launcher_names_the_pinned_item_then_the_windows_seen_then_its_best_guess() {
        let pinned = keys(&["microsoft.calculator!app", "c:\\apps\\app.exe"]);
        let known = [("seen".to_owned(), Some("c:\\apps\\seen.exe".to_owned()))];
        let guess = || "guess".to_owned();

        // Pinned under its AppsFolder name.
        assert_eq!(
            launcher_keys("Microsoft.Calculator!App", None, guess(), &pinned, &known),
            ["microsoft.calculator!app"]
        );
        // Pinned under its executable (a shortcut whose AppsFolder name is a path).
        assert_eq!(
            launcher_keys(
                "C:\\Start\\App",
                Some("C:\\Apps\\App.exe"),
                guess(),
                &pinned,
                &known
            ),
            ["c:\\apps\\app.exe"]
        );
        // Not pinned, but its executable was seen: the key its windows had.
        assert_eq!(
            launcher_keys(
                "start\\seen",
                Some("c:\\apps\\seen.exe"),
                guess(),
                &pinned,
                &known
            ),
            ["seen"]
        );
        // Not pinned, never seen: the key its windows will most likely carry.
        assert_eq!(
            launcher_keys(
                "start\\new",
                Some("c:\\apps\\new.exe"),
                guess(),
                &pinned,
                &known
            ),
            ["guess"]
        );
        // Pinned under both names: both are told, once each.
        let both = keys(&["id", "c:\\a.exe"]);
        assert_eq!(
            launcher_keys("ID", Some("C:\\A.exe"), guess(), &both, &[]),
            ["id", "c:\\a.exe"]
        );
    }
}
