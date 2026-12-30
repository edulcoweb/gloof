//! In-process test of Pick in Carve (`LOOF_SETTINGS_GPUI_CARVE_PICK_SELFTEST=<report.json>` with
//! `LOOF_SETTINGS_GPUI_OFFLINE=1`, `LOOF_SETTINGS_GPUI_OFFSCREEN=1` and a named `LOOF_PROFILE`, so
//! that no running gloof is ever found), never active without them. There is no core and no shell:
//! the test plays the `pick` events the shell would send (the chains of the spike) into
//! [`Shell::adopt_pick_event`] and reads back the selection, its route, what Settings asked the
//! shell to outline, the configuration draft and the toasts.
//!
//! 1. `Start` carries the accent of the edited Theme;
//! 2. the funnel: clicks on a chain go deeper, a Dock module is the draft's `systray`, a chain of no
//!    object changes nothing;
//! 3. drops: a module moves to a zone (draft, sentence, recap, selection), `Undo` restores the draft,
//!    a Dock module moves, a module outside is removed, a stale place changes nothing;
//!    Moves between objects: the shell is told the objects that take each module type (in the
//!    `info` of the Theme), a module goes to another object where the drop aimed (toast, selection, the
//!    outline it plays once, `Undo`), a Dock module goes to a Status bar, an object that does not take
//!    the module is named in the toast and nothing is written, a gone object and a stale rank are
//!    refused;
//! 4. the keyboard, through the real actions and keystrokes: `Tab`, the arrows, `Enter`;
//! 5. the scope tool outlines every place of a module;
//! 6. `Esc` ends Pick before it leaves Carve; an editor that is not Carve ends it;
//! 7. Place (`place-module`): a click on a row of `Add to …` lights Pick and shows what is
//!    carried, `Tab` walks the zones, a click on a zone (`Placed`) writes the draft with an `Undo`,
//!    a stale one is the usual toast, `Esc` cancels the Place and then Pick, another selection, the
//!    end of Pick and an editor that is not compact any more cancel it, and where the desktop cannot
//!    be asked (a new object, an editor that is not compact) the module is added straight away.
//!    `place-fold`: the column folds to one line (`Placing … · Click a zone`), the shell is told the
//!    `info` of the Theme, the arrows walk the zones, the right click (`Cancel`) and `Cancel` end the
//!    Place with nothing written, a click on a zone tells the module that plays its outline once and
//!    opens Carve on its Options, and an object with no module takes the first one in the Center at
//!    once, outline included;
//! 8. Place from elsewhere: `Add` on a Module type of the Library lights the zones of every
//!    object that takes it on every screen (`Tab` goes on from one object to the next, `Esc` and the
//!    closing of the panel cancel, a click puts the module there and names the object), the button is
//!    grey when there is nowhere to put it, and `Place` on the banner of a module in standby moves
//!    it to the zone that is clicked and shows it again (`Enter` brings it back where it was);
//!    The one `Add` popup: it opens on its search, `Down` walks the rows in the order they
//!    are drawn (`Dock` and `Status bar`, then the standby, then the modules) and `Up` from the first
//!    row goes back to the search, `Enter` places the row reached (a Dock), `Esc` gives the popup back
//!    and a second one closes it, `Enter` in the search chooses a single result and nothing else, a
//!    click on a zone puts the module among those of every object and closes the popup, the standby of
//!    every object is a row with its object's name (the click shows it again on that zone), an
//!    object's own popup has no object row and gives itself back after `Esc`;
//! 9. A new object: `Dock` and `Status bar` of the `Add` popup light Pick, fold the column to its
//!    line and tell the shell every edge of the desktop, the occupied ones refused; the arrows walk the
//!    free ones, a click on one (`EdgePlaced`) writes the object and opens its Options, the layer
//!    keeping its footprint until Discard; an occupied edge, a stale click and an editor that is not
//!    compact change nothing; the right click (`Cancel`), `Cancel`, `Esc` and Pick ending end the Place
//!    with nothing written, Pick going back to what it was.
//!
//! The report is rewritten after each step. Nothing is saved, nothing leaves the process.

use std::time::Duration;

use gpui::{App, AppContext as _, AsyncApp, Context, Keystroke, Window, WindowHandle};
use loof_gpui_kit::focus::{Cancel, FocusNext, FocusPrev};
use loof_gpui_kit::toast::ToastCenter;
use loof_gpui_kit::tokens::tokens;
use loof_ipc::pick::{Chain, DropTarget, Link, PickEvent, Side, Target, is_valid_accent};
use loof_settings_model::carve::{Face, Object, Selection};
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::objects::{self, Zone};
use loof_settings_model::options::{AddPlan, Scope};
use serde_json::{Value, json};

use crate::app::Shell;
use crate::carve::options::add::Choice;
use crate::control::Event;
use crate::frame::Mode;
use crate::pick::accent_hex;

const BAR: &str = "top";
const DOCK: &str = "main-dock";
const SETTLE: Duration = Duration::from_millis(250);

pub fn spawn_if_requested(handle: WindowHandle<Shell>, cx: &mut App) {
    let Ok(path) = std::env::var("LOOF_SETTINGS_GPUI_CARVE_PICK_SELFTEST") else {
        return;
    };
    cx.spawn(async move |cx| {
        let mut run = Run {
            handle,
            cx,
            path,
            steps: Vec::new(),
            form: Mode::Compact,
        };
        run.execute().await;
    })
    .detach();
}

struct Run<'a> {
    handle: WindowHandle<Shell>,
    cx: &'a mut AsyncApp,
    path: String,
    steps: Vec<Value>,
    /// The form of the window the scenario is played in: the column, then the full
    /// window with the page Carve. A step of the second pass is named `extended: ...`.
    form: Mode,
}

/// The editor stops being the page the window shows: the column goes to Settings, the full window
/// shows a page of Settings in place of Carve.
fn page_away(shell: &mut Shell, form: Mode) {
    match form {
        Mode::Compact => shell.set_mode(Mode::Full),
        Mode::Full => shell.show_settings_page(),
    }
}

/// The editor is the page again, in the form it was in.
fn page_back(shell: &mut Shell, form: Mode) {
    match form {
        Mode::Compact => shell.set_mode(Mode::Compact),
        Mode::Full => shell.show_carve_page(),
    }
}

/// Pick on or off in the form the window is in. In the column it is the toggle of the header; in the
/// full window that toggle folds the window to the column first, so Pick starts in place, the
/// way a Place starts it.
fn toggle_pick_here(shell: &mut Shell, cx: &mut Context<Shell>) {
    if shell.is_extended() && !shell.picking.active {
        shell.begin_select(cx);
    } else {
        shell.toggle_pick(cx);
    }
}

/// Opens `Add a module` on `object`: it leaves Pick as the section left it.
fn open_sheet(shell: &mut Shell, object: Object, window: &mut Window, cx: &mut Context<Shell>) {
    shell.opt_open_add(object, window, cx);
}

/// What was told of the layer: the name of what is placed, each place as `(screen, side, taken)`, how
/// many footprints of the draft, the lit place.
type Told = (String, Vec<(String, Side, bool)>, usize, Option<usize>);

fn link(node: &str, instance: Option<&str>, boxed: bool) -> Link {
    Link {
        node: node.into(),
        instance: instance.map(str::to_owned),
        bounds: boxed.then_some([0., 0., 40., 24.]),
    }
}

/// The chain the shell reports for a Status bar module: its chip by slot, down to the bar.
fn bar_module(module_type: &str, slot: &str) -> Chain {
    let chip = format!("modules.{module_type}.chip");
    vec![
        link(&chip, Some(slot), true),
        link(&chip, None, false),
        link(&format!("modules.{module_type}"), None, false),
        link("bar", Some(BAR), true),
    ]
}

fn dock_tray() -> Chain {
    vec![
        link("dock.modules.tray", Some("1:2"), true),
        link("dock.modules", None, false),
        link("dock", Some(DOCK), true),
    ]
}

/// The chain the shell reports for the dot of an open window: the mark is tagged with the slot of the
/// `applications` module in the Dock, over the icon of an application.
fn dock_dot() -> Chain {
    let dot = "dock.modules.applications.indicators.open-window";
    vec![
        link(dot, Some("1:1"), true),
        link(dot, None, false),
        link("dock.modules.applications.indicators", None, false),
        link("dock.modules.applications", None, false),
        link("dock.modules", None, false),
        link("dock", Some(DOCK), true),
    ]
}

fn dock_item() -> Chain {
    vec![
        link("dock.items", Some("firefox"), true),
        link("dock.items", None, false),
        link("dock", Some(DOCK), true),
    ]
}

fn zone(node: &str, instance: &str, index: usize) -> Option<DropTarget> {
    Some(DropTarget {
        node: node.into(),
        instance: Some(instance.into()),
        index,
    })
}

fn types(config: &Value, kind: ObjectKind, name: &str, zone: Zone) -> Vec<String> {
    objects::occurrences(config, kind, name, zone)
        .into_iter()
        .map(|occurrence| occurrence.module_type)
        .collect()
}

impl Run<'_> {
    fn with<R>(&mut self, f: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) -> R) -> R {
        self.handle
            .update(self.cx, f)
            .expect("the Settings window is open")
    }

    fn check(&mut self, name: &str, ok: bool, detail: impl Into<String>) {
        let detail = detail.into();
        let name = &match self.form {
            Mode::Compact => name.to_owned(),
            Mode::Full => format!("extended: {name}"),
        };
        eprintln!(
            "[carve-pick-selftest] {} {name}: {detail}",
            if ok { "ok  " } else { "FAIL" }
        );
        self.steps
            .push(json!({ "step": name, "ok": ok, "detail": detail }));
        self.write(None);
    }

    fn write(&self, done: Option<bool>) {
        let ok = self.steps.iter().all(|step| step["ok"] == json!(true));
        let report =
            json!({ "done": done.is_some(), "ok": ok && done != Some(false), "steps": self.steps });
        let _ = std::fs::write(
            &self.path,
            serde_json::to_string_pretty(&report).unwrap_or_default(),
        );
    }

    async fn settle(&mut self) {
        self.cx.background_executor().timer(SETTLE).await;
    }

    fn finish(&mut self) -> ! {
        let ok = self.steps.iter().all(|step| step["ok"] == json!(true));
        self.write(Some(ok));
        let _ = self.cx.update(|cx| cx.quit());
        std::process::exit(i32::from(!ok));
    }

    async fn execute(&mut self) {
        // The offline snapshot and the window need a moment.
        self.cx
            .background_executor()
            .timer(Duration::from_millis(2_500))
            .await;
        if std::env::var_os("LOOF_SETTINGS_GPUI_OFFSCREEN").is_none() {
            self.check(
                "off-screen",
                false,
                "run with LOOF_SETTINGS_GPUI_OFFSCREEN=1: the test opens a window",
            );
            self.finish();
        }
        self.with(|shell, window, cx| {
            crate::carve::options::demo::apply(shell, "carve-options", window, cx);
        });
        self.settle().await;
        let base = self.draft();
        let first = self.selection();
        // The same scenario in both forms of the window: the column, where Pick was made,
        // and the full window showing the page Carve, where it must work as well.
        self.play().await;
        self.restore(&base);
        self.with(|shell, window, cx| {
            shell.end_pick(cx);
            shell.changes_open = false;
            // The full window, on the page Carve: the form changes, then the page the form took away
            // comes back.
            shell.set_mode(Mode::Full);
            shell.show_carve_page();
            window.focus(&shell.root_focus);
            shell.pick_select(first, None, cx);
        });
        self.clear_toasts();
        self.form = Mode::Full;
        self.settle().await;
        self.play().await;
        self.extended().await;
        self.finish();
    }

    /// The scenario, in the form the window is in.
    async fn play(&mut self) {
        self.start();
        self.settle().await;
        self.funnel();
        self.drops();
        self.moves();
        self.settle().await;
        self.keyboard().await;
        self.scope().await;
        self.place().await;
        self.place_fold().await;
        self.place_more().await;
        self.one_sheet().await;
        self.edges().await;
        self.ending().await;
    }

    // -- helpers ----------------------------------------------------------------------------

    fn event(&mut self, event: &PickEvent) {
        let payload = event.to_payload();
        self.with(|shell, _, cx| shell.adopt_pick_event(&payload, cx));
    }

    fn click(&mut self, surface: &str, chain: Chain) -> Selection {
        self.event(&PickEvent::Select {
            surface: surface.into(),
            chain,
        });
        self.with(|shell, _, _| shell.carve.selection().clone())
    }

    fn selection(&mut self) -> Selection {
        self.with(|shell, _, _| shell.carve.selection().clone())
    }

    /// The node the shell was last asked to outline as the selection.
    fn outlined(&mut self) -> Option<Target> {
        self.with(|shell, _, _| match &shell.picking.shown {
            Some(PickEvent::Show { selection, .. }) => selection.clone(),
            _ => None,
        })
    }

    fn draft(&mut self) -> Value {
        self.with(|shell, _, _| shell.settings.config().draft().clone())
    }

    fn toasts(&mut self) -> Vec<String> {
        self.with(|shell, _, cx| shell.toasts.read(cx).messages())
    }

    /// Dismisses every toast: the queue keeps a few, and a count of toasts means nothing once it is full.
    fn clear_toasts(&mut self) {
        self.with(|shell, _, cx| {
            shell.toasts.update(cx, |toasts, cx| {
                let ids: Vec<_> = toasts.queue().items().iter().map(|item| item.id).collect();
                for id in ids {
                    toasts.dismiss(id, cx);
                }
            });
        });
    }

    /// Presses the action of the newest toast, as a click on `Undo` does: from the window, not from
    /// inside an update of the shell, which the action updates itself.
    fn press_undo(&mut self) -> bool {
        let (toasts, id) = self.with(|shell, _, cx| {
            let id = shell
                .toasts
                .read(cx)
                .queue()
                .items()
                .last()
                .map(|item| item.id);
            (shell.toasts.clone(), id)
        });
        let Some(id) = id else {
            return false;
        };
        let window: gpui::AnyWindowHandle = self.handle.into();
        self.cx
            .update_window(window, |_, window, cx| {
                ToastCenter::trigger_action(&toasts, id, window, cx)
            })
            .unwrap_or(false)
    }

    fn at(node: &str, instance: Option<&str>) -> Option<Target> {
        Some(Target {
            node: node.into(),
            instance: instance.map(str::to_owned),
        })
    }

    // -- 1. Start ---------------------------------------------------------------------------

    fn start(&mut self) {
        // Carve opens on the page of the Status bar (an old `Options` is its page).
        self.with(|shell, _, cx| {
            let bar = Selection::new(Object::instance(ObjectKind::StatusBar, BAR));
            shell.pick_select(bar.with_face(Face::Options), None, cx);
            toggle_pick_here(shell, cx);
        });
        let (active, accent, expected, shown) = self.with(|shell, _, cx| {
            (
                shell.picking.active,
                shell.picking.accent.clone(),
                accent_hex(tokens(cx).palette.primary_500),
                shell.picking.shown.clone(),
            )
        });
        self.check(
            "start: the accent is the primary of the edited Theme",
            active && accent.as_deref() == Some(expected.as_str()) && is_valid_accent(&expected),
            format!("active {active}, accent {accent:?}, expected {expected}"),
        );
        self.check(
            "start: the shell is told what the selection is",
            matches!(
                &shown,
                Some(PickEvent::Show { selection: Some(target), .. })
                    if target.node == "bar" && target.instance.as_deref() == Some(BAR)
            ),
            format!("{shown:?}"),
        );
    }

    // -- 2. The funnel ----------------------------------------------------------------------

    fn funnel(&mut self) {
        let object = Object::instance(ObjectKind::StatusBar, BAR);
        let cpu = Object::module(ObjectKind::StatusBar, BAR, Zone::End, 0, "cpu");

        // From the root: the first click on a chain is the first, whatever Carve showed before.
        self.with(|shell, _, cx| {
            shell.pick_select(Selection::root(), None, cx);
            shell.carve.selection_mut().set_face(Face::Options);
        });
        let first = self.click(BAR, bar_module("cpu", "2:0"));
        // A Bar is one page: the click designates it, so its page writes for it alone.
        self.check(
            "funnel: a first click selects the object, on its page, for this object only",
            first.object() == &object
                && first.face() == Face::Look
                && first.scope() == loof_settings_model::options::Scope::Here,
            format!(
                "{:?} {:?} {:?}",
                first.object(),
                first.face(),
                first.scope()
            ),
        );
        let outlined = self.outlined();
        self.check(
            "funnel: the object is outlined by its name",
            outlined == Self::at("bar", Some(BAR)),
            format!("{outlined:?}"),
        );

        let second = self.click(BAR, bar_module("cpu", "2:0"));
        self.check(
            "funnel: a click inside goes down to the module",
            second.object() == &cpu && second.face() == Face::Look,
            format!("{:?} {:?}", second.object(), second.face()),
        );
        let outlined = self.outlined();
        self.check(
            "funnel: the module is outlined by its chip and slot",
            outlined == Self::at("modules.cpu.chip", Some("2:0")),
            format!("{outlined:?}"),
        );

        let third = self.click(BAR, bar_module("cpu", "2:0"));
        self.check(
            "funnel: another click goes down to the chip",
            third.object() == &cpu && third.kept_part() == Some("modules.cpu.chip"),
            format!("{:?} part {:?}", third.object(), third.kept_part()),
        );
        let fourth = self.click(BAR, bar_module("cpu", "2:0"));
        self.check(
            "funnel: at the narrowest a click stays",
            fourth == third,
            format!("{:?}", fourth.kept_part()),
        );

        let dock = self.click(DOCK, dock_item());
        self.check(
            "funnel: a click on another object starts again from the object",
            dock.object() == &Object::instance(ObjectKind::Dock, DOCK)
                && dock.kept_part().is_none(),
            format!("{:?}", dock.object()),
        );
        let items = self.click(DOCK, dock_item());
        self.check(
            "funnel: and goes down to the part",
            items.kept_part() == Some("dock.items"),
            format!("{:?}", items.kept_part()),
        );

        let before = self.selection();
        let nothing = self.click(DOCK, vec![link("nothing.known", None, true)]);
        self.check(
            "funnel: a chain of no object changes nothing",
            nothing == before,
            format!("{:?}", nothing.object()),
        );

        self.click(DOCK, vec![link("dock", Some(DOCK), true)]);
        let tray = self.click(DOCK, dock_tray());
        self.check(
            "funnel: a Dock module the shell calls tray is the draft's systray",
            tray.object() == &Object::module(ObjectKind::Dock, DOCK, Zone::Center, 2, "systray"),
            format!("{:?}", tray.object()),
        );

        // The dot of an open window: the Dock, the applications module, its indicators, the dot.
        self.click(DOCK, vec![link("dock", Some(DOCK), true)]);
        let module = self.click(DOCK, dock_dot());
        self.check(
            "funnel: the dot of an open window leads to the applications module",
            module.object()
                == &Object::module(ObjectKind::Dock, DOCK, Zone::Center, 1, "applications")
                && module.kept_part().is_none(),
            format!("{:?} {:?}", module.object(), module.kept_part()),
        );
        let indicators = self.click(DOCK, dock_dot());
        self.check(
            "funnel: then to its Indicators",
            indicators.kept_part() == Some("dock.modules.applications.indicators"),
            format!("{:?}", indicators.kept_part()),
        );
        let dot = self.click(DOCK, dock_dot());
        self.check(
            "funnel: then to the page of the dot",
            dot.kept_part() == Some("dock.modules.applications.indicators.open-window"),
            format!("{:?}", dot.kept_part()),
        );
    }

    // -- 3. Drops ---------------------------------------------------------------------------

    fn drops(&mut self) {
        let before = self.draft();
        // The selection the funnel left (the funnel scenarios above end elsewhere over time).
        let selected_before = self.selection();
        let sentence_before = self.toasts().len();
        self.event(&PickEvent::Drop {
            surface: BAR.into(),
            from: bar_module("ram", "2:1"),
            to: zone("bar.start", BAR, 2),
            to_surface: None,
            outside: false,
            standby: false,
        });
        let after = self.draft();
        let start = types(&after, ObjectKind::StatusBar, BAR, Zone::Start);
        let end = types(&after, ObjectKind::StatusBar, BAR, Zone::End);
        self.check(
            "drop: the module lands in the zone, at the place dropped",
            start == ["start", "active_window", "ram"] && end == ["cpu", "datetime"],
            format!("start {start:?}, end {end:?}"),
        );
        let toasts = self.toasts();
        let sentence = toasts.last().cloned().unwrap_or_default();
        self.check(
            "drop: a toast says it in a sentence",
            toasts.len() == sentence_before + 1 && sentence.contains("moved to the Start zone"),
            sentence,
        );
        let (selection, recap, pending) = self.with(|shell, _, _| {
            (
                shell.carve.selection().clone(),
                shell.settings.recap(),
                shell.settings.has_pending_changes(),
            )
        });
        self.check(
            "drop: the module is selected where it landed",
            selection.object()
                == &Object::module(ObjectKind::StatusBar, BAR, Zone::Start, 2, "ram"),
            format!("{:?}", selection.object()),
        );
        let sentences: Vec<_> = recap
            .items
            .iter()
            .map(|item| item.sentence.clone())
            .collect();
        self.check(
            "drop: the recap lists it with the other changes",
            pending && !recap.is_empty(),
            format!("{sentences:?}"),
        );

        let pressed = self.press_undo();
        let restored = self.draft();
        let (selection, pending) = self.with(|shell, _, _| {
            (
                shell.carve.selection().clone(),
                shell.settings.has_pending_changes(),
            )
        });
        self.check(
            "undo: the previous draft is back, and nothing is left to save",
            pressed && restored == before && !pending,
            format!("pressed {pressed}, draft restored {}", restored == before),
        );
        self.check(
            "undo: the selection is the one before the drop",
            selection.object() == selected_before.object(),
            format!(
                "{:?}, before the drop {:?}",
                selection.object(),
                selected_before.object()
            ),
        );

        self.event(&PickEvent::Drop {
            surface: DOCK.into(),
            from: dock_tray(),
            to: zone("dock.end", DOCK, 0),
            to_surface: None,
            outside: false,
            standby: false,
        });
        let after = self.draft();
        let end = types(&after, ObjectKind::Dock, DOCK, Zone::End);
        self.check(
            "drop: a Dock module the shell calls tray moves as the draft's systray",
            end.first().map(String::as_str) == Some("systray"),
            format!("end {end:?}"),
        );
        self.press_undo();

        self.event(&PickEvent::Drop {
            surface: BAR.into(),
            from: bar_module("datetime", "2:2"),
            to: None,
            to_surface: None,
            outside: true,
            standby: false,
        });
        let after = self.draft();
        let end = types(&after, ObjectKind::StatusBar, BAR, Zone::End);
        let sentence = self.toasts().last().cloned().unwrap_or_default();
        self.check(
            "drop: outside every object removes the module",
            end == ["cpu", "ram"] && sentence.contains("removed from"),
            format!("end {end:?}, {sentence}"),
        );
        self.press_undo();

        let before = self.draft();
        self.event(&PickEvent::Drop {
            surface: BAR.into(),
            from: bar_module("ram", "2:7"),
            to: zone("bar.start", BAR, 0),
            to_surface: None,
            outside: false,
            standby: false,
        });
        let sentence = self.toasts().last().cloned().unwrap_or_default();
        let unchanged = self.draft() == before;
        self.check(
            "drop: a place that no longer holds the module changes nothing",
            unchanged && sentence.contains("no longer where it was"),
            sentence,
        );
        self.event(&PickEvent::Drop {
            surface: BAR.into(),
            from: bar_module("ram", "2:1"),
            to: zone("bar.start", "another", 0),
            to_surface: None,
            outside: false,
            standby: false,
        });
        let unchanged = self.draft() == before;
        self.check(
            "drop: a zone of an object that is not there is refused",
            unchanged,
            "draft untouched",
        );
    }

    // -- 3b. Drops from an object to another ---------------------------------------------

    fn moves(&mut self) {
        let before = self.draft();
        let selection_before = self.selection();
        // The editor tells the shell where each module type may go: the datetime is taken by all three
        // objects, the CPU by the Status bar alone, and the shell gets the `info` it draws them in.
        let shown = self.with(|shell, _, _| shell.picking.shown.clone());
        let accepts = |module: &str| -> Vec<String> {
            match &shown {
                Some(PickEvent::Show { accepts, .. }) => accepts
                    .iter()
                    .find(|accepts| accepts.module == module)
                    .map(|accepts| {
                        let mut objects: Vec<String> = accepts
                            .targets
                            .iter()
                            .filter_map(|target| target.instance.clone())
                            .collect();
                        objects.dedup();
                        objects
                    })
                    .unwrap_or_default(),
                _ => Vec::new(),
            }
        };
        let info = matches!(&shown, Some(PickEvent::Show { info: Some(info), .. }) if is_valid_accent(info));
        self.check(
            "move: the shell is told which objects take each module type, in the info of the Theme",
            accepts("datetime") == [BAR, DOCK, "side-dock"]
                && accepts("cpu") == [BAR]
                && accepts("tray") == [BAR, DOCK, "side-dock"]
                && info,
            format!(
                "datetime {:?}, cpu {:?}, tray {:?}, info {info}",
                accepts("datetime"),
                accepts("cpu"),
                accepts("tray")
            ),
        );

        // A module goes from the Status bar to a Dock, where the drop aimed.
        self.clear_toasts();
        let sentences = self.toasts().len();
        self.event(&PickEvent::Drop {
            surface: BAR.into(),
            from: bar_module("datetime", "2:2"),
            to: zone("dock.center", "side-dock", 0),
            to_surface: Some("side-dock".into()),
            outside: false,
            standby: false,
        });
        let after = self.draft();
        let bar_end = types(&after, ObjectKind::StatusBar, BAR, Zone::End);
        let side = types(&after, ObjectKind::Dock, "side-dock", Zone::Center);
        self.check(
            "move: the module leaves its place and lands where it was aimed, on the other object",
            bar_end == ["cpu", "ram"] && side == ["datetime"],
            format!("bar end {bar_end:?}, side-dock center {side:?}"),
        );
        let toasts = self.toasts();
        let sentence = toasts.last().cloned().unwrap_or_default();
        self.check(
            "move: the toast says where, with the object",
            toasts.len() == sentences + 1
                && sentence.contains("moved to the Center zone of side-dock"),
            sentence,
        );
        let selection = self.selection();
        self.check(
            "move: the module is selected where it landed, in the other object",
            selection.object()
                == &Object::module(ObjectKind::Dock, "side-dock", Zone::Center, 0, "datetime"),
            format!("{:?}", selection.object()),
        );
        let fresh = self.with(|shell, _, _| match &shell.picking.shown {
            Some(PickEvent::Show { fresh, .. }) => fresh.clone(),
            _ => None,
        });
        self.check(
            "move: the shell is told the module that arrived, to play its outline once",
            fresh.is_some(),
            format!("{fresh:?}"),
        );
        let pressed = self.press_undo();
        let restored = self.draft();
        self.check(
            "move: `Undo` puts the module back, in its object and at its rank",
            pressed && restored == before,
            format!("pressed {pressed}, draft restored {}", restored == before),
        );
        let selection = self.selection();
        self.check(
            "move: and the selection with it",
            selection == selection_before
                || selection.object()
                    == &Object::module(ObjectKind::StatusBar, BAR, Zone::End, 2, "datetime"),
            format!("{:?}", selection.object()),
        );

        // A Dock module goes to the Status bar, between two of its modules.
        self.event(&PickEvent::Drop {
            surface: DOCK.into(),
            from: dock_tray(),
            to: zone("bar.end", BAR, 1),
            to_surface: Some(BAR.into()),
            outside: false,
            standby: false,
        });
        let after = self.draft();
        let end = types(&after, ObjectKind::StatusBar, BAR, Zone::End);
        let center = types(&after, ObjectKind::Dock, DOCK, Zone::Center);
        self.check(
            "move: a Dock module goes to a Status bar, at the rank aimed (the tray is the draft's systray)",
            end == ["cpu", "systray", "ram", "datetime"] && center == ["applications", "separator"],
            format!("bar end {end:?}, dock center {center:?}"),
        );
        self.press_undo();

        // An object that does not take the module: a toast that names it, and nothing is written.
        let before = self.draft();
        self.event(&PickEvent::Drop {
            surface: BAR.into(),
            from: bar_module("cpu", "2:0"),
            to: zone("dock.end", DOCK, 0),
            to_surface: Some(DOCK.into()),
            outside: false,
            standby: false,
        });
        let sentence = self.toasts().last().cloned().unwrap_or_default();
        let unchanged = self.draft() == before;
        self.check(
            "move: an object that does not take the module is named in the toast and nothing is written",
            unchanged && sentence == "main-dock does not take CPU",
            sentence,
        );
        // An object that is not there, and a place past the end: the usual refusals.
        self.event(&PickEvent::Drop {
            surface: BAR.into(),
            from: bar_module("datetime", "2:2"),
            to: zone("dock.center", "nowhere", 0),
            to_surface: Some("nowhere".into()),
            outside: false,
            standby: false,
        });
        let sentence = self.toasts().last().cloned().unwrap_or_default();
        let unchanged = self.draft() == before;
        self.check(
            "move: an object that is gone is refused",
            unchanged && sentence.contains("not in the configuration"),
            sentence,
        );
        self.event(&PickEvent::Drop {
            surface: BAR.into(),
            from: bar_module("datetime", "2:2"),
            to: zone("dock.center", "side-dock", 9),
            to_surface: Some("side-dock".into()),
            outside: false,
            standby: false,
        });
        let sentence = self.toasts().last().cloned().unwrap_or_default();
        let unchanged = self.draft() == before;
        self.check(
            "move: a rank past the end of the zone is stale",
            unchanged && sentence.contains("no longer where it was"),
            sentence,
        );
        self.clear_toasts();
    }

    // -- 4. The keyboard --------------------------------------------------------------------

    async fn keyboard(&mut self) {
        self.with(|shell, window, cx| {
            let bar = Selection::new(Object::instance(ObjectKind::StatusBar, BAR));
            shell.pick_select(bar.with_face(Face::Options), None, cx);
            window.focus(&shell.root_focus);
        });
        self.settle().await;

        let mut seen = Vec::new();
        for _ in 0..3 {
            self.with(|_, window, cx| window.dispatch_action(Box::new(FocusNext), cx));
            self.settle().await;
            seen.push(self.selection().object().clone());
        }
        let expected = [
            Object::instance(ObjectKind::Dock, DOCK),
            Object::instance(ObjectKind::Dock, "side-dock"),
            Object::instance(ObjectKind::StatusBar, BAR),
        ];
        self.check(
            "tab: the Status bars, then the Docks, wrapping",
            seen == expected,
            format!("{seen:?}"),
        );
        self.with(|_, window, cx| window.dispatch_action(Box::new(FocusPrev), cx));
        self.settle().await;
        let back = self.selection();
        self.check(
            "shift+tab: the other way",
            back.object() == &Object::instance(ObjectKind::Dock, "side-dock"),
            format!("{:?}", back.object()),
        );
        let outlined = self.outlined();
        self.check(
            "tab: the shell is told what is outlined now",
            outlined == Self::at("dock", Some("side-dock")),
            format!("{outlined:?}"),
        );

        // The arrows and Enter, as keystrokes through the window.
        self.with(|shell, window, cx| {
            let bar = Selection::new(Object::instance(ObjectKind::StatusBar, BAR));
            shell.pick_select(bar, None, cx);
            window.focus(&shell.root_focus);
        });
        self.settle().await;
        let key = |run: &mut Self, text: &str| {
            let keystroke = Keystroke::parse(text).expect("a keystroke");
            // From the window, not from inside an update of the shell, which the keys update.
            let window: gpui::AnyWindowHandle = run.handle.into();
            let _ = run.cx.update_window(window, |_, window, cx| {
                window.dispatch_keystroke(keystroke, cx)
            });
        };
        key(self, "right");
        self.settle().await;
        let first = self.selection();
        self.check(
            "arrows: the first part of the object is its first module",
            first.object() == &Object::module(ObjectKind::StatusBar, BAR, Zone::Start, 0, "start"),
            format!("{:?}", first.object()),
        );
        key(self, "left");
        self.settle().await;
        let object = self.selection();
        self.check(
            "arrows: and back to the object",
            object.object() == &Object::instance(ObjectKind::StatusBar, BAR),
            format!("{:?}", object.object()),
        );
        key(self, "enter");
        self.settle().await;
        let deeper = self.selection();
        self.check(
            "enter: one level deeper, the first module",
            matches!(deeper.object(), Object::Module { .. }),
            format!("{:?}", deeper.object()),
        );
        self.with(|shell, window, cx| {
            let cpu = Object::module(ObjectKind::StatusBar, BAR, Zone::End, 0, "cpu");
            shell.pick_select(Selection::new(cpu), None, cx);
            window.focus(&shell.root_focus);
        });
        self.settle().await;
        key(self, "enter");
        self.settle().await;
        let chip = self.selection();
        self.check(
            "enter: a module goes down to its chip",
            chip.kept_part() == Some("modules.cpu.chip"),
            format!("{:?}", chip.kept_part()),
        );
    }

    // -- 5. The scope --------------------------------------------------------------------------

    /// The scope tool on `Every …` outlines every place of the module, dashed.
    async fn scope(&mut self) {
        let cpu = Object::module(ObjectKind::StatusBar, BAR, Zone::End, 0, "cpu");
        self.with(|shell, _, cx| {
            shell.pick_select(
                Selection::new(cpu.clone()).with_face(Face::Options),
                None,
                cx,
            );
            // All the Clocks of the kind: the page's own scope.
            shell.carve.selection_mut().set_scope(Scope::All);
            let _ = cpu;
            shell.pick_show(cx);
        });
        self.settle().await;
        let shown = self.with(|shell, _, _| shell.picking.shown.clone());
        let ok = matches!(
            &shown,
            Some(PickEvent::Show { scope, .. })
                if scope.iter().any(|t| t.node == "modules.cpu.chip" && t.instance.is_none())
        );
        self.check(
            "scope: Every module outlines every place of it",
            ok,
            format!("{shown:?}"),
        );
    }

    // -- 7. Place ---------------------------------------------------------------------------

    /// Opens `Add to …` on `object` and clicks the row of `module` (the first one offered when it is
    /// not): the type that was clicked, `None` when the object offers nothing.
    async fn place_row(&mut self, object: Object, module: &str) -> Option<String> {
        self.with(|shell, window, cx| {
            let selection = Selection::new(object.clone()).with_face(Face::Options);
            shell.pick_select(selection, None, cx);
            open_sheet(shell, object, window, cx);
        });
        // The sheet takes the keyboard on its next frame, as it does for a user.
        self.settle().await;
        self.with(|shell, window, cx| {
            let AddPlan::Modules(plan) = shell
                .settings
                .add_plan(shell.carve.selection(), &shell.objects.info)
            else {
                return None;
            };
            let entry = plan.entry(module).or_else(|| plan.entries.first())?;
            let module_type = entry.module_type.clone();
            shell.opt_place_module(&plan, &module_type, window, cx);
            Some(module_type)
        })
    }

    fn placing(&mut self) -> bool {
        self.with(|shell, _, _| shell.picking.placing.is_some())
    }

    fn pick_active(&mut self) -> bool {
        self.with(|shell, _, _| shell.picking.active)
    }

    /// The `Show` the shell was last sent: its zones, the hot one and what is carried.
    fn shown_zones(&mut self) -> (Vec<String>, Option<String>, Option<String>) {
        self.with(|shell, _, _| match &shell.picking.shown {
            Some(PickEvent::Show {
                targets,
                hot,
                carry,
                ..
            }) => (
                targets.iter().map(|target| target.node.clone()).collect(),
                hot.as_ref().map(|target| target.node.clone()),
                carry.clone(),
            ),
            _ => (Vec::new(), None, None),
        })
    }

    /// The press of a key on the window, outside any update of the shell.
    fn press(&mut self, text: &str) {
        let keystroke = Keystroke::parse(text).expect("a keystroke");
        let window: gpui::AnyWindowHandle = self.handle.into();
        let _ = self.cx.update_window(window, |_, window, cx| {
            window.dispatch_keystroke(keystroke, cx)
        });
    }

    /// Puts the draft back to `base`.
    fn restore(&mut self, base: &Value) {
        let base = base.clone();
        self.with(|shell, _, cx| {
            shell.settings.config_mut().set_draft(base);
            shell.changed(cx);
        });
    }

    async fn place(&mut self) {
        let base = self.draft();
        let before = self.selection();
        let bar = Object::instance(ObjectKind::StatusBar, BAR);
        let zones = ["bar.start", "bar.center", "bar.end"];

        // Pick off: a click on a row lights it, the card stands in for the sheet and the shell is told
        // the zones, the one the keyboard stands on and what is carried.
        self.with(|shell, _, cx| shell.end_pick(cx));
        let clicked = self.place_row(bar.clone(), "cpu").await;
        self.settle().await;
        let (listed, hot, carry) = self.shown_zones();
        let label = self.with(|shell, _, _| {
            shell
                .picking
                .placing
                .as_ref()
                .map(|placing| placing.label().to_owned())
        });
        let card = self.with(|shell, _, _| shell.carve.options.add.is_some());
        let lit = self.placing() && self.pick_active();
        self.check(
            "place-module: a click on a row lights Pick and carries the module over the zones",
            clicked.is_some()
                && lit
                && card
                && listed == zones
                && hot.as_deref() == Some("bar.center")
                && carry.is_some()
                && carry == label,
            format!("{clicked:?}, {listed:?}, hot {hot:?}, carry {carry:?}, sheet kept {card}"),
        );

        // Tab and Shift+Tab walk the zones.
        let mut walked = Vec::new();
        for forward in [true, true, true, false] {
            let action: Box<dyn gpui::Action> = if forward {
                Box::new(FocusNext)
            } else {
                Box::new(FocusPrev)
            };
            self.with(|_, window, cx| window.dispatch_action(action, cx));
            self.settle().await;
            walked.push(self.shown_zones().1);
        }
        let walked_ok = walked.iter().map(|hot| hot.as_deref()).collect::<Vec<_>>()
            == [
                Some("bar.end"),
                Some("bar.start"),
                Some("bar.center"),
                Some("bar.start"),
            ];
        let still = self.placing();
        self.check(
            "place-module: Tab walks the zones and wraps, Shift+Tab goes back",
            walked_ok && still,
            format!("{walked:?}"),
        );

        // A click on a zone: the module lands at the rank told, with an Undo.
        let toasts = self.toasts().len();
        self.event(&PickEvent::Placed {
            surface: BAR.into(),
            to: DropTarget {
                node: "bar.start".into(),
                instance: Some(BAR.into()),
                index: 1,
            },
        });
        let start = types(&self.draft(), ObjectKind::StatusBar, BAR, Zone::Start);
        let sentence = self.toasts().last().cloned().unwrap_or_default();
        let selected = self.selection();
        let told = self.toasts().len() == toasts + 1;
        self.check(
            "place-module: a click on a zone writes the draft at the rank told, and the toast says it",
            start.len() == 3
                && start[0] == "start"
                && start[1] == clicked.clone().unwrap_or_default()
                && start[2] == "active_window"
                && told
                && sentence.contains("added to the Start zone")
                && !sentence.contains(" of Bar"),
            format!("{start:?}, {sentence}"),
        );
        let done = !self.placing() && !self.pick_active();
        self.check(
            "place-module: the module is selected, the Place ended and Pick is back off",
            matches!(
                selected.object(),
                Object::Module {
                    zone: Zone::Start,
                    index: 1,
                    ..
                }
            ) && done,
            format!("{:?}", selected.object()),
        );
        let pressed = self.press_undo();
        let restored = self.draft() == base;
        self.check(
            "place-module: Undo gives the draft back",
            pressed && restored,
            format!("pressed {pressed}"),
        );

        // A click that no longer fits the draft is the usual toast and writes nothing.
        self.place_row(bar.clone(), "cpu").await;
        self.settle().await;
        self.event(&PickEvent::Placed {
            surface: BAR.into(),
            to: DropTarget {
                node: "bar.start".into(),
                instance: Some(BAR.into()),
                index: 9,
            },
        });
        let sentence = self.toasts().last().cloned().unwrap_or_default();
        let done = !self.placing() && !self.pick_active();
        let unchanged = self.draft() == base;
        self.check(
            "place-module: a stale click is the existing toast, writes nothing and ends the Place",
            unchanged && sentence.contains("no longer where it was") && done,
            sentence,
        );
        // Told after the Place ended, a click is not a Place.
        self.event(&PickEvent::Placed {
            surface: BAR.into(),
            to: DropTarget {
                node: "bar.start".into(),
                instance: Some(BAR.into()),
                index: 0,
            },
        });
        let unchanged = self.draft() == base;
        self.check(
            "place-module: a click told after the Place ended changes nothing",
            unchanged,
            "",
        );

        // Enter puts it on the zone the keyboard stands on: the end of a zone the selection is not in.
        self.place_row(bar.clone(), "cpu").await;
        self.settle().await;
        self.with(|_, window, cx| window.dispatch_action(Box::new(FocusNext), cx));
        self.settle().await;
        self.press("enter");
        self.settle().await;
        let end = types(&self.draft(), ObjectKind::StatusBar, BAR, Zone::End);
        let kept = types(&base, ObjectKind::StatusBar, BAR, Zone::End);
        let done = !self.placing() && !self.pick_active();
        self.check(
            "place-module: Enter puts it at the end of the zone the keyboard stands on",
            end.len() == kept.len() + 1 && end[..kept.len()] == kept[..] && done,
            format!("{end:?}"),
        );
        self.restore(&base);

        // Esc takes back one thing at a time: the Place, then Pick when it was already on.
        self.with(|shell, _, cx| toggle_pick_here(shell, cx));
        self.place_row(bar.clone(), "cpu").await;
        self.settle().await;
        self.with(|_, window, cx| window.dispatch_action(Box::new(Cancel), cx));
        self.settle().await;
        let (listed, hot, carry) = self.shown_zones();
        let kept_on = !self.placing() && self.pick_active();
        self.check(
            "place-module: Esc cancels the Place and leaves Pick on",
            kept_on && listed.is_empty() && hot.is_none() && carry.is_none(),
            format!("{listed:?}, {hot:?}, {carry:?}"),
        );
        // The end of the Place gives the sheet back: the next Esc closes it, and
        // Pick stays on.
        let given_back = self.with(|shell, _, _| shell.carve.options.add.is_some());
        self.with(|_, window, cx| window.dispatch_action(Box::new(Cancel), cx));
        self.settle().await;
        let (closed, still_on) = (
            !self.with(|shell, _, _| shell.carve.options.add.is_some()),
            self.pick_active(),
        );
        self.check(
            "place-module: the second Esc closes the sheet the Place gave back, Pick stays on",
            given_back && closed && still_on,
            format!("sheet given back {given_back}, closed {closed}, pick {still_on}"),
        );
        self.with(|_, window, cx| window.dispatch_action(Box::new(Cancel), cx));
        self.settle().await;
        let (off, unchanged) = (!self.pick_active(), self.draft() == base);
        self.check(
            "place-module: the third Esc ends Pick",
            off && unchanged,
            format!("pick off {off}, draft unchanged {unchanged}"),
        );
        // Pick lit by the Place goes with it.
        self.place_row(bar.clone(), "cpu").await;
        self.settle().await;
        self.with(|_, window, cx| window.dispatch_action(Box::new(Cancel), cx));
        self.settle().await;
        let (placing, pick) = (self.placing(), self.pick_active());
        let done = !placing && !pick;
        self.check(
            "place-module: Esc on a Place that lit Pick puts it back off",
            done,
            format!("placing {placing}, pick {pick}"),
        );

        // Cancel, the close of the card, the toggle of Pick.
        self.place_row(bar.clone(), "cpu").await;
        self.settle().await;
        self.with(|shell, _, cx| shell.end_place(cx));
        let sheet = self.with(|shell, _, _| shell.carve.options.add.is_some());
        let (placing, pick) = (self.placing(), self.pick_active());
        let done = !placing && !pick;
        self.check(
            "place-module: Cancel ends the Place and gives the sheet back",
            done && sheet,
            format!("placing {placing}, pick {pick}, sheet {sheet}"),
        );
        self.place_row(bar.clone(), "cpu").await;
        self.with(|shell, _, cx| shell.opt_close_add(cx));
        let sheet = self.with(|shell, _, _| shell.carve.options.add.is_some());
        let (placing, pick) = (self.placing(), self.pick_active());
        let done = !placing && !pick;
        self.check(
            "place-module: closing the card ends the Place",
            done && !sheet,
            format!("placing {placing}, pick {pick}, sheet {sheet}"),
        );
        self.place_row(bar.clone(), "cpu").await;
        self.with(|shell, _, cx| toggle_pick_here(shell, cx));
        let done = !self.placing() && !self.pick_active();
        self.check("place-module: the end of Pick ends the Place", done, "");

        // Another selection ends it, whichever way it is made.
        let dock = Object::instance(ObjectKind::Dock, DOCK);
        self.place_row(bar.clone(), "cpu").await;
        self.settle().await;
        self.with(|shell, _, cx| shell.pick_select(Selection::new(dock.clone()), None, cx));
        self.settle().await;
        let done = !self.placing() && !self.pick_active();
        self.check("place-module: another selection ends the Place", done, "");
        self.place_row(bar.clone(), "cpu").await;
        self.settle().await;
        self.with(|shell, _, cx| {
            shell.carve.select(Selection::new(dock.clone()));
            cx.notify();
        });
        self.settle().await;
        let done = !self.placing() && !self.pick_active();
        self.check(
            "place-module: so does a selection that does not go through Add",
            done,
            "",
        );
        // A Bar has one page: there is no other face to leave the Place by.
        self.with(|shell, _, cx| shell.end_placing(cx));

        // Carve not compact any more: the Place goes with Pick.
        self.place_row(bar.clone(), "cpu").await;
        self.settle().await;
        let hover = PickEvent::Hover {
            surface: BAR.into(),
            chain: bar_module("cpu", "2:0"),
        };
        let form = self.form;
        let (ended, still) = self.with(|shell, _, cx| {
            page_away(shell, form);
            shell.adopt_pick_event(&hover.to_payload(), cx);
            page_back(shell, form);
            (shell.picking.placing.is_none(), shell.picking.active)
        });
        self.check(
            "place-module: an editor that is not compact any more ends the Place",
            ended && !still,
            "",
        );

        // Where the desktop cannot be asked, the module is added straight away.
        let (added, asked) = self.with(|shell, window, cx| {
            let object = Object::instance(ObjectKind::StatusBar, BAR);
            let selection = Selection::new(object.clone()).with_face(Face::Options);
            shell.pick_select(selection.clone(), None, cx);
            open_sheet(shell, object, window, cx);
            let AddPlan::Modules(plan) = shell.settings.add_plan(&selection, &shell.objects.info)
            else {
                return (false, true);
            };
            let Some(entry) = plan.entries.first() else {
                return (false, true);
            };
            let module_type = entry.module_type.clone();
            let draft = shell.settings.config().draft().clone();
            page_away(shell, form);
            shell.opt_place_module(&plan, &module_type, window, cx);
            page_back(shell, form);
            (
                *shell.settings.config().draft() != draft,
                shell.picking.placing.is_some() || shell.picking.active,
            )
        });
        self.check(
            "place-module: outside the compact editor a click adds the module at once",
            added && !asked,
            format!("added {added}, asked the desktop {asked}"),
        );
        self.restore(&base);

        // A new object is not on the desktop yet: there is nothing to click on.
        let (new_object, direct) = self.with(|shell, window, cx| {
            shell.obj_add_instance(ObjectKind::Dock, cx);
            let Some(name) = loof_settings_model::nav::object_instances(
                shell.settings.config().draft(),
                ObjectKind::Dock,
            )
            .last()
            .cloned() else {
                return (false, false);
            };
            let new = shell.settings.is_new_instance(ObjectKind::Dock, &name);
            let object = Object::instance(ObjectKind::Dock, name.clone());
            let selection = Selection::new(object.clone()).with_face(Face::Options);
            shell.pick_select(selection.clone(), None, cx);
            open_sheet(shell, object, window, cx);
            let AddPlan::Modules(plan) = shell.settings.add_plan(&selection, &shell.objects.info)
            else {
                return (new, false);
            };
            let Some(entry) = plan.entries.first() else {
                return (new, false);
            };
            let module_type = entry.module_type.clone();
            shell.opt_place_module(&plan, &module_type, window, cx);
            let placed: usize = Zone::ALL
                .into_iter()
                .map(|zone| {
                    objects::occurrences(
                        shell.settings.config().draft(),
                        ObjectKind::Dock,
                        &name,
                        zone,
                    )
                    .len()
                })
                .sum();
            (
                new,
                placed >= 1 && shell.picking.placing.is_none() && !shell.picking.active,
            )
        });
        self.check(
            "place-module: on a new object the module is added at once",
            new_object && direct,
            format!("new {new_object}, added at once {direct}"),
        );
        self.restore(&base);

        // Back as the other phases expect it: Pick on, the selection and the draft as they were.
        self.with(|shell, _, cx| {
            shell.pick_select(before, None, cx);
            if !shell.picking.active {
                toggle_pick_here(shell, cx);
            }
        });
        self.settle().await;
    }

    // -- 7b. Place of a module: the folded column, the colour, the outline ----------------------

    /// What the last `Show` told: the colour of a carry and the module that plays its outline.
    fn shown_look(&mut self) -> (Option<String>, Option<Target>) {
        self.with(|shell, _, _| match &shell.picking.shown {
            Some(PickEvent::Show { info, fresh, .. }) => (info.clone(), fresh.clone()),
            _ => (None, None),
        })
    }

    async fn place_fold(&mut self) {
        let base = self.draft();
        let before = self.selection();
        let bar = Object::instance(ObjectKind::StatusBar, BAR);
        self.with(|shell, _, cx| shell.end_pick(cx));

        // A Place folds the column to one line that says what is placed and what to click, in the
        // `info` of the Theme; nothing else of the column is drawn, and `Cancel` ends it.
        let clicked = self.place_row(bar.clone(), "cpu").await;
        self.settle().await;
        let line = self.with(|shell, _, _| shell.fold_line());
        let (info, fresh) = self.shown_look();
        let folded = self.folded();
        self.check(
            "place-fold: a click on a row folds the column to `Placing …  · Click a zone`",
            clicked.is_some()
                && folded
                && line.as_ref().is_some_and(|(what, hint)| {
                    what.starts_with("Placing ") && *hint == "Click a zone"
                })
                && info.as_deref().is_some_and(is_valid_accent)
                && fresh.is_none(),
            format!("{line:?}, info {info:?}, folded {folded}"),
        );

        // The arrows walk the zones like Tab, and the focus stays in Carve.
        let mut walked = Vec::new();
        for key in ["right", "down", "left"] {
            self.press(key);
            self.settle().await;
            walked.push(self.shown_zones().1);
        }
        let ok = walked.iter().map(|hot| hot.as_deref()).collect::<Vec<_>>()
            == [Some("bar.end"), Some("bar.start"), Some("bar.end")];
        let focus = self.with(|shell, window, _| shell.root_focus.is_focused(window));
        let still = self.placing();
        self.check(
            "place-fold: the arrows walk the zones and Carve keeps the focus",
            ok && focus && still,
            format!("{walked:?}, focus {focus}"),
        );

        // A right click on the desktop, told as `cancel`, ends the Place with nothing written.
        self.event(&PickEvent::Cancel);
        self.settle().await;
        let (folded, unchanged) = (self.folded(), self.draft() == base);
        let done = !self.placing() && !self.pick_active();
        self.check(
            "place-fold: a right click ends the Place, the column unfolds and nothing is written",
            done && !folded && unchanged,
            format!("folded {folded}"),
        );

        // `Cancel` of the line does the same.
        self.place_row(bar.clone(), "cpu").await;
        self.settle().await;
        self.with(|shell, _, cx| shell.end_placing(cx));
        self.settle().await;
        let (folded, unchanged) = (self.folded(), self.draft() == base);
        let done = !self.placing() && !self.pick_active();
        self.check(
            "place-fold: Cancel ends the Place and unfolds the column",
            done && !folded && unchanged,
            "",
        );

        // The click: the module appears, its outline is told once, Carve opens on its Options.
        self.with(|shell, _, cx| toggle_pick_here(shell, cx));
        self.place_row(bar.clone(), "cpu").await;
        self.settle().await;
        self.event(&PickEvent::Placed {
            surface: BAR.into(),
            to: DropTarget {
                node: "bar.end".into(),
                instance: Some(BAR.into()),
                index: 0,
            },
        });
        let (_, fresh) = self.shown_look();
        let selected = self.selection();
        self.check(
            "place-fold: the module just placed is told to play its outline, and Carve opens on its page",
            fresh.as_ref().is_some_and(|fresh| fresh.node.starts_with("modules.") && fresh.instance.as_deref() == Some("2:0"))
                && matches!(selected.object(), Object::Module { zone: Zone::End, index: 0, .. })
                && selected.part().is_none(),
            format!("{fresh:?}, {:?}", selected.object()),
        );
        self.settle().await;
        let (_, fresh) = self.shown_look();
        let folded = self.folded();
        self.check(
            "place-fold: and told only once",
            fresh.is_none() && !folded,
            format!("{fresh:?}"),
        );
        self.restore(&base);

        // With Pick off, a module added at once still plays its outline, in a `Show` of its own.
        self.with(|shell, _, cx| shell.end_pick(cx));
        self.with(|shell, window, cx| {
            let object = Object::instance(ObjectKind::Dock, "side-dock");
            let selection = Selection::new(object.clone()).with_face(Face::Options);
            shell.pick_select(selection, None, cx);
            open_sheet(shell, object, window, cx);
        });
        self.settle().await;
        // An object with no module takes the first one in the Center at once, without a Place.
        let direct = self.with(|shell, window, cx| {
            let AddPlan::Modules(plan) = shell
                .settings
                .add_plan(shell.carve.selection(), &shell.objects.info)
            else {
                return false;
            };
            let Some(entry) = plan.entries.first() else {
                return false;
            };
            let module_type = entry.module_type.clone();
            shell.opt_place_module(&plan, &module_type, window, cx);
            shell.picking.placing.is_none() && !shell.picking.active
        });
        self.settle().await;
        let center = types(&self.draft(), ObjectKind::Dock, "side-dock", Zone::Center);
        let (_, fresh) = self.shown_look();
        let (folded, told) = (self.folded(), fresh.is_some());
        let selected = self.selection();
        self.check(
            "place-fold: an object with no module takes the first one in the Center at once, and it plays its outline",
            direct
                && center.len() == 1
                && !folded
                && told
                && matches!(selected.object(), Object::Module { zone: Zone::Center, index: 0, .. }),
            format!("{center:?}, folded {folded}, told {told}"),
        );
        self.restore(&base);
        self.with(|shell, _, cx| {
            shell.pick_select(before, None, cx);
            if !shell.picking.active {
                toggle_pick_here(shell, cx);
            }
        });
        self.settle().await;
    }

    // -- 8. Place from the Library and from a module in standby -----------------------------

    /// Every zone the shell was last asked to light: node and object.
    fn shown_targets(&mut self) -> Vec<(String, String)> {
        self.with(|shell, _, _| match &shell.picking.shown {
            Some(PickEvent::Show { targets, .. }) => targets
                .iter()
                .map(|target| {
                    (
                        target.node.clone(),
                        target.instance.clone().unwrap_or_default(),
                    )
                })
                .collect(),
            _ => Vec::new(),
        })
    }

    /// The zone the keyboard stands on, as node and object.
    fn shown_hot(&mut self) -> Option<(String, String)> {
        self.with(|shell, _, _| match &shell.picking.shown {
            Some(PickEvent::Show {
                hot: Some(target), ..
            }) => Some((
                target.node.clone(),
                target.instance.clone().unwrap_or_default(),
            )),
            _ => None,
        })
    }

    /// The panel of the Library over Carve, then `Add` on `module_type`: whether the desktop was asked.
    async fn library_add(&mut self, module_type: &str) -> bool {
        let module_type = module_type.to_owned();
        let asked = self.with(|shell, window, cx| {
            shell.pick_select(Selection::root(), None, cx);
            shell.carve_open_library(cx);
            shell.begin_library_place(&module_type, window, cx)
        });
        self.settle().await;
        asked
    }

    async fn place_more(&mut self) {
        let base = self.draft();
        let before = self.selection();
        self.with(|shell, _, cx| shell.end_pick(cx));
        let objects = [("bar", "top"), ("dock", DOCK), ("dock", "side-dock")];

        // `Add` on a Module type of the Library: the zones of every object that takes it, Status bars
        // first (on whichever screen: the screen of an object does not matter to the shell, which
        // paints the zones in each of its windows); the card takes the panel's place.
        let asked = self.library_add("separator").await;
        let listed = self.shown_targets();
        let expected: Vec<(String, String)> = objects
            .iter()
            .flat_map(|(node, name)| {
                Zone::ALL
                    .into_iter()
                    .map(move |zone| (format!("{node}.{}", zone.key()), (*name).to_owned()))
            })
            .collect();
        let (hot, carry) = (self.shown_hot(), self.shown_zones().2);
        let card = self.with(|shell, window, cx| {
            let t = tokens(cx);
            let _ = shell.carve_library_body(&t, window, cx);
            shell.picking.placing.is_some() && shell.carve.library && shell.picking.active
        });
        self.check(
            "place-library: Add lights the zones of every object that takes the module",
            asked
                && listed == expected
                && hot == Some(("bar.center".into(), "top".into()))
                && carry.is_some()
                && card,
            format!("{asked}, {listed:?}, hot {hot:?}, carry {carry:?}, card {card}"),
        );

        // Tab goes on to the next object after the last zone of one.
        let mut walked = Vec::new();
        for _ in 0..2 {
            self.with(|_, window, cx| window.dispatch_action(Box::new(FocusNext), cx));
            self.settle().await;
            walked.push(self.shown_hot());
        }
        self.check(
            "place-library: Tab goes on to the next object after the last zone",
            walked
                == [
                    Some(("bar.end".into(), "top".into())),
                    Some(("dock.start".into(), DOCK.into())),
                ],
            format!("{walked:?}"),
        );

        // Esc takes the Place back and leaves the panel as it was.
        self.with(|_, window, cx| window.dispatch_action(Box::new(Cancel), cx));
        self.settle().await;
        let (placing, panel, pick) = self.with(|shell, _, _| {
            (
                shell.picking.placing.is_some(),
                shell.carve.library,
                shell.picking.active,
            )
        });
        let unchanged = self.draft() == base;
        self.check(
            "place-library: Esc cancels the Place and gives the panel back",
            !placing && panel && !pick && unchanged,
            format!("placing {placing}, panel {panel}, pick {pick}"),
        );

        // The panel going away takes the Place with it.
        self.library_add("separator").await;
        self.with(|shell, _, cx| shell.carve_close_library(cx));
        self.settle().await;
        let (placing, pick) =
            self.with(|shell, _, _| (shell.picking.placing.is_some(), shell.picking.active));
        self.check(
            "place-library: closing the panel ends the Place",
            !placing && !pick,
            "",
        );

        // A click on an object that does not take it, or told after the end, changes nothing.
        self.library_add("separator").await;
        let stray = |surface: &str| PickEvent::Placed {
            surface: surface.into(),
            to: DropTarget {
                node: "bar.start".into(),
                instance: Some(surface.into()),
                index: 0,
            },
        };
        self.event(&stray("elsewhere"));
        let (kept, unchanged) = (self.placing(), self.draft() == base);
        self.check(
            "place-library: a click on an object that is not a target changes nothing",
            kept && unchanged,
            "",
        );

        // A click on a zone of another object: it lands there, the toast names the object, the panel
        // is put away and the module is selected on its Options.
        let toasts = self.toasts().len();
        self.event(&PickEvent::Placed {
            surface: "side-dock".into(),
            to: DropTarget {
                node: "dock.end".into(),
                instance: Some("side-dock".into()),
                index: 0,
            },
        });
        let end = types(&self.draft(), ObjectKind::Dock, "side-dock", Zone::End);
        let sentence = self.toasts().last().cloned().unwrap_or_default();
        let told = self.toasts().len() == toasts + 1;
        let selected = self.selection();
        let (placing, panel, pick) = self.with(|shell, _, _| {
            (
                shell.picking.placing.is_some(),
                shell.carve.library,
                shell.picking.active,
            )
        });
        self.check(
            "place-library: a click on a zone of another object puts the module there and says where",
            end == ["separator"]
                && told
                && sentence.contains("added to the End zone of side-dock")
                && !placing
                && !panel
                && !pick
                && selected.part().is_none()
                && matches!(
                    selected.object(),
                    Object::Module { kind: ObjectKind::Dock, instance, zone: Zone::End, index: 0, .. }
                        if instance == "side-dock"
                ),
            format!("{end:?}, {sentence}, {:?}", selected.object()),
        );
        let pressed = self.press_undo();
        let (restored, back) = (self.draft() == base, self.selection());
        self.check(
            "place-library: Undo gives the draft and the selection back",
            pressed && restored && back.object() == &Object::Root,
            format!("pressed {pressed}"),
        );
        self.restore(&base);

        // The button is grey, for two reasons, and nothing starts.
        let (every, none, asked) = self.with(|shell, window, cx| {
            shell.settings.config_mut().set_draft(json!({ "surface": [
                { "type": "bar", "name": "top", "start": [], "center": ["active_window"], "end": [] }
            ]}));
            let every = shell.library_add("active_window");
            shell
                .settings
                .config_mut()
                .set_draft(json!({ "surface": [] }));
            let none = shell.library_add("cpu");
            let asked = shell.begin_library_place("cpu", window, cx);
            (every, none, asked || shell.picking.placing.is_some())
        });
        self.check(
            "place-library: the button is grey with its reason when there is nowhere to put the module",
            every == Err("Every Dock and Bar already has it.")
                && none == Err("No Dock or Bar to put it on.")
                && !asked,
            format!("{every:?}, {none:?}"),
        );
        self.restore(&base);

        // `Place` on the banner of a module in standby: the zones of its own object, the keyboard on
        // its own zone, and the click moves it and shows it again.
        let cpu = Object::module(ObjectKind::StatusBar, BAR, Zone::End, 0, "cpu");
        self.with(|shell, _, cx| {
            shell.settings.config_mut().edit(|config| {
                objects::set_module_standby(config, ObjectKind::StatusBar, BAR, Zone::End, 0, true);
            });
            shell.changed(cx);
            let selection = Selection::new(cpu.clone()).with_face(Face::Options);
            shell.pick_select(selection, None, cx);
        });
        let held = self.draft();
        self.settle().await;
        let banner = self.with(|shell, window, cx| {
            let t = tokens(cx);
            shell.opt_standby_banner(&t, &cpu, cx).is_some() && {
                shell.opt_place_standby(cpu.clone(), window, cx);
                true
            }
        });
        self.settle().await;
        let (listed, hot, sheet) = (
            self.shown_targets(),
            self.shown_hot(),
            self.with(|shell, _, _| shell.carve.options.add.is_some()),
        );
        let placing = self.placing();
        self.check(
            "place-standby: Place… lights the zones of its own object, on the zone it is in",
            banner
                && placing
                && !sheet
                && listed
                    == Zone::ALL
                        .map(|zone| (format!("bar.{}", zone.key()), BAR.to_owned()))
                        .to_vec()
                && hot == Some(("bar.end".into(), BAR.into())),
            format!("{banner}, {listed:?}, hot {hot:?}, sheet {sheet}"),
        );
        self.event(&PickEvent::Placed {
            surface: BAR.into(),
            to: DropTarget {
                node: "bar.start".into(),
                instance: Some(BAR.into()),
                index: 0,
            },
        });
        let moved =
            objects::occurrence_at(&self.draft(), ObjectKind::StatusBar, BAR, Zone::Start, 0);
        let sentence = self.toasts().last().cloned().unwrap_or_default();
        let selected = self.selection();
        let (done, sheet) = (
            !self.placing() && !self.pick_active(),
            self.with(|shell, _, _| shell.carve.options.add.is_some()),
        );
        self.check(
            "place-standby: the click moves it to the zone and shows it again",
            moved.is_some_and(|moved| moved.module_type == "cpu" && !moved.standby())
                && sentence.to_lowercase().contains("cpu")
                && sentence.contains("moved to the Start zone")
                && !sentence.contains(" of Bar")
                && done
                && !sheet
                && matches!(
                    selected.object(),
                    Object::Module {
                        zone: Zone::Start,
                        index: 0,
                        ..
                    }
                ),
            format!("{sentence}, {:?}", selected.object()),
        );
        let pressed = self.press_undo();
        let again = objects::occurrence_at(&self.draft(), ObjectKind::StatusBar, BAR, Zone::End, 0);
        let kept = self.draft() == held;
        self.check(
            "place-standby: Undo puts it back in standby where it was",
            pressed && kept && again.is_some_and(|again| again.standby()),
            format!("pressed {pressed}"),
        );

        // Enter on the zone it is in is the way back where it was.
        self.with(|shell, window, cx| {
            let selection = Selection::new(cpu.clone()).with_face(Face::Options);
            shell.pick_select(selection, None, cx);
            shell.opt_place_standby(cpu.clone(), window, cx);
        });
        self.settle().await;
        self.press("enter");
        self.settle().await;
        let back = objects::occurrence_at(&self.draft(), ObjectKind::StatusBar, BAR, Zone::End, 0);
        let sentence = self.toasts().last().cloned().unwrap_or_default();
        let placing = self.placing();
        self.check(
            "place-standby: Enter on its own zone brings it back on the bar",
            back.is_some_and(|back| back.module_type == "cpu" && !back.standby())
                && sentence.contains("turned on")
                && !placing,
            sentence,
        );

        // Esc, and the other ways out, give the face back and leave it in standby.
        self.restore(&held);
        for how in ["escape", "cancel"] {
            self.with(|shell, window, cx| {
                let selection = Selection::new(cpu.clone()).with_face(Face::Options);
                shell.pick_select(selection, None, cx);
                shell.opt_place_standby(cpu.clone(), window, cx);
            });
            self.settle().await;
            match how {
                "escape" => {
                    self.with(|_, window, cx| window.dispatch_action(Box::new(Cancel), cx));
                }
                _ => self.with(|shell, _, cx| shell.end_place(cx)),
            }
            self.settle().await;
            let (placing, pick, sheet) = self.with(|shell, _, _| {
                (
                    shell.picking.placing.is_some(),
                    shell.picking.active,
                    shell.carve.options.add.is_some(),
                )
            });
            let kept = self.draft() == held;
            self.check(
                &format!("place-standby: {how} gives the face back, still in standby"),
                !placing && !pick && !sheet && kept,
                format!("placing {placing}, pick {pick}, sheet {sheet}"),
            );
        }

        // Esc by hotkey takes the Place first and Pick after it, as in the window.
        let (visible, first, second) = self.with(|shell, window, cx| {
            toggle_pick_here(shell, cx);
            let selection = Selection::new(cpu.clone()).with_face(Face::Options);
            shell.pick_select(selection, None, cx);
            shell.opt_place_standby(cpu.clone(), window, cx);
            shell.on_control(Event::Escape, cx);
            let first = (shell.picking.placing.is_some(), shell.picking.active);
            shell.on_control(Event::Escape, cx);
            (shell.frame.is_visible(), first, shell.picking.active)
        });
        self.check(
            "esc by hotkey: the Place first, then Pick",
            !visible || (first == (false, true) && !second),
            format!("window visible {visible}, after the first {first:?}, Pick after the second {second}"),
        );
        self.restore(&base);

        // Back as the other phases expect it: Pick on, the selection and the draft as they were.
        self.with(|shell, _, cx| {
            shell.carve.library = false;
            shell.pick_select(before, None, cx);
            if !shell.picking.active {
                toggle_pick_here(shell, cx);
            }
        });
        self.settle().await;
    }

    // -- 8b. The one Add sheet --------------------------------------------------------

    /// Opens the root's sheet (`Objects` › `+`), the way a user finds it.
    async fn open_root_sheet(&mut self) {
        self.with(|shell, window, cx| {
            shell.pick_select(Selection::root(), None, cx);
            shell.opt_open_add(Object::Root, window, cx);
        });
        // The sheet takes the keyboard on its next frame.
        self.settle().await;
    }

    /// Types `text` in the search of the sheet and puts the keyboard there.
    async fn search_for(&mut self, text: &str) {
        let text = text.to_owned();
        self.with(|shell, window, cx| {
            if let Some(search) = shell.carve.options.search.clone() {
                search.update(cx, |input, cx| input.set_value_at_start(&text, cx));
                search.read(cx).focus(window);
            }
        });
        self.settle().await;
    }

    /// The module whose detail the sheet shows.
    fn detail(&mut self) -> Option<String> {
        self.with(|shell, _, _| shell.carve.options.add_detail.clone())
    }

    fn sheet_open(&mut self) -> bool {
        self.with(|shell, _, _| shell.carve.options.add.is_some())
    }

    async fn one_sheet(&mut self) {
        let base = self.draft();
        let before = self.selection();
        self.with(|shell, _, cx| shell.end_pick(cx));

        // The popup opens on its search. A module is added through its detail: `Enter` in the
        // search opens the detail of the first module kept, and `Esc` takes back one step at a time,
        // the detail then the popup.
        self.open_root_sheet().await;
        self.press("enter");
        self.settle().await;
        let (detail, sheet, placing) = (self.detail(), self.sheet_open(), self.placing());
        self.check(
            "add-sheet: Enter in the search opens the detail of the first module kept",
            detail.is_some() && sheet && !placing,
            format!("{detail:?}, sheet {sheet}, placing {placing}"),
        );
        self.with(|_, window, cx| window.dispatch_action(Box::new(Cancel), cx));
        self.settle().await;
        let (detail, sheet, unchanged) = (self.detail(), self.sheet_open(), self.draft() == base);
        self.check(
            "add-sheet: Esc goes back from the detail to the list",
            detail.is_none() && sheet && unchanged,
            format!("{detail:?}, sheet {sheet}"),
        );
        self.with(|_, window, cx| window.dispatch_action(Box::new(Cancel), cx));
        self.settle().await;
        let sheet = self.sheet_open();
        self.check("add-sheet: a second Esc closes the sheet", !sheet, "");

        // `Down` leaves the search for the first row, and `Enter` there opens its detail.
        self.open_root_sheet().await;
        self.press("down");
        self.press("enter");
        self.settle().await;
        let detail = self.detail();
        self.check(
            "add-sheet: Down from the search walks to the first row, Enter opens its detail",
            detail.is_some(),
            format!("{detail:?}"),
        );
        self.with(|shell, _, cx| shell.opt_close_add(cx));

        // A search that keeps one module: `Enter` opens its detail with the keyboard on `Place on …`,
        // and `Enter` again puts the module at the end of the zone proposed. Its page opens, and
        // `Undo` gives the draft back.
        self.open_root_sheet().await;
        self.search_for("separator").await;
        self.press("enter");
        self.settle().await;
        let detail = self.detail();
        self.check(
            "add-sheet: Enter on a search that keeps one module opens its detail",
            detail.as_deref() == Some("separator"),
            format!("{detail:?}"),
        );
        self.press("enter");
        self.settle().await;
        let selected = self.selection();
        let (added, placing) = (self.draft() != base, self.placing());
        self.check(
            "add-sheet: Enter on Place on puts the module there and opens its page",
            added
                && !placing
                && selected.part().is_none()
                && matches!(
                    selected.object(),
                    Object::Module { module_type, .. } if module_type == "separator"
                ),
            format!("added {added}, {:?}", selected.object()),
        );
        let pressed = self.press_undo();
        let restored = self.draft() == base;
        self.check(
            "add-sheet: Undo gives the draft back",
            pressed && restored,
            format!("pressed {pressed}"),
        );
        self.with(|shell, _, cx| shell.opt_close_add(cx));
        self.restore(&base);

        // The search narrows the list; `Enter` on a search that keeps nothing starts nothing.
        self.open_root_sheet().await;
        self.search_for("zzzz-no-such-module").await;
        self.press("enter");
        self.settle().await;
        let (placing, object, sheet) = (
            self.placing(),
            self.with(|shell, _, _| shell.picking.placing_object.is_some()),
            self.sheet_open(),
        );
        self.check(
            "add-sheet: a search that keeps nothing starts nothing",
            !placing && !object && sheet,
            "",
        );
        self.with(|shell, _, cx| shell.opt_close_add(cx));

        // A module in standby is a row of the root's sheet: the Place offers the zones of its own
        // object, and the click brings it back there.
        let cpu = Object::module(ObjectKind::StatusBar, BAR, Zone::End, 0, "cpu");
        self.with(|shell, _, cx| {
            shell.settings.config_mut().edit(|config| {
                objects::set_module_standby(config, ObjectKind::StatusBar, BAR, Zone::End, 0, true);
            });
            shell.changed(cx);
        });
        let held = self.draft();
        self.open_root_sheet().await;
        self.search_for("cpu").await;
        // The standby is drawn before the list: `Down` from the search reaches it, and `Enter` opens
        // its page, where it is shown again or placed.
        self.press("down");
        self.press("enter");
        self.settle().await;
        let selected = self.selection();
        self.check(
            "add-sheet: the standby is drawn before the list: Down from the search walks to it, Enter opens its page",
            selected.object() == &cpu,
            format!("{:?}", selected.object()),
        );
        let (rows, standby) = self.with(|shell, _, _| {
            let sheet = crate::carve::options::add::Sheet::of(&shell.settings, &Object::Root);
            let kept = sheet.kept("cpu");
            (
                kept.modules.len(),
                kept.held
                    .iter()
                    .map(|held| held.object.clone())
                    .collect::<Vec<_>>(),
            )
        });
        self.check(
            "add-sheet: the standby of every object is listed with the name of its object",
            rows == 1 && standby == ["Bar top"],
            format!("{rows}, {standby:?}"),
        );
        // Back on the root, its sheet open: the page of the module took their place.
        self.open_root_sheet().await;
        self.with(|shell, window, cx| {
            shell.opt_add_choose(&Object::Root, Choice::Held(cpu.clone()), window, cx);
        });
        self.settle().await;
        let (listed, hot, placing) = (self.shown_targets(), self.shown_hot(), self.placing());
        self.check(
            "add-sheet: a row in standby lights the zones of its own object, on the zone it is in",
            placing
                && listed
                    == Zone::ALL
                        .map(|zone| (format!("bar.{}", zone.key()), BAR.to_owned()))
                        .to_vec()
                && hot == Some(("bar.end".into(), BAR.into())),
            format!("{placing}, {listed:?}, hot {hot:?}"),
        );
        self.event(&PickEvent::Placed {
            surface: BAR.into(),
            to: DropTarget {
                node: "bar.start".into(),
                instance: Some(BAR.into()),
                index: 0,
            },
        });
        let moved =
            objects::occurrence_at(&self.draft(), ObjectKind::StatusBar, BAR, Zone::Start, 0);
        let selected = self.selection();
        let (placing, sheet) = (self.placing(), self.sheet_open());
        self.check(
            "add-sheet: the click shows it again on that zone, the sheet gone, its page open",
            moved.is_some_and(|moved| moved.module_type == "cpu" && !moved.standby())
                && !placing
                && !sheet
                && selected.part().is_none()
                && matches!(
                    selected.object(),
                    Object::Module {
                        zone: Zone::Start,
                        index: 0,
                        ..
                    }
                ),
            format!("{:?}", selected.object()),
        );
        self.restore(&held);

        // An object's own sheet lists its standby too; `Esc` gives the sheet back, still in standby.
        let bar = Object::instance(ObjectKind::StatusBar, BAR);
        let own = self.with(|shell, _, _| {
            let sheet = crate::carve::options::add::Sheet::of(&shell.settings, &bar);
            (
                sheet.plan.is_some(),
                sheet
                    .held
                    .iter()
                    .map(|held| held.module.clone())
                    .collect::<Vec<_>>(),
            )
        });
        self.check(
            "add-sheet: an object's sheet is its own, with its own standby",
            own == (true, vec![cpu.clone()]),
            format!("{own:?}"),
        );
        self.with(|shell, window, cx| {
            shell.pick_select(
                Selection::new(bar.clone()).with_face(Face::Options),
                None,
                cx,
            );
            open_sheet(shell, bar.clone(), window, cx);
        });
        // The search takes the keyboard on the next frame; a click on a row comes after it.
        self.settle().await;
        self.with(|shell, window, cx| {
            shell.opt_add_choose(&bar, Choice::Held(cpu.clone()), window, cx);
        });
        self.settle().await;
        let (placing, sheet) = (self.placing(), self.sheet_open());
        self.with(|_, window, cx| window.dispatch_action(Box::new(Cancel), cx));
        self.settle().await;
        let (after, still, kept) = (self.placing(), self.sheet_open(), self.draft() == held);
        self.check(
            "add-sheet: from an object's sheet, Esc ends the Place and gives the sheet back",
            placing && sheet && !after && still && kept,
            format!("placing {placing}, sheet {sheet}, then {after}/{still}, kept {kept}"),
        );
        self.with(|shell, _, cx| shell.opt_close_add(cx));
        self.restore(&base);

        // Back as the other phases expect it: Pick on, the selection and the draft as they were.
        self.with(|shell, _, cx| {
            shell.pick_select(before, None, cx);
            if !shell.picking.active {
                toggle_pick_here(shell, cx);
            }
        });
        self.settle().await;
    }

    // -- 9. A new object ---------------------------------------------------------------------

    /// The `Layer` the shell was last told: what it names, its places as `(monitor, side, taken)`, how
    /// many footprints of the draft it holds, and the lit place.
    fn told_layer(&mut self) -> Option<Told> {
        self.with(|shell, _, _| match &shell.layer.told {
            Some(PickEvent::Layer {
                name,
                places,
                drafts,
                hot,
                ..
            }) => Some((
                name.clone(),
                places
                    .iter()
                    .map(|place| (place.monitor.clone(), place.edge, place.taken))
                    .collect(),
                drafts.len(),
                *hot,
            )),
            _ => None,
        })
    }

    /// Starts the Place of a new object of `kind`, as the row of the `Add` sheet does.
    async fn begin_object(&mut self, kind: ObjectKind) -> bool {
        let began = self.with(|shell, window, cx| shell.begin_place_object(kind, window, cx));
        // The first frame tells the shell, after `Start`.
        self.settle().await;
        began
    }

    fn placing_object(&mut self) -> bool {
        self.with(|shell, _, _| shell.picking.placing_object.is_some())
    }

    fn folded(&mut self) -> bool {
        self.with(|shell, _, _| shell.layer.folded)
    }

    fn docks(&mut self) -> Vec<String> {
        let draft = self.draft();
        loof_settings_model::nav::object_instances(&draft, ObjectKind::Dock)
    }

    async fn edges(&mut self) {
        let base = self.draft();
        let before = self.selection();
        let key = |side: Side| format!("{side:?}").to_lowercase();

        // Pick off: the row of the sheet lights it, folds the column to its line and tells the shell
        // every edge of the draft and of the saved configuration, the occupied ones refused.
        self.with(|shell, _, cx| shell.end_pick(cx));
        let wanted = self.with(|shell, _, _| {
            shell
                .settings
                .edge_places(ObjectKind::Dock, &shell.objects.info)
        });
        let began = self.begin_object(ObjectKind::Dock).await;
        let told = self.told_layer();
        let (placing, lit, folded) = (self.placing_object(), self.pick_active(), self.folded());
        let told_places: Vec<(String, String, bool)> = told
            .iter()
            .flat_map(|(_, places, _, _)| {
                places
                    .iter()
                    .map(|(monitor, side, taken)| (monitor.clone(), key(*side), *taken))
            })
            .collect();
        let wanted_places: Vec<(String, String, bool)> = wanted
            .iter()
            .map(|place| {
                (
                    place.monitor.clone(),
                    place.edge.key().to_owned(),
                    !place.is_free(),
                )
            })
            .collect();
        self.check(
            "edges: a new object lights Pick, folds the column and tells the shell every edge",
            began
                && placing
                && lit
                && folded
                && !wanted_places.is_empty()
                && wanted_places.iter().any(|(_, _, taken)| *taken)
                && wanted_places.iter().any(|(_, _, taken)| !*taken)
                && told_places == wanted_places
                && told.as_ref().is_some_and(|(name, _, drafts, hot)| {
                    name == "Dock" && *drafts == 0 && hot.is_none()
                }),
            format!(
                "{told:?} against {wanted_places:?}, placing {placing}, Pick {lit}, folded {folded}"
            ),
        );
        let free: Vec<usize> = wanted
            .iter()
            .enumerate()
            .filter(|(_, place)| place.is_free())
            .map(|(index, _)| index)
            .collect();
        let taken = wanted.iter().position(|place| !place.is_free());

        // The keyboard walks the free edges alone, wrapping, and lights the one it stands on.
        let tab = |run: &mut Self, delta: isize| {
            run.with(|shell, _, cx| shell.place_object_step(delta, cx));
        };
        let mut walked = Vec::new();
        for delta in [1, 1, -1] {
            tab(self, delta);
            self.settle().await;
            walked.push(self.told_layer().and_then(|(_, _, _, hot)| hot));
        }
        let back = free.len() < 2 || walked[2] == Some(free[0]);
        self.check(
            "edges: the arrows walk the free edges, never an occupied one",
            walked[0] == free.first().copied()
                && walked.iter().flatten().all(|hot| free.contains(hot))
                && back,
            format!("walked {walked:?}, free {free:?}"),
        );

        // A click on an occupied edge does nothing; the Place goes on.
        let docks = self.docks();
        if let Some(index) = taken {
            let place = &wanted[index];
            self.event(&PickEvent::EdgePlaced {
                kind: "dock".into(),
                monitor: place.monitor.clone(),
                edge: crate::pick::side_of(place.edge),
            });
            self.settle().await;
        }
        let (same, still) = (self.docks() == docks, self.placing_object());
        self.check(
            "edges: an occupied edge refuses the object and the Place goes on",
            same && still && taken.is_some(),
            format!("{same}, placing {still}"),
        );

        // A click on a free edge puts the object there: the draft, the selection on its Options, the
        // column unfolded, Pick back off, and the footprint kept by the layer until Save or Discard.
        let target = &wanted[free[0]];
        let (monitor, side) = (target.monitor.clone(), crate::pick::side_of(target.edge));
        self.event(&PickEvent::EdgePlaced {
            kind: "dock".into(),
            monitor: monitor.clone(),
            edge: side,
        });
        self.settle().await;
        let after = self.docks();
        let added = after.iter().find(|name| !docks.contains(name)).cloned();
        let sitting = added.clone().and_then(|name| {
            let draft = self.draft();
            let instance = objects::find_instance(&draft, ObjectKind::Dock, &name)?;
            Some((
                instance["monitor"].as_str()?.to_owned(),
                instance["edge"].as_str()?.to_owned(),
            ))
        });
        let selected = self.selection();
        let (placing, folded, lit) = (self.placing_object(), self.folded(), self.pick_active());
        let told = self.told_layer();
        self.check(
            "edges: a click on a free edge writes the object, opens its page, ends the Place and Pick",
            after.len() == docks.len() + 1
                && sitting == Some((monitor.clone(), key(side)))
                && added.as_ref().is_some_and(|name| {
                    matches!(selected.object(), Object::Instance { name: selected, .. } if selected == name)
                })
                && selected.part().is_none()
                && !placing
                && !folded
                && !lit,
            format!("{added:?} on {sitting:?}, placing {placing}, folded {folded}, Pick {lit}"),
        );
        self.check(
            "edges: the layer keeps the footprint of the new object and no place",
            told.as_ref().is_some_and(|(_, places, drafts, hot)| {
                places.is_empty() && *drafts == 1 && hot.is_none()
            }),
            format!("{told:?}"),
        );

        // A click told after that, when the Place has ended, is no object.
        self.event(&PickEvent::EdgePlaced {
            kind: "dock".into(),
            monitor: monitor.clone(),
            edge: side,
        });
        let again = self.docks();
        self.check(
            "edges: a click told after the Place ended changes nothing",
            again == after,
            format!("{again:?}"),
        );

        // Discard takes the footprint away.
        self.restore(&base);
        self.settle().await;
        let told = self.told_layer();
        self.check(
            "edges: Discard empties the layer",
            told.as_ref()
                .is_some_and(|(_, places, drafts, _)| places.is_empty() && *drafts == 0),
            format!("{told:?}"),
        );

        // `Enter` puts the object on the free edge the keyboard stands on; nothing is written if it
        // stands on none.
        self.begin_object(ObjectKind::Dock).await;
        let docks = self.docks();
        self.with(|shell, _, cx| shell.place_object_here(cx));
        let nowhere = self.draft() == base && self.placing_object();
        self.with(|shell, _, cx| shell.place_object_step(1, cx));
        self.with(|shell, _, cx| shell.place_object_here(cx));
        self.settle().await;
        let (placing, after) = (self.placing_object(), self.docks());
        let selected = self.selection();
        self.check(
            "edges: Enter puts the object where the keyboard stands, and nowhere otherwise",
            nowhere
                && !placing
                && after.len() == docks.len() + 1
                && matches!(
                    selected.object(),
                    Object::Instance {
                        kind: ObjectKind::Dock,
                        ..
                    }
                ),
            format!("nowhere {nowhere}, placing {placing}, {after:?} against {docks:?}"),
        );
        self.restore(&base);

        // The right click on the layer, `Cancel` and `Esc` end the Place and write nothing.
        for how in ["right click", "cancel", "escape"] {
            self.begin_object(ObjectKind::Dock).await;
            match how {
                "right click" => self.event(&PickEvent::Cancel),
                "cancel" => self.with(|shell, _, cx| shell.end_object_place(cx)),
                _ => {
                    self.with(|shell, window, _| window.focus(&shell.root_focus));
                    self.with(|_, window, cx| window.dispatch_action(Box::new(Cancel), cx));
                }
            }
            self.settle().await;
            let (placing, lit, folded) = (self.placing_object(), self.pick_active(), self.folded());
            let told = self.told_layer();
            let written = self.draft() != base;
            self.check(
                &format!("edges: {how} ends the Place, writes nothing and gives Pick back"),
                !placing
                    && !lit
                    && !folded
                    && !written
                    && told
                        .as_ref()
                        .is_some_and(|(_, places, drafts, _)| places.is_empty() && *drafts == 0),
                format!("placing {placing}, Pick {lit}, folded {folded}, {told:?}"),
            );
        }

        // Pick already on stays on when the Place ends, and `Esc` takes back one thing at a time.
        self.with(|shell, _, cx| toggle_pick_here(shell, cx));
        self.begin_object(ObjectKind::Dock).await;
        let was_on = self.with(|shell, _, _| {
            shell
                .picking
                .placing_object
                .as_ref()
                .is_some_and(|placing| placing.pick_was_on)
        });
        self.with(|shell, window, _| window.focus(&shell.root_focus));
        self.with(|_, window, cx| window.dispatch_action(Box::new(Cancel), cx));
        self.settle().await;
        let (placing, lit) = (self.placing_object(), self.pick_active());
        self.check(
            "edges: Esc ends the Place only when Pick was on before",
            was_on && !placing && lit,
            format!("was on {was_on}, placing {placing}, Pick {lit}"),
        );

        // A Bar is placed on the desktop like a Dock (the sheet of the column adds it on an edge
        // chosen in the window: the Place stays the gesture of the desktop).
        let kind = self.with(|shell, window, cx| {
            shell.begin_place_object(ObjectKind::StatusBar, window, cx);
            shell
                .picking
                .placing_object
                .as_ref()
                .map(|placing| placing.kind)
        });
        self.check(
            "edges: a Bar is placed like a Dock",
            kind == Some(ObjectKind::StatusBar),
            format!("{kind:?}"),
        );
        self.with(|shell, _, cx| shell.end_object_place(cx));

        // Pick ending ends the Place with it.
        self.begin_object(ObjectKind::Dock).await;
        self.with(|shell, _, cx| shell.end_pick(cx));
        self.settle().await;
        let (placing, folded) = (self.placing_object(), self.folded());
        self.check(
            "edges: Pick ending ends the Place and unfolds the column",
            !placing && !folded,
            format!("placing {placing}, folded {folded}"),
        );

        // Carve that is not the compact editor has no desktop to ask.
        let form = self.form;
        let lit = self.with(|shell, window, cx| {
            page_away(shell, form);
            let began = shell.begin_place_object(ObjectKind::Dock, window, cx);
            let lit = (
                began,
                shell.picking.placing_object.is_some(),
                shell.picking.active,
            );
            page_back(shell, form);
            lit
        });
        self.check(
            "edges: an editor that is not compact places nothing",
            lit == (false, false, false),
            format!("{lit:?}"),
        );

        // Back as the other phases expect it: Pick on, the selection and the draft as they were.
        self.restore(&base);
        self.with(|shell, _, cx| {
            shell.pick_select(before, None, cx);
            if !shell.picking.active {
                toggle_pick_here(shell, cx);
            }
        });
        self.settle().await;
    }

    // -- 6. The end -------------------------------------------------------------------------

    async fn ending(&mut self) {
        // Drafts exist: if Esc reached the Carve handler, it would open the recap to leave.
        self.event(&PickEvent::Drop {
            surface: BAR.into(),
            from: bar_module("ram", "2:1"),
            to: zone("bar.start", BAR, 0),
            to_surface: None,
            outside: false,
            standby: false,
        });
        self.with(|shell, window, _| window.focus(&shell.root_focus));
        self.settle().await;
        self.with(|_, window, cx| window.dispatch_action(Box::new(Cancel), cx));
        self.settle().await;
        let (active, recap_open, mode) =
            self.with(|shell, _, _| (shell.picking.active, shell.changes_open, shell.mode));
        self.check(
            "esc: ends Pick before it leaves Carve",
            !active && !recap_open && mode == self.form,
            format!("active {active}, recap open {recap_open}"),
        );

        // Pick again, then the editor stops being Carve under it.
        self.with(|shell, window, cx| {
            window.focus(&shell.root_focus);
            toggle_pick_here(shell, cx);
        });
        self.settle().await;
        let hover = PickEvent::Hover {
            surface: BAR.into(),
            chain: bar_module("cpu", "2:0"),
        };
        let form = self.form;
        let ended = self.with(|shell, _, cx| {
            page_away(shell, form);
            shell.adopt_pick_event(&hover.to_payload(), cx);
            page_back(shell, form);
            !shell.picking.active
        });
        self.check(
            "end: an editor that is not Carve any more ends Pick",
            ended,
            "",
        );
        let started = self.with(|shell, _, cx| {
            page_away(shell, form);
            toggle_pick_here(shell, cx);
            page_back(shell, form);
            shell.picking.active
        });
        self.check("start: Pick does not start outside Carve", !started, "");

        // Leaving Carve ends Pick, by whichever way it is left: the drafts keep the recap sheet
        // open, not Pick.
        self.with(|shell, window, cx| {
            window.focus(&shell.root_focus);
            toggle_pick_here(shell, cx);
        });
        self.settle().await;
        if self.form == Mode::Compact {
            let (active, recap_open) = self.with(|shell, _, cx| {
                shell.leave_carve(cx);
                (shell.picking.active, shell.changes_open)
            });
            self.check(
                "leave: leaving Carve ends Pick",
                !active && recap_open,
                format!("active {active}, recap open {recap_open}"),
            );
            self.with(|shell, window, cx| shell.close_recap(window, cx));
            self.settle().await;
        } else {
            // The full window is not left by Carve: `leave_carve` does nothing there, and Pick ends
            // with the page (`extended`).
            let (active, shown) = self.with(|shell, _, cx| {
                shell.leave_carve(cx);
                (
                    shell.picking.active,
                    shell.is_extended() && shell.on_carve_page(),
                )
            });
            self.check(
                "leave: the full window is not left, Pick goes on",
                active && shown,
                format!("active {active}, still the page Carve {shown}"),
            );
            self.with(|shell, _, cx| shell.end_pick(cx));
        }

        // `Esc` by hotkey (Carve in the background) while Pick is on ends Pick and nothing else.
        let (visible, active, recap_open) = self.with(|shell, window, cx| {
            window.focus(&shell.root_focus);
            toggle_pick_here(shell, cx);
            let visible = shell.frame.is_visible();
            shell.on_control(Event::Escape, cx);
            (visible, shell.picking.active, shell.changes_open)
        });
        self.check(
            "esc by hotkey: ends Pick only",
            !visible || (!active && !recap_open),
            format!("window visible {visible}, active {active}, recap open {recap_open}"),
        );
    }

    // -- 7. The full window only --------------------------------------------------

    /// What the full window does that the column does not: the Place does not fold it and its line is
    /// the foot's, `Hide editor` is not there, `Esc` by hotkey answers Pick alone, the quiet outline
    /// follows the page and `Compare`, and another page takes everything the editor asked of the
    /// desktop.
    async fn extended(&mut self) {
        self.with(|shell, window, cx| {
            shell.end_pick(cx);
            shell.changes_open = false;
            window.focus(&shell.root_focus);
        });
        self.settle().await;
        let base = self.draft();

        // A Place does not fold the window: the line is the foot's, and nothing moves.
        let rect = self.with(|shell, _, _| shell.frame.rect());
        let began = self.begin_object(ObjectKind::Dock).await;
        let (folded, line, rect_after) =
            self.with(|shell, _, _| (shell.layer.folded, shell.fold_line(), shell.frame.rect()));
        self.check(
            "place: the line goes to the foot and the window is not folded",
            began
                && folded
                && line
                    .as_ref()
                    .is_some_and(|(what, _)| what == "Placing Dock")
                && rect == rect_after,
            format!("began {began}, folded {folded}, {line:?}, {rect:?} then {rect_after:?}"),
        );
        // `Cancel` ends it, as its button does.
        self.with(|shell, _, cx| shell.end_placing(cx));
        self.settle().await;
        let (placing, folded, lit) = (self.placing_object(), self.folded(), self.pick_active());
        self.check(
            "place: Cancel ends it and Pick goes back off",
            !placing && !folded && !lit,
            format!("placing {placing}, folded {folded}, Pick {lit}"),
        );

        // `Hide editor` is not there: nothing hides, Pick goes on.
        self.with(|shell, _, cx| toggle_pick_here(shell, cx));
        let (lit, hidden) = self.with(|shell, _, cx| {
            shell.hide_editor(cx);
            (shell.picking.active, shell.carve.entry.hidden_by_h)
        });
        self.check(
            "hide: the full window has no Hide editor",
            lit && !hidden,
            format!("Pick {lit}, hidden {hidden}"),
        );

        // `Esc` by hotkey answers the full window only for Pick, never to leave Carve.
        use crate::mode::escape_answered;
        let rules = (
            escape_answered(Mode::Full, true, true),
            escape_answered(Mode::Full, true, false),
            escape_answered(Mode::Full, false, true),
            escape_answered(Mode::Compact, true, false),
        );
        self.check(
            "esc by hotkey: the full window answers it for Pick alone",
            rules == (true, false, false, true),
            format!("{rules:?}"),
        );
        self.with(|shell, _, cx| shell.end_pick(cx));

        // The quiet outline: asked with the page, away while `Compare` is held, back on release.
        self.with(|shell, _, cx| {
            shell.obj_add_instance(ObjectKind::Dock, cx);
            shell.carve.entry.swept = false;
            shell.send_entry_sweep(None, cx);
        });
        let shown = self.with(|shell, _, _| shell.carve.entry.quiet_shown());
        let held = self.with(|shell, window, cx| {
            shell.press_compare(window, cx);
            shell.carve.entry.quiet_shown()
        });
        let released = self.with(|shell, _, cx| {
            shell.release_compare(cx);
            shell.carve.entry.quiet_shown()
        });
        self.check(
            "outline: shown with the page, gone while Compare is on, back after",
            (shown, held, released) == (Some(true), Some(false), Some(true)),
            format!("{shown:?}, {held:?}, {released:?}"),
        );

        // Another page of Settings takes the editor's place: the Place and Pick end, the object
        // brought out and the outline go, the window unfolds.
        let brought = PickEvent::Focus {
            target: Self::at("dock", Some(DOCK)),
            accent: None,
            also: Vec::new(),
            release: false,
            strip: false,
        };
        self.with(|shell, _, _| shell.carve.entry.focus_sent = Some(brought));
        self.begin_object(ObjectKind::Dock).await;
        let left = self.with(|shell, _, cx| {
            shell.show_settings_page();
            shell.carve_page_left(cx);
            (
                shell.picking.active,
                shell.picking.placing_object.is_some(),
                shell.layer.folded,
                shell.carve.entry.focus_sent.clone(),
                shell.carve.entry.swept,
                shell.carve.entry.quiet_shown(),
            )
        });
        let released = matches!(left.3, Some(PickEvent::Focus { target: None, .. }));
        self.check(
            "page: another page takes Pick, the Place, the object brought out and the outline",
            !left.0 && !left.1 && !left.2 && released && !left.4 && left.5 == Some(false),
            format!("{left:?}"),
        );
        self.with(|shell, _, _| shell.show_carve_page());
        self.restore(&base);
    }
}
