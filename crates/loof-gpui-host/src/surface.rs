//! A shell surface drawn by GPUI: window in place, state received from the core, rendered by the
//! Dock or the Bar.

use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender, TryRecvError};

use gpui::{
    App, Bounds, Context, Entity, SharedString, Window, WindowBackgroundAppearance, WindowBounds,
    WindowKind, WindowOptions, div, point, prelude::*, px, rgb, rgba, size,
};
use loof_ipc::dock::{DockWindow, PinnedEntry, Starting, WindowsEvent};

use crate::args::SurfaceSpec;
use crate::bar::Bar;
use crate::core_link::{ContentTopics, Incoming, Link};
use crate::dock::{Command, Dock, Entry, EntryKind};

/// Room above the Dock's band for the pickup (×2) and a gesture that leaves the capsule;
/// transparent to clicks outside the hit areas.
pub(crate) const DOCK_HEADROOM: f32 = 220.;

/// State of the `windows` topic: windows, pins and persisted order of the surface, and the
/// applications that the core says are starting.
#[derive(Debug, Default, PartialEq)]
pub struct DockApps {
    windows: Vec<DockWindow>,
    pinned: Vec<PinnedEntry>,
    order: Vec<String>,
    starting: Vec<Starting>,
    /// The contrast chosen for the icon of each application.
    icon_contrast: std::collections::BTreeMap<String, loof_ipc::dock::IconContrast>,
}

impl DockApps {
    pub fn apply(&mut self, event: WindowsEvent) {
        match event {
            WindowsEvent::Snapshot {
                windows,
                order,
                pinned,
                starting,
                icon_contrast,
            } => {
                self.windows = windows;
                self.order = order;
                self.pinned = pinned;
                self.starting = starting;
                self.icon_contrast = icon_contrast;
            }
            WindowsEvent::Added { window } => {
                self.windows.retain(|known| known.id != window.id);
                self.windows.push(window);
            }
            WindowsEvent::Removed { id } => self.windows.retain(|window| window.id != id),
            WindowsEvent::Focused { id } => {
                for window in &mut self.windows {
                    window.focused = Some(window.id) == id;
                }
            }
            WindowsEvent::TitleChanged { id, title } => {
                if let Some(window) = self.windows.iter_mut().find(|window| window.id == id) {
                    window.title = title;
                }
            }
            WindowsEvent::Minimized { id, minimized } => {
                if let Some(window) = self.windows.iter_mut().find(|window| window.id == id) {
                    window.minimized = minimized;
                }
            }
        }
    }

    /// The surface's windows, for their previews.
    pub fn windows(&self) -> &[DockWindow] {
        &self.windows
    }

    /// The applications the core says are starting, as of the last snapshot.
    pub fn starting(&self) -> &[Starting] {
        &self.starting
    }

    fn present(&self, key: &str) -> bool {
        self.pinned.iter().any(|pin| pin.app_key == key)
            || self.windows.iter().any(|window| window.app_key == key)
    }

    /// Keys of the applications held by a group: they are listed inside it and nowhere
    /// else, even when a window of theirs is open or a stale order still names them.
    fn grouped(&self) -> impl Iterator<Item = &str> {
        self.pinned
            .iter()
            .flat_map(|pin| pin.items.iter().map(|item| item.app_key.as_str()))
    }

    /// An application: its pin if any, and every window with its `app_key`.
    fn application(&self, key: &str, pin: Option<&PinnedEntry>) -> Entry {
        let kind = EntryKind::from_wire(pin.and_then(|pin| pin.kind.as_deref()));
        // A pinned file or folder never merges with a window: it is never running.
        let group: Vec<&DockWindow> = self
            .windows
            .iter()
            .filter(|window| kind == EntryKind::Application && window.app_key == key)
            .collect();
        Entry {
            key: key.to_owned(),
            label: pin
                .map(|pin| pin.label.clone())
                .or_else(|| group.first().map(|window| window.title.clone()))
                .unwrap_or_default(),
            icon: pin
                .and_then(|pin| pin.icon.clone())
                .or_else(|| group.iter().find_map(|window| window.icon.clone())),
            windows: group.iter().map(|window| window.id).collect(),
            focused: group
                .iter()
                .find(|window| window.focused)
                .map(|window| window.id),
            minimized: group
                .iter()
                .filter(|window| window.minimized)
                .map(|window| window.id)
                .collect(),
            pinned: pin.is_some(),
            items: Vec::new(),
            kind,
            contrast: self.icon_contrast.get(key).copied().unwrap_or_default(),
        }
    }

    /// A group tile: its applications as child entries, and the windows, focus and minimized
    /// windows of all of them on the tile itself.
    fn group(&self, pin: &PinnedEntry) -> Entry {
        let items: Vec<Entry> = pin
            .items
            .iter()
            .map(|item| self.application(&item.app_key, Some(item)))
            .collect();
        Entry {
            key: pin.app_key.clone(),
            label: pin.label.clone(),
            icon: pin.icon.clone(),
            windows: items
                .iter()
                .flat_map(|item| item.windows.iter().copied())
                .collect(),
            focused: items.iter().find_map(|item| item.focused),
            minimized: items
                .iter()
                .flat_map(|item| item.minimized.iter().copied())
                .collect(),
            pinned: true,
            items,
            kind: EntryKind::Application,
            // A group has no icon of its own: its tile shows those of its applications.
            contrast: Default::default(),
        }
    }

    /// One entry per application, like `dock.html`: persisted order, then pinned, then
    /// open applications in order of appearance. The windows of the same `app_key` are
    /// grouped under the pin. A group is one entry carrying its applications as `items`; the
    /// windows of those applications attach to them and never make a running entry of their own.
    pub fn entries(&self) -> Vec<Entry> {
        let grouped: Vec<&str> = self.grouped().collect();
        let mut keys: Vec<&str> = Vec::new();
        let candidates = self
            .order
            .iter()
            .map(String::as_str)
            .filter(|key| self.present(key))
            .chain(self.pinned.iter().map(|pin| pin.app_key.as_str()))
            .chain(self.windows.iter().map(|window| window.app_key.as_str()));
        for key in candidates {
            if !keys.contains(&key) && !grouped.contains(&key) {
                keys.push(key);
            }
        }
        keys.into_iter()
            .map(
                |key| match self.pinned.iter().find(|pin| pin.app_key == key) {
                    Some(pin) if !pin.items.is_empty() => self.group(pin),
                    pin => self.application(key, pin),
                },
            )
            .collect()
    }
}

struct Surface {
    spec: SurfaceSpec,
    connected: bool,
    /// Its content was rendered once: the first time is a phase of the start.
    rendered: bool,
    /// The first style and windows it received, phases of the start too.
    styled: bool,
    listed: bool,
    /// The Dock's next state, while the images of its icons are built in the background.
    waiting: Option<(Vec<crate::dock::Entry>, Vec<loof_ipc::dock::Starting>)>,
    building: bool,
    /// A declaration has already been received: the Bar stays displayed, drowsing, if the link
    /// drops.
    configured: bool,
    candidate: bool,
    apps: DockApps,
    dock: Option<Entity<Dock>>,
    bar: Option<Entity<Bar>>,
    /// The topics of the Modules the surface declares, which its link subscribes to while awake.
    content: ContentTopics,
    /// The link to the core, for what Pick tells Settings.
    commands: Sender<Command>,
    /// The way of a Bar or a Dock to the screen: cloaked until its content is painted, then
    /// its entrance. `None` for any other surface.
    entrance: Option<crate::entrance::Entrance>,
    /// A full-screen application covers the surface: it shows at rest, without an entrance.
    covered: bool,
}

impl Surface {
    /// Whether the content of a Bar or a Dock is all there for its first painted frame: connected
    /// and styled, its windows listed for a Dock, its declaration received for a Bar.
    fn content_ready(&self) -> bool {
        self.connected
            && self.styled
            && if self.dock.is_some() {
                self.listed
            } else {
                self.configured
            }
    }

    /// One step of the entrance at each frame: the content painted once at rest while
    /// cloaked, the surface reports warm; given its start, it draws the pose at that start and
    /// uncloaks on the next frame. The Bar or the Dock then reads its poses from the scene.
    fn pass_gate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::entrance::Step;
        let ready = self.content_ready();
        // Under a full-screen application or with Windows animations off: the final state at once.
        let still = self.covered || crate::materials::reduced_motion();
        let Some(entrance) = &mut self.entrance else {
            return;
        };
        let start = crate::entrance::start_of(entrance.name());
        let step = entrance.step(ready, still, std::time::Instant::now(), start);
        let scene = entrance.scene();
        match step {
            Step::Nothing => {}
            Step::Report => {
                let this = cx.entity().downgrade();
                // Called before the next frame, once this one is presented.
                window.on_next_frame(move |_, cx| {
                    let _ = this.update(cx, |surface, cx| {
                        if let Some(entrance) = &mut surface.entrance
                            && entrance.warmed()
                        {
                            let name = entrance.name().to_owned();
                            crate::entrance::warm(&name, cx);
                            cx.notify();
                        }
                    });
                });
            }
            Step::Uncloak => {
                let this = cx.entity().downgrade();
                window.on_next_frame(move |window, cx| {
                    let _ = this.update(cx, |surface, cx| surface.uncloak(window, cx));
                });
            }
        }
        if let Some(bar) = &self.bar {
            bar.update(cx, |bar, _| bar.set_entrance(scene));
        }
        if let Some(dock) = &self.dock {
            dock.update(cx, |dock, _| dock.set_entrance(scene));
        }
    }

    /// The pose at the start is on screen, still cloaked: the window shows, its material with it at
    /// the next frame, and the entrance plays.
    fn uncloak(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self
            .entrance
            .as_mut()
            .is_some_and(|entrance| entrance.opened())
        {
            return;
        }
        if let Some(hwnd) = crate::native::hwnd_of(window) {
            crate::native::cloak(hwnd, false);
        }
        self.rendered = true;
        crate::startup_phases::mark(&format!("{} rendered", self.spec.name));
        cx.notify();
    }

    /// The last resort of the gate: still cloaked long after the failsafe, the window shows at
    /// rest at once.
    fn force_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let forced = self
            .entrance
            .as_mut()
            .is_some_and(|entrance| entrance.force_open(std::time::Instant::now()));
        if !forced {
            return;
        }
        eprintln!(
            "[entrance] {}: no frame while cloaked, shown without an entrance",
            self.spec.name
        );
        if let Some(hwnd) = crate::native::hwnd_of(window) {
            crate::native::cloak(hwnd, false);
        }
        self.rendered = true;
        crate::startup_phases::mark(&format!("{} rendered", self.spec.name));
        cx.notify();
    }

    /// The shell is going: the surface plays its entrance backwards from `start`, or is
    /// cloaked at once when nothing would be seen moving. The number of items of its exit when it
    /// plays one.
    fn leave(
        &mut self,
        start: std::time::Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        use crate::entrance::Exit;
        let still = self.covered || crate::materials::reduced_motion();
        let shown = crate::native::hwnd_of(window).is_some_and(crate::native::is_visible);
        let retracted = self
            .dock
            .as_ref()
            .is_some_and(|dock| dock.read(cx).retracted());
        let entrance = self.entrance.as_mut()?;
        match crate::entrance::exit_of(!entrance.is_open(), still, retracted, shown) {
            Exit::Stay => {
                entrance.close();
                self.pass_scene(cx);
                None
            }
            Exit::Cloak => {
                self.vanish(window, cx);
                None
            }
            Exit::Play => {
                entrance.leave(start);
                let items = match (&self.bar, &self.dock) {
                    (Some(bar), _) => bar.read(cx).entrance_items(),
                    (None, Some(dock)) => dock.read(cx).entrance_items(),
                    (None, None) => 0,
                };
                self.pass_scene(cx);
                cx.notify();
                Some(items)
            }
        }
    }

    /// The surface is gone: its window and its material cloaked, nothing of it shows until
    /// the process ends.
    fn vanish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entrance) = &mut self.entrance else {
            return;
        };
        entrance.close();
        if let Some(hwnd) = crate::native::hwnd_of(window) {
            crate::native::cloak(hwnd, true);
        }
        if let Some(bar) = &self.bar {
            bar.update(cx, |bar, _| bar.cloak_material());
        }
        if let Some(dock) = &self.dock {
            dock.update(cx, |dock, _| dock.cloak_material());
        }
        self.pass_scene(cx);
    }

    /// Hands the scene of the entrance to the Bar or the Dock, outside a frame.
    fn pass_scene(&self, cx: &mut Context<Self>) {
        let Some(scene) = self.entrance.as_ref().map(|entrance| entrance.scene()) else {
            return;
        };
        if let Some(bar) = &self.bar {
            bar.update(cx, |bar, _| bar.set_entrance(scene));
        }
        if let Some(dock) = &self.dock {
            dock.update(cx, |dock, _| dock.set_entrance(scene));
        }
    }

    /// Redraws the Bar or the Dock: their material rereads the full-screen mode, and Gloofy freezes
    /// or resumes.
    fn refresh_views(&mut self, cx: &mut Context<Self>) {
        if let Some(bar) = &self.bar {
            bar.update(cx, |bar, cx| bar.follow_saving(cx));
        }
        if let Some(dock) = &self.dock {
            dock.update(cx, |dock, cx| {
                dock.follow_saving(cx);
                cx.notify();
            });
        }
        cx.notify();
    }

    /// A Dock that sits under the windows is held above them while the editor brings it out,
    /// and goes back under after. Its window changes order outside any GPUI update.
    fn hold_up_if_brought_out(&self, cx: &mut Context<Self>) {
        if self.dock.is_none() {
            return;
        }
        let name = self.spec.name.to_string();
        let on = crate::carve_focus::brings_out(&name);
        cx.spawn(async move |_, cx| {
            if let Some(hwnd) = crate::seating::hwnd_of(&name) {
                crate::foreground::hold_up(hwnd, on);
                // The reserved strip of its page lies just above it, in its band: the
                // Popup connection may have seated it before the Dock was held up.
                let _ = cx.update(crate::pick_layer::object_level_changed);
            }
        })
        .detach();
    }

    /// Full screen opened or closed on the surface's screen: the Bar and the Dock go to rest
    /// or catch up with the received state.
    fn set_covered(&mut self, covered: bool, cx: &mut Context<Self>) {
        self.covered = covered;
        if let Some(bar) = &self.bar {
            bar.update(cx, |bar, cx| bar.set_covered(covered, cx));
        }
        if let Some(dock) = &self.dock {
            dock.update(cx, |dock, cx| dock.set_covered(covered, cx));
        }
    }

    /// Link state passed to the Bar or the Dock (Gloofy drowsing or awake).
    fn link_bar(&self, cx: &mut Context<Self>) {
        let connected = self.connected;
        if let Some(bar) = &self.bar {
            bar.update(cx, |bar, cx| bar.set_connected(connected, cx));
        }
        if let Some(dock) = &self.dock {
            dock.update(cx, |dock, cx| dock.set_connected(connected, cx));
        }
        cx.notify();
    }

    fn receive(&mut self, incoming: Incoming, cx: &mut Context<Self>) {
        if let Incoming::Event { topic, .. } = &incoming {
            crate::frame_trace::topic(topic);
        }
        match incoming {
            Incoming::Connected => {
                if !self.connected {
                    crate::startup_phases::mark(&format!("{} connected", self.spec.name));
                }
                self.connected = true;
                self.link_bar(cx);
            }
            Incoming::Disconnected(reason) => {
                self.connected = false;
                // What Carve brought out on the desktop goes with the link that asked for it.
                crate::carve_focus::lose_link();
                self.hold_up_if_brought_out(cx);
                self.link_bar(cx);
                eprintln!("[loof-gpui-host] {} disconnected: {reason}", self.spec.name);
            }
            // `windows` of a Bar (`active_window` module) goes to the Bar, like its other topics.
            Incoming::Event { topic, payload }
                if topic == loof_ipc::dock::TOPIC_WINDOWS && self.dock.is_some() =>
            {
                match WindowsEvent::from_payload(&payload) {
                    Ok(event) => {
                        self.apps.apply(event);
                        crate::preview::observe(self.spec.name.as_ref(), self.apps.windows());
                        if self.dock.is_some() {
                            self.waiting =
                                Some((self.apps.entries(), self.apps.starting().to_vec()));
                            self.deliver(cx);
                        }
                    }
                    Err(error) => {
                        eprintln!("[loof-gpui-host] unreadable windows event ({error})")
                    }
                }
            }
            Incoming::Style { style, immediate } => {
                // A change blends unless it must not be seen: a live edit, the first style, the
                // system asks for reduced motion. The Bar and the Dock add the entrance of the
                // shell, which they know the clock of.
                let immediate = immediate || !self.styled || crate::materials::reduced_motion();
                if let Some(dock) = &self.dock {
                    dock.update(cx, |dock, cx| {
                        dock.set_style(&style, immediate, cx);
                        cx.notify();
                    });
                }
                if let Some(bar) = &self.bar {
                    bar.update(cx, |bar, cx| {
                        bar.set_style(&style, immediate);
                        cx.notify();
                    });
                }
                if !self.styled {
                    self.styled = true;
                    crate::startup_phases::mark(&format!("{} style applied", self.spec.name));
                }
            }
            // `immediate`: the Modules of the Bar and of the Dock land at once.
            Incoming::Config { surface, immediate } => {
                let first = !self.configured;
                if first {
                    crate::startup_phases::mark(&format!("{} configured", self.spec.name));
                }
                self.configured = true;
                // Its seat: a preview moves the window, a Save the band it reserves.
                let change = crate::seating::declared(self.spec.name.as_str(), &surface);
                // A preview that removes the surface or puts it in standby puts it away.
                let away =
                    surface.get("put_away").and_then(serde_json::Value::as_bool) == Some(true);
                if crate::seating::put_away(self.spec.name.as_str(), away) {
                    crate::seating::schedule(cx);
                }
                let (moved, renegotiated, level) =
                    (change.moved, change.renegotiated, change.level);
                // A Bar whose thickness changes on the same edge grows or shrinks its plate:
                // its window holds the larger end meanwhile, the band takes its final value once.
                // Another edge, or an instant change, plays nothing and holds nothing.
                if let Some(bar) = &self.bar
                    && (change.thickness.is_some() || change.edge)
                {
                    let held = change.thickness.and_then(|(from, to)| {
                        let instant =
                            immediate || first || change.edge || crate::materials::reduced_motion();
                        bar.update(cx, |bar, _| {
                            bar.begin_span(from, to, instant, std::time::Instant::now())
                        })
                    });
                    crate::seating::hold(self.spec.name.as_str(), held);
                    if held.is_some() {
                        crate::seating::widen(cx);
                    } else {
                        bar.update(cx, |bar, _| {
                            bar.begin_span(0., 0., true, std::time::Instant::now());
                        });
                    }
                }
                if moved {
                    // What was measured in the window, and what hangs from it, no longer holds.
                    if let Some(bar) = &self.bar {
                        bar.update(cx, |bar, _| bar.reseated());
                    }
                    if let Some(dock) = &self.dock {
                        dock.update(cx, |dock, _| dock.reseated());
                    }
                }
                // Above or under the windows: taken outside any GPUI update, like a move.
                if moved || renegotiated || level {
                    crate::seating::schedule(cx);
                }
                // The band a preview asks for is taken once the gesture is still.
                if change.settling {
                    crate::seating::settle(cx);
                }
                // The strip the open page's object reserves follows a preview at once.
                if moved {
                    crate::pick_layer::object_moved(cx);
                }
                if let Some(bar) = &self.bar {
                    let topics = bar.update(cx, |bar, cx| {
                        bar.configure(&surface, immediate, cx);
                        cx.notify();
                        bar.content_topics()
                    });
                    if self.content.set(topics) {
                        let _ = self.commands.send(Command::resubscribe());
                    }
                }
                if let Some(dock) = &self.dock {
                    let topics = dock.update(cx, |dock, cx| {
                        dock.configure(&surface, immediate);
                        cx.notify();
                        dock.content_topics()
                    });
                    if self.content.set(topics) {
                        let _ = self.commands.send(Command::resubscribe());
                    }
                }
            }
            Incoming::Event { topic, payload } if topic == loof_ipc::attention::TOPIC_ATTENTION => {
                match (
                    loof_ipc::attention::AttentionEvent::from_payload(&payload),
                    &self.dock,
                ) {
                    (Ok(loof_ipc::attention::AttentionEvent::Snapshot { apps }), Some(dock)) => {
                        dock.update(cx, |dock, cx| {
                            dock.set_attention(apps);
                            if !dock.covered() {
                                cx.notify();
                            }
                        });
                    }
                    (Err(error), _) => {
                        eprintln!("[loof-gpui-host] unreadable attention event ({error})")
                    }
                    _ => {}
                }
            }
            // Dock notification area; that of a Bar follows the general case.
            Incoming::Event { topic, payload }
                if topic == loof_ipc::systray::TOPIC_SYSTRAY && self.dock.is_some() =>
            {
                match loof_ipc::systray::SystrayEvent::from_payload(&payload) {
                    Ok(loof_ipc::systray::SystrayEvent::Snapshot { icons, pinned }) => {
                        if let Some(dock) = &self.dock {
                            dock.update(cx, |dock, cx| {
                                // Published again as it was: nothing to redraw.
                                if dock.tray.snapshot(icons, pinned) && !dock.covered() {
                                    cx.notify();
                                }
                            });
                        }
                    }
                    Err(error) => eprintln!("[loof-gpui-host] unreadable systray ({error})"),
                }
            }
            Incoming::Event { topic, payload } if topic == loof_ipc::pick::TOPIC_PICK => {
                match loof_ipc::pick::PickEvent::from_payload(&payload) {
                    Ok(event) => {
                        let focus = matches!(
                            event,
                            loof_ipc::pick::PickEvent::Focus { .. }
                                | loof_ipc::pick::PickEvent::Quiet { .. }
                        );
                        crate::pick::apply(event);
                        if focus {
                            self.hold_up_if_brought_out(cx);
                        }
                        self.refresh_views(cx);
                        // The popups open draw the outlines too.
                        crate::popup::refresh(cx);
                    }
                    Err(error) => eprintln!("[loof-gpui-host] unreadable pick event ({error})"),
                }
            }
            Incoming::Event { topic, payload } => {
                if let Some(bar) = &self.bar {
                    bar.update(cx, |bar, cx| {
                        let changed = bar.event(&topic, payload);
                        bar.sync_timer(cx);
                        // Under a full-screen application, the Bar does not redraw: it
                        // catches up with the values when it closes. A measure waits for the
                        // next second, with the others; what changed nothing is not drawn.
                        if changed && crate::bar::is_ambient(&topic) {
                            bar.redraw_at_next_second(cx);
                        } else if changed && !bar.covered() {
                            cx.notify();
                        }
                    });
                } else if let Some(dock) = &self.dock {
                    dock.update(cx, |dock, cx| {
                        dock.module_event(&topic, payload, cx);
                        if !dock.covered() {
                            cx.notify();
                        }
                    });
                }
            }
        }
    }
}

impl Surface {
    /// Hands the Dock its waiting state once the images of its icons are built: the missing ones
    /// are built in the background first, so that a state full of new icons never holds the UI
    /// thread, and every surface's frames with it. States that come meanwhile replace it.
    fn deliver(&mut self, cx: &mut Context<Self>) {
        let Some(dock) = self.dock.clone() else {
            return;
        };
        if self.building {
            return;
        }
        let Some((entries, starting)) = self.waiting.take() else {
            return;
        };
        let look = dock.read(cx).icon_look();
        let missing = look.missing(&entries);
        if missing.is_empty() {
            self.hand_over(entries, &starting, cx);
            return;
        }
        self.waiting = Some((entries, starting));
        self.building = true;
        // One task an icon: the background threads build them side by side.
        let builds: Vec<_> = missing
            .into_iter()
            .map(|icon| {
                let look = look.clone();
                cx.background_spawn(async move { look.build(&[icon]) })
            })
            .collect();
        cx.spawn(async move |surface, cx| {
            for build in builds {
                build.await;
            }
            let _ = surface.update(cx, |surface, cx| {
                surface.building = false;
                // An icon that could not be built (not extracted yet) does not hold the state back.
                if let Some((entries, starting)) = surface.waiting.take() {
                    surface.hand_over(entries, &starting, cx);
                }
            });
        })
        .detach();
    }

    fn hand_over(
        &mut self,
        entries: Vec<crate::dock::Entry>,
        starting: &[loof_ipc::dock::Starting],
        cx: &mut Context<Self>,
    ) {
        if let Some(dock) = &self.dock {
            dock.update(cx, |dock, cx| {
                dock.receive(entries, starting);
                if !dock.covered() {
                    cx.notify();
                }
            });
        }
        if !self.listed {
            self.listed = true;
            crate::startup_phases::mark(&format!("{} windows applied", self.spec.name));
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // Its Bar or Dock is no longer an object for the sweep to outline.
        crate::carve_sweep::forget(self.spec.name.as_str());
    }
}

impl Render for Surface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A Bar or a Dock marks its start as rendered when it uncloaks.
        if self.entrance.is_none() && self.connected && !self.rendered {
            self.rendered = true;
            crate::startup_phases::mark(&format!("{} rendered", self.spec.name));
        }
        self.pass_gate(window, cx);
        let pick = || crate::pick::layer(self.spec.name.as_str(), self.commands.clone());
        // Carve's entry: the sweep and the quiet outline around the objects of this window.
        let sweep = || crate::carve_sweep::layer(self.spec.name.as_str());
        // The object Carve has selected: its outline and its name.
        let focus = || crate::carve_focus::layer(self.spec.name.as_str());
        if let (Some(dock), true) = (&self.dock, self.connected) {
            return div()
                .size_full()
                .child(dock.clone())
                .children(pick())
                .children(sweep())
                .children(focus());
        }
        // An already configured Bar stays displayed during an outage, Gloofy drowsing.
        if let (Some(bar), true) = (&self.bar, self.connected || self.configured) {
            return div()
                .size_full()
                .child(bar.clone())
                .children(pick())
                .children(sweep())
                .children(focus());
        }
        let frame = if self.candidate {
            rgb(0x2f7cf6)
        } else {
            rgba(0x00000000)
        };
        let label = if self.connected {
            format!("{} · GPUI", self.spec.name)
        } else {
            format!("{} — connecting to the core…", self.spec.name)
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .px_3()
            .bg(rgba(0x14161cd9))
            .border_2()
            .border_color(frame)
            .text_color(rgb(0xe8eaf0))
            .text_sm()
            .child(SharedString::from(label))
    }
}

/// Screen of the surface (`monitor` field), falling back on the main one.
fn display_for(
    spec: &SurfaceSpec,
    cx: &App,
) -> Result<std::rc::Rc<dyn gpui::PlatformDisplay>, String> {
    let target = crate::monitor::resolve(&spec.monitor);
    target
        .and_then(|target| target.index)
        .and_then(|index| {
            cx.displays()
                .into_iter()
                .find(|display| u32::from(display.id()) == index)
        })
        .or_else(|| cx.primary_display())
        .ok_or_else(|| "no monitor".to_owned())
}

/// Thickness of the surface window, measured away from its edge. A Dock spans its whole edge and
/// keeps headroom past its capsule: a grabbed item stays visible wherever the pointer takes it.
fn thickness_for(spec: &SurfaceSpec) -> f32 {
    crate::seating::window_thickness(spec.thickness, spec.is_dock())
}

/// First bounds of the window, before [`crate::native::place`] seats it in physical pixels.
fn bounds_for(spec: &SurfaceSpec, display: &dyn gpui::PlatformDisplay) -> Bounds<gpui::Pixels> {
    use crate::args::Edge;
    let display = display.bounds();
    let thickness = px(thickness_for(spec));
    let (origin, far) = (
        display.origin,
        display.origin + point(display.size.width, display.size.height),
    );
    match spec.edge() {
        Edge::Top => Bounds::new(origin, size(display.size.width, thickness)),
        Edge::Bottom => Bounds::new(
            point(origin.x, far.y - thickness),
            size(display.size.width, thickness),
        ),
        Edge::Left => Bounds::new(origin, size(thickness, display.size.height)),
        Edge::Right => Bounds::new(
            point(far.x - thickness, origin.y),
            size(thickness, display.size.height),
        ),
    }
}

pub fn open(
    cx: &mut App,
    spec: &SurfaceSpec,
    insets: (f32, f32),
    holds_its_edge: bool,
    link: Receiver<Incoming>,
    commands: Sender<Command>,
    control: Link,
) -> Result<(), String> {
    let display = display_for(spec, cx)?;
    let bounds = bounds_for(spec, display.as_ref());
    let profile = loof_profile::Profile::current().map_err(|error| error.to_string())?;
    let candidate = profile.is_candidate();
    let icons = profile
        .icon_cache_dir()
        .ok_or("local profile folder not found")?;
    let placement = crate::monitor::resolve(&spec.monitor);
    let monitor_target = spec.monitor.clone();
    let is_bar = spec.is_bar();
    let seat = crate::native::Seat {
        edge: spec.edge(),
        thickness: thickness_for(spec),
        insets,
    };
    // Reserving Bar or Dock: band negotiated with the shell, window glued to its edge. On an edge
    // a Dock and a Bar share, the widest band alone is reserved.
    let appbar = (spec.reserves_space && !candidate && holds_its_edge)
        .then(|| spec.reserved.unwrap_or(spec.thickness));
    // The seat may change while the shell runs: a preview moves the window, a Save the band.
    crate::seating::declare(spec, candidate);
    // Bar and Dock, reserving or floating, always yield the room to the full screen (302).
    let respect_fullscreen = spec.is_bar() || spec.is_dock();
    // Bar and Dock open cloaked and come in with the Cascade.
    let animated = spec.is_bar() || spec.is_dock();
    let dormant = control.dormant.clone();
    let content = control.content.clone();
    let spec_name = spec.name.to_string();
    let spec = spec.clone();
    let handle = cx
        .open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                display_id: Some(display.id()),
                titlebar: None,
                focus: false,
                // Shown once styled, cloaked and placed, never before: GPUI would show the window
                // as Windows completes it, with a caption, its frame and shadow, and, when the
                // bounds are not on the screen at GPUI's scale, centered at 1536 × 864 on it: the
                // flash at each start of the host.
                show: false,
                kind: WindowKind::PopUp,
                is_movable: false,
                is_resizable: false,
                is_minimizable: false,
                window_background: WindowBackgroundAppearance::Transparent,
                ..Default::default()
            },
            |window, cx| {
                window.set_window_title(&format!("gloof {}", spec.name));
                crate::native::make_shell_surface(window);
                crate::native::install_click_through(window);
                // A Bar or a Dock shows once its content is painted, never before. The
                // window stays `WS_VISIBLE` and keeps being painted: `presence` and the appbars
                // are untouched.
                let hwnd = crate::native::hwnd_of(window);
                let entrance = animated.then(|| {
                    if let Some(hwnd) = hwnd {
                        crate::native::cloak(hwnd, true);
                    }
                    crate::entrance::Entrance::new(spec.name.as_str(), hwnd)
                });
                let scale = window.scale_factor();
                let dock = spec.is_dock().then(|| {
                    cx.new(|_| {
                        let mut dock = Dock::new(
                            spec.name.clone(),
                            icons.clone(),
                            commands.clone(),
                            candidate,
                            spec.dock_options(),
                        );
                        dock.start_at_scale(scale);
                        dock
                    })
                });
                let pick = commands.clone();
                let bar = spec.is_bar().then(|| {
                    cx.new(|cx| {
                        let mut bar = Bar::new(spec.name.clone(), icons, commands, candidate);
                        // The screen the Brightness Module follows.
                        bar.set_screen(&spec.monitor);
                        bar.set_auto_hide(spec.auto_hide(), cx);
                        bar
                    })
                });
                // A sample popup of the editor may come from one of its modules.
                if let Some(bar) = &bar {
                    crate::carve_sample::register_bar(window.window_handle(), bar.downgrade());
                }
                cx.new(|_| Surface {
                    spec,
                    connected: false,
                    rendered: false,
                    styled: false,
                    listed: false,
                    waiting: None,
                    building: false,
                    configured: false,
                    candidate,
                    apps: DockApps::default(),
                    dock,
                    bar,
                    content,
                    commands: pick,
                    entrance,
                    covered: false,
                })
            },
        )
        .map_err(|error| error.to_string())?;
    // A content that never gets ready (a core that does not answer) must not keep the surface
    // cloaked: one more frame past the failsafe opens it with what it has.
    OPEN.with_borrow_mut(|open| open.push((spec_name.clone(), handle)));
    if animated {
        // It leaves with the others when the shell goes.
        LEAVING.with_borrow_mut(|surfaces| surfaces.push(handle));
        cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(crate::entrance::FAILSAFE)
                .await;
            let _ = handle.update(cx, |_, window, _| window.refresh());
            // The steps above all ride on drawn frames. Should none be drawn for a cloaked
            // window, the surface uncloaks from here, outside any frame.
            cx.background_executor()
                .timer(crate::entrance::LAST_RESORT)
                .await;
            let _ = handle.update(cx, |surface, window, cx| surface.force_open(window, cx));
        })
        .detach();
    }
    // Placement in physical pixels of the target screen, then reservation of the band: GPUI creates
    // the window at the main screen's scale, its logical bounds would be wrong at another scale.
    // Outside any GPUI update: the move resizes the window synchronously and GPUI must be able to
    // process this resize.
    cx.spawn(async move |cx| {
        let hwnd = handle
            .update(cx, |_, window, _| crate::native::hwnd_of(window))
            .ok()
            .flatten();
        crate::startup_phases::mark(&format!("{} window opened", spec_name));
        if let (Some(hwnd), Some(target)) = (hwnd, placement) {
            crate::native::place(hwnd, target.bounds, seat);
            // Opened hidden, it shows at its place; a Bar or a Dock is still cloaked until its
            // entrance. Without a screen, `presence` places and shows it, or keeps it hidden.
            crate::native::show_window(hwnd);
        }
        // A candidate session reserves no band: the active shell keeps the screen. At the start
        // the band is only declared: every band is reserved in one pass when the shell enters, the
        // window already at its place for its first painted frame.
        if let Some(reserved) = appbar {
            let _ = handle.update(cx, |_, window, _| {
                crate::native::declare_appbar(window, seat, reserved)
            });
            crate::startup_phases::mark(&format!("{} band declared", spec_name));
        }
        // Screen absent: the surface disappears, except for the main group's fallback; it then
        // follows each display change (`presence`).
        if let Some(hwnd) = hwnd {
            crate::presence::register(crate::presence::Entry {
                hwnd,
                target: monitor_target,
                seat,
                bar: is_bar,
            });
            // A declaration that came before the window opened moves it now.
            crate::seating::opened(&spec_name, hwnd, seat, appbar);
            let _ = cx.update(crate::seating::schedule);
        }
        // Yields the Z-order to the full screen of its screen, on a foreground signal and without
        // polling; covered, the surface sleeps: topics unsubscribed, no animation or
        // redraw.
        if let (Some(hwnd), true) = (hwnd, respect_fullscreen) {
            crate::foreground::watch(hwnd);
            let mut seen = 0;
            // Until the surface goes: its window removed, or no longer tracked.
            while let Some((covered, generation)) =
                crate::foreground::covered_changed(hwnd, seen).await
            {
                seen = generation;
                crate::fullscreen::yield_to_fullscreen(hwnd, covered);
                dormant.store(covered, Ordering::SeqCst);
                let updated = handle.update(cx, |surface, _, cx| surface.set_covered(covered, cx));
                if updated.is_err() {
                    break;
                }
            }
        }
    })
    .detach();
    // Full-screen application in the foreground, or end of it: the surface's glass goes into
    // saving mode or sleep, or comes back from it.
    cx.spawn(async move |cx| {
        let mut seen = crate::foreground::generation();
        let mut last = crate::foreground::saving();
        loop {
            seen = crate::foreground::changed(seen).await;
            let saving = crate::foreground::saving();
            if saving == last {
                continue;
            }
            last = saving;
            if handle
                .update(cx, |surface, _, cx| surface.refresh_views(cx))
                .is_err()
            {
                break;
            }
        }
    })
    .detach();
    // Drains the link to the core at each message, without polling; a closed link closes the
    // surface. Each view notifies itself: the whole surface does not redraw at each
    // value received.
    cx.spawn(async move |cx| {
        loop {
            control.signal.wait().await;
            crate::frame_trace::wake("surface link");
            let mut received = Vec::new();
            let closed = loop {
                match link.try_recv() {
                    Ok(incoming) => received.push(incoming),
                    Err(TryRecvError::Empty) => break false,
                    Err(TryRecvError::Disconnected) => break true,
                }
            };
            if !received.is_empty() {
                let _span = crate::frame_trace::span("surface link");
                let updated = handle.update(cx, |surface, _, cx| {
                    for incoming in received {
                        surface.receive(incoming, cx);
                    }
                });
                if updated.is_err() {
                    break;
                }
            }
            if closed {
                break;
            }
        }
    })
    .detach();
    Ok(())
}

thread_local! {
    /// The Bars and the Docks, which leave together when the shell goes.
    static LEAVING: std::cell::RefCell<Vec<gpui::WindowHandle<Surface>>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// Every surface window, by the name of its surface: one a preview brought closes by it.
    static OPEN: std::cell::RefCell<Vec<(String, gpui::WindowHandle<Surface>)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// What the host was launched with, and the surfaces it shows since.
    static LAUNCH: std::cell::RefCell<Option<Launch>> = const { std::cell::RefCell::new(None) };
}

/// What opening a surface takes beyond its own description: the way to the core, the thumbnails'
/// resolver, and the other surfaces, which bound it.
pub struct Launch {
    pub endpoint: crate::args::Endpoint,
    pub preview_port: u16,
    pub preview_token: String,
    /// The surfaces the host shows: those of its launch, then those a preview brings.
    pub specs: Vec<SurfaceSpec>,
}

/// Keeps what the host was launched with, for the surfaces that open later.
pub fn set_launch(launch: Launch) {
    LAUNCH.set(Some(launch));
}

/// Opens the window of `spec`, one of the surfaces of [`Launch::specs`], and its link to the core.
pub fn launch(cx: &mut App, spec: &SurfaceSpec) {
    let Some((endpoint, preview_port, preview_token, specs)) = LAUNCH.with_borrow(|launch| {
        let launch = launch.as_ref()?;
        Some((
            launch.endpoint.clone(),
            launch.preview_port,
            launch.preview_token.clone(),
            launch.specs.clone(),
        ))
    }) else {
        return;
    };
    let (link, commands, control) =
        crate::core_link::connect(&endpoint, spec.name.clone(), spec.topics(), true);
    // Thumbnails of the Docks and of the `applications` module of the Bars.
    if spec.is_dock() || spec.is_bar() {
        crate::preview::configure(
            crate::preview::Resolver {
                port: preview_port,
                token: preview_token,
                surface: spec.name.to_string(),
            },
            commands.clone(),
        );
    }
    let insets = spec.insets(&specs);
    let holds = spec.holds_its_edge(&specs);
    if let Err(error) = open(cx, spec, insets, holds, link, commands, control) {
        eprintln!("[loof-gpui-host] surface {} not opened: {error}", spec.name);
    }
}

/// Whether the host may open `name` now: it shows no surface of that name, and is not going.
fn may_arrive(shown: &[String], name: &str, going: bool) -> bool {
    !going && !shown.iter().any(|shown| shown == name)
}

/// A preview of Settings brings a surface the shell has not: `surface` describes it as an
/// entry of `--surfaces` does. Its window opens beside the others, which make room at the next
/// reseat; it enters on its own. Ignored when the description cannot be read, when a surface of
/// that name is already shown, and while the shell is going.
pub fn arrive(cx: &mut App, surface: serde_json::Value) {
    let Ok(spec) = serde_json::from_value::<SurfaceSpec>(surface) else {
        eprintln!("[loof-gpui-host] surface of a preview not understood");
        return;
    };
    let shown: Vec<String> =
        OPEN.with_borrow(|open| open.iter().map(|(name, _)| name.clone()).collect());
    if !may_arrive(&shown, spec.name.as_str(), crate::entrance::departing()) {
        return;
    }
    let specs = LAUNCH.with_borrow_mut(|launch| {
        let launch = launch.as_mut()?;
        launch.specs.retain(|other| other.name != spec.name);
        launch.specs.push(spec.clone());
        Some(launch.specs.clone())
    });
    let Some(specs) = specs else {
        return;
    };
    eprintln!(
        "[loof-gpui-host] surface {} opened for a preview",
        spec.name
    );
    crate::carve_menu::set_objects(&specs);
    launch(cx, &spec);
}

/// The preview that brought the surface `name` ended: its popups close, its band is given
/// back, its window goes, and the others take the room at the next reseat. Its link ends with the
/// window. Nothing for a surface the host does not show.
pub fn depart(cx: &mut App, name: &str) {
    let Some(handle) = OPEN.with_borrow_mut(|open| {
        let at = open.iter().position(|(shown, _)| shown == name)?;
        Some(open.remove(at).1)
    }) else {
        return;
    };
    eprintln!("[loof-gpui-host] surface {name} closed with its preview");
    LEAVING.with_borrow_mut(|surfaces| surfaces.retain(|other| *other != handle));
    let specs = LAUNCH.with_borrow_mut(|launch| {
        let launch = launch.as_mut()?;
        launch.specs.retain(|other| other.name.as_str() != name);
        Some(launch.specs.clone())
    });
    if let Some(specs) = specs {
        crate::carve_menu::set_objects(&specs);
    }
    crate::popup::request_close();
    let name = name.to_owned();
    // Outside any GPUI update: giving a band back makes the shell move other windows.
    cx.spawn(async move |cx| {
        if let Some(hwnd) = crate::seating::hwnd_of(&name) {
            crate::native::release(hwnd);
            crate::presence::forget(hwnd);
        }
        crate::seating::forget(&name);
        let _ = handle.update(cx, |_, window, _| window.remove_window());
        let _ = cx.update(crate::seating::schedule);
    })
    .detach();
}

/// The core stops or relaunches the host: the open popups close, every shown Bar and Dock
/// plays its entrance backwards from one start, then all are cloaked and the host answers
/// `shell.left` once. A surface that cannot be seen moving is cloaked at once. `release` (a stop, a
/// hand-over): once all are cloaked, every band is given back to the work area in one pass, before
/// the answer, and none is reserved again. Otherwise (a relaunch) the bands stay for the next host,
/// which the answer names so that it removes them once their windows are gone.
pub fn leave_all(cx: &mut App, release: bool) {
    if !crate::entrance::begin_departure() {
        return;
    }
    eprintln!("[entrance] the shell is going (release {release}): the surfaces leave");
    // No band is reserved any more, whatever the shell, a display or a late entrance says.
    crate::entrance::stop_arrival();
    // Flyouts, panels and the Launcher go first, by their own closing path.
    crate::popup::request_close();
    crate::popup::poll(cx);
    let start = std::time::Instant::now() + crate::entrance::LEAD;
    let surfaces = LEAVING.with_borrow(Clone::clone);
    let plays: Vec<usize> = surfaces
        .iter()
        .filter_map(|handle| {
            handle
                .update(cx, |surface, window, cx| surface.leave(start, window, cx))
                .ok()
                .flatten()
        })
        .collect();
    let end = crate::entrance::exit_end(start, &plays);
    cx.spawn(async move |cx| {
        if let Some(end) = end {
            let wait = end.saturating_duration_since(std::time::Instant::now());
            cx.background_executor().timer(wait).await;
        }
        for handle in surfaces {
            let _ = handle.update(cx, |surface, window, cx| surface.vanish(window, cx));
        }
        if crate::entrance::finish_departure() {
            // Cloaked: the work area changes now, in one pass, while nothing of the shell shows.
            let bands = if release {
                let removed = crate::native::close_bands(true);
                eprintln!("[entrance] {removed} band(s) given back in one pass");
                Vec::new()
            } else {
                crate::native::close_bands(false);
                crate::native::held_bands()
            };
            if let Some(link) = crate::popup::untargeted_link() {
                let _ = link.send(crate::core_link::Command::notify(
                    loof_ipc::shell::method::LEFT,
                    serde_json::json!({ "bands": bands }),
                ));
            }
            eprintln!("[entrance] the surfaces left");
        }
    })
    .detach();
}

#[cfg(test)]
mod arrival_tests {
    use super::may_arrive;

    #[test]
    fn a_surface_of_a_preview_opens_once_and_never_while_the_shell_goes() {
        let shown = vec!["top".to_owned(), "dock".to_owned()];
        assert!(may_arrive(&shown, "side", false));
        assert!(!may_arrive(&shown, "dock", false), "already shown");
        assert!(!may_arrive(&shown, "side", true), "the shell is going");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: i64, app: &str, title: &str) -> DockWindow {
        DockWindow {
            id,
            app_key: app.into(),
            title: title.into(),
            icon: Some(format!("https://loof.icons/{app}.png")),
            minimized: false,
            maximized: false,
            focused: false,
            on_monitor: None,
        }
    }

    fn pin(app: &str, label: &str) -> PinnedEntry {
        PinnedEntry {
            app_key: app.into(),
            label: label.into(),
            icon: Some(format!("https://loof.icons/pin-{app}.png")),
            items: Vec::new(),
            kind: None,
        }
    }

    #[test]
    fn the_choice_of_contrast_reaches_the_entry_of_its_application_and_not_a_group() {
        use loof_ipc::dock::IconContrast;
        let mut grouped = pin("g", "Group");
        grouped.items = vec![pin("in", "Inside")];
        let mut dock = DockApps::default();
        dock.apply(WindowsEvent::Snapshot {
            icon_contrast: [
                ("a".to_owned(), IconContrast::Inverted),
                ("in".to_owned(), IconContrast::Original),
            ]
            .into(),
            starting: Vec::new(),
            windows: vec![window(1, "a", "Alpha"), window(2, "b", "Beta")],
            order: Vec::new(),
            pinned: vec![grouped],
        });
        let entries = dock.entries();
        let contrast = |key: &str| {
            entries
                .iter()
                .find(|entry| entry.key == key)
                .map(|entry| entry.contrast)
        };
        assert_eq!(contrast("a"), Some(IconContrast::Inverted));
        assert_eq!(contrast("b"), Some(IconContrast::Auto), "no choice: Auto");
        assert_eq!(contrast("g"), Some(IconContrast::Auto), "a group has none");
        let group = entries.iter().find(|entry| entry.key == "g").unwrap();
        assert_eq!(group.items[0].contrast, IconContrast::Original);
        // The next snapshot replaces the table: a choice removed reads Auto again.
        dock.apply(WindowsEvent::Snapshot {
            icon_contrast: Default::default(),
            starting: Vec::new(),
            windows: vec![window(1, "a", "Alpha")],
            order: Vec::new(),
            pinned: Vec::new(),
        });
        assert_eq!(dock.entries()[0].contrast, IconContrast::Auto);
    }

    #[test]
    fn merges_pins_and_windows_in_persisted_order() {
        let mut dock = DockApps::default();
        dock.apply(WindowsEvent::Snapshot {
            icon_contrast: Default::default(),
            starting: Vec::new(),
            windows: vec![
                window(1, "a", "Alpha"),
                window(2, "b", "Beta"),
                window(3, "a", "Alpha 2"),
            ],
            order: vec!["b".into(), "gone".into()],
            pinned: vec![pin("p", "Pinned"), pin("a", "Alpha app")],
        });
        dock.apply(WindowsEvent::Focused { id: Some(3) });
        let entries = dock.entries();
        let keys: Vec<&str> = entries.iter().map(|entry| entry.key.as_str()).collect();
        assert_eq!(keys, ["b", "p", "a"]);
        let alpha = &entries[2];
        assert_eq!(alpha.label, "Alpha app");
        assert_eq!(alpha.icon.as_deref(), Some("https://loof.icons/pin-a.png"));
        assert_eq!(alpha.windows, [1, 3]);
        assert_eq!(alpha.focused, Some(3));
        assert!(entries[1].windows.is_empty());
        dock.apply(WindowsEvent::Removed { id: 2 });
        dock.apply(WindowsEvent::Added {
            window: window(4, "c", "Gamma"),
        });
        let keys: Vec<String> = dock.entries().into_iter().map(|entry| entry.key).collect();
        assert_eq!(keys, ["p", "a", "c"]);
    }

    fn group(id: &str, label: &str, items: Vec<PinnedEntry>) -> PinnedEntry {
        PinnedEntry {
            app_key: format!("group:{id}"),
            label: label.into(),
            icon: None,
            items,
            kind: None,
        }
    }

    fn grouped_state() -> DockApps {
        let mut dock = DockApps::default();
        dock.apply(WindowsEvent::Snapshot {
            icon_contrast: Default::default(),
            starting: Vec::new(),
            windows: vec![
                window(1, "a", "Alpha"),
                window(2, "b", "Beta"),
                window(3, "a", "Alpha 2"),
                window(4, "x", "Loose"),
            ],
            // The order still names a grouped application: it must not list it on its own.
            order: vec!["x".into(), "a".into(), "group:1".into()],
            pinned: vec![
                group(
                    "1",
                    "Work",
                    vec![
                        pin("a", "Alpha app"),
                        pin("b", "Beta app"),
                        pin("c", "Gamma app"),
                    ],
                ),
                pin("p", "Pinned"),
            ],
        });
        dock
    }

    #[test]
    fn a_group_entry_carries_its_applications_with_their_windows() {
        let mut dock = grouped_state();
        dock.apply(WindowsEvent::Focused { id: Some(3) });
        dock.apply(WindowsEvent::Minimized {
            id: 2,
            minimized: true,
        });
        let entries = dock.entries();
        let keys: Vec<&str> = entries.iter().map(|entry| entry.key.as_str()).collect();
        assert_eq!(
            keys,
            ["x", "group:1", "p"],
            "windows of grouped applications make no running entry of their own"
        );
        let work = &entries[1];
        assert!(work.is_group() && work.pinned);
        assert_eq!(work.label, "Work");
        let item_keys: Vec<&str> = work.items.iter().map(|item| item.key.as_str()).collect();
        assert_eq!(item_keys, ["a", "b", "c"], "the order of the group");
        let (alpha, beta, gamma) = (&work.items[0], &work.items[1], &work.items[2]);
        assert_eq!(alpha.windows, [1, 3]);
        assert_eq!(alpha.focused, Some(3));
        assert_eq!(alpha.label, "Alpha app");
        assert_eq!(alpha.icon.as_deref(), Some("https://loof.icons/pin-a.png"));
        assert_eq!(beta.windows, [2]);
        assert_eq!(beta.minimized, [2]);
        assert!(gamma.windows.is_empty() && gamma.pinned);
        assert!(alpha.items.is_empty(), "a group never nests");
        // The tile gathers what its applications have.
        assert_eq!(work.windows, [1, 3, 2]);
        assert_eq!(work.focused, Some(3));
        assert_eq!(work.minimized, [2]);
        // A plain application keeps its shape.
        assert!(!entries[0].is_group() && entries[0].items.is_empty());
        assert_eq!(entries[0].windows, [4]);
    }

    #[test]
    fn a_group_follows_the_persisted_order_like_any_item() {
        let mut dock = grouped_state();
        dock.apply(WindowsEvent::Snapshot {
            icon_contrast: Default::default(),
            starting: Vec::new(),
            windows: Vec::new(),
            order: vec!["p".into(), "group:1".into()],
            pinned: vec![
                group("1", "Work", vec![pin("a", "Alpha app")]),
                pin("p", "Pinned"),
            ],
        });
        let keys: Vec<String> = dock.entries().into_iter().map(|entry| entry.key).collect();
        assert_eq!(keys, ["p", "group:1"]);
    }

    #[test]
    fn a_window_of_a_grouped_application_follows_the_events() {
        let mut dock = grouped_state();
        dock.apply(WindowsEvent::Removed { id: 2 });
        dock.apply(WindowsEvent::Added {
            window: window(9, "c", "Gamma"),
        });
        let entries = dock.entries();
        let work = entries
            .iter()
            .find(|entry| entry.key == "group:1")
            .expect("the group");
        assert_eq!(work.items[1].windows, Vec::<i64>::new());
        assert_eq!(work.items[2].windows, [9]);
        assert_eq!(entries.len(), 3, "no entry for the window of a grouped app");
    }

    fn path_pin(path: &str, label: &str, kind: &str) -> PinnedEntry {
        PinnedEntry {
            app_key: path.into(),
            label: label.into(),
            icon: None,
            items: Vec::new(),
            kind: Some(kind.into()),
        }
    }

    #[test]
    fn the_kind_of_a_pin_reaches_its_entry_and_a_file_or_folder_never_runs() {
        use crate::dock::EntryKind;
        let mut dock = DockApps::default();
        dock.apply(WindowsEvent::Snapshot {
            icon_contrast: Default::default(),
            starting: Vec::new(),
            // A window that carries the key of a folder must not make it a running item.
            windows: vec![
                window(1, "C:\\Docs", "Docs - Explorer"),
                window(2, "a", "Alpha"),
            ],
            order: Vec::new(),
            pinned: vec![
                path_pin("C:\\Docs", "Docs", loof_ipc::dock::KIND_FOLDER),
                path_pin("C:\\notes.txt", "notes.txt", loof_ipc::dock::KIND_FILE),
                pin("a", "Alpha app"),
            ],
        });
        let entries = dock.entries();
        let kinds: Vec<(&str, EntryKind)> = entries
            .iter()
            .map(|entry| (entry.key.as_str(), entry.kind))
            .collect();
        assert_eq!(
            kinds,
            [
                ("C:\\Docs", EntryKind::Folder),
                ("C:\\notes.txt", EntryKind::File),
                ("a", EntryKind::Application)
            ]
        );
        assert!(entries[0].windows.is_empty() && entries[0].focused.is_none());
        assert!(entries[0].pinned && entries[1].pinned);
        assert_eq!(entries[0].label, "Docs");
        assert_eq!(entries[2].windows, [2], "an application still merges");
    }

    #[test]
    fn a_file_and_a_folder_keep_their_kind_inside_a_group() {
        use crate::dock::EntryKind;
        let mut dock = DockApps::default();
        dock.apply(WindowsEvent::Snapshot {
            icon_contrast: Default::default(),
            starting: Vec::new(),
            windows: vec![window(1, "a", "Alpha")],
            order: Vec::new(),
            pinned: vec![group(
                "1",
                "Work",
                vec![
                    pin("a", "Alpha app"),
                    path_pin("C:\\Docs", "Docs", loof_ipc::dock::KIND_FOLDER),
                    path_pin("C:\\notes.txt", "notes.txt", loof_ipc::dock::KIND_FILE),
                ],
            )],
        });
        let entries = dock.entries();
        assert_eq!(entries.len(), 1);
        let work = &entries[0];
        assert!(work.is_group());
        assert_eq!(work.kind, EntryKind::Application);
        let kinds: Vec<EntryKind> = work.items.iter().map(|item| item.kind).collect();
        assert_eq!(
            kinds,
            [EntryKind::Application, EntryKind::Folder, EntryKind::File]
        );
        assert_eq!(work.windows, [1], "the group only gathers what runs");
    }
}
