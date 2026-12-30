//! In-process test of Carve's Look face (`LOOF_SETTINGS_GPUI_CARVE_LOOK_SELFTEST=<report.json>` with
//! `LOOF_SETTINGS_GPUI_OFFLINE=1` and `LOOF_SETTINGS_GPUI_OFFSCREEN=1`), never active without them.
//! It plays the gestures of the face on the shell of the demonstration snapshot (no core, the window
//! is off any screen) and reads the Theme draft back. For the exceptions of the recipe, run it on a
//! Theme that writes values (`LOOF_SETTINGS_GPUI_OFFLINE_THEME=…/daylight.json`); it passes without.
//!
//! 1. the face builds for every kind of selection, and a second frame on the same draft builds
//!    nothing;
//! 2. a decision is open and written from a swatch, then undone (one step);
//! 3. a row is written, says its sentence, is undone;
//! 4. the window of a row: a value not saved yet has `Undo` and no way up; saved, `Make …
//!    use this value` is one step that moves the value up, then undone;
//! 5. the window of a colour set by hand offers to follow again: one step that removes the key,
//!    then undone;
//! 6. `Every value`: a write through its table reaches the draft, the filter narrows it, `Nothing
//!    matches.` says so; a jump (`Go to…`, an old route) to a setting no object holds opens `All
//!    settings` on the place that lists it, with its line selected;
//! 7. `Esc` closes one thing at a time, in the order of the spec, and only then goes up;
//! 8. the object and its layer: a Dock arrives on the generic with `Only main-dock` and
//!    writes nothing; in the layer a gesture writes the layer and leaves the Theme as
//!    it is, and the band, the tab, the row and the sentence say so; `Back to All Docks` and `Edit its
//!    layer`; `Follow` and `Move to` as the window of the row carries them out; the popups (`Geometry is set on each
//!    popup`); a change of Theme says who keeps a layer; and a second rendering of the same draft
//!    builds nothing;
//! 9. the page of an Effect: it opens in the column, its level writes the instance's override and
//!    leaves the common value, and `Esc` goes back where it came from;
//! 10. the colour picker by keyboard alone (what the recipe of the Theme page played): the arrows
//!     open it and choose a Theme colour, written live, `Esc` gives the draft back; the alpha slider
//!     answers `Shift+Left`, `Home` and `End`. The code field is not played here: its Tab stop in the
//!     picker of the Theme colours is not the one the recipe of the Theme page knew;
//!     10b. `Custom` of `Accent color`: Down opens it, an arrow writes the accent live, `Esc`
//!     gives it back without a step, `Enter` (OK) keeps it in one step;
//! 11. the strip of the modules: at the head of an instance's `Look`, none on the page of
//!     a module or of a type, a click on a chip opens the module on `Look` and `‹` comes back to the
//!     instance on `Look`.
//!
//! 12. the window of a row by keyboard: from the window, `Tab` reaches the name of a written
//!     row, `Enter` pins its window, `Esc` closes it and the focus is on the row again; a row that
//!     follows has its window too, with no sign. Steps 4, 5, 8d and 13 read the window of a row
//!     from the model (`Shell::look_window_of_setting`) and press its actions the way a press does
//!     (`Shell::look_window_act`), whether the page draws the row or keeps its part folded.
//! 13. `Reset to what the Theme ships`, last since it makes the Theme of the demonstration a
//!     shipped one: offered by the window of a saved value the Theme does not ship, one step with `As the Theme ships it ·
//!     Undo`, gone once the value is the Theme's, back with `Undo`.
//!
//! The report is rewritten after each step. Nothing is saved, nothing leaves the process: the
//! drafts of the layers are drafts, and the test discards them.

use std::time::Duration;

use gpui::{App, AppContext as _, AsyncApp, Context, Keystroke, Window, WindowHandle};
use loof_gpui_kit::probe;
use loof_settings_model::all_settings::{self, Place};
use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::engine::Values;
use loof_settings_model::history::PagePlace;
use loof_settings_model::inherit_mark::MarkKind;
use loof_settings_model::layer_mode::{Host, ObjectLayer};
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::row_window::{BlockAct, BlockValues};
use loof_settings_model::theme_editor::look::{Chips, DecisionKind, EveryItem, WhyAction};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::{Value, json};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
};

use super::DecisionWrite;
use super::cache::Stamp;
use crate::app::Shell;
use crate::carve::row_window::real::look_row_id;
use crate::frame::Mode;

const OPACITY: &str = "dock.background.grain.opacity";
const BORDER: &str = "dock.frame.border.color";
/// The tint of the Dock: a colour that is live whatever the border width is.
const TINT: &str = "dock.background.color";
const RADIUS: &str = "dock.frame.radius.top-left";
const ACCENT: &str = "palette.primary.500";
const SETTLE: Duration = Duration::from_millis(250);
/// Between two keys: the focus tree of the last paint is the one the next key meets.
const KEY_SETTLE: Duration = Duration::from_millis(80);
/// The Dock of the demonstration the instance steps play on; the demonstration has another one.
const MAIN: &str = "main-dock";
const RESET_KEY: &str = super::demo::RESET_KEY;

pub fn spawn_if_requested(handle: WindowHandle<Shell>, cx: &mut App) {
    let Ok(path) = std::env::var("LOOF_SETTINGS_GPUI_CARVE_LOOK_SELFTEST") else {
        return;
    };
    cx.spawn(async move |cx| {
        let mut run = Run {
            handle,
            cx,
            path,
            steps: Vec::new(),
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
}

/// The value of a setting in the draft of the Theme, as written (`None`: no key).
fn written(shell: &Shell, id: &str) -> Option<String> {
    shell.settings.theme().values().get(id).cloned()
}

/// The Dock, as the recipe opens it.
fn dock(shell: &Shell) -> Selection {
    shell.look_object_selection("dock")
}

/// The page of all the Docks, which writes the Theme for all of them (the parent first). The
/// page of one Dock is another page: a frame gives it the scope `This dock only`, and it
/// writes the layer of that Dock, so a step that writes the Theme across frames stands here.
fn all_docks() -> Selection {
    Selection::new(Object::Type {
        kind: ObjectKind::Dock,
    })
}

/// The Dock `main-dock`, its page for all the Docks (the parent first).
fn main_dock() -> Selection {
    Selection::new(Object::instance(ObjectKind::Dock, MAIN))
}

/// The Dock `main-dock`, its page for this Dock only: in its layer when it has one.
fn main_dock_only() -> Selection {
    main_dock().designated()
}

/// The Dock `main-dock` as an object that can have a layer.
fn main_host() -> Host {
    Host::new(ObjectKind::Dock, MAIN)
}

/// The actions of the window of the row `id` on the page being edited, in the order of its blocks.
fn window_acts(shell: &Shell, id: &str) -> Vec<BlockAct> {
    shell
        .look_window_of_setting(id)
        .into_iter()
        .flat_map(|window| window.blocks)
        .flat_map(|block| block.actions)
        .map(|action| action.act)
        .collect()
}

/// `Make … use this value`: the value goes up to a wider place.
fn is_move(act: &BlockAct) -> bool {
    matches!(act, BlockAct::Why(WhyAction::MoveTo { .. }))
}

/// `Reset to what the Theme ships` as the window offers it on the Flyout's glass grain of the page
/// of the Popups.
fn theme_reset_of(shell: &Shell) -> Option<WhyAction> {
    window_acts(shell, RESET_KEY)
        .into_iter()
        .find_map(|act| match act {
            BlockAct::Why(action @ WhyAction::ResetToTheme { .. }) => Some(action),
            _ => None,
        })
}

fn theme_values(shell: &Shell) -> Values {
    shell.settings.theme().values().clone()
}

/// The funnel of `selection` as the cache builds it, and how many views the cache has built.
fn funnel_of(
    shell: &mut Shell,
    selection: &Selection,
) -> (
    std::rc::Rc<loof_settings_model::theme_editor::look::FunnelView>,
    usize,
) {
    let stamp = Stamp::of(&shell.settings);
    let view = shell.look.cache.funnel(&shell.settings, &stamp, selection);
    (view, shell.look.cache.builds)
}

impl Run<'_> {
    fn with<R>(&mut self, f: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) -> R) -> R {
        self.handle
            .update(self.cx, f)
            .expect("the Settings window is open")
    }

    fn check(&mut self, name: &str, ok: bool, detail: impl Into<String>) {
        let detail = detail.into();
        eprintln!(
            "[carve-look-selftest] {} {name}: {detail}",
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
            super::demo::apply(shell, "carve-look", window, cx);
        });
        self.settle().await;
        self.faces_build();
        self.settle().await;
        self.frame_builds_nothing();
        self.settle().await;
        self.decision();
        self.settle().await;
        self.row();
        self.settle().await;
        self.scope();
        self.settle().await;
        self.why();
        self.settle().await;
        self.instance_arrival();
        self.settle().await;
        self.settle().await;
        self.instance_own_level();
        self.settle().await;
        self.instance_why();
        self.settle().await;
        self.popups();
        self.settle().await;
        self.theme_change();
        self.column().await;
        self.every();
        self.settle().await;
        self.jump().await;
        self.settle().await;
        self.effect();
        self.settle().await;
        self.colour_keyboard().await;
        self.settle().await;
        self.accent_custom().await;
        self.settle().await;
        self.row_window_keyboard().await;
        self.settle().await;
        self.module_slots_chip();
        self.settle().await;
        self.modules_strip();
        self.settle().await;
        self.escape();
        self.settle().await;
        self.history_jumps().await;
        self.settle().await;
        // Last: it makes the Theme of the demonstration a shipped one.
        self.theme_reset();
        self.finish();
    }

    /// Step 14: a link that leads elsewhere leaves the place it was followed from in the
    /// history. `Previous` gives that place back, with the window of the row it was followed from
    /// and what its page stood for, and `Next` follows the link again. Every link that
    /// changes the page or its level has its case here.
    async fn history_jumps(&mut self) {
        use loof_settings_model::carve::Reach;
        use loof_settings_model::nav::ObjectKind;
        use loof_settings_model::object_page::Section;
        use loof_settings_model::options::Scope;
        const OVERLAY_RADIUS: &str = "surfaces.overlay.frame.radius";
        const COMMON_RADIUS: &str = "surfaces.common.frame.radius";
        let home = self.with(|shell, _, _| dock(shell));

        // 14a. `Open in Overlay`: the level of the page, on the row.
        let mut popups = Selection::new(Object::Popups);
        popups.descend_part("surfaces.overlay.frame");
        let place = self
            .history_start(&home, popups.clone(), Some(COMMON_RADIUS))
            .await;
        self.with(|shell, _, cx| {
            shell.look_open_level(Reach::narrow("overlay"), OVERLAY_RADIUS, cx);
        });
        self.history_round(
            "Open in a level",
            (&popups, &place),
            Some(COMMON_RADIUS),
            Some(OVERLAY_RADIUS),
        )
        .await;

        // 14b. `Open in Main dock` from a module in all the Docks: the same object, another page.
        // The first module placed in a Dock or a Bar of the configuration.
        let placed = self.with(|shell, _, _| {
            let config = shell.settings.config().draft();
            [ObjectKind::Dock, ObjectKind::StatusBar]
                .into_iter()
                .find_map(|kind| {
                    loof_settings_model::nav::object_instances(config, kind)
                        .into_iter()
                        .find_map(|name| {
                            loof_settings_model::objects::Zone::ALL
                                .iter()
                                .find_map(|zone| {
                                    loof_settings_model::objects::occurrences(
                                        config, kind, &name, *zone,
                                    )
                                    .into_iter()
                                    .next()
                                    .map(|found| {
                                        Selection::new(Object::module(
                                            kind,
                                            name.clone(),
                                            *zone,
                                            found.index,
                                            found.module_type,
                                        ))
                                    })
                                })
                        })
                })
        });
        match placed {
            Some(placed) => {
                let everywhere = placed.clone().with_scope(Scope::All);
                let place = self.history_start(&home, everywhere.clone(), None).await;
                self.with(|shell, _, cx| {
                    shell.page_arrive(placed.object(), Some(&Section::Appearance), "", cx);
                    shell.look_goto(placed.clone(), cx);
                });
                self.history_round(
                    "Open in a Dock, from a module in all of them",
                    (&everywhere, &place),
                    None,
                    None,
                )
                .await;
            }
            // The configuration of the self-test places none: the model's own test holds the rule
            // (`open_in_from_a_module_in_all_docks_leaves_that_page_behind`).
            None => self.check("no module is placed: the step is the model's", true, ""),
        }

        // 14c. A link to another row of the same page: the row left is a place too.
        let mut ground = home.clone();
        ground.descend_part("dock.background");
        let place = self.history_start(&popups, ground.clone(), None).await;
        self.with(|shell, _, cx| {
            shell.page_arrive(ground.object(), Some(&Section::Appearance), TINT, cx);
            shell.row_window_follow(look_row_id(TINT));
            shell.look_goto(ground.clone(), cx);
        });
        self.history_round(
            "A link to a row of the page",
            (&ground, &place),
            None,
            Some(TINT),
        )
        .await;

        // 14d. `Edit` an Effect from a Dock: Previous is the Dock, Next the page of the
        // Effect of that Dock again, never the Effect of the Theme.
        const EFFECT: &str = "gloof-dock-organic-motion";
        let place = self.history_start(&popups, home.clone(), None).await;
        // The Dock as the window stands on it (its page gives it the scope of that Dock alone).
        let left = self.with(|shell, _, _| shell.carve.selection().clone());
        self.with(|shell, _, cx| shell.look_edit_effect(EFFECT, cx));
        self.history_round("Edit an Effect from a Dock", (&home, &place), None, None)
            .await;

        // 14e. On that page, the level changes (`Open in` all the Docks): Previous gives back the
        // level of the Dock it was opened at.
        let effect = Selection::new(Object::effect(EFFECT));
        let opened =
            self.with(|shell, _, _| (shell.carve.selection().clone(), shell.carve.place.clone()));
        self.check(
            "Edit an Effect from a Dock: its page stands for the Dock",
            opened.0 == effect && opened.1.effect_return.as_ref() == Some(&left),
            format!("{opened:?}"),
        );
        self.with(|shell, _, cx| {
            shell.carve.place.effect_only = !shell.carve.place.effect_only;
            cx.notify();
        });
        self.history_round(
            "Another level on the page of an Effect",
            (&effect, &opened.1),
            None,
            None,
        )
        .await;

        // 14f. `Bars` and `Docks`, the heads of the compact form's Theme page: each opens the
        // page of all of its kind, the place the column's heading opens.
        let theme = Selection::new(Object::Root);
        for kind in [ObjectKind::StatusBar, ObjectKind::Dock] {
            let place = self.history_start(&home, theme.clone(), None).await;
            let opens = super::recipe_view::compact_head_opens(kind);
            self.with(|shell, _, cx| shell.look_goto(opens.clone(), cx));
            self.repaint().await;
            let stands = self.with(|shell, _, _| shell.carve.selection().clone());
            self.check(
                &format!("The head of {}: the page of all of its kind", kind.plural()),
                stands.same_page(&opens) && stands.object() == &Object::Type { kind },
                format!("{stands:?}"),
            );
            self.history_round(
                &format!("The head of {} on the Theme page", kind.plural()),
                (&theme, &place),
                None,
                None,
            )
            .await;
        }

        // 14g. The links of `Appearance` on the Theme page: each opens the page the column
        // opens, its `Appearance` signalled (the Popups are their appearance as a whole).
        for object in super::recipe_view::appearance_links() {
            let label = object.label(&|_| None);
            let place = self.history_start(&home, theme.clone(), None).await;
            let target = object.clone();
            self.with(|shell, _, cx| shell.look_open_appearance(target, cx));
            self.repaint().await;
            self.repaint().await;
            let (stands, signalled) = self.with(|shell, _, _| {
                (
                    shell.carve.selection().object().clone(),
                    shell.page_arrival_painted(),
                )
            });
            self.check(
                &format!("The link {label} of the Theme page: its Appearance, signalled"),
                stands == object && signalled == (object != Object::Popups),
                format!("{stands:?}, signalled {signalled}"),
            );
            self.history_round(
                &format!("The link {label} of the Theme page"),
                (&theme, &place),
                None,
                None,
            )
            .await;
        }

        self.with(|shell, window, cx| {
            shell.row_window_close(window, cx);
            shell.discard_all(cx);
        });
    }

    /// The window stands on `before`, then on `from` with the window of `row` open: the place a link
    /// is about to be followed from. What that page stands for beside its selection comes back.
    async fn history_start(
        &mut self,
        before: &Selection,
        from: Selection,
        row: Option<&str>,
    ) -> PagePlace {
        let before = before.clone();
        self.with(|shell, window, cx| {
            shell.row_window_close(window, cx);
            shell.carve.select(before);
            window.focus(&shell.root_focus);
            cx.notify();
        });
        self.repaint().await;
        self.with(|shell, _, cx| {
            shell.carve.select(from);
            if let Some(row) = row {
                shell.row_window_follow(look_row_id(row));
            }
            cx.notify();
        });
        self.repaint().await;
        self.repaint().await;
        self.with(|shell, _, _| shell.carve.place.clone())
    }

    /// A link was followed from `from`, where the window of `row` was open and the page stood for
    /// `place`: `Previous` is that place, with what its page stood for (the object an Effect was
    /// opened from, its level) and that window; `Next` the place the link led to, with what it
    /// stood for and the window of `arrived`. The whole [`PagePlace`] is compared, so a page that
    /// keeps more than its selection is covered as soon as it keeps it there.
    async fn history_round(
        &mut self,
        name: &str,
        (from, place): (&Selection, &PagePlace),
        row: Option<&str>,
        arrived: Option<&str>,
    ) {
        // A place left with no window open is given back with none.
        let on = |shell: &Shell, row: Option<&str>| match row {
            Some(row) => shell.row_window_pinned_on(&look_row_id(row)),
            None => shell.row_window_open_id().is_none(),
        };
        self.repaint().await;
        self.repaint().await;
        let to = self.with(|shell, _, _| {
            (
                shell.carve.selection().clone(),
                on(shell, arrived),
                shell.carve.place.clone(),
            )
        });
        self.check(
            &format!("{name}: the link leads somewhere, its row window open"),
            (!to.0.same_page(from) || &to.2 != place || row != arrived) && to.1,
            format!("{to:?}"),
        );
        let went = self.with(|shell, window, cx| shell.previous(window, cx));
        self.repaint().await;
        self.repaint().await;
        let back = self.with(|shell, _, _| {
            (
                shell.carve.selection().clone(),
                on(shell, row),
                shell.carve.place.clone(),
            )
        });
        self.check(
            &format!("{name}: Previous is the place left, as it stood, its row window open"),
            went && back.0.same_page(from) && back.1 && &back.2 == place,
            format!("went {went}, {back:?}"),
        );
        let went = self.with(|shell, window, cx| shell.next(window, cx));
        self.repaint().await;
        self.repaint().await;
        let again = self.with(|shell, _, _| {
            (
                shell.carve.selection().clone(),
                on(shell, arrived),
                shell.carve.place.clone(),
            )
        });
        self.check(
            &format!("{name}: Next follows the link again, as it stood"),
            went && again.0.same_page(&to.0) && again.1 && again.2 == to.2,
            format!("went {went}, {again:?}"),
        );
    }

    fn finish(&mut self) -> ! {
        let ok = self.steps.iter().all(|step| step["ok"] == json!(true));
        self.write(Some(ok));
        let _ = self.cx.update(|cx| cx.quit());
        std::process::exit(i32::from(!ok));
    }

    /// 1a. The face builds for every selection, with and without `Every value`.
    fn faces_build(&mut self) {
        let mut built = 0;
        let selections = self.with(|shell, _, _| {
            let mut all = vec![
                Selection::root(),
                dock(shell),
                shell.look_object_selection("bar"),
                Selection::new(Object::Popups),
                Selection::new(Object::Modules),
                Selection::new(Object::AllModules),
                Selection::new(Object::module_type("cpu")),
                Selection::new(Object::module_type("battery")),
            ];
            let mut items = dock(shell);
            items.descend_part("dock.items");
            let mut attention = items.clone();
            attention.descend_state("attention");
            let mut flyout = Selection::new(Object::Popups);
            flyout.descend_part("surfaces.flyout");
            let mut flyout_frame = Selection::new(Object::Popups);
            flyout_frame.descend_part("surfaces.flyout.frame");
            all.extend([items, attention, flyout, flyout_frame]);
            all
        });
        for selection in selections {
            self.with(|shell, _, _| {
                shell.carve.select(selection.clone());
                let stamp = Stamp::of(&shell.settings);
                if selection.is_root() {
                    let _ = shell.look.cache.recipe(&shell.settings, &stamp);
                }
                let _ = shell.look.cache.funnel(&shell.settings, &stamp, &selection);
                let _ = shell.look_every_built(&selection, &stamp, "");
            });
            built += 1;
        }
        self.check(
            "the funnel, the recipe and the table build for every selection",
            true,
            format!("{built} faces"),
        );
    }

    /// 1b. Nothing changed: nothing is built again.
    fn frame_builds_nothing(&mut self) {
        let (first, second) = self.with(|shell, _, _| {
            let selection = dock(shell);
            shell.carve.select(selection.clone());
            let stamp = Stamp::of(&shell.settings);
            let _ = shell.look.cache.funnel(&shell.settings, &stamp, &selection);
            let first = shell.look.cache.builds;
            let stamp = Stamp::of(&shell.settings);
            let _ = shell.look.cache.funnel(&shell.settings, &stamp, &selection);
            (first, shell.look.cache.builds)
        });
        self.check(
            "a second frame on the same draft builds nothing",
            first == second,
            format!("builds: {first} then {second}"),
        );
        let (before, after) = self.with(|shell, _, cx| {
            let selection = dock(shell);
            let before = shell.look.cache.builds;
            shell.look_write(OPACITY, "0.61", cx);
            shell.look_commit(OPACITY, cx);
            let stamp = Stamp::of(&shell.settings);
            let _ = shell.look.cache.funnel(&shell.settings, &stamp, &selection);
            let after = shell.look.cache.builds;
            shell.look_undo(cx);
            (before, after)
        });
        self.check(
            "a change of the draft builds the funnel again",
            after > before,
            format!("builds: {before} then {after}"),
        );
    }

    /// 2. A decision, from its swatch, in one step.
    fn decision(&mut self) {
        let (before, after, steps, sentence) = self.with(|shell, _, cx| {
            shell.carve.select(Selection::root());
            shell.look.open = Some(DecisionKind::Accent);
            let before = written(shell, ACCENT);
            shell.look_decide(
                DecisionWrite::Accent {
                    anchor: "#3366ff".to_owned(),
                    with_status: false,
                },
                true,
                cx,
            );
            (
                before,
                written(shell, ACCENT),
                shell.look.log.len(),
                shell.look.after.as_ref().map(|after| after.text.clone()),
            )
        });
        self.check(
            "a swatch writes the accent, in one step",
            after.is_some() && after != before && steps == 1,
            format!("{before:?} -> {after:?}, {steps} step(s)"),
        );
        self.check(
            "the sentence after a decision is Theme-wide, with its Undo",
            sentence.as_deref() == Some("Theme-wide · Undo"),
            format!("{sentence:?}"),
        );
        let (restored, steps) = self.with(|shell, _, cx| {
            shell.look_undo(cx);
            (written(shell, ACCENT), shell.look.log.len())
        });
        self.check(
            "Undo gives the accent back, scale included",
            restored == before && steps == 0,
            format!("{restored:?}, {steps} step(s)"),
        );
        // The roundness is a macro: the default radius and its steps move together.
        let (moved, undone) = self.with(|shell, _, cx| {
            let before = shell.settings.theme().values().clone();
            shell.look_decide(DecisionWrite::Roundness(18.), false, cx);
            shell.look_decide(DecisionWrite::Roundness(20.), false, cx);
            shell.look_commit(DecisionKind::Frame.param_id(), cx);
            let moved = shell.settings.theme().values() != &before && shell.look.log.len() == 1;
            shell.look_undo(cx);
            (moved, shell.settings.theme().values() == &before)
        });
        self.check(
            "a drag on Roundness is one step, and Undo gives every step of the scale back",
            moved && undone,
            format!("moved: {moved}, undone: {undone}"),
        );
    }

    /// 3. A row, its sentence and its Undo.
    fn row(&mut self) {
        let (value, sentence, steps) = self.with(|shell, _, cx| {
            let selection = all_docks();
            shell.carve.select(selection.clone());
            shell.look_write(OPACITY, "0.82", cx);
            let during = shell.look.gesture_on().map(str::to_owned);
            let status = shell.look_status_text();
            shell.look_commit(OPACITY, cx);
            let sentence = shell.look.sentence_of(OPACITY).map(str::to_owned);
            (
                (written(shell, OPACITY), during, status),
                sentence,
                shell.look.log.len(),
            )
        });
        self.check(
            "a slider drag is live, one gesture, with its status line",
            value.0.as_deref() == Some("0.82")
                && value.1.as_deref() == Some(OPACITY)
                && value.2.as_deref()
                    == Some("All Docks · Glass grain 82 % · release to write · Esc cancels"),
            format!("{value:?}"),
        );
        self.check(
            "its end leaves one step and the sentence of the row",
            steps == 1 && sentence.as_deref() == Some("All Docks · Undo"),
            format!("{steps} step(s), {sentence:?}"),
        );
        let after = self.with(|shell, _, cx| {
            shell.look_undo(cx);
            (written(shell, OPACITY), shell.look.after.is_none())
        });
        self.check(
            "Undo removes the key again and the sentence goes",
            after.0.is_none() && after.1,
            format!("{after:?}"),
        );
    }

    /// Step 4, the window of a row: a value not saved yet has `Undo` and no way up (rule 3);
    /// once saved, `Make … use this value` is one step that moves it up.
    fn scope(&mut self) {
        let clean = self.with(|shell, _, _| super::demo::theme_document(shell));
        let unsaved = self.with(|shell, _, cx| {
            shell.look_write(OPACITY, "0.82", cx);
            shell.look_commit(OPACITY, cx);
            let acts = window_acts(shell, OPACITY);
            let undo = acts.iter().any(|act| matches!(act, BlockAct::RestoreSaved));
            let up = acts.iter().any(is_move);
            shell.look_window_act(OPACITY, &BlockAct::RestoreSaved, cx);
            (undo, up, written(shell, OPACITY), acts.len())
        });
        self.check(
            "the window of a value not saved yet offers Undo and no way up; Undo gives the saved value back",
            unsaved.0 && !unsaved.1 && unsaved.2.is_none(),
            format!("{unsaved:?}"),
        );
        let outcome = self.with(|shell, _, cx| {
            shell.look_write(OPACITY, "0.82", cx);
            shell.look_commit(OPACITY, cx);
            // Saved: the window of a saved value has its way up.
            super::demo::settle_theme(shell);
            shell.look.log.clear();
            shell.look.after = None;
            let action = window_acts(shell, OPACITY).into_iter().find(is_move)?;
            let steps = shell.look.log.len();
            shell.look_window_act(OPACITY, &action, cx);
            Some((
                written(shell, OPACITY),
                written(shell, "shell.background.grain.opacity"),
                shell.look.log.len() - steps,
                shell.look.sentence_of(OPACITY).map(str::to_owned),
            ))
        });
        match outcome {
            Some((local, shared, steps, sentence)) => {
                self.check(
                    "Make … use this value moves the saved value up in one step",
                    local.is_none() && shared.is_some() && steps == 1,
                    format!("{local:?} {shared:?} {steps} step"),
                );
                self.check(
                    "the sentence says where it went",
                    sentence
                        .as_deref()
                        .is_some_and(|text| text.starts_with("Moved to ")),
                    format!("{sentence:?}"),
                );
            }
            None => self.check(
                "the window of a saved value offers Make … use this value",
                false,
                "no step wider keeps it",
            ),
        }
        let restored = self.with(|shell, _, cx| {
            shell.look_undo(cx);
            let back = written(shell, OPACITY).as_deref() == Some("0.82")
                && written(shell, "shell.background.grain.opacity").is_none();
            // The Theme of the demonstration as it was, nothing to save.
            super::demo::load_theme(shell, clean);
            shell.look.log.clear();
            shell.look.after = None;
            back && written(shell, OPACITY).is_none() && !shell.settings.has_pending_changes()
        });
        self.check("Undo puts both keys back", restored, "");
    }

    /// Step 5, the window of a colour set by hand and saved: it compares in a few lines and offers
    /// to follow again, one step that removes the key.
    fn why(&mut self) {
        let clean = self.with(|shell, _, _| super::demo::theme_document(shell));
        let outcome = self.with(|shell, _, cx| {
            shell.look_write(BORDER, "#336699", cx);
            shell.look_commit(BORDER, cx);
            super::demo::settle_theme(shell);
            shell.look.log.clear();
            shell.look.after = None;
            let lines = shell
                .look_window_of_setting(BORDER)
                .into_iter()
                .flat_map(|window| window.blocks)
                .map(|block| match block.values {
                    BlockValues::Table(rows) => rows.len(),
                    _ => 0,
                })
                .max()
                .unwrap_or(0);
            let action = window_acts(shell, BORDER).into_iter().find(|act| {
                matches!(
                    act,
                    BlockAct::Why(WhyAction::FollowAccent | WhyAction::FollowAgain { .. })
                )
            });
            let Some(action) = action else {
                return (lines, false, None);
            };
            let steps = shell.look.log.len();
            shell.look_window_act(BORDER, &action, cx);
            (
                lines,
                true,
                Some((written(shell, BORDER), shell.look.log.len() - steps)),
            )
        });
        self.check(
            "the window compares in four lines at most and offers to follow again",
            (1..=4).contains(&outcome.0) && outcome.1,
            format!("{} line(s), offered: {}", outcome.0, outcome.1),
        );
        self.check(
            "following again removes the key in one step",
            outcome.2 == Some((None, 1)),
            format!("{:?}", outcome.2),
        );
        let restored = self.with(|shell, _, cx| {
            shell.look_undo(cx);
            let back = written(shell, BORDER).as_deref() == Some("#336699");
            super::demo::load_theme(shell, clean);
            shell.look.log.clear();
            shell.look.after = None;
            back && !shell.settings.has_pending_changes()
        });
        self.check("Undo gives the colour back", restored, "");
    }

    /// 8a. A Dock arrives on the generic: `Only main-dock` is offered, no segment, nothing written. A
    /// second rendering of the same draft builds nothing.
    fn instance_arrival(&mut self) {
        let arrival = self.with(|shell, _, _| {
            shell.carve.select(main_dock());
            let selection = main_dock();
            let (view, first) = funnel_of(shell, &selection);
            let (_, second) = funnel_of(shell, &selection);
            (
                view.levels.segments.len(),
                matches!(
                    shell.settings.object_layer_view(&selection),
                    Some(ObjectLayer::Free { .. })
                ),
                shell.settings.has_pending_changes(),
                shell.look.log.len(),
                first == second,
            )
        });
        self.check(
            "an object with no layer arrives on the generic with Only main-dock… and nothing is written",
            arrival.0 == 0 && arrival.1 && !arrival.2 && arrival.3 == 0,
            format!("{arrival:?}"),
        );
        self.check(
            "a second rendering of the same draft builds nothing",
            arrival.4,
            "",
        );
    }

    /// 8c. In the layer a gesture writes the layer alone; the page says it.
    fn instance_own_level(&mut self) {
        let outcome = self.with(|shell, _, cx| {
            let before = theme_values(shell);
            let layer = shell.settings.start_layer(&main_host());
            shell.carve.select(main_dock_only());
            shell.look_write(OPACITY, "0.7", cx);
            let during = shell.look_status_text();
            shell.look_commit(OPACITY, cx);
            let selection = main_dock_only();
            let (view, first) = funnel_of(shell, &selection);
            let (_, second) = funnel_of(shell, &selection);
            let row = view.rows.iter().find(|row| row.id == OPACITY).cloned();
            (
                theme_values(shell) == before,
                shell.settings.layer_values(&layer).get(OPACITY).cloned(),
                shell.look.sentence_of(OPACITY).map(str::to_owned),
                during,
                matches!(
                    shell.settings.object_layer_view(&selection),
                    Some(ObjectLayer::Writing { .. })
                ),
                // The row wears the full dot: the page writes its own appearance.
                row.as_ref().and_then(|row| {
                    let keys = loof_settings_model::inherit_mark::row_keys(&row.row);
                    shell
                        .settings
                        .theme_mark(&selection, &row.row, &keys)
                        .map(|mark| mark.kind)
                }),
                row.map(|row| (row.raw.clone(), row.in_layer)),
                first == second,
            )
        });
        self.check(
            "in the layer the gesture writes the layer and the Theme stays identical",
            outcome.0 && outcome.1.as_deref() == Some("0.7"),
            format!("theme untouched: {}, layer: {:?}", outcome.0, outcome.1),
        );
        self.check(
            "the sentence and the footer say Only main-dock",
            outcome.2.as_deref() == Some("This dock only · Undo")
                && outcome
                    .3
                    .as_deref()
                    .is_some_and(|text: &str| text.starts_with("This dock only · ")),
            format!("{:?} / {:?}", outcome.2, outcome.3),
        );
        self.check(
            "the page writes its layer and the row wears the full dot, with no word under it",
            outcome.4
                && outcome.5 == Some(MarkKind::Own)
                && outcome.6 == Some(("0.7".to_owned(), true)),
            format!("{:?} {:?} {:?}", outcome.4, outcome.5, outcome.6),
        );
        self.check(
            "a second rendering of the same draft builds nothing in the layer",
            outcome.7,
            "",
        );
    }

    /// Step 8d, the window of the row in the layer: its value is not saved yet, so it has `Undo`
    /// alone (rule 3). `Reset to All Docks` and `Make All Docks use this value`, the actions of a saved
    /// value, are carried out the way a press in the window does, each one step. `Back to All Docks`
    /// and `Edit its layer` change the mode of the object and nothing else.
    fn instance_why(&mut self) {
        let window = self.with(|shell, _, _| {
            let acts = window_acts(shell, OPACITY);
            (
                shell
                    .look_window_of_setting(OPACITY)
                    .and_then(|window| window.sign()),
                acts.iter()
                    .filter(|act| matches!(act, BlockAct::RestoreSaved))
                    .count(),
                acts.len(),
            )
        });
        self.check(
            "in the layer the window of a value not saved yet has a sign and Undo alone",
            window.0.is_some() && window.1 == 1 && window.2 == 1,
            format!("{window:?}"),
        );
        let moved = self.with(|shell, _, cx| {
            let steps = shell.look.log.len();
            let action = BlockAct::Why(WhyAction::MoveToParent {
                place: "All Docks".to_owned(),
            });
            shell.look_window_act(OPACITY, &action, cx);
            let layer = shell
                .settings
                .object_layer(&main_host())
                .unwrap_or_default();
            let moved = (
                shell.settings.layer_values(&layer).is_empty(),
                written(shell, OPACITY).as_deref() == Some("0.7"),
                shell.look.log.len() - steps,
            );
            shell.look_undo(cx);
            let back = shell.settings.layer_values(&layer).get(OPACITY).cloned();
            (moved, back)
        });
        self.check(
            "Move to hands the value to the Theme in one step, and Undo brings it back",
            moved.0 == (true, true, 1) && moved.1.as_deref() == Some("0.7"),
            format!("{moved:?}"),
        );
        let followed = self.with(|shell, _, cx| {
            let before = theme_values(shell);
            let layer = shell
                .settings
                .object_layer(&main_host())
                .unwrap_or_default();
            let action = BlockAct::Why(WhyAction::FollowLevel {
                parent: "All Docks".to_owned(),
            });
            shell.look_window_act(OPACITY, &action, cx);
            let followed = (
                shell.settings.layer_values(&layer).is_empty(),
                theme_values(shell) == before,
            );
            shell.look_undo(cx);
            let back = shell.settings.layer_values(&layer).get(OPACITY).cloned();
            // The write itself goes, and the draft is clean again.
            shell.look_undo(cx);
            let clean = shell.settings.layer_values(&layer).is_empty();
            (followed, back, clean)
        });
        self.check(
            "Follow empties the layer and leaves the Theme alone; Undo gives it back",
            followed.0 == (true, true) && followed.1.as_deref() == Some("0.7") && followed.2,
            format!("{followed:?}"),
        );
        // The scope of the page: `All docks` writes the Theme and the layer is kept, `This
        // dock only` writes the layer again.
        let mode = self.with(|shell, _, cx| {
            shell.carve.select(main_dock_only());
            shell.look_write(OPACITY, "0.66", cx);
            shell.look_commit(OPACITY, cx);
            let in_layer = shell.settings.layer_mode(shell.carve.selection()).is_some();
            shell.look_use_generic(cx);
            let generic = (
                shell.settings.layer_mode(shell.carve.selection()).is_none(),
                matches!(
                    shell.settings.object_layer_view(shell.carve.selection()),
                    Some(ObjectLayer::Keeps { .. })
                ),
            );
            shell.look_use_layer(cx);
            let back = shell.settings.layer_mode(shell.carve.selection()).is_some();
            shell.settings.discard_all();
            shell.carve.select(main_dock());
            (in_layer, generic, back)
        });
        self.check(
            "All docks edits the generic and the layer is kept; This dock only comes back to it",
            mode == (true, (true, true), true),
            format!("{mode:?}"),
        );
    }

    /// 8e. The popups: their segment, and the page that says `Geometry is set on each popup`.
    fn popups(&mut self) {
        let outcome = self.with(|shell, _, _| {
            let mut flyout = Selection::new(Object::Popups);
            flyout.descend_part("surfaces.flyout");
            shell.carve.select(flyout.clone());
            let (view, _) = funnel_of(shell, &flyout);
            let labels: Vec<String> = view
                .levels
                .segments
                .iter()
                .map(|segment| segment.label.clone())
                .collect();
            let mut geometry = Selection::new(Object::Popups);
            geometry.descend_part("surfaces.flyout.geometry");
            let (says, _) = funnel_of(shell, &geometry);
            (labels, says.levels.says.clone())
        });
        self.check(
            "the popups offer All popups, Flyout, Overlay and Panel",
            outcome.0 == ["All popups", "Flyout", "Overlay", "Panel"],
            format!("{:?}", outcome.0),
        );
        self.check(
            "a setting set on each popup says so",
            outcome.1 == "Geometry is set on each popup",
            outcome.1.clone(),
        );
    }

    /// 8f. A change of Theme says who keeps a layer of their own where no mark says it, and `Review`
    /// opens exactly its list. The page of a Dock, a Bar or a placed module has no `Review`.
    fn theme_change(&mut self) {
        let outcome = self.with(|shell, _, cx| {
            let quiet = shell.settings.instance_look_note().is_none();
            let layer = shell.settings.start_layer(&main_host());
            shell.settings.edit_layer_values(&layer, |values| {
                values.insert(OPACITY.to_owned(), "0.7".to_owned());
            });
            // A layer of the demonstration: a change of composition, whatever Theme the run uses.
            if !shell.settings.composition_mut().add_layer("wide-dock") {
                shell.settings.discard_all();
                return (quiet, None, None, (false, false));
            }
            let note = shell.settings.instance_look_note();
            let text = note.as_ref().map(|note| note.text.clone());
            // The page of a Dock says nothing of it (the ring of each row does); the
            // pages with no mark keep the sentence and `Review`.
            let stamp = Stamp::of(&shell.settings);
            let bands = shell.look.cache.bands(&shell.settings, &stamp);
            let on_object = super::inspector::notices_of(&bands, None, main_dock().object());
            let elsewhere = super::inspector::notices_of(&bands, None, &Object::Root);
            // The popups are reached by no instance's layer: their page says nothing.
            let popups = super::inspector::notices_of(&bands, None, &Object::Popups);
            let said = (
                on_object.iter().all(|notice| notice.action != "Review")
                    && popups.iter().all(|notice| notice.action != "Review"),
                elsewhere.iter().any(|notice| {
                    notice.action == "Review"
                        && notice
                            .text
                            .starts_with(&format!("{MAIN} keeps its own setting for "))
                }),
            );
            // `Review` opens `All settings` on `Layers`, with the layer of the instance unfolded:
            // the `Every value` table and its `Changed` chip it once opened are gone.
            // `Review` from the page of the Docks; `Back` comes back to that page, not to the
            // instance it reviewed (the history).
            let origin = Selection::new(Object::Type {
                kind: ObjectKind::Dock,
            });
            shell.carve.select(origin.clone());
            let opened = note.map(|note| {
                shell.look_review_instance(note.review, cx);
                let open = shell.look.all.open.clone();
                let seen = (
                    open.as_ref()
                        .is_some_and(|open| open.place == Place::Layers),
                    open.is_some_and(|open| open.unfolded == Some(Some(layer.clone()))),
                    shell.settings.layer_mode(shell.carve.selection()).is_some(),
                );
                shell.all_back(cx);
                (seen, *shell.carve.selection() == origin)
            });
            shell.settings.discard_all();
            shell.carve.select(main_dock());
            (quiet, text, opened, said)
        });
        self.check(
            "a change of Theme says who keeps what of their own where no mark does, with no Review on the page of a Dock or of the popups, Review opens All settings on Layers, the layer unfolded, and Back comes back to the page it was pressed on",
            outcome.0
                && outcome
                    .1
                    .as_deref()
                    .is_some_and(|text| text.starts_with(&format!("{MAIN} keeps its own setting for ")))
                && outcome.2 == Some(((true, true, true), true))
                && outcome.3 == (true, true),
            format!("{outcome:?}"),
        );
    }

    /// 6. `Every value`: a write through the table, the filter, the empty answer.
    fn every(&mut self) {
        let opened = self.with(|shell, _, cx| {
            let selection = dock(shell);
            shell.carve.select(selection.clone());
            shell.look_toggle_every(&selection, cx);
            let stamp = Stamp::of(&shell.settings);
            let built = shell.look_every_built(&selection, &stamp, "");
            built.items.len()
        });
        self.check(
            "Every value lists the keys under the Dock",
            opened > 8,
            format!("{opened} items"),
        );
        let edited = self.with(|shell, _, cx| {
            let selection = dock(shell);
            let origin = written(shell, RADIUS);
            shell.look_write(RADIUS, "30px", cx);
            shell.look_commit(RADIUS, cx);
            let stamp = Stamp::of(&shell.settings);
            let built = shell.look_every_built(&selection, &stamp, "");
            let read = built.items.iter().find_map(|item| match item {
                EveryItem::Row(line) if line.row.id == RADIUS => Some(line.row.raw.clone()),
                _ => None,
            });
            shell.look_undo(cx);
            (written(shell, RADIUS) == origin, read)
        });
        self.check(
            "a write through the table reaches the draft and the line reads it",
            edited.0 && edited.1.as_deref() == Some("30px"),
            format!("{edited:?}"),
        );
        let filtered = self.with(|shell, _, _| {
            let selection = dock(shell);
            let stamp = Stamp::of(&shell.settings);
            let narrowed = shell.look_every_built(&selection, &stamp, "opacity");
            let rows = narrowed
                .items
                .iter()
                .filter(|item| matches!(item, EveryItem::Row(_)))
                .count();
            let empty = shell.look_every_built(&selection, &stamp, "zzzzz").empty;
            (rows, empty)
        });
        self.check(
            "the filter narrows the table, and says Nothing matches.",
            filtered.0 > 0 && filtered.0 < opened && filtered.1 == Some("Nothing matches."),
            format!("{filtered:?}"),
        );
        self.with(|shell, _, _| {
            shell.look.every.open = None;
        });
    }

    /// 6a. A jump to a setting no object holds (`Go to…`, an old route to Foundations or the shared
    /// background): `All settings` opens on the place that lists the line, the line selected
    /// with its `Why this value`; the way back is the page the jump came from. An old route that names
    /// a node, not a setting, opens the place of the node with no line selected.
    async fn jump(&mut self) {
        const KEY: &str = "shell.background.color";
        let report = self.with(|shell, _, cx| {
            shell.carve.select(Selection::root());
            shell.look_open_every("Background color", Some(KEY), cx);
            let open = shell.look.all.open.clone();
            let tree = all_settings::all_settings_tree(shell.settings.registry());
            let rows = shell.settings.place_rows(&Place::Everywhere, &tree, "");
            let holds = rows.iter().any(|row| row.id() == Some(KEY));
            let at = (
                open.as_ref().map(|open| open.place.clone()),
                open.as_ref().and_then(|open| open.focus.clone()),
                open.as_ref().map(|open| open.back.clone()),
            );
            // The way back closes the screen, on the page it was opened from.
            shell.all_back(cx);
            (
                at,
                holds,
                shell.look.all.open.is_none(),
                shell.carve.selection() == &Selection::root(),
            )
        });
        self.check(
            "a jump to a setting no object holds opens All settings on its place, the line selected, and the way back closes it",
            report.0
                == (
                    Some(Place::Everywhere),
                    Some(KEY.to_owned()),
                    Some(Selection::root()),
                )
                && report.1
                && report.2
                && report.3,
            format!("{report:?}"),
        );
        let node = self.with(|shell, _, cx| {
            let mut opened = Vec::new();
            // A node that is no setting: the place of its key, no line selected. A setting named as
            // a node is the setting itself.
            for node in ["shell.background", "dock.items", "foundations", TINT] {
                shell.look_open_node(node, cx);
                let open = shell.look.all.open.clone();
                opened.push((
                    shell.settings.registry().param(node).is_some(),
                    open.as_ref().map(|open| open.place.clone()),
                    open.and_then(|open| open.focus),
                ));
            }
            shell.all_back(cx);
            opened
        });
        self.check(
            "an old route opens the place of its node with no line selected, and of a setting with the line selected",
            node == [
                (false, Some(Place::Everywhere), None),
                (false, Some(Place::All(ObjectKind::Dock)), None),
                (false, Some(Place::Everywhere), None),
                (true, Some(Place::All(ObjectKind::Dock)), Some(TINT.to_owned())),
            ],
            format!("{node:?}"),
        );
        self.column().await;
    }

    /// `All settings` lives in the full window: opening it from the column expands the window,
    /// which this run does not want (an Effect opens in the column). The window goes back to it.
    async fn column(&mut self) {
        self.settle().await;
        self.with(|shell, _, cx| {
            shell.all_back(cx);
            if shell.mode == Mode::Full {
                shell.toggle_form(cx);
            }
        });
        self.settle().await;
        self.settle().await;
    }

    /// 6b. The page of an Effect: it opens in the column, its level writes the override of the
    /// instance it came from, and the way back leads there.
    fn effect(&mut self) {
        const EFFECT: &str = "gloof-dock-organic-motion";
        let report = self.with(|shell, _, cx| {
            let from = dock(shell);
            shell.carve.select(from.clone());
            shell.carve_open_effect(EFFECT, cx);
            shell.carve.note_selection();
            let opened = shell.carve.selection().object() == &Object::effect(EFFECT);
            let stays = shell.mode == Mode::Compact;
            let level = shell.carve.place.effect_from.is_some();
            let name = shell
                .settings
                .effects_catalog()
                .effect(EFFECT)
                .and_then(|effect| {
                    effect
                        .params
                        .iter()
                        .find(|spec| spec.name == "magnification_scale")
                        .map(|spec| spec.name.clone())
                })
                .unwrap_or_default();
            // An Effect of the Theme opened from an instance writes for that instance: the path
            // decides the level.
            let at_all = shell.opt_effect_surface().is_some();
            shell.carve.place.effect_only = true;
            let surface = shell.opt_effect_surface();
            // What the page writes, as the Theme and the layers compose it.
            let assignment = |shell: &Shell| {
                let catalog = shell.settings.effects_catalog();
                catalog
                    .effect(EFFECT)
                    .map(|effect| shell.settings.effect_assignment(effect))
            };
            let common = |shell: &Shell| {
                assignment(shell).is_some_and(|assignment| assignment.has_value(None, &name))
            };
            let common_before = common(shell);
            shell.edit_effects(cx, |draft| {
                draft.set_parameter(EFFECT, surface.as_deref(), &name, json!(2));
            });
            let own = surface.is_some()
                && assignment(shell)
                    .is_some_and(|assignment| assignment.has_value(surface.as_deref(), &name));
            let common_kept = common(shell) == common_before;
            shell.edit_effects(cx, |draft| {
                draft.undo_parameter(EFFECT, surface.as_deref(), &name);
            });
            let gone = shell.carve_escape(cx);
            let back = shell.carve.selection() == &from;
            shell.carve.note_selection();
            let forgotten = shell.carve.place.effect_return.is_none()
                && shell.carve.place.effect_from.is_none()
                && !shell.carve.place.effect_only;
            [
                opened,
                stays,
                level,
                at_all,
                own,
                common_kept,
                gone,
                back,
                forgotten,
            ]
        });
        self.check(
            "an Effect opens in Carve at the level of the instance it came from, writes its override, Esc returns and forgets it",
            report.iter().all(|step| *step),
            format!("{report:?}"),
        );
    }

    /// The page is drawn again: a row says it holds the focus when it is painted, and the window
    /// off screen paints when a key comes, before the key. A key nothing listens to is that paint.
    async fn repaint(&mut self) {
        self.with(|_, _, cx| cx.notify());
        self.key("f24").await;
    }

    /// A key, as the window receives it, then a moment for the paint.
    async fn key(&mut self, keystroke: &str) {
        let parsed = Keystroke::parse(keystroke).expect("valid keystroke");
        // Not through the shell's own update: the action the key runs updates the shell itself.
        let _ = self
            .cx
            .update_window(self.handle.into(), move |_, window, cx| {
                window.dispatch_keystroke(parsed, cx);
            });
        self.cx.background_executor().timer(KEY_SETTLE).await;
    }

    /// A mouse message posted to the window, at a point in logical pixels of the window.
    fn mouse(&mut self, message: u32, buttons: usize, x: f32, y: f32) {
        let hwnd = self.with(|_, window, _| {
            let RawWindowHandle::Win32(handle) =
                window.window_handle().expect("window handle").as_raw()
            else {
                panic!("not a Win32 window");
            };
            HWND(handle.hwnd.get() as *mut _)
        });
        let scale = self.with(|_, window, _| window.scale_factor());
        let (px, py) = ((x * scale) as i32, (y * scale) as i32);
        let position = ((py << 16) | (px & 0xffff)) as isize;
        // SAFETY: messages sent to the window of this process from its UI thread, outside any
        // borrow of the application.
        unsafe {
            SendMessageW(hwnd, message, Some(WPARAM(buttons)), Some(LPARAM(position)));
        }
    }

    /// The colour picker by keyboard alone (10): the tint of the Dock's background. A click takes the
    /// focus to the trigger (the layout probe says where it is), Esc closes what it opened, and the
    /// keys do the rest.
    async fn colour_keyboard(&mut self) {
        let frame = self.with(|_, _, _| {
            let mut selection = all_docks();
            selection.descend_part("dock.background");
            selection
        });
        probe::start();
        let written_steps = self.with(|shell, _, cx| {
            shell.look_write(TINT, "#336699", cx);
            shell.look.log.len()
        });
        self.with(|shell, window, cx| {
            shell.discard_all(cx);
            shell.look.every.open = None;
            shell.carve.select(frame);
            window.focus(&shell.root_focus);
            cx.notify();
        });
        self.settle().await;
        self.settle().await;
        let trigger = probe::snapshot()
            .into_iter()
            .find(|(name, _)| name.starts_with("color") && name.contains(TINT))
            .map(|(_, bounds)| {
                (
                    f32::from(bounds.origin.x) + f32::from(bounds.size.width) / 2.,
                    f32::from(bounds.origin.y) + f32::from(bounds.size.height) / 2.,
                )
            });
        probe::stop();
        let (can_undo, undid) = self.with(|shell, _, _| {
            let can_undo = shell.look.log.can_undo();
            let undid = super::actions::undo(&mut shell.settings, &mut shell.look);
            (can_undo, undid)
        });
        self.check(
            "Discard forgets the history: Undo cannot write a discarded value back",
            written_steps > 0 && !can_undo && !undid,
            format!("{written_steps} step(s) before Discard, can undo {can_undo}, undid {undid}"),
        );
        // What the draft and the history hold before the picker is touched: a Theme can ship a tint
        // (Daylight does).
        let (tint_before, steps_before) =
            self.with(|shell, _, _| (written(shell, TINT), shell.look.log.len()));
        let Some((x, y)) = trigger else {
            self.check(
                "the colour picker of the tint opens by keyboard and writes",
                false,
                "the face draws no colour trigger for the tint",
            );
            return;
        };
        // Move, press and release in the same burst, then Esc: the picker the click opened closes
        // and the focus is on its trigger.
        self.mouse(WM_MOUSEMOVE, 0, x, y);
        self.mouse(WM_LBUTTONDOWN, 1, x, y);
        self.mouse(WM_LBUTTONUP, 0, x, y);
        self.settle().await;
        self.key("escape").await;
        self.settle().await;

        // Down opens the picker (the focus enters its Theme list), Down and Space choose the next
        // Theme colour, written live.
        self.key("down").await;
        self.settle().await;
        self.key("down").await;
        self.key("space").await;
        let chosen = self.with(|shell, _, _| written(shell, TINT));
        self.check(
            "Down opens the picker, Down and Space choose a Theme colour, written live in the draft",
            chosen
                .as_deref()
                .is_some_and(|value| value.contains("{palette.")),
            format!("{chosen:?}"),
        );
        if chosen.is_none() {
            self.with(|shell, _, cx| shell.discard_all(cx));
            self.key("escape").await;
            return;
        }

        // Esc: the draft as it was, the focus on the trigger (the arrow changes nothing).
        self.key("escape").await;
        let (back, steps) = self.with(|shell, _, _| (written(shell, TINT), shell.look.log.len()));
        self.key("right").await;
        let after_arrow = self.with(|shell, _, _| written(shell, TINT));
        self.check(
            "Esc gives the draft back, leaves no step, and the focus returns to the trigger",
            back == tint_before && after_arrow == tint_before && steps == steps_before,
            format!(
                "after Esc {back:?} (before {tint_before:?}), {steps} step(s) (before {steps_before}), after an arrow {after_arrow:?}"
            ),
        );

        // The alpha slider: Tab from the Theme list to the plane choice, the plane, the hue, the alpha.
        self.key("down").await;
        self.settle().await;
        self.key("down").await;
        self.key("space").await;
        for _ in 0..4 {
            self.key("tab").await;
        }
        // The alpha of what is written, in whatever notation: `#rrggbbaa`, or the percentage of the
        // `color-mix` of a Theme colour; a bare Theme colour or `#rrggbb` is opaque.
        let alpha = |value: &Option<String>| -> Option<u32> {
            let value = value.as_deref()?;
            if let Some(hex) = value.strip_prefix('#') {
                return match hex.len() {
                    8 => u32::from_str_radix(&hex[6..], 16)
                        .ok()
                        .map(|alpha| (alpha * 100 + 127) / 255),
                    6 => Some(100),
                    _ => None,
                };
            }
            if let Some(mix) = value.strip_prefix("color-mix(") {
                let percent = mix.split(", transparent").next()?.rsplit(' ').next()?;
                return percent.strip_suffix('%')?.parse().ok();
            }
            value.starts_with('{').then_some(100)
        };
        self.key("shift-left").await;
        let lowered = self.with(|shell, _, _| written(shell, TINT));
        self.key("home").await;
        let zero = self.with(|shell, _, _| written(shell, TINT));
        self.key("end").await;
        let opaque = self.with(|shell, _, _| written(shell, TINT));
        self.check(
            "the alpha slider is reached by Tab and written by Shift+Left, Home and End",
            alpha(&lowered).is_some_and(|alpha| alpha < 100)
                && alpha(&zero) == Some(0)
                && alpha(&opaque) == Some(100),
            format!("Shift+Left {lowered:?}, Home {zero:?}, End {opaque:?}"),
        );

        self.key("escape").await;
        self.key("escape").await;
        self.with(|shell, _, cx| shell.discard_all(cx));
    }

    /// Step 10b: `Custom` of `Accent color`, the editor alone with a draft. Down on its
    /// trigger opens it on the plane, an arrow writes the accent live in the draft, Esc gives it back
    /// without a step; opened again, an arrow then Enter (OK) leaves the accent written, in one step.
    async fn accent_custom(&mut self) {
        const CUSTOM: &str = "look-accent-custom";
        probe::start();
        self.with(|shell, window, cx| {
            shell.discard_all(cx);
            shell.look.every.open = None;
            shell.carve.select(Selection::root());
            shell.look.open = Some(DecisionKind::Accent);
            window.focus(&shell.root_focus);
            cx.notify();
        });
        self.settle().await;
        self.settle().await;
        let trigger = probe::snapshot()
            .into_iter()
            .find(|(name, _)| name.starts_with("color") && name.contains(CUSTOM))
            .map(|(_, bounds)| {
                (
                    f32::from(bounds.origin.x) + f32::from(bounds.size.width) / 2.,
                    f32::from(bounds.origin.y) + f32::from(bounds.size.height) / 2.,
                )
            });
        probe::stop();
        let Some((x, y)) = trigger else {
            self.check(
                "Custom… of Accent color previews live, Esc gives back, OK writes",
                false,
                "the open Accent color draws no Custom… trigger",
            );
            return;
        };
        let (before, steps_before) =
            self.with(|shell, _, _| (written(shell, ACCENT), shell.look.log.len()));
        // The click opens the draft and takes the focus to the trigger; Esc cancels what it opened.
        self.mouse(WM_MOUSEMOVE, 0, x, y);
        self.mouse(WM_LBUTTONDOWN, 1, x, y);
        self.mouse(WM_LBUTTONUP, 0, x, y);
        self.settle().await;
        self.key("escape").await;
        self.settle().await;

        // Down opens on the plane; Shift+Left moves the colour, previewed in the draft.
        self.key("down").await;
        self.settle().await;
        self.key("shift-left").await;
        self.settle().await;
        let live = self.with(|shell, _, _| written(shell, ACCENT));
        self.check(
            "Custom… of Accent color writes the accent live in the draft while it moves",
            live.is_some() && live != before,
            format!("{before:?} -> {live:?}"),
        );
        self.key("escape").await;
        self.settle().await;
        let (back, steps) = self.with(|shell, _, _| (written(shell, ACCENT), shell.look.log.len()));
        self.check(
            "Esc in Custom… gives the accent back and leaves no step",
            back == before && steps == steps_before,
            format!("{back:?} (before {before:?}), {steps} step(s) (before {steps_before})"),
        );

        // Opened again: a move, then Enter is OK.
        self.key("down").await;
        self.settle().await;
        self.key("shift-left").await;
        self.settle().await;
        let previewed = self.with(|shell, _, _| written(shell, ACCENT));
        self.key("enter").await;
        self.settle().await;
        let (kept, steps) = self.with(|shell, _, _| (written(shell, ACCENT), shell.look.log.len()));
        self.check(
            "OK in Custom… keeps the accent written, in one step",
            kept.is_some() && kept != before && kept == previewed && steps == steps_before + 1,
            format!("{before:?} -> {kept:?} (previewed {previewed:?}), {steps} step(s)"),
        );
        self.with(|shell, _, cx| {
            shell.look_undo(cx);
            shell.discard_all(cx);
            shell.look.open = None;
        });
    }

    /// Step 12: the window of a row by keyboard. The opacity of the Dock's background is
    /// written; the focus starts on the window, `Tab` walks the page until the row holds it (its
    /// name is the target of its window), `Enter` pins the window, `Esc` closes it and the row has
    /// the focus again. The row that follows has its target too: its window opens, with no sign.
    async fn row_window_keyboard(&mut self) {
        let frame = self.with(|shell, _, _| {
            let mut selection = dock(shell);
            selection.descend_part("dock.background");
            selection
        });
        self.with(|shell, window, cx| {
            shell.discard_all(cx);
            shell.look.every.open = None;
            shell.carve.select(frame);
            shell.look_write(OPACITY, "0.82", cx);
            shell.look_commit(OPACITY, cx);
            window.focus(&shell.root_focus);
            cx.notify();
        });
        self.settle().await;
        self.settle().await;
        let target = look_row_id(OPACITY);
        let mut stops = 0;
        let mut reached = false;
        for _ in 0..60 {
            self.key("tab").await;
            self.repaint().await;
            stops += 1;
            reached = self.with(|shell, _, _| shell.look.focused_row.as_deref() == Some(OPACITY));
            if reached {
                break;
            }
        }
        self.check(
            "Tab reaches a written row",
            reached && stops < 60,
            format!("{stops} stop(s) from the window to the row"),
        );
        if !reached {
            self.with(|shell, _, cx| shell.discard_all(cx));
            return;
        }
        self.key("enter").await;
        self.settle().await;
        let pinned = self.with(|shell, _, _| {
            (
                shell.row_window_pinned_on(&target),
                shell
                    .look_window_of_setting(OPACITY)
                    .and_then(|window| window.sign()),
            )
        });
        self.check(
            "Enter on the name of a written row pins its window, which has a sign",
            pinned.0 && pinned.1.is_some(),
            format!("{pinned:?}"),
        );
        self.key("escape").await;
        self.settle().await;
        let closed = self.with(|shell, _, _| {
            (
                !shell.row_window_pinned_on(&target),
                shell.look.focused_row.clone(),
            )
        });
        self.check(
            "Esc closes the window and the row has the focus again",
            closed.0 && closed.1.as_deref() == Some(OPACITY),
            format!("{closed:?}"),
        );
        self.with(|shell, window, cx| {
            shell.look_undo(cx);
            shell.discard_all(cx);
            window.focus(&shell.root_focus);
            cx.notify();
        });
        self.settle().await;
        self.repaint().await;
        // The row that follows wears the link, and its window opens all the same.
        let mut stops = 0;
        let mut opened = false;
        for _ in 0..60 {
            self.key("tab").await;
            self.repaint().await;
            stops += 1;
            if self.with(|shell, _, _| shell.look.focused_row.as_deref() == Some(OPACITY)) {
                self.key("enter").await;
                self.settle().await;
                opened = self.with(|shell, _, _| shell.row_window_pinned_on(&target));
                break;
            }
        }
        let sign = self.with(|shell, _, _| {
            shell
                .look_window_of_setting(OPACITY)
                .map(|window| window.sign())
        });
        self.check(
            "a row that follows opens its window by Tab and Enter, and wears the link",
            opened && sign == Some(Some(loof_settings_model::row_window::RowState::Linked)),
            format!("{stops} stop(s), opened {opened}, sign {sign:?}"),
        );
        self.key("escape").await;
        self.settle().await;
        let closed = self.with(|shell, _, cx| {
            let closed = !shell.row_window_pinned_on(&target);
            shell.discard_all(cx);
            closed
        });
        self.check("Esc closes that window too", closed, "");
    }

    /// The switch of `Chip` under the `Module slots` of a Bar, on the page that writes for
    /// this Bar only: the gesture the switch of its title makes writes the Theme (`Writes All
    /// modules.`), never an appearance of the Bar, so the part reads on and unfolds its lines; a second
    /// gesture turns it off again.
    fn module_slots_chip(&mut self) {
        const ENABLED: &str = "modules.common.chip.enabled";
        let outcome = self.with(|shell, _, cx| {
            let bar = shell.look_object_selection("bar").designated();
            let host = loof_settings_model::layer_mode::host_of(&bar);
            let own = |shell: &Shell| {
                host.as_ref()
                    .and_then(|host| shell.settings.own_layer(host))
            };
            let layer_before = own(shell);
            shell.carve.select(bar.clone());
            // What the title of the part reads: the row `<part>.enabled` of the `Chip` of the page
            // `Module slots` shows, and the lines the part unfolds.
            let chip = |shell: &mut Shell| {
                let (page, _) = funnel_of(shell, &bar);
                let slots = match &page.chips {
                    Chips::Parts { parts, .. } => {
                        parts.iter().find(|part| part.writes.is_some()).cloned()
                    }
                    _ => None,
                }?;
                let (shared, _) = funnel_of(shell, &slots.target);
                let part = match &shared.chips {
                    Chips::Parts { parts, .. } => parts
                        .iter()
                        .find(|part| format!("{}.enabled", part.node) == ENABLED)
                        .cloned(),
                    _ => None,
                }?;
                let (view, _) = funnel_of(shell, &part.target);
                let on = view
                    .rows
                    .iter()
                    .find(|row| row.row.id == ENABLED)
                    .map(|row| matches!(row.row.value.as_str(), "1" | "true"))?;
                Some((on, view.rows.len()))
            };
            let before = chip(shell);
            shell.look_write(ENABLED, "true", cx);
            let turned_on = (written(shell, ENABLED), chip(shell));
            let layer_after = own(shell);
            shell.look_write(ENABLED, "false", cx);
            let turned_off = chip(shell);
            (before, turned_on, turned_off, layer_before == layer_after)
        });
        self.check(
            "the switch of Chip under Module slots turns the chip on in the Theme and the part has its lines",
            matches!(outcome.0, Some((false, _)))
                && matches!(outcome.1.0.as_deref(), Some("1" | "true"))
                && matches!(outcome.1.1, Some((true, lines)) if lines > 1),
            format!("before {:?}, after {:?}", outcome.0, outcome.1),
        );
        self.check(
            "it turns off again, and no appearance of the Bar was started for it",
            matches!(outcome.2, Some((false, _))) && outcome.3,
            format!("off {:?}, same layer {}", outcome.2, outcome.3),
        );
    }

    /// Step 11: the strip of the modules heads the `Look` of an instance and nothing else; a module
    /// placed in it opens on `Look`, and the way back is the instance, still on `Look`.
    fn modules_strip(&mut self) {
        let outcome = self.with(|shell, window, cx| {
            let t = loof_gpui_kit::tokens::tokens(cx);
            let instance = Object::instance(ObjectKind::Dock, MAIN);
            let module = Object::module(
                ObjectKind::Dock,
                MAIN,
                loof_settings_model::objects::Zone::Center,
                0,
                "applications",
            );
            // The band is in the `Modules` of the page of the instance, not on the
            // page of a part of its appearance, never on the page of a module.
            let look = Selection::new(instance.clone());
            let mut part = look.clone();
            let on_instance = shell.opt_band(&t, &look, window, cx).is_some()
                && part.descend_part("dock.items")
                && shell.opt_band(&t, &part, window, cx).is_none();
            let on_module = shell
                .opt_band(&t, &Selection::new(module.clone()), window, cx)
                .is_some();
            let on_type = shell
                .opt_band(
                    &t,
                    &Selection::new(Object::module_type("applications")),
                    window,
                    cx,
                )
                .is_some();
            shell.carve.select(Selection::new(instance.clone()));
            shell.carve_select(module.clone(), cx);
            let opened = (
                shell.carve.selection().object() == &module,
                shell.carve.selection().face() == loof_settings_model::carve::Face::Look,
            );
            shell.carve.go_up(false);
            let back = (
                shell.carve.selection().object() == &instance,
                shell.carve.selection().face() == loof_settings_model::carve::Face::Look,
            );
            (on_instance, on_module, on_type, opened, back)
        });
        self.check(
            "the strip of the modules is in the page of an instance and on no part, module page or type",
            outcome.0 && !outcome.1 && !outcome.2,
            format!("{outcome:?}"),
        );
        self.check(
            "a chip opens the page of the module and the way back is the page of the instance",
            outcome.3 == (true, true) && outcome.4 == (true, true),
            format!("{:?} {:?}", outcome.3, outcome.4),
        );
    }

    /// Step 13, `Reset to what the Theme ships`: on a shipped Theme, the window of a saved
    /// value of the user's offers it; it writes the draft in one step with its sentence, the action
    /// is gone once the value is the Theme's, and `Undo` gives the value back.
    fn theme_reset(&mut self) {
        let offered = self.with(|shell, _, _| {
            super::demo::ship_theme(
                shell,
                &[(RESET_KEY, super::demo::SHIPPED_OPACITY)],
                &[(RESET_KEY, "0.82")],
            );
            shell.look.log.clear();
            shell.look.after = None;
            shell.carve.select(super::demo::reset_page());
            theme_reset_of(shell)
        });
        self.check(
            "the window offers Reset to what the Theme ships on a value the shipped Theme does not have",
            offered
                == Some(WhyAction::ResetToTheme {
                    value: Some(super::demo::SHIPPED_OPACITY.to_owned()),
                }),
            format!("{offered:?}"),
        );
        let Some(action) = offered else {
            return;
        };
        let (value, steps, sentence, again) = self.with(|shell, _, cx| {
            let before = shell.look.log.len();
            shell.look_window_act(RESET_KEY, &BlockAct::Why(action), cx);
            (
                written(shell, RESET_KEY),
                shell.look.log.len() - before,
                shell.look.sentence_of(RESET_KEY).map(str::to_owned),
                theme_reset_of(shell),
            )
        });
        self.check(
            "it writes the shipped value in one step, with its sentence",
            value.as_deref() == Some(super::demo::SHIPPED_OPACITY)
                && steps == 1
                && sentence.as_deref() == Some("As the Theme ships it · Undo"),
            format!("{value:?}, {steps} step(s), {sentence:?}"),
        );
        self.check(
            "the action is gone once the value is the Theme's",
            again.is_none(),
            format!("{again:?}"),
        );
        let (restored, back) = self.with(|shell, _, cx| {
            shell.look_undo(cx);
            (written(shell, RESET_KEY), theme_reset_of(shell))
        });
        self.check(
            "Undo gives the value of the user back, and the action with it",
            restored.as_deref() == Some("0.82") && back.is_some(),
            format!("{restored:?}, {back:?}"),
        );
    }

    /// 7. `Esc`, in order.
    fn escape(&mut self) {
        let trail = self.with(|shell, _, cx| {
            let mut selection = dock(shell);
            selection.descend_part("dock.items");
            shell.carve.select(selection.clone());
            // A gesture and the table are both open.
            shell.look_write(OPACITY, "0.5", cx);
            shell.look.every.open = Some(selection);
            let mut trail: Vec<String> = Vec::new();
            for _ in 0..8 {
                let before = (
                    shell.look.gesture.is_some(),
                    shell.carve.selection().clone(),
                );
                if !shell.carve_escape(cx) {
                    trail.push("stays".to_owned());
                    break;
                }
                let step = if before.0 && shell.look.gesture.is_none() {
                    "gesture"
                } else if shell.carve.selection() != &before.1 {
                    "up"
                } else {
                    "?"
                };
                trail.push(step.to_owned());
            }
            // `All` is a mode: Esc goes through it and leaves it open.
            let all = shell.look.every.open.take().is_some();
            (trail, written(shell, OPACITY), all)
        });
        self.check(
            "Esc ends the gesture, leaves `All` as it is, goes up, then stays",
            trail.0 == ["gesture", "up", "up", "stays"] && trail.1.is_none() && trail.2,
            format!("{:?}, opacity {:?}", trail.0, trail.1),
        );
    }
}
