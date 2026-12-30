//! `applications` module of the Bar, logic of the `bar.html` worker: windows grouped by
//! application in recent-use order (MRU), main window of each group (the focused one, otherwise
//! the last focused, otherwise the first), pinned applications of the Bar and fold of
//! the icons that do not fit in the band.

use std::collections::HashMap;

use loof_ipc::dock::{DockWindow, PinnedEntry, WindowId};

pub use crate::dock::Show;

/// Options of the occurrence (`preview`, `preview_layout`, `preview_thumbnails`, `max_visible`,
/// `windows`, `show`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    pub preview: bool,
    pub layout: crate::preview::Layout,
    /// Live thumbnails in the previews, drawn by the GPUI popup.
    pub thumbnails: bool,
    /// 0: no fixed limit, only the fold on collision applies.
    pub max_visible: usize,
    /// `windows = "all"`, or a launcher; otherwise only the windows of the Bar's screen.
    pub all: bool,
    /// What the list contains: pinned and open (default), pinned only, or open only.
    pub show: Show,
}

impl Options {
    pub fn parse(options: &serde_json::Value) -> Self {
        let show = Show::parse(options.get("show").and_then(serde_json::Value::as_str));
        Self {
            preview: options.get("preview").and_then(serde_json::Value::as_bool) != Some(false),
            layout: crate::preview::Layout::parse(
                options
                    .get("preview_layout")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default(),
            ),
            thumbnails: options
                .get("preview_thumbnails")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
            max_visible: options
                .get("max_visible")
                .and_then(serde_json::Value::as_u64)
                .map_or(0, |count| count.min(64) as usize),
            // A launcher answers its pins wherever their windows are.
            all: show == Show::Pinned
                || options.get("windows").and_then(serde_json::Value::as_str) == Some("all"),
            show,
        }
    }

    /// Does the menu of an application offer to pin? Not in a list of open applications only.
    pub fn allows_pin(&self) -> bool {
        self.show != Show::Running
    }
}

/// An application and its windows, as the Bar draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub key: String,
    pub title: String,
    pub icon: Option<String>,
    pub ids: Vec<WindowId>,
    /// Minimized windows of the application.
    pub minimized: Vec<WindowId>,
    pub focused: Option<WindowId>,
    /// Window that the middle click closes and that the overflow grid focuses; `None` for a pinned
    /// application that has no window.
    pub primary: Option<WindowId>,
    /// The application is pinned to the Bar.
    pub pinned: bool,
    /// The contrast chosen for its icon, set by the Bar from the last snapshot.
    pub contrast: loof_ipc::dock::IconContrast,
}

/// An application pinned to the Bar, as the core publishes it in the `windows` snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pin {
    pub key: String,
    pub label: String,
    pub icon: Option<String>,
}

/// The pinned applications of a Bar, in the order they were pinned (that of the snapshot). A
/// persisted `order` (reordering, out of the Bar's scope for now) would come first, as on the Dock;
/// the keys it does not rank keep their relative rank.
///
/// A Bar has no group, file or folder: if its state contains any, it shows the applications it can
/// (those of a group take its place) and ignores the rest.
pub fn pins(entries: &[PinnedEntry], order: &[String]) -> Vec<Pin> {
    let rank = |key: &str| {
        order
            .iter()
            .position(|ranked| ranked == key)
            .unwrap_or(usize::MAX)
    };
    let mut ranked: Vec<(usize, &PinnedEntry)> = Vec::new();
    for entry in entries {
        let at = rank(&entry.app_key);
        if entry.items.is_empty() {
            ranked.push((at, entry));
        } else {
            ranked.extend(entry.items.iter().map(|item| (at, item)));
        }
    }
    ranked.sort_by_key(|(at, _)| *at);
    let mut pins: Vec<Pin> = Vec::new();
    for (_, entry) in ranked {
        let application = crate::dock::EntryKind::from_wire(entry.kind.as_deref())
            == crate::dock::EntryKind::Application
            && entry.items.is_empty();
        if application && !pins.iter().any(|pin| pin.key == entry.app_key) {
            pins.push(Pin {
                key: entry.app_key.clone(),
                label: entry.label.clone(),
                icon: entry.icon.clone(),
            });
        }
    }
    pins
}

impl Group {
    /// A pinned application that has no window.
    fn idle(pin: &Pin) -> Self {
        Self {
            key: pin.key.clone(),
            title: if pin.label.is_empty() {
                pin.key.clone()
            } else {
                pin.label.clone()
            },
            icon: pin.icon.clone(),
            ids: Vec::new(),
            minimized: Vec::new(),
            focused: None,
            primary: None,
            pinned: true,
            contrast: Default::default(),
        }
    }

    /// The application as the Dock's click and menu logic reads it.
    pub fn entry(&self) -> crate::dock::Entry {
        crate::dock::Entry {
            key: self.key.clone(),
            label: self.title.clone(),
            icon: self.icon.clone(),
            windows: self.ids.clone(),
            focused: self.focused,
            minimized: self.minimized.clone(),
            pinned: self.pinned,
            items: Vec::new(),
            kind: Default::default(),
            contrast: self.contrast,
        }
    }

    /// What a click on the application in the overflow grid sends: focus it if it has a window,
    /// launch it otherwise (pinned without a window).
    pub fn grid_click(&self) -> (&'static str, serde_json::Value) {
        use loof_ipc::dock::method;
        match self.primary {
            Some(id) => (method::FOCUS, serde_json::json!({ "id": id })),
            None => (method::LAUNCH, serde_json::json!({ "app_key": self.key })),
        }
    }
}

/// The list of an occurrence, in the order it is drawn: the pinned applications first, in the order
/// they were pinned — a pinned one that is running keeps its place — then the open unpinned
/// applications, from the most recently used to the least recent.
///
/// `running` comes from [`Recency::groups`] (MRU order). `show` chooses what the list keeps:
/// `All` both blocks; `Pinned` the first only (a launcher); `Running` only the applications with a
/// window, in the MRU order from before pinning, a pinned one that is running has no separate
/// place there.
///
/// The fold (`visible`) keeps a prefix of this list: what overflows first is therefore the end,
/// that is the open unpinned applications least recently used, and only then the pinned ones, the
/// last pinned first.
pub fn list(running: Vec<Group>, pins: &[Pin], show: Show) -> Vec<Group> {
    let mut running = running;
    if show == Show::Running {
        for group in &mut running {
            group.pinned = pins.iter().any(|pin| pin.key == group.key);
        }
        return running;
    }
    let mut listed: Vec<Group> = pins
        .iter()
        .map(
            |pin| match running.iter().position(|group| group.key == pin.key) {
                Some(at) => {
                    let mut group = running.remove(at);
                    group.pinned = true;
                    if !pin.label.is_empty() {
                        group.title = pin.label.clone();
                    }
                    if group.icon.is_none() {
                        group.icon = pin.icon.clone();
                    }
                    group
                }
                None => Group::idle(pin),
            },
        )
        .collect();
    if show == Show::All {
        listed.extend(running);
    }
    listed
}

/// Recent-use order and last focused window of each application, maintained at each `windows`
/// snapshot.
#[derive(Clone, Debug, Default)]
pub struct Recency {
    mru: Vec<String>,
    last: HashMap<String, WindowId>,
}

impl Recency {
    /// Integrates a snapshot: the focused application moves to the front, new ones are added at the
    /// end, those that disappeared leave the order. A remembered window that is gone is forgotten:
    /// its id is never listed again, and each application ever focused kept one for as long as
    /// the host ran.
    pub fn observe(&mut self, windows: &[DockWindow]) {
        self.mru
            .retain(|key| windows.iter().any(|window| &window.app_key == key));
        self.last
            .retain(|_, id| windows.iter().any(|window| window.id == *id));
        if let Some(focused) = windows.iter().find(|window| window.focused) {
            self.last.insert(focused.app_key.clone(), focused.id);
            self.mru.retain(|key| key != &focused.app_key);
            self.mru.insert(0, focused.app_key.clone());
        }
        for window in windows {
            if !self.mru.contains(&window.app_key) {
                self.mru.push(window.app_key.clone());
            }
        }
    }

    /// Groups of the occurrence, in MRU order, limited to its screen unless `all`.
    pub fn groups(&self, windows: &[DockWindow], all: bool) -> Vec<Group> {
        let mut grouped: HashMap<&str, Group> = HashMap::new();
        for window in windows
            .iter()
            .filter(|window| all || window.on_monitor != Some(false))
        {
            let group = grouped
                .entry(window.app_key.as_str())
                .or_insert_with(|| Group {
                    key: window.app_key.clone(),
                    title: if window.title.is_empty() {
                        window.app_key.clone()
                    } else {
                        window.title.clone()
                    },
                    icon: None,
                    ids: Vec::new(),
                    minimized: Vec::new(),
                    focused: None,
                    primary: Some(window.id),
                    pinned: false,
                    contrast: Default::default(),
                });
            group.ids.push(window.id);
            if window.minimized {
                group.minimized.push(window.id);
            }
            if group.icon.is_none() {
                group.icon = window.icon.clone();
            }
            if window.focused {
                group.focused = Some(window.id);
            }
        }
        self.mru
            .iter()
            .filter_map(|key| grouped.remove(key.as_str()))
            .map(|mut group| {
                let remembered = self.last.get(&group.key).copied();
                group.primary = group
                    .focused
                    .or(remembered.filter(|id| group.ids.contains(id)))
                    .or(group.ids.first().copied());
                group
            })
            .collect()
    }
}

/// Number of icons displayed: `max_visible`, then the fold measured at the collision of the zones.
pub fn visible(count: usize, max_visible: usize, fit: usize) -> usize {
    let limit = if max_visible > 0 {
        max_visible.min(count)
    } else {
        count
    };
    limit.min(fit)
}

/// New fold bound after a frame: one icon fewer as long as the zones overlap, one more when the
/// tightest gap leaves room for an icon.
pub fn refit(
    fit: usize,
    shown: usize,
    wanted: usize,
    collides: bool,
    slack: f32,
    item: f32,
) -> usize {
    if collides && shown > 0 {
        shown - 1
    } else if !collides && shown < wanted && slack >= item {
        shown + 1
    } else {
        fit.max(shown)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: WindowId, app: &str, focused: bool, on_monitor: Option<bool>) -> DockWindow {
        DockWindow {
            id,
            app_key: app.into(),
            title: format!("{app} {id}"),
            icon: None,
            minimized: false,
            maximized: false,
            focused,
            on_monitor,
        }
    }

    #[test]
    fn groups_follow_the_most_recent_focus_and_remember_the_last_window() {
        let mut recency = Recency::default();
        recency.observe(&[window(1, "a", false, None), window(2, "b", true, None)]);
        recency.observe(&[
            window(1, "a", true, None),
            window(2, "b", false, None),
            window(3, "b", false, None),
        ]);
        let groups = recency.groups(
            &[
                window(1, "a", true, None),
                window(2, "b", false, None),
                window(3, "b", false, None),
            ],
            true,
        );
        assert_eq!(
            groups.iter().map(|g| g.key.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert_eq!(groups[0].focused, Some(1));
        // b is no longer focused: its main window stays the last focused one.
        assert_eq!(
            (groups[1].ids.clone(), groups[1].primary),
            (vec![2, 3], Some(2))
        );
        assert!(groups.iter().all(|group| !group.pinned));
    }

    /// Each window focused then closed leaves nothing behind; the last window of an
    /// application still open is remembered.
    #[test]
    fn the_last_window_of_a_closed_application_is_forgotten() {
        let mut recency = Recency::default();
        for id in 1..=1_000 {
            let app = format!("app-{id}");
            recency.observe(&[window(0, "kept", false, None), window(id, &app, true, None)]);
            recency.observe(&[window(0, "kept", true, None)]);
            assert!(recency.last.len() <= 2, "window {id}: {:?}", recency.last);
        }
        assert_eq!(recency.last.get("kept"), Some(&0));
        assert_eq!(recency.mru, ["kept"]);
    }

    #[test]
    fn this_monitor_scope_drops_windows_known_to_be_elsewhere() {
        let mut recency = Recency::default();
        let windows = [
            window(1, "a", false, Some(true)),
            window(2, "b", false, Some(false)),
            window(3, "c", false, None),
        ];
        recency.observe(&windows);
        let keys = |all| {
            recency
                .groups(&windows, all)
                .into_iter()
                .map(|g| g.key)
                .collect::<Vec<_>>()
        };
        assert_eq!(keys(false), ["a", "c"]);
        assert_eq!(keys(true), ["a", "b", "c"]);
    }

    #[test]
    fn options_and_visible_count_match_the_former_settings_module() {
        let options = Options::parse(&serde_json::json!({
            "preview": false, "preview_layout": "grid", "preview_thumbnails": true,
            "max_visible": 200, "windows": "all"
        }));
        assert_eq!(
            options,
            Options {
                preview: false,
                layout: crate::preview::Layout::Grid,
                thumbnails: true,
                max_visible: 64,
                all: true,
                show: Show::All
            }
        );
        assert_eq!(
            Options::parse(&serde_json::json!({})),
            // A list without thumbnails by default.
            Options {
                preview: true,
                layout: crate::preview::Layout::List,
                thumbnails: false,
                max_visible: 0,
                all: false,
                show: Show::All
            }
        );
        assert_eq!(visible(10, 0, usize::MAX), 10);
        assert_eq!(visible(10, 4, usize::MAX), 4);
        assert_eq!(visible(10, 0, 6), 6);
    }

    fn entry(key: &str, label: &str) -> PinnedEntry {
        PinnedEntry {
            app_key: key.into(),
            label: label.into(),
            icon: Some(format!("https://loof.icons/{key}.png")),
            items: Vec::new(),
            kind: None,
        }
    }

    fn keys(groups: &[Group]) -> Vec<&str> {
        groups.iter().map(|group| group.key.as_str()).collect()
    }

    /// Running applications "a" (focused), "b" and "c", most recent first.
    fn running() -> (Recency, Vec<DockWindow>) {
        let windows = vec![
            window(1, "a", true, None),
            window(2, "b", false, None),
            window(3, "c", false, None),
        ];
        let mut recency = Recency::default();
        recency.observe(&windows);
        (recency, windows)
    }

    #[test]
    fn a_launcher_sees_the_windows_of_every_screen() {
        let all = |value: serde_json::Value| Options::parse(&value).all;
        assert!(!all(serde_json::json!({ "windows": "this_monitor" })));
        assert!(all(
            serde_json::json!({ "show": "pinned", "windows": "this_monitor" })
        ));
        assert!(!all(serde_json::json!({ "show": "running" })));
    }

    #[test]
    fn show_is_read_per_occurrence_and_defaults_to_everything() {
        let show = |value: serde_json::Value| Options::parse(&value).show;
        assert_eq!(show(serde_json::json!({})), Show::All);
        assert_eq!(show(serde_json::json!({ "show": "pinned" })), Show::Pinned);
        assert_eq!(
            show(serde_json::json!({ "show": "running" })),
            Show::Running
        );
        assert_eq!(show(serde_json::json!({ "show": "nonsense" })), Show::All);
        assert!(Options::parse(&serde_json::json!({ "show": "pinned" })).allows_pin());
        assert!(Options::parse(&serde_json::json!({})).allows_pin());
        assert!(!Options::parse(&serde_json::json!({ "show": "running" })).allows_pin());
    }

    #[test]
    fn pins_keep_the_order_they_were_pinned_in() {
        let entries = [entry("p", "P"), entry("q", "Q"), entry("r", "R")];
        let keys: Vec<_> = pins(&entries, &[]).into_iter().map(|pin| pin.key).collect();
        assert_eq!(keys, ["p", "q", "r"]);
        let pin = &pins(&entries, &[])[1];
        assert_eq!(
            (pin.label.as_str(), pin.icon.as_deref()),
            ("Q", Some("https://loof.icons/q.png"))
        );
        // A persisted order, which only a later reordering writes, ranks the pins it names first.
        let ranked: Vec<_> = pins(&entries, &["r".into(), "p".into()])
            .into_iter()
            .map(|pin| pin.key)
            .collect();
        assert_eq!(ranked, ["r", "p", "q"]);
    }

    #[test]
    fn a_bar_shows_the_applications_of_a_group_and_ignores_files_folders_and_duplicates() {
        let mut group = entry("group:1", "Work");
        group.icon = None;
        group.items = vec![entry("g1", "G1"), {
            let mut folder = entry("gf", "Folder");
            folder.kind = Some(loof_ipc::dock::KIND_FOLDER.into());
            folder
        }];
        let mut folder = entry("f", "Folder");
        folder.kind = Some(loof_ipc::dock::KIND_FOLDER.into());
        let mut file = entry("d", "Notes.txt");
        file.kind = Some(loof_ipc::dock::KIND_FILE.into());
        let entries = [
            entry("p", "P"),
            folder,
            group,
            file,
            entry("p", "P again"),
            entry("g1", "G1 again"),
            entry("q", "Q"),
        ];
        let pins = pins(&entries, &[]);
        assert_eq!(
            pins.iter().map(|pin| pin.key.as_str()).collect::<Vec<_>>(),
            ["p", "g1", "q"]
        );
        assert_eq!(pins[0].label, "P", "the first pin of a key wins");
    }

    #[test]
    fn a_snapshot_of_the_core_gives_the_list_of_the_bar() {
        use loof_ipc::dock::WindowsEvent;
        // What the core publishes to a Bar that lists applications: windows, the persisted order
        // (empty for a Bar) and its pinned entries.
        let payload = WindowsEvent::Snapshot {
            icon_contrast: Default::default(),
            starting: Vec::new(),
            windows: vec![window(1, "a", true, None), window(2, "b", false, None)],
            order: Vec::new(),
            pinned: vec![entry("b", "B app"), entry("z", "Zed")],
        }
        .to_payload();
        let Ok(WindowsEvent::Snapshot {
            windows,
            order,
            pinned,
            ..
        }) = WindowsEvent::from_payload(&payload)
        else {
            panic!("a snapshot was expected");
        };
        let mut recency = Recency::default();
        recency.observe(&windows);
        let listed = list(
            recency.groups(&windows, true),
            &pins(&pinned, &order),
            Show::All,
        );
        assert_eq!(keys(&listed), ["b", "z", "a"]);
        // A Bar without a pinned application gets the former list, from the same payload shape.
        let payload = WindowsEvent::Snapshot {
            icon_contrast: Default::default(),
            starting: Vec::new(),
            windows: windows.clone(),
            order: Vec::new(),
            pinned: Vec::new(),
        }
        .to_payload();
        let Ok(WindowsEvent::Snapshot { pinned, .. }) = WindowsEvent::from_payload(&payload) else {
            panic!("a snapshot was expected");
        };
        let listed = list(
            recency.groups(&windows, true),
            &pins(&pinned, &[]),
            Show::All,
        );
        assert_eq!(keys(&listed), ["a", "b"]);
    }

    #[test]
    fn pinned_applications_come_first_then_the_running_ones_by_recency() {
        let (recency, windows) = running();
        let pinned = pins(&[entry("z", "Zed"), entry("c", "C app")], &[]);
        let listed = list(recency.groups(&windows, true), &pinned, Show::All);
        // Pinned in pinning order (z has no window), then the unpinned running ones, MRU first.
        assert_eq!(keys(&listed), ["z", "c", "a", "b"]);
        assert_eq!(
            listed.iter().map(|group| group.pinned).collect::<Vec<_>>(),
            [true, true, false, false]
        );
        // z runs nowhere: no window to act on, nothing to preview, but its pin's label and icon.
        let idle = &listed[0];
        assert_eq!(idle.primary, None);
        assert!(idle.ids.is_empty() && idle.minimized.is_empty() && idle.focused.is_none());
        assert_eq!(idle.title, "Zed");
        assert_eq!(idle.icon.as_deref(), Some("https://loof.icons/z.png"));
    }

    #[test]
    fn a_pinned_application_that_runs_stays_at_its_pinned_place() {
        let (recency, windows) = running();
        // c was used least recently, yet pinned first: it leads, windows and focus intact.
        let pinned = pins(&[entry("c", "C app"), entry("a", "A app")], &[]);
        let listed = list(recency.groups(&windows, true), &pinned, Show::All);
        assert_eq!(keys(&listed), ["c", "a", "b"]);
        assert_eq!(listed[0].ids, [3]);
        assert_eq!(listed[0].primary, Some(3));
        assert_eq!(listed[1].focused, Some(1), "the focus still shows");
        assert_eq!(listed[0].title, "C app");
        // A window's icon is kept over the pin's.
        let mut with_icon = windows.clone();
        with_icon[2].icon = Some("https://loof.icons/window-c.png".into());
        let listed = list(recency.groups(&with_icon, true), &pinned, Show::All);
        assert_eq!(
            listed[0].icon.as_deref(),
            Some("https://loof.icons/window-c.png")
        );
    }

    #[test]
    fn without_a_pinned_application_the_list_is_what_it_was() {
        let (recency, windows) = running();
        let groups = recency.groups(&windows, true);
        for show in [Show::All, Show::Running] {
            assert_eq!(list(groups.clone(), &[], show), groups, "{show:?}");
        }
        assert!(list(groups, &[], Show::Pinned).is_empty());
    }

    #[test]
    fn show_chooses_what_the_list_holds() {
        let (recency, windows) = running();
        let pinned = pins(&[entry("z", "Zed"), entry("b", "B app")], &[]);
        let groups = recency.groups(&windows, true);
        // Pinned only: a launcher, a running application that is not pinned stays out.
        let launcher = list(groups.clone(), &pinned, Show::Pinned);
        assert_eq!(keys(&launcher), ["z", "b"]);
        assert!(launcher.iter().all(|group| group.pinned));
        assert_eq!(
            launcher[1].ids,
            [2],
            "a pinned application that runs is its window"
        );
        // Running only: the order of use, with no block and no application without a window; a
        // pinned one that runs is still known as pinned.
        let open = list(groups, &pinned, Show::Running);
        assert_eq!(keys(&open), ["a", "b", "c"]);
        assert_eq!(
            open.iter().map(|group| group.pinned).collect::<Vec<_>>(),
            [false, true, false]
        );
        assert_eq!(open[1].title, "b 2", "its window title, as before pinning");
    }

    #[test]
    fn the_unpinned_running_applications_overflow_first_then_the_last_pinned() {
        let (recency, windows) = running();
        let pinned = pins(&[entry("z", "Zed"), entry("y", "Why")], &[]);
        let listed = list(recency.groups(&windows, true), &pinned, Show::All);
        assert_eq!(keys(&listed), ["z", "y", "a", "b", "c"]);
        let hidden = |fit: usize| {
            let shown = visible(listed.len(), 0, fit);
            keys(&listed[shown..]).join("")
        };
        // The least recently used of the unpinned leave first...
        assert_eq!(hidden(4), "c");
        assert_eq!(hidden(3), "bc");
        assert_eq!(hidden(2), "abc");
        // ...and only then the pins, the last one pinned first.
        assert_eq!(hidden(1), "yabc");
        assert_eq!(hidden(0), "zyabc");
        // `max_visible` bounds the same list.
        let shown = visible(listed.len(), 3, usize::MAX);
        assert_eq!(keys(&listed[..shown]), ["z", "y", "a"]);
    }

    /// Labels and commands of the actions of the menu of `group`, as the Bar builds it.
    fn menu(
        group: &Group,
        allow_pin: bool,
    ) -> Vec<(String, Vec<(&'static str, serde_json::Value)>)> {
        let context = crate::dock::MenuContext {
            allow_pin,
            ..Default::default()
        };
        crate::dock::menu_entries_on(
            crate::dock::PinHome::StatusBar,
            &group.entry(),
            None,
            &context,
        )
        .into_iter()
        .filter_map(|entry| match entry {
            crate::popup::MenuEntry::Action {
                label, commands, ..
            } => Some((label, commands)),
            _ => None,
        })
        .collect()
    }

    #[test]
    fn the_menu_of_a_bar_application_pins_and_unpins_with_the_status_bar_wording() {
        use loof_ipc::dock::method;
        let (recency, windows) = running();
        let pinned = pins(&[entry("z", "Zed"), entry("b", "B app")], &[]);
        let listed = list(recency.groups(&windows, true), &pinned, Show::All);
        let labels = |group: &Group, allow_pin| {
            menu(group, allow_pin)
                .into_iter()
                .map(|(label, _)| label)
                .collect::<Vec<_>>()
        };
        // z: pinned, no window: unpin only, nothing to close.
        assert_eq!(labels(&listed[0], true), ["Unpin from bar"]);
        // b: pinned and running: a new instance, unpin, close.
        assert_eq!(
            labels(&listed[1], true),
            ["New instance", "Unpin from bar", "Close"]
        );
        // a: running, not pinned: pin, close.
        assert_eq!(labels(&listed[2], true), ["Pin to bar", "Close"]);
        // The Dock's wording is its own.
        assert_eq!(
            crate::dock::menu_entries(
                &listed[2].entry(),
                None,
                &crate::dock::MenuContext {
                    allow_pin: true,
                    ..Default::default()
                }
            )
            .iter()
            .filter_map(|entry| match entry {
                crate::popup::MenuEntry::Action { label, .. } => Some(label.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>(),
            ["Pin to dock", "Close"]
        );
        // The commands pin and unpin the application by key.
        assert_eq!(
            menu(&listed[2], true)[0].1,
            [(
                method::PIN,
                serde_json::json!({ "app_key": "a", "pinned": true })
            )]
        );
        assert_eq!(
            menu(&listed[0], true)[0].1,
            [(
                method::PIN,
                serde_json::json!({ "app_key": "z", "pinned": false })
            )]
        );
        // A list of running applications only offers no pinning.
        assert_eq!(labels(&listed[2], false), ["Close"]);
        assert_eq!(
            labels(&listed[1], false),
            ["New instance", "Close"],
            "a pinned application that runs keeps its new instance"
        );
    }

    #[test]
    fn the_overflow_grid_focuses_a_running_application_and_launches_an_idle_one() {
        use loof_ipc::dock::method;
        let (recency, windows) = running();
        let pinned = pins(&[entry("z", "Zed"), entry("b", "B app")], &[]);
        let listed = list(recency.groups(&windows, true), &pinned, Show::All);
        assert_eq!(
            listed[0].grid_click(),
            (method::LAUNCH, serde_json::json!({ "app_key": "z" }))
        );
        assert_eq!(
            listed[1].grid_click(),
            (method::FOCUS, serde_json::json!({ "id": 2 }))
        );
        // The click of the Bar itself launches an idle pin (`app.launch`) and focuses a running one.
        let click = |group: &Group| crate::dock::click_commands(&group.entry());
        assert_eq!(
            click(&listed[0]),
            [(method::LAUNCH, serde_json::json!({ "app_key": "z" }))]
        );
        assert_eq!(
            click(&listed[1]),
            [(method::FOCUS, serde_json::json!({ "id": 2 }))]
        );
    }

    #[test]
    fn refit_drops_one_icon_per_frame_on_collision_and_regrows_with_room() {
        assert_eq!(refit(usize::MAX, 8, 8, true, 0., 26.), 7);
        assert_eq!(refit(7, 7, 8, false, 10., 32.), 7);
        assert_eq!(refit(7, 7, 8, false, 40., 32.), 8);
        assert_eq!(refit(3, 0, 5, true, 0., 32.), 3);
    }
}
