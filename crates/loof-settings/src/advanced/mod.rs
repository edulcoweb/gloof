//! The System page (the former Advanced page): everything the
//! configuration contains outside Status bars, Docks and Module defaults, and the repair tools. It
//! is what works with no desktop: the tools that bring a broken one back (*Open configuration file*,
//! the logs, *Repair gloof*) need no more than a running Settings.
//!
//! No code is specific to a setting: the page reads the registry and builds each
//! setting's widget from the `kind` table ([`crate::kinds`]). Only the **arrangement** is declared
//! here ([`SECTIONS`]): which line goes in which group, the current ones first, the maintenance
//! next, what removes something last. A test closes the loop: every root setting of the
//! configuration is placed in a group, or declared internal ([`INTERNAL_PARAMS`]); a setting added
//! to the registry without a place fails the compilation of the tests, not the page.
//!
//! The groups are **parts** that fold ([`crate::section::Part`]): one is open at a time, the
//! page remembers which, and a folded part says what it holds or what is set in it ([`parts`]). A
//! link into the page (`Go to…`, the tutorial) opens the part and puts the focus on the line
//! ([`Shell::pick_advanced_section`]); `Esc` folds the open one.
//!
//! The row is the shared one ([`crate::section::Row`]): name, cost mark and control, on the
//! anatomy of Carve's. The sentence lives in the window its name opens ([`words`]) and ends with
//! the product default
//! (`Default: Off.`); a line stands under the label only for a state, or for the values of a segment
//! that do not explain themselves. The states of a setting's row:
//!
//! - **modified here** (a `warn` dot in the margin): the draft differs from the saved state;
//! - **default value**: no mark, it is the normal state of a key absent from the document. The way
//!   back to the product default is the control itself (defaults keep following the
//!   product).
//!
//! A page of common values (Defaults, here the root settings) shows no `(default)`
//! suffix: the suffix belongs to the instances, which inherit. The problems from
//! `settings.validate` appear under the field that carries them, 220 ms after the last
//! modification ([`loof_settings_model::validation`]).

mod activity_log;
mod help;
pub(crate) mod parts;
pub mod selftest;
pub(crate) mod system;
mod words;

use std::collections::HashMap;
use std::sync::OnceLock;

use gpui::{
    AnyElement, App, Context, ElementId, Entity, FocusHandle, FontWeight, IntoElement,
    ScrollHandle, SharedString, Window, div, prelude::*, px,
};
use loof_gpui_kit::banner::{Banner, BannerKind};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::choice_cards::Choice;
use loof_gpui_kit::cost::Cost as KitCost;
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::icons::Icon;
use loof_gpui_kit::scroll_area::ScrollArea;
use loof_gpui_kit::segmented::Segmented;
use loof_gpui_kit::switch::Switch;
use loof_gpui_kit::tokens::{Tokens, tokens};
use loof_gpui_kit::tooltip::tooltip_text;
use loof_ipc::maintenance::RepairPhase;
use loof_settings_model::ConfigParamState;
use loof_settings_model::engine::{self, WidgetSpec};
use loof_settings_model::registry::Param;
use loof_settings_model::repair as repair_words;
use loof_settings_model::route::{Element, Route};

use crate::app::Shell;
use crate::kinds::{KindWidget, widget_for_param};
use crate::layout::centered;
use crate::model::Link;
use crate::section::{self, CONTROL_WIDTH, Part, Parts, Row};

/// A repair tool (the "Troubleshooting" group, and the two of "Reset and remove").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    /// Restarts the core and joins the replacement: same gesture as the restart of "Save and
    /// restart", without saving anything.
    RestartGloof,
    /// "Repair gloof": the core's diagnostic of the program files, shown in a dialog,
    /// then, on confirmation, the installed version re-applied under the guardian.
    RepairGloof,
    /// `Reset`: the sheet that brings back the appearance gloof ships, or everything as gloof
    /// was installed, as unsaved changes ([`crate::your_changes`]).
    Reset,
    /// *Reset desktop layout*: the draft's Status bars and Docks become the ones gloof ships.
    /// Asks the core for them (`settings.layout.default`), confirms, then edits the configuration
    /// draft only: Save restarts the shell, Discard undoes it.
    ResetLayout,
    /// Opens `gloof.toml` in the system's editor; usable without a core, since a
    /// configuration that keeps the desktop from starting is what it is for.
    OpenConfigFile,
    /// Opens the logs folder in Explorer; usable without a core.
    OpenLogsFolder,
    /// *Activity log*: the sheet of the last gestures of the editor and restarts of the shell.
    ActivityLog,
    /// "Save a diagnostic bundle": the core zips the logs and update records where the
    /// user chose; nothing is sent.
    SaveDiagnostics,
    /// Opens the uninstall window; inactive outside the public install, with
    /// the explanation.
    Uninstall,
}

impl Tool {
    /// The identifier of the tool's line: its focus, and the node of a link that leads to it.
    pub const fn line_id(self) -> &'static str {
        match self {
            Self::RestartGloof => "restart-gloof",
            Self::RepairGloof => "repair-gloof",
            Self::Reset => "reset",
            Self::ResetLayout => "reset-layout",
            Self::OpenConfigFile => "open-config-file",
            Self::OpenLogsFolder => "open-logs-folder",
            Self::ActivityLog => "activity-log",
            Self::SaveDiagnostics => "save-diagnostics",
            Self::Uninstall => "uninstall-gloof",
        }
    }
}

/// A preference of the Settings application itself: outside the shell configuration, no draft and
/// no Save, applied and saved at once on this PC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pref {
    /// "Start with Windows": the logon entry of the public install. Settings asks, the
    /// core reads and writes it (`settings.system.autostart*`); applied at once, like the other
    /// preferences, but it is Windows' state, not this window's.
    StartWithWindows,
    /// Developer mode: gloof's development tools appear.
    DeveloperMode,
    /// Opens the UI kit (the GPUI kit gallery) in a window of this process; the line exists only
    /// when developer mode is active.
    UiKit,
    /// The performance recipe: a scripted run that measures what gloof costs, and the result
    /// of the last one; the line exists only when developer mode is active.
    PerfRecipe,
    /// Shows the tour of the first launch again, and the tips of the pages.
    Tour,
}

impl Pref {
    /// The identifier of the preference's line (see [`Tool::line_id`]).
    pub const fn line_id(self) -> &'static str {
        match self {
            Self::StartWithWindows => "start-with-windows",
            Self::DeveloperMode => "developer-mode",
            Self::UiKit => "open-ui-kit",
            Self::PerfRecipe => "perf-recipe",
            Self::Tour => "show-the-tour",
        }
    }

    /// The line belongs to the developer tools: it exists only while developer mode is active.
    fn needs_developer_mode(self) -> bool {
        matches!(self, Self::UiKit | Self::PerfRecipe)
    }
}

/// A line of a group: a registry setting (by its canonical id), a Settings preference or a tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Param(&'static str),
    Pref(Pref),
    Tool(Tool),
    /// The facts of the About group: version, installation, commit, build day, location and
    /// profile of the running gloof, as the core reported them. Read-only, so no control.
    About,
}

impl Item {
    /// The identifier of the line: the registry id of a setting, else the tool's or the
    /// preference's. The facts of About are the part's own (`about`): the head takes the focus.
    pub fn line_id(&self) -> &'static str {
        match self {
            Self::Param(id) => id,
            Self::Pref(pref) => pref.line_id(),
            Self::Tool(tool) => tool.line_id(),
            Self::About => "about",
        }
    }
}

/// A part of the page.
#[derive(Clone, Copy, Debug)]
pub struct Section {
    /// Stable identifier of the part (what the page remembers, a node of `Go to…`, a capture).
    pub id: &'static str,
    pub title: &'static str,
    /// The sentence beside its title while it is open, when it teaches something.
    pub help: Option<&'static str>,
    /// What removes something: set apart from the parts above by a margin and a rule.
    pub apart: bool,
    pub items: &'static [Item],
}

/// The parts, in page order: the maintenance, which works with no desktop and opens first, the
/// current settings, the facts, the developer's tools, and last what removes something.
pub const SECTIONS: [Section; 5] = [
    Section {
        id: "troubleshooting",
        title: "Troubleshooting",
        help: Some("Most of these work without the desktop."),
        apart: false,
        items: &[
            Item::Tool(Tool::RestartGloof),
            Item::Tool(Tool::RepairGloof),
            Item::Tool(Tool::OpenConfigFile),
            Item::Tool(Tool::OpenLogsFolder),
            Item::Tool(Tool::ActivityLog),
            Item::Tool(Tool::SaveDiagnostics),
        ],
    },
    Section {
        id: "windows",
        title: "Windows",
        help: None,
        apart: false,
        items: &[
            Item::Pref(Pref::StartWithWindows),
            Item::Param("behavior.hide-taskbar"),
            Item::Param("behavior.fullscreen-saving"),
            Item::Param("behavior.customize-modifier"),
        ],
    },
    Section {
        id: "about",
        title: "About",
        help: None,
        apart: false,
        items: &[Item::About, Item::Pref(Pref::Tour)],
    },
    Section {
        id: "developer",
        title: "Developer",
        help: None,
        apart: false,
        items: &[
            Item::Pref(Pref::DeveloperMode),
            Item::Pref(Pref::UiKit),
            Item::Pref(Pref::PerfRecipe),
        ],
    },
    Section {
        id: "reset-and-remove",
        title: "Reset and remove",
        help: None,
        apart: true,
        items: &[
            Item::Tool(Tool::Reset),
            Item::Tool(Tool::ResetLayout),
            Item::Tool(Tool::Uninstall),
        ],
    },
];

/// `Reset` of `Reset and remove`: the row and what it says.
const RESET_LABEL: &str = "Appearance and settings";
const RESET_TEXT: &str = "Bring back the theme as it ships, or everything as gloof was installed. You see the result first: nothing is lost until you save.";

/// The root settings that the page does not show: the document manages them on its own.
/// `behavior.version` is the document's format number, "not meant for manual editing" in the
/// registry; the old Settings did not show it either.
#[cfg_attr(not(test), allow(dead_code))]
pub const INTERNAL_PARAMS: [&str; 1] = ["behavior.version"];

impl Section {
    /// The part has nothing that reads the core's registry: it opens when no core is joined.
    fn works_without_core(&self) -> bool {
        !self.items.iter().any(|item| matches!(item, Item::Param(_)))
            && !self.items.contains(&Item::Pref(Pref::StartWithWindows))
    }

    /// The part shows its summary and does not unfold: it holds what the registry gives, and no
    /// core gave it.
    fn locked(&self, core_ready: bool) -> bool {
        !core_ready && !self.works_without_core()
    }

    /// The part holds the line `id` (a tool, a preference or a setting).
    fn holds(&self, id: &str) -> bool {
        self.items.iter().any(|item| item.line_id() == id)
    }
}

/// Every part is listed, in order, with whether it is locked (`Windows` while there is no core: it
/// keeps its place and says `Needs the core`).
fn shown_sections(core_ready: bool) -> Vec<(&'static Section, bool)> {
    SECTIONS
        .iter()
        .map(|section| (section, section.locked(core_ready)))
        .collect()
}

/// One of the part's settings differs from the saved state (`modified` says it of a setting): the
/// folded part puts a `warn` dot on its line.
fn has_draft(section: &Section, modified: impl Fn(&str) -> bool) -> bool {
    section
        .items
        .iter()
        .any(|item| matches!(item, Item::Param(id) if modified(id)))
}

/// The part `Esc` would fold: the open one, unless it shows its summary only (no core).
fn foldable(parts: &Parts, core_ready: bool) -> Option<&'static Section> {
    parts
        .current()
        .and_then(|id| SECTIONS.iter().find(|section| section.id == id))
        .filter(|section| !section.locked(core_ready))
}

/// Where a link into the page lands: a node names a part (its first line takes the focus) or a line
/// (its part opens). `None` for a node of no part.
pub fn locate(node: &str) -> Option<(&'static Section, &'static str)> {
    SECTIONS
        .iter()
        .find(|section| section.id == node)
        .and_then(|section| Some((section, section.items.first()?.line_id())))
        .or_else(|| {
            SECTIONS
                .iter()
                .find(|section| section.holds(node))
                .and_then(|section| {
                    let line = section.items.iter().find(|item| item.line_id() == node)?;
                    Some((section, line.line_id()))
                })
        })
}

/// The identifiers of the settings that the page shows.
pub fn param_ids() -> impl Iterator<Item = &'static str> {
    SECTIONS
        .iter()
        .flat_map(|section| section.items.iter())
        .filter_map(|item| match item {
            Item::Param(id) => Some(*id),
            Item::Pref(_) | Item::Tool(_) | Item::About => None,
        })
}

/// What the page keeps between two paints.
pub struct State {
    /// The handle of the scrolling area: the scroll to a part.
    scroll: ScrollHandle,
    /// Which part is open, and the memory of it in `settings-ui.json`.
    pub(crate) parts: Parts,
    /// The focus of each part's head, and of each line a link can send the user to.
    heads: HashMap<&'static str, FocusHandle>,
    lines: HashMap<&'static str, FocusHandle>,
    /// Where the focus goes once the page has painted the part that was just opened.
    focus_pending: Option<Focus>,
    /// "Start with Windows" and the diagnostic bundle, which the core executes.
    pub(crate) system: system::System,
    /// The sheet of the activity log.
    pub(crate) activity: activity_log::Sheet,
}

/// Where the focus goes after a link or `Esc`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Focus {
    /// The head of a part.
    Head(&'static str),
    /// A line, then its control.
    Line(&'static str),
}

impl Default for State {
    /// The first opening (tests, captures): `Troubleshooting`.
    fn default() -> Self {
        Self::with(Parts::new(parts::KEY, parts::DEFAULT))
    }
}

impl State {
    /// The page as the last session left it.
    pub fn load() -> Self {
        let known: Vec<&str> = SECTIONS.iter().map(|section| section.id).collect();
        Self::with(Parts::load(parts::KEY, parts::DEFAULT, &known))
    }

    fn with(parts: Parts) -> Self {
        Self {
            scroll: ScrollHandle::new(),
            parts,
            heads: HashMap::new(),
            lines: HashMap::new(),
            focus_pending: None,
            system: system::System::default(),
            activity: activity_log::Sheet::default(),
        }
    }

    /// The focus handles of every head and every line, made once.
    fn ensure_focus(&mut self, cx: &mut App) {
        if !self.heads.is_empty() {
            return;
        }
        for section in &SECTIONS {
            self.heads
                .insert(section.id, cx.focus_handle().tab_stop(true));
            for item in section.items {
                // The facts of About are not a line: the head takes the focus.
                if *item != Item::About {
                    self.lines.insert(item.line_id(), cx.focus_handle());
                }
            }
        }
    }
}

/// The readable value of a setting: the option label of a closed choice, Yes/No of a boolean,
/// otherwise the text as is.
pub fn display_value(param: &Param, raw: &str) -> String {
    if let Some((_, label)) = param
        .value_labels
        .iter()
        .flatten()
        .find(|(value, _)| value == raw)
    {
        return label.clone();
    }
    match (param.kind.as_str(), raw) {
        // A set: the label of each of its values.
        ("set", _) => loof_settings_model::engine::value_set::names(raw)
            .map(|name| {
                param
                    .value_labels
                    .iter()
                    .flatten()
                    .find(|(value, _)| value == name)
                    .map_or(name, |(_, label)| label.as_str())
            })
            .collect::<Vec<_>>()
            .join(", "),
        ("bool", "true") => "On".to_owned(),
        ("bool", "false") => "Off".to_owned(),
        _ => raw.to_owned(),
    }
}

/// The space above the rule of the part that removes something.
const APART_MARGIN: f32 = 16.;

/// How many characters of a path the About group shows before its middle is cut out (a line of its
/// own).
const PATH_BUDGET: usize = 90;

/// The room the page keeps under its last part.
const TRAILING_SPACE: f32 = 8.;

/// The same in a reading column, which has about 300 px at the opening width: the file name or the
/// folder at the end of the path is what is looked for, and a cut of the end by the ellipsis would
/// lose it.
const READING_PATH_BUDGET: usize = 48;

/// The profile's logs folder, as the "Logs" line displays it: read once, it does not change during
/// the life of the process.
fn logs_folder_text() -> &'static str {
    static TEXT: OnceLock<String> = OnceLock::new();
    TEXT.get_or_init(|| {
        loof_profile::logs::dir()
            .map(|folder| folder.display().to_string())
            .unwrap_or_else(|| "Log folder unavailable for this profile.".to_owned())
    })
}

/// The profile's configuration file, as the "Configuration file" line displays it: read once.
fn config_file_text() -> Option<&'static str> {
    static TEXT: OnceLock<Option<String>> = OnceLock::new();
    TEXT.get_or_init(|| {
        loof_profile::Profile::current()
            .ok()
            .and_then(|profile| profile.config_file())
            .map(|file| file.display().to_string())
    })
    .as_deref()
}

/// The "Uninstall gloof" line: offered (`Ok`) or, for a copy the setup did not install, where
/// this one runs (empty when it cannot tell), read once.
fn uninstall_line() -> &'static Result<(), String> {
    static LINE: OnceLock<Result<(), String>> = OnceLock::new();
    LINE.get_or_init(|| {
        if loof_profile::install::uninstall_offered() {
            return Ok(());
        }
        Err(std::env::current_exe()
            .ok()
            .and_then(|exe| {
                exe.parent()
                    .map(|directory| directory.display().to_string())
            })
            .map(|directory| format!("This copy runs from {directory}."))
            .unwrap_or_default())
    })
}

/// The help of a setting's row, ending with its product default: `Default: Off.`
fn help_with_default(help: Option<String>, param: &Param, state: &ConfigParamState) -> String {
    let default = format!("Default: {}.", display_value(param, &state.default));
    match help {
        Some(help) => format!("{help} {default}"),
        None => default,
    }
}

/// What each value of a segment does, one line per value; the chosen one reads in the text colour.
fn value_legend(legend: &[(String, String, String)], chosen: &str, t: &Tokens) -> AnyElement {
    let c = &t.colors;
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .pt(px(2.))
        .text_size(px(t.typography.small))
        .line_height(px(14.))
        .children(legend.iter().map(|(value, label, text)| {
            let chosen = value == chosen;
            div()
                .flex()
                .items_baseline()
                .gap(px(8.))
                .text_color(if chosen { c.text } else { c.text_muted })
                .child(
                    div()
                        .flex_none()
                        .w(px(56.))
                        .when(chosen, |label| label.font_weight(FontWeight::SEMIBOLD))
                        .child(SharedString::from(label.clone())),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(SharedString::from(text.clone())),
                )
        }))
        .into_any_element()
}

/// A closed choice of a few short words as a segment: the choice shown at once, its words on the
/// line under the label.
fn choice_segment(param: &Param, value: &str, entity: &Entity<Shell>) -> AnyElement {
    let labels = param.value_labels.as_deref().unwrap_or_default();
    let choices = param.values.iter().flatten().map(|option| {
        let label = labels
            .iter()
            .find(|(key, _)| key == option)
            .map_or_else(|| option.clone(), |(_, label)| label.clone());
        Choice::new(option.clone(), label)
    });
    let (entity, id) = (entity.clone(), param.id.clone());
    Segmented::new(ElementId::from(SharedString::from(format!(
        "advanced-segmented-{}",
        param.id
    ))))
    .choices(choices)
    .selected(value.to_owned())
    .on_select(move |choice, _, cx| {
        entity.update(cx, |shell, cx| shell.edit_param(&id, choice, cx));
    })
    .into_any_element()
}

impl Shell {
    pub(crate) fn render_advanced(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = tokens(cx);
        let ready = self.advanced_ready();
        self.advanced.ensure_focus(cx);
        self.refresh_advanced_system(cx);
        if self.developer_mode {
            self.refresh_perf_last();
        }
        let entity = cx.entity();
        let groups: Vec<AnyElement> = shown_sections(ready)
            .into_iter()
            .enumerate()
            .map(|(index, (section, locked))| {
                self.render_advanced_section(index, section, locked, &entity, &t, cx)
            })
            .collect();
        let outside = if ready {
            self.render_outside_issues(&t)
        } else {
            Some(self.render_no_core(&t))
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .children(outside)
            .child(
                // The parts are the direct children of the scrolling, so that one can be brought to
                // the top; each follows the window width, centered beyond the pages' bound.
                ScrollArea::new("advanced-scroll")
                    .track_scroll(&self.advanced.scroll)
                    // Short, so that `Troubleshooting` open with its six rows fits a window of the
                    // opening height without scrolling (the kit's default is 24 px).
                    .end_space(TRAILING_SPACE)
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .children(groups),
            )
            .into_any_element()
    }

    /// A core is joined and its registry received: the settings of the page can be read.
    fn advanced_ready(&self) -> bool {
        !self.settings.registry().params().is_empty()
    }

    /// The tools that ask the core are disabled while it is not joined, and say so in their
    /// reading column.
    fn core_missing(&self) -> bool {
        self.conn.link != Link::Connected
    }

    /// With no core the page keeps what needs none, and says why the rest is not there.
    fn render_no_core(&self, t: &Tokens) -> AnyElement {
        div()
            .px(px(t.spacing.page_padding))
            .pt(px(12.))
            .child(
                Banner::new(
                    "advanced-no-core",
                    BannerKind::Warning,
                    "Settings keeps retrying. Until the core answers, only the tools that need no core are here.",
                )
                .title("The core is not connected."),
            )
            .into_any_element()
    }

    /// A link into the page (`Go to…`, the tutorial, a capture): the part `id` opens and the one
    /// that was open folds. With a `line`, the page brings the part to the top and the focus goes
    /// to that line, once painted. The part that cannot unfold (no core) stays as it is.
    pub(crate) fn pick_advanced_section(
        &mut self,
        id: &str,
        line: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let ready = self.advanced_ready();
        let Some((index, section)) = SECTIONS
            .iter()
            .enumerate()
            .find(|(_, section)| section.id == id)
        else {
            return;
        };
        if section.locked(ready) {
            return;
        }
        if self.advanced.parts.reveal(id) {
            self.save_parts(cx);
        }
        self.advanced.scroll.scroll_to_top_of_item(index);
        self.advanced.focus_pending = line.map(|line| {
            section
                .items
                .iter()
                .map(Item::line_id)
                .find(|id| *id == line)
                .map_or(Focus::Head(section.id), Focus::Line)
        });
        cx.notify();
    }

    /// A node of a route to System (`Go to…`): the part it names, or the part that holds the line.
    /// Returns whether the node is one of the page's.
    pub(crate) fn open_system_node(&mut self, node: &str, cx: &mut Context<Self>) -> bool {
        let Some((section, line)) = locate(node) else {
            return false;
        };
        self.pick_advanced_section(section.id, Some(line), cx);
        true
    }

    /// A click on the head of a part, or Enter and Space on it.
    pub(crate) fn toggle_advanced_part(&mut self, id: &str, cx: &mut Context<Self>) {
        self.advanced.parts.toggle(id);
        self.save_parts(cx);
        cx.notify();
    }

    /// `Esc` at the end of the chain: the open part folds and the focus returns to its head. False
    /// when none is open, or when the open one shows its summary only (no core).
    pub(crate) fn fold_advanced_part(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(section) = foldable(&self.advanced.parts, self.advanced_ready()) else {
            return false;
        };
        self.advanced.parts.fold();
        self.save_parts(cx);
        if let Some(head) = self.advanced.heads.get(section.id) {
            window.focus(head);
        }
        cx.notify();
        true
    }

    /// The memory of the open part; a profile that cannot be written says so and goes on.
    fn save_parts(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.advanced.parts.save() {
            self.toast(
                loof_gpui_kit::toast::ToastKind::Error,
                format!("The open part of System could not be saved: {error}"),
                cx,
            );
        }
    }

    /// Asks for the focus where a link sent the user, after the frame that paints it. Called from
    /// the shell's render, which has the window.
    pub(crate) fn schedule_advanced_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.advanced.focus_pending.take() else {
            return;
        };
        let entity = cx.entity();
        window.on_next_frame(move |window, cx| {
            entity.update(cx, |shell, cx| shell.focus_advanced(target, window, cx));
        });
    }

    /// The line takes the focus, then its control; a line with none to reach keeps it. The head of
    /// a part takes it as it is.
    fn focus_advanced(&mut self, target: Focus, window: &mut Window, cx: &mut Context<Self>) {
        match target {
            Focus::Head(id) => {
                if let Some(head) = self.advanced.heads.get(id) {
                    window.focus(head);
                }
            }
            Focus::Line(id) => {
                let Some(line) = self.advanced.lines.get(id).cloned() else {
                    // The facts of About, or a developer line while the mode is off.
                    if let Some(section) = SECTIONS.iter().find(|section| section.holds(id))
                        && let Some(head) = self.advanced.heads.get(section.id)
                    {
                        window.focus(head);
                    }
                    return;
                };
                window.focus(&line);
                window.focus_next();
                if !line.contains_focused(window, cx) {
                    window.focus(&line);
                }
            }
        }
        cx.notify();
    }

    /// The configuration problems that no line of the page carries (Docks, Status bars…): a warning
    /// line rather than silence, so that Save is not a surprise.
    fn render_outside_issues(&self, t: &Tokens) -> Option<AnyElement> {
        let owned: Vec<String> = param_ids()
            .filter_map(|id| self.settings.config_issue_path(id))
            .collect();
        let issues: Vec<_> = self.validation.issues_outside(&owned).collect();
        let first = issues.first()?;
        let place = if first.path == "$" {
            String::new()
        } else {
            format!("{}: ", first.path)
        };
        let more = match issues.len() {
            1 => String::new(),
            count => format!(" ({} more)", count - 1),
        };
        Some(
            div()
                .px(px(t.spacing.page_padding))
                .pt(px(12.))
                .child(
                    Banner::new(
                        "advanced-issues",
                        BannerKind::Warning,
                        format!("{place}{}{more}", first.message),
                    )
                    .title("The configuration has problems elsewhere."),
                )
                .into_any_element(),
        )
    }

    /// What a folded part says: what it holds, or what is set in it.
    fn advanced_summary(&self, section: &Section, locked: bool) -> Option<String> {
        if locked {
            return Some(parts::NEEDS_CORE.to_owned());
        }
        let value = |id: &str| {
            let state = self.settings.config_param_state(id).ok()?;
            Some(match self.settings.registry().param(id) {
                Some(param) => display_value(param, &state.value),
                None => state.value,
            })
        };
        let version = crate::updates::current_version(self);
        let about = loof_settings_model::about::rows(Some(&version), &self.conn.build, None);
        let about = |label: &str| {
            about
                .iter()
                .find(|row| row.label == label)
                .map(|row| row.value.clone())
        };
        parts::summary(
            section.id,
            &parts::Facts {
                autostart: self
                    .advanced
                    .system
                    .autostart
                    .as_ref()
                    .map(|status| status.enabled),
                taskbar_hidden: value("behavior.hide-taskbar").map(|value| value == "On"),
                saving: value("behavior.fullscreen-saving"),
                version: about("Version"),
                installation: about("Installation"),
                developer: self.developer_mode,
            },
        )
    }

    /// A draft lives in the part: one of its settings differs from the saved state.
    fn advanced_part_unsaved(&self, section: &Section) -> bool {
        has_draft(section, |id| {
            self.settings
                .config_param_state(id)
                .is_ok_and(|state| state.modified)
        })
    }

    fn render_advanced_section(
        &mut self,
        index: usize,
        section: &Section,
        locked: bool,
        entity: &Entity<Shell>,
        t: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.advanced.parts.is_open(section.id) && !locked;
        let mut rows: Vec<AnyElement> = Vec::new();
        // Where the window of a line says it is.
        let crumb = format!("System \u{203a} {}", section.title);
        for item in section.items.iter().filter(|_| open) {
            // The developer-mode tools exist only while it is active.
            if matches!(item, Item::Pref(pref) if pref.needs_developer_mode())
                && !self.developer_mode
            {
                continue;
            }
            match item {
                Item::Param(id) => {
                    let row = self.advanced_param_line(id, entity, t);
                    rows.push(self.page_row(t, row, &crumb, cx));
                }
                Item::Pref(pref) => {
                    let row = self.advanced_pref_line(*pref, entity, t);
                    rows.push(self.page_row(t, row, &crumb, cx));
                    // Under the performance recipe's line, the result of its last run.
                    if *pref == Pref::PerfRecipe {
                        rows.extend(self.perf_result(entity, t));
                    }
                }
                Item::Tool(tool) => {
                    let row = self.advanced_tool_line(*tool, entity, t);
                    rows.push(self.page_row(t, row, &crumb, cx));
                }
                Item::About => rows.extend(self.advanced_about_lines(entity, t)),
            }
        }
        let id = section.id;
        let toggle = {
            let entity = entity.clone();
            move |_: &mut Window, cx: &mut App| {
                entity.update(cx, |shell, cx| shell.toggle_advanced_part(id, cx));
            }
        };
        let mut part = Part::new(id, section.title, open)
            .summary(self.advanced_summary(section, locked).unwrap_or_default())
            .unsaved(self.advanced_part_unsaved(section))
            .locked(locked)
            .focus(self.advanced.heads.get(id).cloned())
            .body(rows);
        if let Some(help) = section.help {
            part = part.about(help);
        }
        centered(
            div()
                .id(ElementId::from(SharedString::from(format!(
                    "advanced-section-{}",
                    section.id
                ))))
                .flex()
                .flex_col()
                .px(px(t.spacing.page_padding))
                .pt(px(match (index, section.apart) {
                    (0, _) => section::PAGE_TOP,
                    (_, true) => APART_MARGIN,
                    (_, false) => 0.,
                }))
                // What removes something is set apart by a margin above it: the rule of the part
                // above (Developer) is the only one.
                .child(part.render(t, toggle)),
        )
        .into_any_element()
    }

    /// A row of the page, its control measured by the test probe (`loof_gpui_kit::probe`): its place
    /// does not depend on what the row says under its label.
    pub(crate) fn sys_row(&self, id: &str, label: &str, control: AnyElement) -> Row {
        let control = loof_gpui_kit::probe::measure(format!("advanced {id}"), control);
        Row::new(id.to_owned(), label.to_owned(), control)
            .focus(self.advanced.lines.get(id).cloned())
    }

    /// A row for a setting of the registry: the widget of its `kind`, the cost mark, the dot of a
    /// draft, the product default at the end of its window, and the validation message under the
    /// field.
    fn advanced_param_line(&self, id: &str, entity: &Entity<Shell>, t: &Tokens) -> Row {
        let Some(param) = self.settings.registry().param(id) else {
            return self
                .sys_row(id, id, div().into_any_element())
                .hint("This parameter is not in the core's registry.");
        };
        let state = match self.settings.config_param_state(id) {
            Ok(state) => state,
            Err(error) => {
                return self
                    .sys_row(id, &param.label, div().into_any_element())
                    .hint(error.to_string());
            }
        };
        let segment = matches!(engine::widget_for(param), Ok(WidgetSpec::Cards { .. }));
        let control = if segment {
            choice_segment(param, &state.value, entity)
        } else if matches!(
            widget_for_param(param),
            Some(KindWidget::Slider | KindWidget::Choice | KindWidget::TextField)
        ) {
            div()
                .w(px(CONTROL_WIDTH))
                .child(self.control_for(param, &state.value, entity, t))
                .into_any_element()
        } else {
            self.control_for(param, &state.value, entity, t)
        };
        let error = self
            .settings
            .config_issue_path(id)
            .and_then(|path| self.validation.issues_at(&path).next().cloned())
            .map(|issue| issue.message);
        let (hint, help) = words::param_words(param, &state.value);
        // A setting that is not a segment says its sentence in its window, whichever words it has.
        let help = help.or_else(|| hint.clone().filter(|_| !segment));
        let mut row = self
            .sys_row(id, &param.label, control)
            .cost((param.live == Some(false)).then_some(KitCost::Restart))
            .unsaved(state.modified)
            .about(help_with_default(help, param, &state))
            .error(error);
        // A segment keeps a line for the value it shows; any other setting says its
        // sentence in its window.
        if let Some(hint) = hint.filter(|_| segment) {
            row = row.hint(hint);
        }
        // A segment whose values are all described says what each does, under the label, without a
        // click: the line of the chosen value alone would hide the other two.
        let legend = words::value_legend(param);
        if segment && !legend.is_empty() {
            row = row.note(Some(value_legend(&legend, &state.value, t)));
        }
        row
    }

    fn advanced_pref_line(&self, pref: Pref, entity: &Entity<Shell>, t: &Tokens) -> Row {
        match pref {
            Pref::StartWithWindows => {
                let state = &self.advanced.system;
                let shown = system::autostart_line(state.autostart.as_ref(), state.autostart_busy);
                let entity = entity.clone();
                let control = Switch::new("start-with-windows", shown.on)
                    .disabled(!shown.usable || self.conn.link != Link::Connected)
                    .on_toggle(move |on, _, cx| {
                        entity.update(cx, |shell, cx| shell.set_autostart(on, cx));
                    })
                    .into_any_element();
                // Where the switch cannot act, the line says why: a state stays under the label.
                let mut row = self
                    .sys_row(
                        Pref::StartWithWindows.line_id(),
                        "Start with Windows",
                        control,
                    )
                    .about(system::AUTOSTART_TEXT);
                if let Some(explanation) = shown.explanation {
                    row = row.hint(explanation);
                }
                row
            }
            Pref::DeveloperMode => {
                let entity = entity.clone();
                let control = Switch::new("developer-mode", self.developer_mode)
                    .on_toggle(move |on, _, cx| {
                        entity.update(cx, |shell, cx| shell.set_developer_mode(on, cx));
                    })
                    .into_any_element();
                self.sys_row(Pref::DeveloperMode.line_id(), "Developer mode", control)
                    .about(words::DEVELOPER_HELP)
            }
            Pref::PerfRecipe => self.perf_recipe_row(entity, t),
            Pref::Tour => {
                let entity = entity.clone();
                let button = Button::new("show-the-tour", "Show")
                    .small()
                    .on_click(move |_, cx| {
                        entity.update(cx, |shell, cx| shell.open_tour(cx));
                    })
                    .into_any_element();
                self.sys_row(Pref::Tour.line_id(), "Tour of gloof", button)
                    .reading(words::TOUR_READING)
            }
            Pref::UiKit => {
                let entity = entity.clone();
                let button = Button::new("open-ui-kit", "Open")
                    .small()
                    .on_click(move |_, cx| {
                        entity.update(cx, |shell, cx| shell.open_ui_kit(cx));
                    })
                    .into_any_element();
                self.sys_row(Pref::UiKit.line_id(), "UI kit", button)
                    .about(words::UI_KIT_HELP)
            }
        }
    }

    /// The About group: the facts of the running gloof in a grid of columns, as `On your
    /// desktop` of Home lays out its own: the name muted, the value under it in the monospaced
    /// face. The location is a long path, so it takes the whole width and keeps its two ends. It
    /// all comes from the core (`conn.build`, the version it reported); the page reads nothing
    /// from the disk.
    fn advanced_about_lines(&self, entity: &Entity<Shell>, t: &Tokens) -> Vec<AnyElement> {
        const CARVE_NAME_LINE: &str =
            "Carve \u{2014} the editor's name. gloof is made by a woodworker.";
        let version = crate::updates::current_version(self);
        let home = std::env::var("USERPROFILE").ok();
        let (location, facts): (Vec<_>, Vec<_>) =
            loof_settings_model::about::rows(Some(&version), &self.conn.build, home.as_deref())
                .into_iter()
                .partition(|row| row.label == "Location");
        let fact = |label: &str, value: SharedString, whole: Option<SharedString>| {
            let id = ElementId::from(SharedString::from(format!(
                "about-{}",
                label.to_lowercase()
            )));
            let value = div()
                .id((id.clone(), "value"))
                .min_w_0()
                .ellipsis()
                .font_family(t.typography.mono.clone())
                .text_size(px(t.typography.body))
                .text_color(t.colors.text_strong)
                .child(value)
                .when_some(whole, |value, whole| value.tooltip(tooltip_text(whole)));
            div()
                .id(id)
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(t.typography.small))
                        .text_color(t.colors.text_muted)
                        .child(SharedString::from(label.to_owned())),
                )
                .child(value)
        };
        let columns = 3;
        let mut lines: Vec<AnyElement> = facts
            .chunks(columns)
            .map(|chunk| {
                let mut line = div().flex().gap(px(24.));
                for row in chunk {
                    line = line.child(fact(row.label, row.value.clone().into(), None));
                }
                // The last line keeps the columns of the lines above it.
                for _ in chunk.len()..columns {
                    line = line.child(div().flex_1().min_w_0());
                }
                line.into_any_element()
            })
            .collect();
        for row in location {
            let shown = section::shorten_middle(&row.value, PATH_BUDGET);
            let whole = (shown != row.value).then(|| SharedString::from(row.value.clone()));
            lines.push(
                div()
                    .flex()
                    .child(fact(row.label, shown.into(), whole))
                    .into_any_element(),
            );
        }
        // The one place the interface keeps the editor's own name: elsewhere it says
        // `Customize`.
        lines.push(
            div()
                .id("about-carve")
                .text_size(px(t.typography.small))
                .text_color(t.colors.text_muted)
                .child(CARVE_NAME_LINE)
                .into_any_element(),
        );
        // The components gloof ships and their licenses, on a page of their own. The count
        // comes from the model of that page, which reads nothing until it opens: a constant here.
        let licenses = {
            let entity = entity.clone();
            let open = Button::new("open-licenses", "Open")
                .small()
                .on_click(move |_, cx| {
                    entity.update(cx, |shell, cx| {
                        shell.navigate(Route::new(Element::Licenses), cx);
                    });
                })
                .into_any_element();
            self.sys_row("third-party-licenses", "Third-party licenses", open)
                .reading(format!("{} components", crate::licenses::component_count()))
                .render(t)
        };
        vec![
            div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .py(px(14.))
                .children(lines)
                .into_any_element(),
            licenses,
        ]
    }

    fn advanced_tool_line(&self, tool: Tool, entity: &Entity<Shell>, t: &Tokens) -> Row {
        match tool {
            Tool::RestartGloof => {
                let restart = entity.clone();
                let usable =
                    self.conn.link == Link::Connected && self.conn.can_restart() && !self.busy();
                let waiting = self.conn.restart == crate::model::Restart::Waiting;
                let button = Button::new(
                    "restart-gloof",
                    if waiting {
                        "Restarting\u{2026}"
                    } else {
                        words::RESTART_BUTTON
                    },
                )
                .small()
                .disabled(!usable)
                // With the desktop stopped, restarting is what the page is for.
                .when(
                    crate::home::desktop_state().is_some_and(|state| !state.running),
                    |button| button.primary(),
                )
                .on_click(move |_, cx| {
                    restart.update(cx, |shell, cx| shell.restart_gloof(cx));
                })
                .into_any_element();
                let draft = self.settings.has_pending_changes();
                let row = self
                    .sys_row(Tool::RestartGloof.line_id(), words::RESTART_LABEL, button)
                    .about(words::RESTART_HELP);
                let row = if self.core_missing() {
                    row.reading(parts::NEEDS_CORE)
                } else {
                    row
                };
                // A restart that costs a draft is a state: it stays under the label.
                if draft {
                    row.hint(words::RESTART_HINT_DRAFT).warn(true)
                } else {
                    row
                }
            }
            Tool::RepairGloof => {
                let state = &self.advanced.system;
                let connected = self.conn.link == Link::Connected;
                let usable =
                    repair_words::button_usable(&state.repair, state.repair_checking, connected);
                let open = entity.clone();
                // The label of the row says the situation; the button says the gesture, then the phase
                // the model words while it works.
                let label = repair_words::button_label(&state.repair, state.repair_checking);
                let button = Button::new("repair-gloof", label)
                    .small()
                    .disabled(!usable)
                    .on_click(move |_, cx| {
                        open.update(cx, |shell, cx| shell.open_repair(cx));
                    })
                    .into_any_element();
                let control = if repair_words::needs_setup(&state.repair) {
                    let setup = entity.clone();
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            Button::new("repair-get-setup", "Get the setup")
                                .ghost()
                                .icon(Icon::External)
                                .small()
                                .on_click(move |_, cx| {
                                    setup.update(cx, |shell, cx| shell.open_setup_page(cx));
                                }),
                        )
                        .child(button)
                        .into_any_element()
                } else {
                    button
                };
                let (now, offset) = crate::updates::clock();
                let last = self.conn.update.as_ref().and_then(|status| {
                    repair_words::last_repair_line(&status.history, |at| {
                        loof_settings_model::update::when_text(at, now, offset)
                    })
                });
                // The phase and the failure are states: they stay under the label. The last repair is
                // a reading, in the column between the label and the button.
                let phase = repair_words::phase_line(&state.repair);
                let note = phase.clone().map(|text| {
                    let failed = matches!(state.repair, RepairPhase::Failed { .. });
                    div()
                        .text_size(px(t.typography.small))
                        .line_height(px(14.))
                        .text_color(if failed {
                            t.colors.warn
                        } else {
                            t.colors.text_muted
                        })
                        .child(SharedString::from(text))
                        .into_any_element()
                });
                let row = self
                    .sys_row(
                        Tool::RepairGloof.line_id(),
                        repair_words::ROW_LABEL,
                        control,
                    )
                    .about(repair_words::ROW_TEXT)
                    .note(note);
                // A phase or a failure takes the width: nothing to read beside it.
                let reading = if phase.is_some() {
                    None
                } else if self.core_missing() {
                    Some(parts::NEEDS_CORE.to_owned())
                } else {
                    last
                };
                match reading {
                    Some(reading) => row.reading(reading),
                    None => row,
                }
            }
            Tool::Reset => {
                let open = entity.clone();
                let usable = self.advanced_ready() && !self.busy();
                let button = Button::new("reset-sheet-open", "Reset")
                    .small()
                    .disabled(!usable)
                    .on_click(move |_, cx| {
                        open.update(cx, |shell, cx| shell.open_reset_sheet(cx));
                    })
                    .into_any_element();
                let row = self
                    .sys_row(Tool::Reset.line_id(), RESET_LABEL, button)
                    .about(RESET_TEXT);
                if self.core_missing() || !self.advanced_ready() {
                    row.reading(parts::NEEDS_CORE)
                } else {
                    row
                }
            }
            Tool::ResetLayout => {
                let state = &self.advanced.system;
                let ask = entity.clone();
                let usable = self.conn.link == Link::Connected
                    && self.advanced_ready()
                    && !state.layout_asking
                    && !self.busy();
                let button = Button::new(
                    "reset-layout",
                    if state.layout_asking {
                        "Checking\u{2026}"
                    } else {
                        repair_words::RESET_BUTTON
                    },
                )
                .small()
                .disabled(!usable)
                .on_click(move |_, cx| {
                    ask.update(cx, |shell, cx| shell.ask_reset_layout(cx));
                })
                .into_any_element();
                // No cost glyph: saving the reset relaunches the Bars and Docks, never the shell;
                // the Save button says so should it ever take a restart.
                let row = self
                    .sys_row(
                        Tool::ResetLayout.line_id(),
                        repair_words::RESET_LABEL,
                        button,
                    )
                    .about(repair_words::RESET_TEXT);
                if self.core_missing() || !self.advanced_ready() {
                    row.reading(parts::NEEDS_CORE)
                } else {
                    row
                }
            }
            Tool::OpenConfigFile => {
                let open = entity.clone();
                let button = Button::new("open-config-file", "Open file")
                    .small()
                    .on_click(move |_, cx| {
                        open.update(cx, |shell, cx| shell.open_config_file(cx));
                    })
                    .into_any_element();
                let row = self
                    .sys_row(
                        Tool::OpenConfigFile.line_id(),
                        repair_words::CONFIG_FILE_LABEL,
                        button,
                    )
                    .about(words::CONFIG_FILE_HELP);
                match config_file_text() {
                    Some(place) => {
                        let shown = section::shorten_middle(place, READING_PATH_BUDGET);
                        if shown == place {
                            row.reading(shown)
                        } else {
                            row.reading_cut(shown, place)
                        }
                    }
                    None => row.reading("Configuration file unavailable for this profile."),
                }
            }
            Tool::OpenLogsFolder => {
                let open = entity.clone();
                let button = Button::new("open-logs-folder", "Open folder")
                    .small()
                    .on_click(move |_, cx| {
                        open.update(cx, |shell, cx| shell.open_logs_folder(cx));
                    })
                    .into_any_element();
                let place = logs_folder_text();
                self.sys_row(Tool::OpenLogsFolder.line_id(), "Logs", button)
                    .about(words::LOGS_HELP)
                    .reading_cut(section::shorten_middle(place, READING_PATH_BUDGET), place)
            }
            Tool::ActivityLog => self.activity_log_line(entity),
            Tool::SaveDiagnostics => {
                let save = entity.clone();
                let busy = self.advanced.system.diagnostics_busy;
                let button = Button::new(
                    "save-diagnostics",
                    if busy {
                        "Saving\u{2026}"
                    } else {
                        "Save bundle"
                    },
                )
                .small()
                .disabled(busy || self.conn.link != Link::Connected)
                .on_click(move |_, cx| {
                    save.update(cx, |shell, cx| shell.save_diagnostics(cx));
                })
                .into_any_element();
                self.sys_row(Tool::SaveDiagnostics.line_id(), "Diagnostic bundle", button)
                    .about(words::BUNDLE_HELP)
                    .reading(if self.core_missing() {
                        parts::NEEDS_CORE
                    } else {
                        words::BUNDLE_READING
                    })
            }
            Tool::Uninstall => {
                let offered = uninstall_line();
                let open = entity.clone();
                let button = Button::new("uninstall-gloof", words::UNINSTALL_BUTTON)
                    .danger()
                    .small()
                    .disabled(offered.is_err())
                    .on_click(move |_, cx| {
                        open.update(cx, |shell, cx| shell.open_uninstaller(cx));
                    })
                    .into_any_element();
                let row = self.sys_row(Tool::Uninstall.line_id(), words::UNINSTALL_LABEL, button);
                match offered {
                    Ok(()) => row.about(words::UNINSTALL_HELP),
                    // A copy the setup did not install: the hint says so, the window where it runs.
                    Err(place) => {
                        let row = row.hint(words::UNINSTALL_ELSEWHERE_HINT);
                        if place.is_empty() {
                            row
                        } else {
                            row.about(place.clone())
                        }
                    }
                }
            }
        }
    }

    /// "Uninstall gloof": the uninstall window is this same program in `--uninstall` mode;
    /// Settings stays open until the uninstall closes it.
    pub(crate) fn open_uninstaller(&mut self, cx: &mut Context<Self>) {
        if uninstall_line().is_err() {
            return;
        }
        let launched = std::env::current_exe().and_then(|exe| {
            std::process::Command::new(exe)
                .arg(loof_profile::install::SETTINGS_UNINSTALL_ARG)
                .spawn()
                .map(|_| ())
        });
        if let Err(error) = launched {
            self.toast(
                loof_gpui_kit::toast::ToastKind::Error,
                format!("Cannot open the uninstaller: {error}"),
                cx,
            );
        }
    }

    /// The "Developer mode" switch: applied and saved at once, outside the draft.
    pub(crate) fn set_developer_mode(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.developer_mode == on {
            return;
        }
        self.developer_mode = on;
        if let Err(error) = crate::ui_prefs::set_developer_mode(on) {
            self.toast(
                loof_gpui_kit::toast::ToastKind::Error,
                format!("The developer mode could not be saved: {error}"),
                cx,
            );
        }
        cx.notify();
    }

    /// "Open UI kit": the kit gallery in a window of this process (tokens, kit keyboard and
    /// presentation are already those of Settings). A gallery already open takes the focus back.
    pub(crate) fn open_ui_kit(&mut self, cx: &mut Context<Self>) {
        use loof_gpui_kit::gallery::{self, Gallery};
        let open = cx
            .windows()
            .into_iter()
            .find_map(|window| window.downcast::<Gallery>());
        if let Some(window) = open
            && window
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        {
            return;
        }
        if let Err(error) = gallery::open_window(cx, gallery::Options::default()) {
            self.toast(
                loof_gpui_kit::toast::ToastKind::Error,
                format!("Cannot open the UI kit: {error}"),
                cx,
            );
        }
    }

    /// "Open configuration file": `gloof.toml` in Notepad, which every Windows has and which reads
    /// a `.toml` that nothing is associated with. It needs no core, and creates nothing: a profile
    /// that never saved has no file, and the toast says gloof then runs on its defaults.
    pub(crate) fn open_config_file(&mut self, cx: &mut Context<Self>) {
        if crate::inert::is_on() {
            return;
        }
        let file = loof_profile::Profile::current()
            .ok()
            .and_then(|profile| profile.config_file());
        let Some(file) = file else {
            self.toast(
                loof_gpui_kit::toast::ToastKind::Error,
                "Cannot find the configuration file: this profile has no folder.",
                cx,
            );
            return;
        };
        if !file.is_file() {
            self.toast(
                loof_gpui_kit::toast::ToastKind::Info,
                format!(
                    "There is no configuration file yet at {}: gloof runs on its defaults until you save.",
                    file.display()
                ),
                cx,
            );
            return;
        }
        if let Err(error) = std::process::Command::new("notepad.exe").arg(&file).spawn() {
            self.toast(
                loof_gpui_kit::toast::ToastKind::Error,
                format!("Cannot open the configuration file: {error}"),
                cx,
            );
        }
    }

    /// "Open logs folder": creates the folder if needed and opens it in Explorer.
    pub(crate) fn open_logs_folder(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = loof_profile::logs::open_folder() {
            self.toast(
                loof_gpui_kit::toast::ToastKind::Error,
                format!("Cannot open the log folder: {error}"),
                cx,
            );
        }
    }

    /// For the demonstration without a core: the answer `settings.validate` would give to an
    /// unknown `fullscreen_saving`, stored as if the call had succeeded.
    pub(crate) fn show_demo_validation_issue(&mut self, cx: &mut Context<Self>) {
        let version = self.settings.config().version();
        self.validation.draft_changed(version, true);
        self.validation.begin(version);
        self.validation.finish(
            version,
            Ok(&serde_json::json!({ "valid": false, "issues": [
                { "path": "fullscreen_saving", "code": "enum",
                  "message": "expected `normal`, `economy` or `standby`" },
                { "path": "defaults.dock.thickness", "code": "range", "message": "must be at least 24" },
            ]})),
        );
        cx.notify();
    }

    /// "Restore default": the key leaves the draft and the value becomes the product default again.
    pub(crate) fn reset_param(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.refuse_while_trying_on(cx) {
            return;
        }
        match self.settings.reset_param_value(id) {
            Ok(()) => self.changed(cx),
            Err(error) => self.toast(
                loof_gpui_kit::toast::ToastKind::Error,
                error.to_string(),
                cx,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use loof_settings_model::config_diff::diff;
    use loof_settings_model::config_schema::ConfigScope;
    use loof_settings_model::{Entry, Registry};
    use serde_json::json;

    use super::*;
    use crate::kinds::{KindWidget, widget_for_param};

    fn compiled_registry() -> Registry {
        Registry::from_value(&loof_registry::Registry.to_json()).expect("the compiled registry")
    }

    fn group(id: &str) -> &'static Section {
        SECTIONS
            .iter()
            .find(|section| section.id == id)
            .unwrap_or_else(|| panic!("no {id} group"))
    }

    #[test]
    fn the_parts_come_in_the_order_of_the_need_with_what_removes_last() {
        let ids: Vec<&str> = SECTIONS.iter().map(|section| section.id).collect();
        assert_eq!(
            ids,
            [
                "troubleshooting",
                "windows",
                "about",
                "developer",
                "reset-and-remove"
            ]
        );
        let titles: Vec<&str> = SECTIONS.iter().map(|section| section.title).collect();
        assert_eq!(
            titles,
            [
                "Troubleshooting",
                "Windows",
                "About",
                "Developer",
                "Reset and remove"
            ]
        );
        let unique: BTreeSet<&str> = ids.iter().copied().collect();
        assert_eq!(unique.len(), SECTIONS.len(), "unique part ids");
        for section in SECTIONS {
            assert!(!section.items.is_empty(), "{}", section.id);
            // A part has a sentence only to teach something.
            assert!(
                section.help.is_none_or(|text| !text.is_empty()),
                "{}",
                section.id
            );
        }
        // The subtitles left: the sentence of Troubleshooting is beside the title of its part, the others
        // said nothing the rows and the buttons do not say.
        assert_eq!(
            group("troubleshooting").help,
            Some("Most of these work without the desktop.")
        );
        assert!(
            SECTIONS
                .iter()
                .filter(|section| section.help.is_some())
                .count()
                == 1
        );
        // Only what removes something is set apart.
        let apart: Vec<&str> = SECTIONS
            .iter()
            .filter(|section| section.apart)
            .map(|section| section.id)
            .collect();
        assert_eq!(apart, ["reset-and-remove"]);
    }

    #[test]
    fn the_first_opening_is_troubleshooting_and_one_part_is_open_at_a_time() {
        let state = State::default();
        assert_eq!(state.parts.current(), Some("troubleshooting"));
        let open: Vec<&str> = SECTIONS
            .iter()
            .filter(|section| state.parts.is_open(section.id))
            .map(|section| section.id)
            .collect();
        assert_eq!(open, ["troubleshooting"]);
    }

    #[test]
    fn the_open_part_is_remembered_by_the_ids_of_the_page_and_all_folded_too() {
        let known: Vec<&str> = SECTIONS.iter().map(|section| section.id).collect();
        let mut parts = Parts::new(parts::KEY, parts::DEFAULT);
        for section in &SECTIONS {
            parts.reveal(section.id);
            let again = Parts::restore(
                parts::KEY,
                parts::DEFAULT,
                Some(&parts.saved_value()),
                &known,
            );
            assert_eq!(again.current(), Some(section.id));
        }
        parts.fold();
        let again = Parts::restore(
            parts::KEY,
            parts::DEFAULT,
            Some(&parts.saved_value()),
            &known,
        );
        assert_eq!(
            again.current(),
            None,
            "every part folded is a state of its own"
        );
        // A part that left the page is the first opening.
        let gone = Parts::restore(parts::KEY, parts::DEFAULT, Some(&json!("repair")), &known);
        assert_eq!(gone.current(), Some("troubleshooting"));
        assert_eq!(parts::KEY, "system_part");
    }

    #[test]
    fn every_root_parameter_of_the_configuration_is_placed_or_declared_internal() {
        let registry = compiled_registry();
        let schema = loof_settings_model::config_schema::ConfigSchema::from_registry(&registry);
        let root: Vec<&str> = registry
            .params()
            .iter()
            .filter(|param| param.document == "config" && param.id.starts_with("behavior."))
            .map(|param| param.id.as_str())
            .collect();
        assert!(!root.is_empty());
        // `behavior.*` is indeed the root scope of the configuration schema.
        assert_eq!(
            schema.params_in(ConfigScope::Root, |_| true).len(),
            root.len()
        );
        let placed: BTreeSet<&str> = param_ids().collect();
        for id in &root {
            assert!(
                placed.contains(id) || INTERNAL_PARAMS.contains(id),
                "{id} is a root parameter of the configuration with no group on the System page"
            );
        }
        for id in placed.iter().chain(INTERNAL_PARAMS.iter()) {
            assert!(
                root.contains(id),
                "{id} is placed but is not a root parameter"
            );
        }
        assert!(
            placed.iter().all(|id| !INTERNAL_PARAMS.contains(id)),
            "a parameter is either shown or internal"
        );
    }

    #[test]
    fn every_shown_parameter_has_a_real_widget_and_belongs_to_the_advanced_entry() {
        let registry = compiled_registry();
        for id in param_ids() {
            let param = registry.param(id).unwrap_or_else(|| panic!("{id} unknown"));
            assert!(
                matches!(
                    widget_for_param(param),
                    Some(
                        KindWidget::Switch
                            | KindWidget::ColorPicker
                            | KindWidget::Slider
                            | KindWidget::Choice
                            | KindWidget::TextField
                    )
                ),
                "{id} ({}) has no editable widget: its list editor is not ported",
                param.kind
            );
            // The storage path is a root key: the model assigns it to Advanced.
            let model = {
                let mut model = loof_settings_model::SettingsModel::new();
                model
                    .adopt_snapshot(&loof_settings_model::Snapshot {
                        revision: "r".into(),
                        config: json!({}),
                        registry: loof_registry::Registry.to_json(),
                        appearance: json!({ "available": false }),
                        effects: json!({ "available": false }),
                    })
                    .unwrap();
                model
            };
            let path = model.config_issue_path(id).expect("a storage path");
            assert!(!path.contains('.'), "{id} -> {path}: not a root key");
            let changes = diff(&json!({}), &json!({ path.clone(): 1 }));
            assert_eq!(changes[0].entry, Entry::Advanced, "{id} -> {path}");
        }
    }

    #[test]
    fn the_tools_come_in_the_order_of_the_need_and_the_two_that_remove_end_the_page() {
        let tools = |id: &str| -> Vec<Tool> {
            group(id)
                .items
                .iter()
                .filter_map(|item| match item {
                    Item::Tool(tool) => Some(*tool),
                    Item::Param(_) | Item::Pref(_) | Item::About => None,
                })
                .collect()
        };
        assert_eq!(
            tools("troubleshooting"),
            [
                Tool::RestartGloof,
                Tool::RepairGloof,
                Tool::OpenConfigFile,
                Tool::OpenLogsFolder,
                Tool::ActivityLog,
                Tool::SaveDiagnostics,
            ]
        );
        assert_eq!(
            tools("reset-and-remove"),
            [Tool::Reset, Tool::ResetLayout, Tool::Uninstall]
        );
        let all: Vec<Tool> = SECTIONS
            .iter()
            .flat_map(|section| tools(section.id))
            .collect();
        assert_eq!(all.len(), 9, "every tool is placed, once");
        assert_eq!(all.last(), Some(&Tool::Uninstall));
    }

    #[test]
    fn the_settings_app_preferences_left_the_page() {
        // The navigation mode is not offered here any more. The tour is back.
        assert!(SECTIONS.iter().all(|section| section.id != "settings-app"));
        let prefs: Vec<Pref> = SECTIONS
            .iter()
            .flat_map(|section| section.items.iter())
            .filter_map(|item| match item {
                Item::Pref(pref) => Some(*pref),
                _ => None,
            })
            .collect();
        assert_eq!(
            prefs,
            [
                Pref::StartWithWindows,
                Pref::Tour,
                Pref::DeveloperMode,
                Pref::UiKit,
                Pref::PerfRecipe
            ]
        );
    }

    #[test]
    fn without_a_core_windows_keeps_its_place_and_does_not_unfold() {
        let locked = |ready| -> Vec<&'static str> {
            shown_sections(ready)
                .into_iter()
                .filter(|(_, locked)| *locked)
                .map(|(section, _)| section.id)
                .collect()
        };
        // Every part is listed, with a core or without.
        for ready in [true, false] {
            assert_eq!(shown_sections(ready).len(), SECTIONS.len());
        }
        assert_eq!(locked(true), Vec::<&str>::new());
        // The settings read the registry; the tools, the developer's and About do not.
        assert_eq!(locked(false), ["windows"]);
        // The two tools that bring a broken desktop back stay usable.
        assert!(
            group("troubleshooting")
                .items
                .contains(&Item::Tool(Tool::OpenConfigFile))
        );
        assert!(
            group("reset-and-remove")
                .items
                .contains(&Item::Tool(Tool::ResetLayout))
        );
        assert_eq!(parts::NEEDS_CORE, "Needs the core");
    }

    #[test]
    fn esc_folds_the_open_part_unless_it_shows_its_summary_only() {
        let mut parts = Parts::new(parts::KEY, parts::DEFAULT);
        assert_eq!(
            foldable(&parts, false).map(|section| section.id),
            Some("troubleshooting")
        );
        parts.reveal("windows");
        // Windows is open in the memory but locked without a core: Esc leaves it to the chain.
        assert!(foldable(&parts, false).is_none());
        assert_eq!(
            foldable(&parts, true).map(|section| section.id),
            Some("windows")
        );
        parts.fold();
        assert!(foldable(&parts, true).is_none());
    }

    #[test]
    fn a_folded_part_with_a_draft_in_it_has_the_dot() {
        let modified = |only: &'static str| move |id: &str| id == only;
        assert!(has_draft(
            group("windows"),
            modified("behavior.hide-taskbar")
        ));
        assert!(has_draft(
            group("windows"),
            modified("behavior.fullscreen-saving")
        ));
        assert!(!has_draft(group("windows"), |_| false));
        // A draft of a setting that lives in Windows does not light the other parts.
        for id in ["troubleshooting", "about", "developer", "reset-and-remove"] {
            assert!(!has_draft(group(id), |_| true), "{id}");
        }
    }

    #[test]
    fn the_windows_group_has_the_logon_entry_the_taskbar_the_fullscreen_choice_then_the_right_click_key()
     {
        assert_eq!(
            group("windows").items,
            [
                Item::Pref(Pref::StartWithWindows),
                Item::Param("behavior.hide-taskbar"),
                Item::Param("behavior.fullscreen-saving"),
                Item::Param("behavior.customize-modifier"),
            ]
        );
    }

    #[test]
    fn the_developer_group_has_the_mode_switch_then_the_ui_kit_button_then_the_perf_recipe() {
        let section = group("developer");
        assert_eq!(section.title, "Developer");
        assert_eq!(
            section.items,
            [
                Item::Pref(Pref::DeveloperMode),
                Item::Pref(Pref::UiKit),
                Item::Pref(Pref::PerfRecipe)
            ]
        );
    }

    #[test]
    fn the_developer_tools_need_developer_mode_and_the_other_lines_do_not() {
        assert!(Pref::UiKit.needs_developer_mode());
        assert!(Pref::PerfRecipe.needs_developer_mode());
        for pref in [Pref::StartWithWindows, Pref::DeveloperMode, Pref::Tour] {
            assert!(!pref.needs_developer_mode(), "{pref:?}");
        }
    }

    #[test]
    fn about_is_a_group_of_the_facts_of_the_running_gloof() {
        assert_eq!(group("about").items, [Item::About, Item::Pref(Pref::Tour)]);
        assert!(param_ids().all(|id| !id.is_empty()));
        // The six rows, in the order of the issue.
        let labels: Vec<&str> = loof_settings_model::about::rows(None, &Default::default(), None)
            .iter()
            .map(|row| row.label)
            .collect();
        assert_eq!(
            labels,
            [
                "Version",
                "Installation",
                "Commit",
                "Built",
                "Location",
                "Profile"
            ]
        );
    }

    #[test]
    fn a_development_build_says_where_it_runs_when_it_cannot_uninstall() {
        // The test binary runs from target\: never the public installation.
        let place = uninstall_line().as_ref().unwrap_err();
        assert!(place.starts_with("This copy runs from"), "{place}");
    }

    #[test]
    fn a_choice_shows_its_label_and_a_switch_shows_on_or_off() {
        let registry = compiled_registry();
        let saving = registry.param("behavior.fullscreen-saving").unwrap();
        assert_eq!(display_value(saving, "economy"), "Slow down");
        assert_eq!(display_value(saving, "unknown"), "unknown");
        let taskbar = registry.param("behavior.hide-taskbar").unwrap();
        assert_eq!(display_value(taskbar, "true"), "On");
        assert_eq!(display_value(taskbar, "false"), "Off");
    }

    fn state(is_default: bool, modified: bool) -> ConfigParamState {
        ConfigParamState {
            value: "x".into(),
            default: "y".into(),
            is_default,
            explicit: !is_default,
            modified,
        }
    }

    #[test]
    fn the_help_of_a_setting_ends_with_its_product_default() {
        let registry =
            loof_settings_model::Registry::from_value(&loof_registry::Registry.to_json())
                .expect("the compiled registry");
        let taskbar = registry.param("behavior.hide-taskbar").unwrap();
        let state = state(true, false);
        let state = ConfigParamState {
            default: "false".into(),
            ..state
        };
        assert_eq!(
            help_with_default(Some("Hides it.".into()), taskbar, &state),
            "Hides it. Default: Off."
        );
        assert_eq!(help_with_default(None, taskbar, &state), "Default: Off.");
    }

    #[test]
    fn no_setting_of_the_page_carries_the_restart_glyph() {
        // Every setting of System applies without a restart, so none draws the ↻.
        let registry = compiled_registry();
        for id in param_ids() {
            let param = registry.param(id).unwrap();
            assert_eq!(param.live, Some(true), "{id} applies without a restart");
        }
    }

    #[test]
    fn every_setting_of_the_page_has_a_help_and_a_segment_a_line_for_its_value() {
        let registry = compiled_registry();
        for id in param_ids() {
            let param = registry.param(id).unwrap();
            let value = param
                .values
                .as_ref()
                .and_then(|values| values.first().cloned())
                .unwrap_or_else(|| param.default.clone());
            let (hint, help) = words::param_words(param, &value);
            assert!(help.is_some_and(|help| !help.is_empty()), "{id}");
            // The sentence is in the window; only a segment keeps a line under its label.
            if matches!(engine::widget_for(param), Ok(WidgetSpec::Cards { .. })) {
                assert!(hint.is_some_and(|hint| !hint.is_empty()), "{id}");
            }
        }
    }
    #[test]
    fn the_lines_have_distinct_ids_and_a_link_finds_a_part_by_either() {
        let mut lines: Vec<&str> = SECTIONS
            .iter()
            .flat_map(|section| section.items.iter())
            .map(Item::line_id)
            .collect();
        let count = lines.len();
        lines.sort_unstable();
        lines.dedup();
        assert_eq!(lines.len(), count, "a line id is unique");
        // A part id opens the part, on its first line.
        for section in &SECTIONS {
            let (found, line) = locate(section.id).expect(section.id);
            assert_eq!(found.id, section.id);
            assert_eq!(line, section.items[0].line_id());
        }
        // A line id opens the part that holds it, on that line.
        let (found, line) = locate("restart-gloof").unwrap();
        assert_eq!((found.id, line), ("troubleshooting", "restart-gloof"));
        let (found, line) = locate("behavior.hide-taskbar").unwrap();
        assert_eq!((found.id, line), ("windows", "behavior.hide-taskbar"));
        let (found, _) = locate("uninstall-gloof").unwrap();
        assert_eq!(found.id, "reset-and-remove");
        let (found, _) = locate("perf-recipe").unwrap();
        assert_eq!(found.id, "developer");
        assert!(locate("nowhere").is_none());
    }

    #[test]
    fn every_line_of_the_page_is_found_by_go_to_and_every_entry_of_system_opens_a_line() {
        use loof_settings_model::goto::{self, GotoTarget};
        use loof_settings_model::route::Element;
        let mut model = loof_settings_model::SettingsModel::new();
        model
            .adopt_snapshot(&loof_settings_model::Snapshot {
                revision: "r".into(),
                config: json!({}),
                registry: loof_registry::Registry.to_json(),
                appearance: json!({ "available": false }),
                effects: json!({ "available": false }),
            })
            .unwrap();
        let entries = goto::entries(&model, &crate::app::Labels(&model, &[]));
        let nodes: Vec<&str> = entries
            .iter()
            .filter_map(|entry| match &entry.target {
                GotoTarget::Page(route) if matches!(route.element(), Element::Advanced) => {
                    route.node()
                }
                _ => None,
            })
            .collect();
        // Each tool, preference and setting has its entry, and About has `Version`.
        for section in &SECTIONS {
            for item in section.items {
                // The two lines of the developer's tools hang under `Developer mode`'s entry.
                if matches!(item, Item::Pref(pref) if pref.needs_developer_mode()) {
                    continue;
                }
                assert!(
                    nodes.contains(&item.line_id()),
                    "no Go to… entry for {}",
                    item.line_id()
                );
            }
        }
        // And every node an entry names is one the page opens.
        for node in nodes {
            assert!(locate(node).is_some(), "{node} opens nothing");
        }
    }

    #[test]
    fn the_line_ids_of_the_tools_belong_to_a_part_and_the_facts_of_about_are_the_part_itself() {
        // The ids the rows are built with are the ones the focus map is keyed by.
        for tool in [
            Tool::RestartGloof,
            Tool::RepairGloof,
            Tool::Reset,
            Tool::ResetLayout,
            Tool::OpenConfigFile,
            Tool::OpenLogsFolder,
            Tool::ActivityLog,
            Tool::SaveDiagnostics,
            Tool::Uninstall,
        ] {
            assert!(
                SECTIONS.iter().any(|section| section.holds(tool.line_id())),
                "{tool:?}"
            );
        }
        assert_eq!(Item::About.line_id(), "about");
        assert!(group("about").holds("about"));
    }
}
