//! The Settings shell: the window state and its actions, without the drawing (see `chrome`).
//!
//! [`Shell`] brings together the Settings model (`loof-settings-model`: the three drafts, the cost,
//! the queries, the route), the core client and the window state (changes panel, close
//! confirmation). It holds the contract:
//!
//! - the core snapshot replaces the baselines and the drafts ([`SettingsModel::adopt_snapshot`]),
//!   but the toast offers "Keep my changes": the discarded drafts are replayed onto the new
//!   state, until the next edit or the end of the delay;
//! - the Save button of the foot is adaptive (**Save** or **Save and restart**, according to
//!   [`SettingsModel::save_label`]); **Save live only** when the configuration is also modified;
//!   no restart without the label announcing it;
//! - `settings.save`, then the answer to the model; after a successful Save the client itself ends
//!   the previews (the core does not) and restarts the core if `restart_required`;
//! - closing the window with pending changes asks for confirmation; a save that
//!   fails does not close.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use futures::StreamExt;
use futures::channel::mpsc::UnboundedReceiver;
use gpui::{
    AnyWindowHandle, AppContext, Context, Entity, FocusHandle, SharedString, Subscription, Task,
    Window,
};
use loof_gpui_kit::text_input::{TextInput, TextInputEvent};
use loof_gpui_kit::toast::{ToastCenter, ToastId, ToastKind};
use loof_ipc::settings::method;
use loof_settings_model::recap::{Kept, SaveView};
use loof_settings_model::route::{Element, Route};
use loof_settings_model::save::{SaveBlocker, SaveOutcome, SaveRequest, SaveScope};
use loof_settings_model::validation::{ConfigValidation, VALIDATION_DELAY, request_params};
use loof_settings_model::{Entry, SettingsModel, Snapshot};
use serde_json::{Value, json};

use crate::client::{CallError, Client, Notice};
use crate::control::Control;
use crate::frame::{Frame, Mode};
use crate::gates::rows::Source;
use crate::gates::{Gates, GatesEvent};
use crate::kinds::{KindWidget, widget_for_param};
use crate::mode::{Page, SwitchTiming};
use crate::model::{Link, Model, Restart, Rpc};
use crate::previews::{PreviewOp, Previews};
use crate::restart;

/// The development pages, outside the Settings path: connection diagnostics, proofs of the
/// blocking prerequisites and the demonstration of the widgets by `kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DevPage {
    Diagnostics,
    Gates,
    Kinds,
}

impl DevPage {
    /// The page requested by `LOOF_SETTINGS_GPUI_PAGE`.
    pub fn from_env(value: &str) -> Option<Self> {
        match value {
            "diagnostics" => Some(Self::Diagnostics),
            "gates" => Some(Self::Gates),
            "kinds" => Some(Self::Kinds),
            _ => None,
        }
    }
}

/// What the save does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum After {
    Nothing,
    /// Save, then close the window (the window's close asked for the recap, see [`ClosePrompt`]).
    Close,
}

/// The window's close is waiting on the recap sheet (`WM_CLOSE` with drafts): there is no
/// close dialog any more, the one Save is the recap. The marker lives as long as the sheet is open;
/// a Save that leaves no draft, or Discard, then closes the window.
#[derive(Debug, Clone, Copy, Default)]
pub struct ClosePrompt;

/// The preview coalescing delay: a slider being dragged does not cost a round trip per pixel
/// (`scheduleDesktopThemePreview` of the old Settings).
const PREVIEW_DEBOUNCE: Duration = Duration::from_millis(90);
/// How long "Keep my changes" stays offered after a core state has replaced drafts
/// (`Shell::undo_window`, which the automated tests shorten).
const UNDO_WINDOW: Duration = Duration::from_secs(30);
/// How long the drafts a previous Settings left on disk stay offered, in undo windows: long
/// enough to see the toast after the window opened.
const KEPT_DRAFTS_WINDOWS: u32 = 10;
/// The drafts file is written this long after the first change it has not seen yet: a
/// slider being dragged writes it a few times, not on every step.
const DRAFTS_WRITE_DELAY: Duration = Duration::from_secs(1);

/// What a gesture that would lose the drafts waits for once the recap sheet it opened is answered:
/// a Save that leaves nothing pending, or a Discard, lets it go on; a
/// Cancel calls it off.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AfterRecap {
    /// `Restart gloof`.
    RestartGloof,
    /// Installing an update, which restarts gloof.
    ApplyUpdate {
        version: String,
        accept_unproven: bool,
    },
}

/// `settings-drafts.json` of the profile.
fn drafts_file() -> Option<std::path::PathBuf> {
    loof_profile::Profile::current()
        .ok()
        .and_then(|profile| profile.settings_drafts_file())
}

/// A save is longer than a read: atomic write of several files.
const SAVE_TIMEOUT: Duration = Duration::from_secs(20);

pub struct Shell {
    pub(crate) client: Client,
    /// Pick, the spike (`LOOF_PICK_SPIKE=1`).
    pub(crate) picking: crate::pick::Picking,
    /// The layer of the desktop (the footprints of the new objects), which outlives Pick.
    pub(crate) layer: crate::pick::Layer,
    /// State of the core link (diagnostics page, header banner).
    pub conn: Model,
    pub settings: SettingsModel,
    pub dev: Option<DevPage>,
    pub gates: Entity<Gates>,
    pub toasts: Entity<ToastCenter>,
    /// Text fields of the demonstration page, per setting.
    pub(crate) text_inputs: HashMap<String, Entity<TextInput>>,
    /// UI state of the Theme controls and of the color picker (Carve's Look and the Effects pages).
    pub(crate) theme_ui: crate::theme::ThemeUi,
    /// State of the Advanced page (scroll, active rail section).
    pub(crate) advanced: crate::advanced::State,
    /// Carve's Launcher face: the shortcut capture, the status the core reported.
    pub(crate) launcher: crate::launcher::State,
    /// Deferred validation of the configuration (`settings.validate`, 220 ms): problems per field.
    pub(crate) validation: ConfigValidation,
    validation_timer: Option<Task<()>>,
    pub(crate) previews: Previews,
    /// Last core answer to a preview call (`previewing`, `ended`, `invalid`, or the failure).
    pub(crate) preview_status: Option<String>,
    preview_timer: Option<Task<()>>,
    pub(crate) saving: bool,
    pub(crate) banner: Option<SharedString>,
    /// An instance of another build asked for this window while changes were unsaved: the
    /// banner that offers `Restart Settings`, until it is closed.
    pub(crate) other_build: Option<crate::instance::OtherBuild>,
    /// The banner a refused live preview put up: the next accepted preview takes it down, and
    /// any other message stays.
    preview_banner: Option<SharedString>,
    /// The banner telling how the core read `gloof.toml` was closed; the next snapshot
    /// shows it again.
    pub(crate) config_load_dismissed: bool,
    /// The Updates page's own state.
    pub(crate) updates: crate::updates::Ui,
    /// The dot that tells an update waits, and its pulses.
    pub(crate) update_dot: crate::update_dot::Ui,
    pub(crate) changes_open: bool,
    /// The sidebar collapsed to a column of icons.
    pub(crate) sidebar_collapsed: bool,
    /// The lines of the column, kept until the draft or the screens change, and the sheet
    /// `Add a new bar` / `Add a new dock` of its sections.
    pub(crate) column: crate::column::ColumnUi,
    /// The `Reset` sheet.
    pub(crate) your_changes_ui: crate::your_changes::YourChangesUi,
    /// Developer mode of Advanced › Developer: gloof's development tools.
    pub(crate) developer_mode: bool,
    /// The performance recipe of Advanced › Developer: its dialog, its run, its last result.
    pub(crate) perf: crate::perf_recipe::State,
    /// The Go to… palette when open (Ctrl K).
    pub(crate) goto: Option<crate::goto::GotoUi>,
    /// The tour when open, at its step (first launch or System › About).
    pub(crate) tour: Option<crate::tour::TourUi>,
    /// The tips of the pages, shown on their first visit.
    pub(crate) tips: crate::tips::Tips,
    /// The window height at the last paint: sizes the Home map and the dialogs.
    pub(crate) viewport_height: Cell<f32>,
    /// Its width: enough to estimate the size of the Overview card on screen.
    pub(crate) viewport_width: Cell<f32>,
    /// The composed values of the Theme from which the Settings tokens are drawn (`tokens`).
    pub(crate) theme_values: Option<loof_settings_model::Values>,
    /// The state of the Library page.
    pub(crate) library: crate::library::LibraryUi,
    /// The Third-party licenses page while it is open; dropped when the window leaves it.
    pub(crate) licenses: Option<crate::licenses::LicensesUi>,
    /// The component the licenses page opens on, once (the Weather Module's `Licenses`).
    pub(crate) licenses_query: Option<String>,
    pub(crate) close_prompt: Option<ClosePrompt>,
    /// Handle of the root: the focus returns to it when a panel or a dialog closes, so that Tab and
    /// Esc keep reaching the window's actions.
    pub(crate) root_focus: FocusHandle,
    /// Handle of the page body (outside the header). A click in an area without a control places
    /// the focus there: Esc and Tab then stay in the window, and the keyboard run sheet knows
    /// whether the focus is in the page (`contains_focused`).
    pub(crate) body_focus: FocusHandle,
    /// State of the option editors Carve's Options face shares: text fields, Manage
    /// applications, the date and Gloofy editors.
    pub(crate) objects: crate::objects::Objects,
    /// The "Keep my changes" toast offered after an adoption that discarded drafts, and the token
    /// of the undo it offers.
    pub(crate) dropped_toast: Option<(ToastId, u64)>,
    /// The core a partial Save is restarting: until its replacement is adopted, what the recap left
    /// out comes back by itself.
    left_out_of: Option<u32>,
    /// The delay of that undo ([`UNDO_WINDOW`]).
    pub(crate) undo_window: Duration,
    /// The write of the drafts file that is due, see [`Shell::keep_drafts_soon`].
    drafts_write: Option<Task<()>>,
    /// The drafts a previous Settings left on disk were looked for: at the first snapshot only.
    kept_drafts_read: bool,
    /// What `Restart gloof` or an update waits for: the recap sheet it opened.
    pub(crate) after_recap: Option<AfterRecap>,
    /// The page the core asked this Settings to open on (`system.open_settings`, `launch`), waiting
    /// for the first snapshot: the Docks it may name are not known before.
    pub(crate) pending_request: Option<crate::launch::Request>,
    pub(crate) window: AnyWindowHandle,
    /// Carve (compact) or Settings (full): the form of the one window (`mode`). Which page it shows
    /// is `page`.
    pub(crate) mode: Mode,
    /// The page the window shows: Carve, or the page the router holds (`mode`). The router is not
    /// touched by it, so the page Settings comes back to, its tab and its sheet are the ones it
    /// left, and the history of `Previous` gains no entry from a visit to Carve.
    pub(crate) page: Page,
    /// The one history of the window, pages and steps of Carve in the order they were lived
    /// (`window_history`). The form of the window is never in it.
    pub(crate) history: loof_settings_model::history::History,
    /// The window is being widened by a step of the history: until it has, the history does not
    /// read the window (it would see the place it has already left).
    pub(crate) history_hold: Option<(Mode, std::time::Instant)>,
    /// What the toggle folded into the column, for the `Expand` that follows (`mode::FormReturn`).
    pub(crate) form_return: Option<crate::mode::FormReturn>,
    /// `Select on desktop` started from the full window folded it: the form `Done` gives back.
    pub(crate) select_return: Option<crate::mode::SelectReturn>,
    /// Where the desktop last opened the editor on each Bar and Dock (the point of the right-click and
    /// the rectangle of the object, by its name): `Compact` stands against the object of the page
    /// there.
    pub(crate) entry_anchors: HashMap<String, crate::frame::Placement>,
    /// The scroll of the main area of the pages the history gives back as they were (Home, the
    /// Library, Carve), by the id of the area (`window_history::Shell::scroll_handle`).
    pub(crate) scrolls: RefCell<HashMap<String, gpui::ScrollHandle>>,
    /// The window's Win32 frame, saved placements included (`frame`).
    pub(crate) frame: Frame,
    /// The control window: the `Esc` hotkey and the mode requests of a second instance (`control`).
    pub(crate) control: Option<Control>,
    /// The last switch of mode, as the self-test reads it.
    pub(crate) last_switch: Rc<RefCell<SwitchTiming>>,
    /// The motion between the two forms: the width the page keeps while the edge slides, and what the
    /// last one did (`form_motion`).
    pub(crate) form_motion: crate::form_motion::State,
    /// What had the keyboard focus in full Settings while the window is Carve: it gets it back.
    pub(crate) full_focus: Option<FocusHandle>,
    /// Carve's view state: the session of the model (selection, mode) (`carve`).
    pub(crate) carve: crate::carve::State,
    /// The windows of the rows: which one is open, pinned or previewed, and in which form.
    pub(crate) row_window: crate::carve::row_window::RowWindowUi,
    /// The recap sheet of the one Save (`carve::recap`); open while `changes_open`.
    pub(crate) recap: crate::carve::recap::RecapUi,
    /// The Look face's row state: gesture, sentence after it, queued writes (`carve::look`).
    pub(crate) look: crate::carve::look::LookUi,
    /// What Home keeps of its gestures on the map: the menu of an object, a drag, `Place`.
    pub(crate) home: crate::home_gestures::HomeUi,
    /// Follows the window's activation to register the `Esc` hotkey only while it is needed.
    _activation: Subscription,
}

impl Shell {
    pub fn new(
        client: Client,
        mut notices: UnboundedReceiver<Notice>,
        start: Option<DevPage>,
        launch: Option<crate::launch::Request>,
        start_mode: Mode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let gates = cx.new(Gates::new);
        cx.subscribe_in(
            &gates,
            window,
            |this, _, event: &GatesEvent, window, cx| match event {
                GatesEvent::Back => this.show_dev(Some(DevPage::Diagnostics), window, cx),
            },
        )
        .detach();
        let toasts = cx.new(|_| ToastCenter::new());
        // Closing goes through the confirmation.
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            weak.update(cx, |shell, cx| shell.should_close(window, cx))
                .unwrap_or(true)
        });
        // The client's notifications feed the shell; the task sleeps between two messages.
        cx.spawn(async move |this, cx| {
            while let Some(notice) = notices.next().await {
                if this
                    .update(cx, |shell, cx| shell.apply_notice(notice, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        // The control window answers `Esc` while Carve is not in the foreground, and the mode a
        // second instance asks for.
        let control = loof_profile::Profile::current()
            .ok()
            .and_then(|profile| Control::create(&profile.settings_window_title()));
        let control = control.map(|(control, mut events)| {
            cx.spawn(async move |this, cx| {
                while let Some(event) = events.next().await {
                    if this
                        .update(cx, |shell, cx| shell.on_control(event, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
            control
        });
        // A screen plugged in or out: Home follows it without a new snapshot. The messages
        // come in bursts: the last one of a burst asks.
        let mut displays = crate::frame::watch_displays();
        cx.spawn(async move |this, cx| {
            while displays.next().await.is_some() {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(400))
                    .await;
                while displays.try_recv().is_ok() {}
                if this
                    .update(cx, |shell, cx| shell.refresh_monitors(cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let activation = cx.observe_window_activation(window, |shell, window, cx| {
            shell.sync_hotkey();
            shell.on_restored(cx);
            // The window coming back to the front reads the screens too: a change missed while
            // no message came.
            if window.is_window_active() {
                shell.refresh_monitors(cx);
            }
        });
        let opening = crate::layout::opening_size(&loof_gpui_kit::tokens::tokens(cx));
        crate::frame::set_full_open(opening);
        let mut this = Self {
            client,
            picking: crate::pick::Picking::default(),
            layer: crate::pick::Layer::default(),
            conn: Model::default(),
            settings: SettingsModel::new(),
            dev: None,
            gates,
            toasts,
            text_inputs: HashMap::new(),
            theme_ui: crate::theme::ThemeUi::new(),
            advanced: crate::advanced::State::load(),
            launcher: crate::launcher::State::default(),
            validation: ConfigValidation::new(),
            validation_timer: None,
            previews: Previews::default(),
            preview_status: None,
            preview_banner: None,
            preview_timer: None,
            saving: false,
            banner: None,
            other_build: None,
            config_load_dismissed: false,
            updates: crate::updates::Ui::default(),
            update_dot: crate::update_dot::Ui::default(),
            changes_open: false,
            sidebar_collapsed: crate::nav_mode::load_sidebar_collapsed(),
            column: crate::column::ColumnUi::default(),
            your_changes_ui: crate::your_changes::YourChangesUi::default(),
            developer_mode: crate::ui_prefs::developer_mode(),
            perf: crate::perf_recipe::State::default(),
            goto: None,
            // No tutorial on top of a development page, nor on top of Carve.
            tour: crate::tour::at_start(cx).filter(|_| start.is_none() && start_mode == Mode::Full),
            tips: crate::tips::Tips::load(),
            // Until the first paint reads the window: the size it opens at.
            viewport_height: Cell::new(opening.1),
            viewport_width: Cell::new(opening.0),
            theme_values: None,
            library: crate::library::LibraryUi::new(cx),
            licenses: None,
            licenses_query: None,
            close_prompt: None,
            root_focus: cx.focus_handle(),
            body_focus: cx.focus_handle(),
            objects: crate::objects::Objects::default(),
            dropped_toast: None,
            left_out_of: None,
            undo_window: UNDO_WINDOW,
            drafts_write: None,
            kept_drafts_read: false,
            after_recap: None,
            pending_request: None,
            window: window.window_handle(),
            // The window is created as full Settings; a Carve start is a first switch (below).
            mode: start_mode,
            page: Page::of(start_mode),
            history: loof_settings_model::history::History::new(
                loof_settings_model::history::Stop::new(
                    if Page::of(start_mode) == Page::Carve {
                        loof_settings_model::history::Page::Carve
                    } else {
                        loof_settings_model::history::Page::Settings
                    },
                    Route::new(Element::Overview),
                    loof_settings_model::carve::Selection::default(),
                ),
            ),
            history_hold: None,
            form_return: None,
            select_return: None,
            entry_anchors: HashMap::new(),
            scrolls: RefCell::new(HashMap::new()),
            frame: Frame::of(window, (crate::nav_mode::min_width(), crate::MIN_SIZE.1)),
            control,
            last_switch: Rc::new(RefCell::new(SwitchTiming::default())),
            form_motion: crate::form_motion::State::default(),
            full_focus: None,
            carve: crate::carve::State::default(),
            row_window: crate::carve::row_window::RowWindowUi::default(),
            recap: crate::carve::recap::RecapUi::default(),
            look: crate::carve::look::LookUi::default(),
            home: crate::home_gestures::HomeUi::default(),
            _activation: activation,
        };
        window.focus(&this.root_focus);
        // The element that had the focus is gone (the list of the Library lays its cards out again
        // when a sheet opens beside it): without this, no key reaches the window's actions any more,
        // Esc and Tab included.
        cx.on_focus_lost(window, |shell, window, _| {
            window.focus(&shell.body_focus);
        })
        .detach();
        this.show_dev(start, window, cx);
        // Started by the core on a page, or on Carve next to an object: the window opens on it at
        // once, without a "back" to Overview; what needs the first snapshot waits for it
        // (`begin_launch`, `apply_notice`). Carve starts hidden and shows itself compact without
        // taking the focus.
        this.begin_launch(launch, start_mode, cx);
        this
    }

    // -----------------------------------------------------------------------------------------
    // Core
    // -----------------------------------------------------------------------------------------

    pub fn apply_notice(&mut self, notice: Notice, cx: &mut Context<Self>) {
        // The nominal capture holds the link it was given: the client, which finds no core, would
        // report it lost.
        if crate::offline::link_held()
            && matches!(notice, Notice::Disconnected(_) | Notice::Connecting)
        {
            return;
        }
        self.conn.apply(&notice);
        self.sync_update_dot(cx);
        match &notice {
            Notice::Snapshot(snapshot) => {
                // A new snapshot is a new core, or one that has just restarted: the Launcher
                // status is asked again.
                self.launcher.expire_status();
                self.adopt(snapshot, cx);
                if let Some(request) = self.pending_request.take() {
                    self.run_request_soon(request, cx);
                }
            }
            // The shell asks for a page (`system.open_settings`): navigate in place.
            Notice::Event { topic, payload, .. }
                if topic == loof_ipc::system::OPEN_SETTINGS_TOPIC =>
            {
                self.receive_request(payload, cx)
            }
            // What the shell says lies under the pointer, or was clicked.
            Notice::Event { topic, payload, .. } if topic == loof_ipc::pick::TOPIC_PICK => {
                self.adopt_pick_event(payload, cx)
            }
            // Where Repair gloof stands.
            Notice::Event { topic, payload, .. }
                if topic == loof_ipc::maintenance::REPAIR_TOPIC =>
            {
                self.adopt_repair_event(payload, cx)
            }
            // Each connection asks the core where the update stands.
            Notice::Connected(_) => {
                self.refresh_update(cx);
                // A sweep asked for at a cold start (before the link) plays now, if still fresh.
                self.replay_entry_sweep(cx);
                // A new link: the shell holds no sample of a page any more; the next frame
                // asks again.
                self.carve.entry.sample_sent = None;
                self.carve.entry.sampled = None;
            }
            // The core releases the previews with the connection; what it said about the Launcher
            // is no longer true.
            Notice::Disconnected(_) => {
                self.previews.reset();
                self.launcher.forget_status();
                // The host forgets the outline with the link: the next page Carve is swept anew.
                self.carve.entry.welcomed = false;
            }
            _ => {}
        }
        cx.notify();
    }

    /// The core snapshot replaces the baselines and the drafts.
    fn adopt(&mut self, snapshot: &crate::client::Snapshot, cx: &mut Context<Self>) {
        let dropped = self.settings.has_pending_changes();
        let model_snapshot = Snapshot {
            revision: snapshot.revision.clone(),
            config: snapshot.config.clone(),
            registry: snapshot.registry.clone(),
            appearance: snapshot.appearance.clone(),
            effects: snapshot.effects.clone(),
        };
        // The installed Modules (Library): a block of the snapshot that the state model does not
        // carry.
        self.settings.adopt_modules(&snapshot.modules);
        // The Setups of the library (`appearance.setups`); their analyses are asked for again.
        self.settings.adopt_setups(&snapshot.appearance["setups"]);
        self.library.analysing.clear();
        self.settings
            .adopt_config_load(snapshot.config_load.clone());
        self.config_load_dismissed = false;
        match self.settings.adopt_snapshot(&model_snapshot) {
            Ok(()) => {
                self.banner = None;
                if dropped {
                    if self.left_out_of.is_some() {
                        self.keep_left_out(cx);
                    } else {
                        self.offer_dropped_changes(cx);
                    }
                }
                // The first state of the core: the drafts a Settings that ended without being asked
                // left on disk are offered.
                if !std::mem::replace(&mut self.kept_drafts_read, true) {
                    self.offer_kept_drafts(cx);
                }
                // The replacement core is the one adopted: the Save's restart is over.
                if self
                    .left_out_of
                    .is_some_and(|pid| self.conn.core_pid != Some(pid))
                {
                    self.left_out_of = None;
                }
            }
            Err(error) => {
                self.banner =
                    Some(format!("The core's settings could not be read: {error}").into());
            }
        }
        self.gates.update(cx, |gates, cx| {
            gates.set_registry(&snapshot.registry, Source::Core, cx)
        });
        self.objects.adopt_monitors(&snapshot.monitors);
        self.ensure_text_inputs(cx);
        self.validation.reset();
        self.validation_timer = None;
        self.changed(cx);
    }

    /// Control RPC round trip on the configuration: `settings.validate`, which changes nothing on
    /// the core side. Launched when the diagnostics page opens.
    pub fn probe_rpc(&mut self, cx: &mut Context<Self>) {
        self.conn.rpc = Rpc::Pending;
        cx.notify();
        let started = std::time::Instant::now();
        let call = self.client.call(
            method::VALIDATE,
            json!({ "config": self.settings.config().draft() }),
        );
        cx.spawn(async move |this, cx| {
            let outcome = call.await;
            let millis = started.elapsed().as_millis();
            let _ = this.update(cx, |this, cx| {
                this.conn.rpc = match outcome {
                    Ok(result) => Rpc::of_validation(&result, millis),
                    Err(error) => Rpc::Failed(error.to_string()),
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks the core for the screens (`settings.monitors`, the snapshot's `monitors` read now) and
    /// adopts them: Home's map and its band of objects whose screen is not available follow a screen
    /// plugged in or out. The drafts and what is saved are not touched. An old core that does
    /// not know the method, or no core: nothing changes.
    pub(crate) fn refresh_monitors(&mut self, cx: &mut Context<Self>) {
        if crate::inert::is_on() || self.settings.registry().params().is_empty() {
            return;
        }
        let call = self.client.call(method::MONITORS, json!({}));
        cx.spawn(async move |this, cx| {
            let Ok(monitors) = call.await else {
                return;
            };
            if !monitors.is_array() {
                return;
            }
            let _ = this.update(cx, |shell, cx| {
                shell.objects.adopt_monitors(&monitors);
                cx.notify();
            });
        })
        .detach();
    }

    // -----------------------------------------------------------------------------------------
    // Navigation
    // -----------------------------------------------------------------------------------------

    pub fn navigate(&mut self, route: Route, cx: &mut Context<Self>) {
        // An old route that names a layer under the Themes tab lands on the Layers tab...
        let route = loof_settings_model::catalog::canonical_route(&self.settings, route);
        // ...and the layers left the Library for the `Layers` page of the column:
        // `library/layers` is an alias of it.
        if matches!(
            route.element(),
            Element::Library {
                tab: loof_settings_model::route::LibraryTab::Layers,
                ..
            }
        ) {
            self.library_open_carve(
                loof_settings_model::carve::Selection::new(
                    loof_settings_model::carve::Object::Composition,
                ),
                cx,
            );
            return;
        }
        // The old Objects pages (4G1) and the Theme, Effects and Composition pages (4G2) are gone:
        // their routes only parse, and resolve into Carve or the Library (`Shell::library_open`,
        // the launch plan, Go to…). A page for one would draw nothing.
        debug_assert!(
            !crate::objects::is_objects_element(route.element())
                && !matches!(
                    route.element(),
                    Element::Theme { .. }
                        | Element::Effects { .. }
                        | Element::Composition
                        // The page Carve is the shell's (`Shell::show_carve_page`), not the router's.
                        | Element::Carve
                ),
            "{} is no page of Settings: resolve it with the legacy resolver",
            route.to_path()
        );
        // The place the page is left from goes in the history before anything moves.
        self.note_history(cx);
        self.dev = None;
        self.launcher.leave();
        // A page of Settings is shown in the full window; in the column the switch to it brings it.
        self.show_settings_page();
        // A route that names a usage filter (Home's cards: `In use`) sets the Library's; one that
        // does not leaves the filter where the user put it.
        if let Some(usage) = route.usage() {
            self.library.usage = usage;
        }
        self.settings.router_mut().navigate(route);
        cx.notify();
    }

    /// The mouse Previous / Next buttons (XBUTTON1 / XBUTTON2): `Previous` and `Next` of the one
    /// history, like `Alt+←` and `Alt+→`, in both forms of the window. Nothing behind a modal layer
    /// (the recap sheet, a dialog, `Go to…`), nor when there is nowhere to go from. On a
    /// development page, "Previous" leaves it, like its header arrow.
    pub fn mouse_navigate(
        &mut self,
        direction: gpui::NavigationDirection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match direction {
            gpui::NavigationDirection::Back => self.previous(window, cx),
            gpui::NavigationDirection::Forward => self.next(window, cx),
        }
    }

    pub fn show_dev(&mut self, page: Option<DevPage>, window: &mut Window, cx: &mut Context<Self>) {
        self.dev = page;
        match page {
            Some(DevPage::Gates) => self.gates.read(cx).focus_first(window),
            Some(DevPage::Diagnostics) => self.probe_rpc(cx),
            _ => {}
        }
        cx.notify();
    }

    // -----------------------------------------------------------------------------------------
    // Editing
    // -----------------------------------------------------------------------------------------

    /// Writes a value into the draft that carries the setting (widget engine by `kind`).
    pub fn edit_param(&mut self, id: &str, raw: &str, cx: &mut Context<Self>) {
        if !self.edit_allowed(id, raw, cx) {
            return;
        }
        match self.settings.set_param_value(id, raw) {
            Ok(()) => self.changed(cx),
            Err(error) => self.toast(ToastKind::Error, error.to_string(), cx),
        }
    }

    /// The guards of a write of `raw` into `id`: Theme library unavailable, material this machine
    /// does not render. `false` (and a message) when it is refused.
    pub(crate) fn edit_allowed(&mut self, id: &str, raw: &str, cx: &mut Context<Self>) -> bool {
        // A Setup being tried on is kept or taken off before anything else changes.
        if self.refuse_while_trying_on(cx) {
            return false;
        }
        let is_theme = self
            .settings
            .registry()
            .param(id)
            .is_some_and(|param| param.document == "theme");
        if is_theme && !self.settings.appearance_available() {
            let reason = self.settings.appearance_unavailable_reason();
            let reason = if reason.is_empty() {
                "not available"
            } else {
                reason
            };
            self.toast(
                ToastKind::Error,
                format!("The Theme cannot be edited: the core's Theme library is {reason}."),
                cx,
            );
            return false;
        }
        // A material this machine does not render cannot be chosen; an already stored
        // value stays, with no fallback.
        let material = self
            .settings
            .registry()
            .param(id)
            .is_some_and(|param| param.kind == "material");
        if material
            && let loof_settings_model::material_support::Availability::Blocked(reason) =
                self.settings.material_availability(raw)
        {
            // The reason is a whole sentence of the core: what is missing and what shows instead.
            self.toast(ToastKind::Error, reason, cx);
            return false;
        }
        // The first Theme value written for one object alone starts its own appearance, at once
        // (owner's review: no question).
        if is_theme {
            self.look_start_own_layer(id);
        }
        true
    }

    /// After any modification of a draft: fields, previews, paint.
    pub fn changed(&mut self, cx: &mut Context<Self>) {
        self.end_stale_undo(cx);
        self.sync_tokens(cx);
        self.sync_text_inputs(cx);
        self.sync_validation(cx);
        self.schedule_previews(cx);
        // The gestures this change made go to the activity log, grouped, nothing awaited.
        self.flush_activity(cx);
        self.keep_drafts_soon(cx);
        cx.notify();
    }

    /// The drafts file follows the drafts, a moment after the change: written while
    /// something is pending, removed once nothing is (saved or discarded). Kept as it is while a
    /// "Keep my changes" is offered: what it holds is what the toast would bring back.
    pub(crate) fn keep_drafts_soon(&mut self, cx: &mut Context<Self>) {
        if self.drafts_write.is_some() {
            return;
        }
        self.drafts_write = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DRAFTS_WRITE_DELAY).await;
            let _ = this.update(cx, |shell, _| {
                shell.drafts_write = None;
                shell.write_kept_drafts();
            });
        }));
    }

    /// Writes or removes the drafts file now (see [`Shell::keep_drafts_soon`]).
    fn write_kept_drafts(&self) {
        let Some(path) = drafts_file() else {
            return;
        };
        match self.settings.drafts_to_keep() {
            Some(text) => {
                // Whole or not at all: a Settings that ends while writing leaves the last file.
                let partial = path.with_extension("json.partial");
                if std::fs::write(&partial, text).is_ok() {
                    let _ = std::fs::rename(&partial, &path);
                }
            }
            None if self.settings.dropped_drafts().is_none() => {
                let _ = std::fs::remove_file(&path);
            }
            None => {}
        }
    }

    /// The drafts a Settings that ended without being asked left on disk: set aside, and the
    /// toast offers to keep them, as after a reload from the core.
    fn offer_kept_drafts(&mut self, cx: &mut Context<Self>) {
        let Some(path) = drafts_file() else {
            return;
        };
        let Ok(text) = std::fs::read_to_string(&path) else {
            return;
        };
        if self.settings.set_aside_kept_drafts(&text) {
            let window = self.undo_window * KEPT_DRAFTS_WINDOWS;
            self.offer_set_aside("Settings closed before saving", window, cx);
        } else if !self.settings.has_pending_changes() {
            // Unreadable, or nothing left to bring back: the file has done its job.
            let _ = std::fs::remove_file(&path);
        }
    }

    /// Discards the changes of an entry (changes panel).
    pub fn discard_entry(&mut self, entry: Entry, cx: &mut Context<Self>) {
        self.settings.discard_entry(entry);
        if entry == Entry::Theme {
            self.look.forget_history();
        }
        self.after_discard(cx);
    }

    /// Discards everything (Discard button of the header).
    pub fn discard_all(&mut self, cx: &mut Context<Self>) {
        self.settings.discard_all();
        self.look.forget_history();
        self.after_discard(cx);
        // The recap that the window's close opened was answered with Discard: the window closes.
        if self.close_prompt.take().is_some() {
            self.close_now(cx);
        }
    }

    fn after_discard(&mut self, cx: &mut Context<Self>) {
        if !self.settings.has_pending_changes() {
            self.changes_open = false;
        }
        self.keep_drafts_soon(cx);
        // A Discard ends the previews at once, without waiting for the coalescing.
        self.sync_text_inputs(cx);
        self.sync_validation(cx);
        self.sync_previews_now(false, cx);
        self.flush_activity(cx);
        cx.notify();
    }

    /// The Changes button of the header: opens the recap sheet, or closes it.
    pub fn toggle_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.changes_open {
            self.close_recap(window, cx);
        } else {
            self.open_recap(cx);
        }
    }

    /// Leaves a development page for the current Settings page.
    pub fn leave_dev(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_dev(None, window, cx);
        window.focus(&self.root_focus);
    }

    pub fn toast(
        &mut self,
        kind: ToastKind,
        message: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        let message = message.into();
        self.toasts
            .update(cx, |toasts, cx| toasts.push(kind, message, cx));
    }

    // -----------------------------------------------------------------------------------------
    // Adoption of a core state that can be undone
    // -----------------------------------------------------------------------------------------

    /// The core state has just replaced drafts: the toast says so and offers to keep them. The
    /// model set them aside; "Keep my changes" replays them onto the new state, until the next edit
    /// or the end of the delay ([`Shell::undo_window`]).
    fn offer_dropped_changes(&mut self, cx: &mut Context<Self>) {
        self.offer_set_aside("Reloaded from gloof", self.undo_window, cx);
    }

    /// The toast that offers the drafts the model set aside: `why` they were, for `window`.
    fn offer_set_aside(&mut self, why: &str, window: Duration, cx: &mut Context<Self>) {
        let Some(summary) = self.settings.dropped_drafts() else {
            return;
        };
        let token = summary.token;
        let aside = rubric_list(summary.entries.iter().map(|change| change.label));
        let message = format!("{why}. Set aside: {aside}.");
        let weak = cx.weak_entity();
        let id = self.toasts.update(cx, |toasts, cx| {
            toasts.push_with_action(
                ToastKind::Warning,
                message,
                window,
                "Keep my changes",
                move |_, cx| {
                    let _ = weak.update(cx, |shell, cx| shell.keep_dropped_changes(token, cx));
                },
                cx,
            )
        });
        // A new toast replaces the one of the previous adoption.
        if let Some((previous, _)) = self.dropped_toast.replace((id, token)) {
            self.toasts
                .update(cx, |toasts, cx| toasts.dismiss(previous, cx));
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(window).await;
            let _ = this.update(cx, |shell, cx| {
                shell.settings.forget_dropped_drafts_of(token);
                // Not taken: the file has nothing left to offer.
                shell.keep_drafts_soon(cx);
            });
        })
        .detach();
    }

    /// What the recap left out stays a draft across the restart its Save caused: the user
    /// chose it, there is nothing to ask.
    fn keep_left_out(&mut self, cx: &mut Context<Self>) {
        if let Ok(restored) = self.settings.restore_dropped_drafts()
            && !restored.lost.is_empty()
        {
            self.toast(
                ToastKind::Warning,
                format!("Not restored: {}.", restored.lost.join("; ")),
                cx,
            );
        }
    }

    /// "Keep my changes": replays the discarded drafts onto the new core state. A revision
    /// conflict, if the core has moved again, shows at Save as usual.
    pub fn keep_dropped_changes(&mut self, token: u64, cx: &mut Context<Self>) {
        let current = self.settings.dropped_drafts().map(|summary| summary.token);
        if current != Some(token) {
            self.toast(
                ToastKind::Info,
                "Those changes can no longer be restored.",
                cx,
            );
            return;
        }
        match self.settings.restore_dropped_drafts() {
            Ok(restored) => {
                self.dropped_toast = None;
                self.changed(cx);
                self.changes_open = false;
                if restored.restored.is_empty() && restored.lost.is_empty() {
                    self.toast(ToastKind::Info, "Gloof already has these changes.", cx);
                } else if !restored.restored.is_empty() {
                    let rubrics = rubric_list(restored.restored.iter().map(|change| change.label));
                    self.toast(
                        ToastKind::Success,
                        format!("Changes restored: {rubrics}. Save to apply."),
                        cx,
                    );
                }
                if !restored.lost.is_empty() {
                    self.toast(
                        ToastKind::Warning,
                        format!("Not restored: {}.", restored.lost.join("; ")),
                        cx,
                    );
                }
            }
            Err(error) => self.toast(ToastKind::Info, error.to_string(), cx),
        }
    }

    /// As soon as anything is modified, the undo no longer applies: the toast goes away, the model
    /// forgets what it kept (replaying would overwrite the user's work).
    fn end_stale_undo(&mut self, cx: &mut Context<Self>) {
        let Some((id, _)) = self.dropped_toast else {
            return;
        };
        if self.settings.dropped_drafts().is_some() {
            return;
        }
        self.settings.forget_dropped_drafts();
        self.dropped_toast = None;
        self.toasts.update(cx, |toasts, cx| toasts.dismiss(id, cx));
    }

    // -----------------------------------------------------------------------------------------
    // Text fields of the demonstration page
    // -----------------------------------------------------------------------------------------

    /// One text field per demonstration setting whose widget is a text field.
    fn ensure_text_inputs(&mut self, cx: &mut Context<Self>) {
        let ids = crate::kinds_page::DEMO_PARAMS
            .into_iter()
            .chain(crate::advanced::param_ids());
        for id in ids {
            let is_text = self
                .settings
                .registry()
                .param(id)
                .and_then(widget_for_param)
                == Some(KindWidget::TextField);
            if !is_text || self.text_inputs.contains_key(id) {
                continue;
            }
            let input = cx.new(TextInput::new);
            let param = id.to_owned();
            cx.subscribe(&input, move |this, input, event: &TextInputEvent, cx| {
                if matches!(event, TextInputEvent::Changed) {
                    let value = input.read(cx).value().to_owned();
                    this.edit_param(&param, &value, cx);
                }
            })
            .detach();
            self.text_inputs.insert(id.to_owned(), input);
        }
    }

    /// The fields follow the draft when it changes outside them (Discard, snapshot).
    fn sync_text_inputs(&mut self, cx: &mut Context<Self>) {
        for (id, input) in &self.text_inputs {
            let value = self.settings.param_value(id).unwrap_or_default();
            input.update(cx, |input, cx| {
                if input.value() != value {
                    input.set_value_at_start(&value, cx);
                }
            });
        }
    }

    // -----------------------------------------------------------------------------------------
    // Deferred validation of the configuration
    // -----------------------------------------------------------------------------------------

    /// After any modification of the configuration draft: arms (or rearms) the 220 ms validation
    /// (`markDraftChanged`). With no change of version, does nothing.
    pub(crate) fn sync_validation(&mut self, cx: &mut Context<Self>) {
        let (version, dirty) = {
            let config = self.settings.config();
            (config.version(), config.is_dirty())
        };
        if !self.validation.draft_changed(version, dirty) {
            return;
        }
        self.validation_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(VALIDATION_DELAY).await;
            let _ = this.update(cx, |shell, cx| shell.run_validation(version, cx));
        }));
    }

    /// The `version` timer has expired: the `settings.validate` call goes out if nothing has
    /// changed.
    fn run_validation(&mut self, version: u64, cx: &mut Context<Self>) {
        self.validation_timer = None;
        if !self.validation.begin(version) {
            return;
        }
        if self.conn.link != Link::Connected {
            self.validation
                .finish(version, Err("the core is not connected".to_owned()));
            cx.notify();
            return;
        }
        let call = self.client.call(
            method::VALIDATE,
            request_params(self.settings.config().draft()),
        );
        cx.spawn(async move |this, cx| {
            let outcome = call.await;
            let _ = this.update(cx, |shell, cx| {
                let outcome = outcome.as_ref().map_err(ToString::to_string);
                if shell.validation.finish(version, outcome) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // -----------------------------------------------------------------------------------------
    // Previews
    // -----------------------------------------------------------------------------------------

    fn schedule_previews(&mut self, cx: &mut Context<Self>) {
        self.preview_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PREVIEW_DEBOUNCE).await;
            // The debounced path is the live edit: the surfaces apply it at once.
            let _ = this.update(cx, |shell, cx| shell.sync_previews_now(true, cx));
        }));
    }

    /// Brings the core to the preview state the model wants: the calls go out in order. `immediate`
    /// marks them as a live edit (the debounced path alone): the surfaces apply it at once instead
    /// of animating the change, as they do for Compare, Save and Discard.
    pub fn sync_previews_now(&mut self, immediate: bool, cx: &mut Context<Self>) {
        self.preview_timer = None;
        // While the sheet of Save is open the desktop shows what it would save.
        let ops = if self.changes_open {
            self.previews.plan_kept(&self.settings, &self.recap.kept)
        } else {
            self.previews.plan(&self.settings)
        };
        for op in ops {
            self.send_preview(op, immediate, cx);
        }
        // A session that has just ended gives the tokens back to the saved Theme.
        self.sync_tokens(cx);
        // A draft saved or discarded while the editor is hidden takes the dot off the icon.
        self.sync_tray_dot(cx);
    }

    fn send_preview(&mut self, op: PreviewOp, immediate: bool, cx: &mut Context<Self>) {
        let call = self.client.call(op.method(), op.wire_params(immediate));
        cx.spawn(async move |this, cx| {
            let status = match call.await {
                Ok(result) => {
                    let status = result["status"].as_str().unwrap_or("ok");
                    if let PreviewOp::ThemePreview(sent) = &op {
                        // The core shows these values on all surfaces: Settings follows at once.
                        let _ = this.update(cx, |shell, cx| {
                            if shell.previews.accept_theme_reply(sent, &result) {
                                shell.sync_tokens(cx);
                            }
                        });
                    }
                    if status == "invalid" {
                        log::warn!("{} refused: {result}", op.method());
                    }
                    // The core shows the rest of the draft and names what it set aside.
                    let set_aside = discarded_note(&result);
                    let _ = this.update(cx, |shell, _| match set_aside {
                        Some(note) => shell.show_preview_banner(note),
                        None => shell.clear_preview_banner(),
                    });
                    format!("{}: {status}", op.method())
                }
                Err(error) => {
                    if error == CallError::Disconnected {
                        let _ = this.update(cx, |shell, _| shell.previews.reset());
                    } else {
                        // A refused preview leaves the surfaces on the last accepted values: say
                        // so, instead of letting the edits seem to do nothing.
                        let _ = this.update(cx, |shell, _| {
                            shell.show_preview_banner(format!("Live preview stopped: {error}"))
                        });
                    }
                    log::warn!("{} failed: {error}", op.method());
                    format!("{}: failed ({error})", op.method())
                }
            };
            // The paint (preview status line, ◐ badge) follows the core's answer.
            let _ = this.update(cx, |shell, cx| {
                shell.preview_status = Some(status);
                cx.notify();
            });
        })
        .detach();
    }

    fn show_preview_banner(&mut self, text: String) {
        let text = SharedString::from(text);
        self.banner = Some(text.clone());
        self.preview_banner = Some(text);
    }

    fn clear_preview_banner(&mut self) {
        if let Some(text) = self.preview_banner.take()
            && self.banner.as_ref() == Some(&text)
        {
            self.banner = None;
        }
    }

    // -----------------------------------------------------------------------------------------
    // Saving
    // -----------------------------------------------------------------------------------------

    /// True when a save or a restart is in progress: the buttons are inactive.
    pub fn busy(&self) -> bool {
        self.saving || self.conn.restart == Restart::Waiting
    }

    /// The Save button can be pressed: something to save, the core joined, nothing in progress.
    pub fn can_save(&self) -> bool {
        self.settings.save_label().is_some() && self.conn.link == Link::Connected && !self.busy()
    }

    pub fn save(&mut self, scope: SaveScope, after: After, cx: &mut Context<Self>) {
        self.save_with(scope, after, None, cx);
    }

    /// [`Shell::save`] for what `kept` leaves checked in the recap sheet: the other changes stay
    /// drafts. `None`: everything that is modified.
    pub fn save_with(
        &mut self,
        scope: SaveScope,
        after: After,
        kept: Option<Kept>,
        cx: &mut Context<Self>,
    ) {
        if self.busy() {
            return;
        }
        self.flush_activity(cx);
        // The window is closing: the recap's Save is the last one (see [`ClosePrompt`]).
        let after = if self.close_prompt.is_some() {
            After::Close
        } else {
            after
        };
        let built = match &kept {
            Some(kept) => self.settings.build_save_with(scope, &SaveView::kept(kept)),
            None => self.settings.build_save(scope),
        };
        let request = match built {
            Ok(request) => request,
            Err(error) => {
                self.settings.note_save_blocked(&error.blockers);
                self.flush_activity(cx);
                let text = describe_blockers(&error.blockers);
                self.report_failure(after, text, cx);
                return;
            }
        };
        self.saving = true;
        self.banner = None;
        cx.notify();
        let call =
            self.client
                .call_with_timeout(request.method(), request.params_value(), SAVE_TIMEOUT);
        cx.spawn(async move |this, cx| {
            let outcome = call.await;
            let _ = this.update(cx, |shell, cx| {
                shell.finish_save(&request, outcome, after, cx)
            });
        })
        .detach();
    }

    fn finish_save(
        &mut self,
        request: &SaveRequest,
        outcome: Result<Value, CallError>,
        after: After,
        cx: &mut Context<Self>,
    ) {
        self.saving = false;
        let response = match outcome {
            Ok(response) => response,
            Err(error) => {
                self.report_failure(after, format!("Could not save: {error}"), cx);
                return;
            }
        };
        match self.settings.apply_save_response(request, &response) {
            Err(error) => self.report_failure(after, error.to_string(), cx),
            Ok(SaveOutcome::Saved(report)) => {
                // The recap sheet has done its job, whatever the shell does next.
                let kept_setup = self.recap_saved(cx);
                // A saved Theme changes the composed values: the Settings tokens follow.
                self.sync_tokens(cx);
                self.sync_text_inputs(cx);
                self.sync_validation(cx);
                // The core does not end the previews at save: the client does it, for each draft
                // that has become clean.
                self.sync_previews_now(false, cx);
                if !report.import_warnings.is_empty() {
                    let warnings = report.import_warnings.join(" ");
                    self.toast(ToastKind::Warning, warnings, cx);
                }
                self.keep_drafts_soon(cx);
                if report.restart_required {
                    self.left_out_of = self
                        .conn
                        .core_pid
                        .filter(|_| self.settings.has_pending_changes());
                    self.restart_core(after, cx);
                } else {
                    if kept_setup.is_none() {
                        self.toast(ToastKind::Success, "Saved", cx);
                    }
                    self.finish(after, cx);
                    self.run_after_recap(false, cx);
                }
                // The Keep of a Setup: the toast, and Carve at its root.
                if let Some(name) = kept_setup {
                    self.after_keep(&name, cx);
                }
                // A Try on that asked for this Save first.
                self.library_try_on_after_save(report.restart_required, cx);
            }
            Ok(other) => {
                let detail = other
                    .failure_detail()
                    .unwrap_or_else(|| "Save failed.".into());
                self.report_failure(after, detail, cx);
            }
        }
        cx.notify();
    }

    /// Restarts the core after a save; the link joins the replacement by itself (see
    /// `restart`).
    pub fn restart_core(&mut self, after: After, cx: &mut Context<Self>) {
        self.restart_core_inner(after, true, cx);
    }

    /// The "Restart gloof" gesture of the Advanced page: restarts the core without saving anything.
    /// Drafts do not survive the reconnection (the core snapshot replaces them).
    /// With changes pending, the recap sheet asks first: a Save or a Discard restarts.
    pub fn restart_gloof(&mut self, cx: &mut Context<Self>) {
        if !self.busy() && !self.ask_before(AfterRecap::RestartGloof, cx) {
            self.restart_core_inner(After::Nothing, false, cx);
        }
    }

    /// "Restart gloof" without asking: the end-to-end test of the reload (`snapshot_selftest`),
    /// whose drafts are what it checks.
    pub(crate) fn restart_gloof_now(&mut self, cx: &mut Context<Self>) {
        if !self.busy() {
            self.restart_core_inner(After::Nothing, false, cx);
        }
    }

    /// A gesture that would lose the drafts: with changes pending, the recap sheet opens and
    /// `action` waits for its answer. True when it waits.
    pub(crate) fn ask_before(&mut self, action: AfterRecap, cx: &mut Context<Self>) -> bool {
        if !self.settings.has_pending_changes() {
            return false;
        }
        if !self.changes_open && !self.begin_recap(false, cx) {
            // Pending, but nothing that could be saved or reviewed: nothing to lose.
            return false;
        }
        self.after_recap = Some(action);
        cx.notify();
        true
    }

    /// The recap sheet was answered by a Save or a Discard: what waited goes on, unless changes
    /// were left out (they stay drafts, and the gesture is pressed again). `restarted`: the Save
    /// restarted gloof already, which a `Restart gloof` was for.
    pub(crate) fn run_after_recap(&mut self, restarted: bool, cx: &mut Context<Self>) {
        let Some(action) = self.after_recap.take() else {
            return;
        };
        if self.settings.has_pending_changes() {
            return;
        }
        match action {
            AfterRecap::RestartGloof if restarted => {}
            AfterRecap::RestartGloof => self.restart_core_inner(After::Nothing, false, cx),
            AfterRecap::ApplyUpdate {
                version,
                accept_unproven,
            } => self.send_apply_update(version, accept_unproven, cx),
        }
    }

    /// The restart of the performance recipe: the same path as "Restart gloof". The outcome
    /// reaches the recipe through `perf_restart_done`.
    pub(crate) fn restart_gloof_for_perf(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        if self.busy() || self.conn.core_pid.is_none() || !self.conn.can_restart() {
            return Err("gloof cannot be restarted from here".to_owned());
        }
        self.restart_core_inner(After::Nothing, false, cx);
        Ok(())
    }

    fn restart_core_inner(&mut self, after: After, saved: bool, cx: &mut Context<Self>) {
        let Some(previous_core_pid) = self.conn.core_pid.filter(|_| self.conn.can_restart()) else {
            let text = if saved {
                "Saved, but the core cannot be restarted from here."
            } else {
                "gloof cannot be restarted from here."
            };
            self.report_failure(after, text.to_owned(), cx);
            return;
        };
        self.conn.restart = Restart::Waiting;
        cx.notify();
        let (sender, receiver) = futures::channel::oneshot::channel();
        std::thread::spawn(move || {
            let _ = sender.send(restart::restart_core_and_wait(
                previous_core_pid,
                restart::TIMEOUT,
            ));
        });
        cx.spawn(async move |this, cx| {
            let outcome = receiver
                .await
                .unwrap_or_else(|_| Err("restart thread ended".into()));
            let _ = this.update(cx, |shell, cx| {
                match outcome {
                    Ok(_) => {
                        if shell.conn.restart == Restart::Waiting {
                            shell.conn.restart = Restart::Idle;
                        }
                        let text = if saved {
                            "Saved · restarted"
                        } else {
                            "The core restarted."
                        };
                        shell.toast(ToastKind::Success, text, cx);
                        shell.finish(after, cx);
                        shell.perf_restart_done(Ok(()));
                        // An update that waited for this Save goes now, on the new core.
                        shell.run_after_recap(true, cx);
                    }
                    Err(reason) => {
                        shell.left_out_of = None;
                        shell.after_recap = None;
                        shell.conn.restart = Restart::Failed(reason.clone());
                        shell.perf_restart_done(Err(reason.clone()));
                        let prefix = if saved { "Saved, but the" } else { "The" };
                        shell.report_failure(
                            after,
                            format!("{prefix} core did not restart: {reason}"),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The last gesture of a save that succeeded: the window that was closing closes, unless the
    /// recap left changes out (they are still drafts).
    fn finish(&mut self, after: After, cx: &mut Context<Self>) {
        if after == After::Close && !self.settings.has_pending_changes() {
            self.close_now(cx);
        }
    }

    /// A save that fails does not close: the error is stated in the recap sheet if it is open, in
    /// the banner otherwise.
    fn report_failure(&mut self, _after: After, text: String, cx: &mut Context<Self>) {
        if self.changes_open {
            self.recap.error = Some(text.into());
        } else {
            self.banner = Some(text.into());
        }
        cx.notify();
    }

    // -----------------------------------------------------------------------------------------
    // Closing
    // -----------------------------------------------------------------------------------------

    /// `WM_CLOSE`: nothing pending, we close; otherwise the recap sheet opens, in full Settings and
    /// in Carve alike (the window keeps its mode): one Save everywhere. Saving what it leaves
    /// nothing to save of, or discarding, then closes the window.
    fn should_close(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.settings.has_pending_changes() {
            return true;
        }
        if !self.changes_open && !self.begin_recap(false, cx) {
            // Pending, but nothing that could be saved or reviewed: nothing to lose.
            return true;
        }
        self.close_prompt.get_or_insert(ClosePrompt);
        cx.notify();
        false
    }

    /// Opens the recap sheet as `WM_CLOSE` does (tests and captures; the window goes through
    /// `should_close`).
    pub fn open_close_prompt(&mut self, cx: &mut Context<Self>) {
        if !self.changes_open {
            self.begin_recap(false, cx);
        }
        self.close_prompt.get_or_insert(ClosePrompt);
        cx.notify();
    }

    /// Cancel: the sheet closes, the window stays open, and so do the drafts. A `Restart Settings`
    /// that opened the sheet is called off.
    pub fn cancel_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        crate::instance::set_relaunch(None);
        self.close_prompt = None;
        self.close_recap(window, cx);
    }

    /// An instance of another build asked for this window while nothing was unsaved: the
    /// window closes and the other build opens in its place. A change that came meanwhile keeps the
    /// window, with the banner instead.
    pub(crate) fn yield_to(&mut self, other: crate::instance::OtherBuild, cx: &mut Context<Self>) {
        if self.settings.has_pending_changes() {
            self.other_build = Some(other);
            cx.notify();
            return;
        }
        self.close_now(cx);
    }

    /// `Restart Settings` of the banner of another build: the window closes as `WM_CLOSE`
    /// closes it (the recap sheet asks about unsaved changes, `Cancel` calls it off), then the
    /// executable of the other build starts (`instance::relaunch_if_asked`).
    pub(crate) fn restart_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(other) = self.other_build.clone() else {
            return;
        };
        crate::instance::set_relaunch(Some(other));
        if self.should_close(window, cx) {
            self.close_now(cx);
        }
    }

    fn close_now(&mut self, cx: &mut Context<Self>) {
        // Closed when asked: what is left to keep is written now, nothing waits for the delay.
        self.drafts_write = None;
        self.write_kept_drafts();
        let handle = self.window;
        cx.spawn(async move |_, cx| {
            let _ = cx.update(|cx| {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            });
        })
        .detach();
    }
}

/// The names Go to… lists besides the pages: the instances of the objects and the Module types, read
/// from the configuration the shell holds (see `navbar`), and the screens of the core's snapshot,
/// which name the objects whose edge is taken on several screens.
pub struct Labels<'a>(
    pub &'a SettingsModel,
    pub &'a [loof_settings_model::overview::MonitorInfo],
);

/// What the shell says when the save is refused before any call.
/// The sections of an adoption toast, on one line: their names as long as they fit, otherwise their
/// count (a toast is 400 px wide at most, action button included: two lines of text).
fn rubric_list<'a>(labels: impl Iterator<Item = &'a str>) -> String {
    const MAX_LEN: usize = 24;
    let labels: Vec<&str> = labels.collect();
    let joined = labels.join(", ");
    if joined.chars().count() <= MAX_LEN {
        joined
    } else {
        format!("{} sections", labels.len())
    }
}

/// What a Theme preview left out, for the banner: `None` when the core kept the whole draft.
fn discarded_note(result: &Value) -> Option<String> {
    let discarded = result["discarded"]
        .as_array()
        .filter(|list| !list.is_empty())?;
    let first = discarded[0]["message"].as_str().unwrap_or("not valid");
    Some(match discarded.len() {
        1 => format!("Live preview: 1 setting set aside. {first}"),
        count => format!("Live preview: {count} settings set aside. {first}"),
    })
}

pub fn describe_blockers(blockers: &[SaveBlocker]) -> String {
    let Some(first) = blockers.first() else {
        return "Nothing to save.".to_owned();
    };
    match first {
        SaveBlocker::NothingToSave => "Nothing to save.".to_owned(),
        SaveBlocker::Conflict(_) => {
            "Settings changed outside the app. Close and reopen Settings before trying again."
                .to_owned()
        }
        SaveBlocker::MissingRevision(_) => {
            "Settings are not loaded from the core yet. Wait for the connection and try again."
                .to_owned()
        }
        SaveBlocker::ThemeInvalid(_) => {
            "The Theme name or description is not valid (name 1 to 80 characters).".to_owned()
        }
        SaveBlocker::EffectsInvalid(issues) => issues
            .first()
            .cloned()
            .unwrap_or_else(|| "Your unsaved changes to the Effects are not valid.".to_owned()),
        SaveBlocker::EffectsUnavailable => "Effects are not available.".to_owned(),
        SaveBlocker::SurfacesLost(names) => format!(
            "Not saved: this would remove {}, which the review does not list.",
            names.join(", ")
        ),
    }
}

#[cfg(test)]
mod tests {
    use loof_settings_model::save::SaveTarget;

    use super::*;

    #[test]
    fn a_preview_says_what_it_set_aside() {
        assert_eq!(discarded_note(&json!({ "status": "previewing" })), None);
        assert_eq!(discarded_note(&json!({ "discarded": [] })), None);
        let one = json!({ "discarded": [{ "id": "dock.gap", "message": "Gap is too wide." }] });
        assert_eq!(
            discarded_note(&one).as_deref(),
            Some("Live preview: 1 setting set aside. Gap is too wide.")
        );
        let two = json!({ "discarded": [{ "id": "a", "message": "First." }, { "id": "b" }] });
        assert_eq!(
            discarded_note(&two).as_deref(),
            Some("Live preview: 2 settings set aside. First.")
        );
    }

    #[test]
    fn a_blocked_save_explains_itself_in_plain_words() {
        assert_eq!(describe_blockers(&[]), "Nothing to save.");
        assert!(
            describe_blockers(&[SaveBlocker::Conflict(SaveTarget::Config)])
                .contains("changed outside")
        );
        assert!(
            describe_blockers(&[SaveBlocker::MissingRevision(SaveTarget::Theme)])
                .contains("not loaded")
        );
        assert_eq!(
            describe_blockers(&[SaveBlocker::EffectsInvalid(vec!["out of bounds".into()])]),
            "out of bounds"
        );
    }

    #[test]
    fn dev_pages_are_chosen_by_name() {
        assert_eq!(DevPage::from_env("gates"), Some(DevPage::Gates));
        assert_eq!(DevPage::from_env("kinds"), Some(DevPage::Kinds));
        assert_eq!(DevPage::from_env("diagnostics"), Some(DevPage::Diagnostics));
        assert_eq!(DevPage::from_env("overview"), None);
    }
}
