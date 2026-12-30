//! `All settings`: the one
//! screen from which every setting is reachable and explained. It is never an entry of the column: a
//! page opens it (`All settings ›` at the foot of a section, `Search settings`, `Manage layers`)
//! and `‹ Back to …` returns.
//!
//! ```text
//! ‹ Back to Bottom dock    All settings                 [ Filter all settings ]
//! Your changes        3 │ Bottom dock · 212 settings       │ Icon size
//! Layers              4 │ Visibility                       │ Docks › Bottom dock
//! Everywhere            │ ● Auto-hide            [  on  ] │ 48 px
//! BARS                  │ Items                            │ WHY THIS VALUE
//!   All bars            │ ● Icon size            [ 48 px ]│ This dock only   48 px  Used
//!   Top bar             │   Corner radius        [ Large ]│ Layer Wide dock  44 px  Off
//! DOCKS                 │   Glass grain   Needs Glass     │ All docks        40 px  Reset to 40 px
//!   All docks           │                                 │ Theme Nord       38 px  Reset to 38 px
//!   Bottom dock      2  │                                 │ gloof's default  32 px  Reset to 32 px
//! MODULES · MORE        │                                 │
//! ```
//!
//! What this module decides, with no window:
//!
//! - the **places** ([`Place`]) and the tree of the left ([`SettingsModel::all_settings_where`]): two
//!   levels drawn, never more than three; the parts deeper than a place are the groups of its list;
//! - the **rows of a place** ([`SettingsModel::place_rows`]): its configuration rows, as its page
//!   holds them, then every Theme key under its node (`Every value`'s machinery, [`every_rows_at`]);
//!   a row's help is its registry description when it may be shown ([`help_of`]); the screen shows it
//!   in the `Why this value` pane, not in the list, and the filter still finds a row by it;
//! - **`Why this value`** ([`SettingsModel::why_stack`], [`SettingsModel::config_why`]): the sources
//!   of one value from the one that wins down to gloof's default, `Used` on the winner, the sources
//!   that are off shown as such, and `Reset to…` on a lower line ([`SettingsModel::reset_to`]), which
//!   makes that source win by removing what is above it, as unsaved changes;
//! - **`Layers`** ([`SettingsModel::layers_view`]): the stack in order, the Theme first, each source
//!   with what it writes, its switch, its order and its removal. The only place the word appears;
//! - **`Your changes` by layer** ([`SettingsModel::changes_by_layer`]): the lines of
//!   [`crate::your_changes`] grouped by the source that writes them;
//! - where `Search settings` lands for a Theme setting no page holds ([`Place::of_key`]).
//!
//! Nothing of the engine changes: the stack is the composition's order, read.
//!
//! # Cost
//!
//! [`SettingsModel::place_rows`] is `Every value` of one node plus one plan of the configuration: the
//! view keeps it until the drafts, the place or the filter change, and draws it in a virtualized
//! list. [`SettingsModel::why_stack`] is built for the selected row only: one pass over the layers of
//! the composition and one reading per line.

use crate::carve::{
    Object, Selection, all_modules_words, config_module_type, placed_module,
    registry_module_segment,
};
use crate::engine::{TreeLevel, Values};
use crate::layer_drafts::DocKey;
use crate::nav::ObjectKind;
use crate::object_page::{PageRow, Section};
use crate::objects::{self, Zone};
use crate::options::{Scope, Target, fields_in};
use crate::registry::{Param, Registry};
use crate::state::SettingsModel;
use crate::theme_editor::look::{
    EveryChips, EveryItem, EveryRow, IN_A_DOCK, IN_A_STATUS_BAR, every_rows_at,
    every_rows_of_foundations, level_of, part_label, row_label,
};
use crate::theme_editor::tree::{RootInfo, owned_tree};
use crate::updates::{ReadableValue, readable};
use crate::your_changes::{Change, Place as ChangePlace, ResetRefused, YourChanges};

/// The title of the screen.
pub const TITLE: &str = "All settings";

/// The word that opens the screen at the foot of a section, under a part, beside a row.
pub const OPEN: &str = "All settings \u{203a}";

/// The title of the panel of the right.
pub const WHY_TITLE: &str = "Why this value";

/// What the panel says while no row is selected.
pub const WHY_EMPTY: &str = "Select a setting to see where its value comes from, and to reset it.";

/// The placeholder of the filter of the list.
pub const FILTER: &str = "Filter all settings";

/// What the list says when the filter leaves nothing.
pub const NOTHING: &str = "No setting matches.";

/// The line of the registry default in the stack.
pub const DEFAULT_WORDS: &str = "gloof's default";

/// The mark of the line that wins.
pub const USED: &str = "Used";

/// The mark of a source that is switched off.
pub const OFF: &str = "Off";

/// A source that holds no value for the setting, where one is shown.
pub const NOT_SET: &str = "Not set";

/// The sentence of the `Layers` view: the only place the order is explained.
pub const LAYERS_SENTENCE: &str =
    "In the order gloof applies them: a layer lower in the list wins over the ones above it.";

/// The title of the group of `Your changes` by layer that the configuration writes.
pub const CONFIGURATION: &str = "Behavior and layout";

/// The way back to the page the screen was opened from: `‹ Back to Bottom dock`.
pub fn back_words(page: &str) -> String {
    format!("\u{2039} Back to {page}")
}

/// A place of the screen: a node of the tree on the left.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    /// `Your changes`, grouped by object or by layer.
    Changes,
    /// `Layers`: the stack in order.
    Layers,
    /// `Everywhere`: what the whole Theme shares (colors, background, corners, density, icons).
    Everywhere,
    /// `All bars` / `All docks`: the defaults of the kind and the Theme keys of the kind.
    All(ObjectKind),
    /// A Bar or a Dock: its own rows and its own look.
    Instance {
        kind: ObjectKind,
        name: String,
    },
    /// `All modules`: what the module types share.
    AllModules,
    /// A module type, by its type in the configuration (`systray`, `datetime`).
    ModuleType(String),
    Popups,
    Launcher,
}

impl Place {
    /// The page of the editor the place reads and writes as: its selection. `None` for the two
    /// places that are views (`Your changes`, `Layers`).
    pub fn selection(&self) -> Option<Selection> {
        Some(match self {
            Self::Changes | Self::Layers => return None,
            Self::Everywhere => Selection::root(),
            Self::All(kind) => Selection::new(Object::Type { kind: *kind }),
            Self::Instance { kind, name } => {
                Selection::new(Object::instance(*kind, name.clone())).with_scope(Scope::Here)
            }
            Self::AllModules => Selection::new(Object::AllModules),
            Self::ModuleType(module_type) => {
                Selection::new(Object::module_type(module_type.clone()))
            }
            Self::Popups => Selection::new(Object::Popups),
            Self::Launcher => Selection::new(Object::Launcher),
        })
    }

    /// Where the screen opens from a page (`All settings ›`): the place its writes go to. A page of
    /// an object for all of its kind opens on all of them, one for this object only on it; a placed
    /// module on its type, which its look is written for.
    pub fn of_selection(selection: &Selection) -> Self {
        match selection.object() {
            Object::Root | Object::Effect { .. } | Object::Effects => Self::Everywhere,
            Object::Composition => Self::Layers,
            Object::Type { kind } => Self::All(*kind),
            Object::Instance { kind, name } => match selection.scope() {
                Scope::Here => Self::Instance {
                    kind: *kind,
                    name: name.clone(),
                },
                Scope::All => Self::All(*kind),
            },
            Object::Module { module_type, .. } | Object::ModuleType { module_type } => {
                Self::ModuleType(module_type.clone())
            }
            Object::Modules | Object::AllModules => Self::AllModules,
            Object::Popups => Self::Popups,
            Object::Launcher => Self::Launcher,
        }
    }

    /// The place that lists the Theme setting `key`: where `Search settings` lands for a setting no
    /// page holds.
    pub fn of_key(key: &str) -> Self {
        // What a Bar or a Dock keeps for a module is the module's.
        if let Some((_, segment)) = placed_module(key) {
            return Self::ModuleType(config_module_type(segment).to_owned());
        }
        let mut parts = key.split('.');
        match (parts.next(), parts.next()) {
            (Some("dock"), _) => Self::All(ObjectKind::Dock),
            (Some("bar"), _) => Self::All(ObjectKind::StatusBar),
            (Some("modules"), Some("common")) | (Some("modules"), None) => Self::AllModules,
            (Some("modules"), Some(segment)) => {
                Self::ModuleType(config_module_type(segment).to_owned())
            }
            (Some("surfaces"), _) => Self::Popups,
            (Some("launcher"), _) => Self::Launcher,
            _ => Self::Everywhere,
        }
    }

    /// The place that lists a line of `Your changes`: a press on it in the screen selects it there.
    pub fn of_change(change: &Change) -> Self {
        use crate::your_changes::Group;
        match (&change.place, &change.group) {
            (ChangePlace::Theme { .. }, Group::Instance { kind, name }) => Self::Instance {
                kind: *kind,
                name: name.clone(),
            },
            (ChangePlace::Theme { key, .. }, _) => Self::of_key(key),
            (ChangePlace::Config { target, .. }, group) => match target {
                Target::Instance(kind, name) => Self::Instance {
                    kind: *kind,
                    name: name.clone(),
                },
                Target::TypeDefaults(kind) => Self::All(*kind),
                Target::ModuleDefaults(module_type)
                | Target::KindModuleDefaults { module_type, .. } => {
                    Self::ModuleType(module_type.clone())
                }
                Target::Occurrence { .. } => match group {
                    Group::Module(module_type) => Self::ModuleType(module_type.clone()),
                    _ => Self::AllModules,
                },
            },
            (ChangePlace::Launcher { .. }, _) => Self::Launcher,
        }
    }

    /// The Theme node whose keys the place lists; `None` for `Everywhere` (the roots of the whole
    /// Theme) and the views.
    pub fn theme_node(&self) -> Option<String> {
        match self {
            Self::Changes | Self::Layers | Self::Everywhere => None,
            Self::All(kind) | Self::Instance { kind, .. } => Some(kind.theme_node().to_owned()),
            Self::AllModules => Some("modules.common".to_owned()),
            Self::ModuleType(module_type) => {
                Some(format!("modules.{}", registry_module_segment(module_type)))
            }
            Self::Popups => Some("surfaces".to_owned()),
            Self::Launcher => Some("launcher".to_owned()),
        }
    }

    /// The object a source must reach to write a value here: its kind and its instance. A layer
    /// aimed at objects reaches no place that is not one of them.
    fn host(&self) -> (Option<ObjectKind>, Option<&str>) {
        match self {
            Self::All(kind) => (Some(*kind), None),
            Self::Instance { kind, name } => (Some(*kind), Some(name)),
            _ => (None, None),
        }
    }

    /// A stable identifier: an element id of the view.
    pub fn id(&self) -> String {
        match self {
            Self::Changes => "changes".to_owned(),
            Self::Layers => "layers".to_owned(),
            Self::Everywhere => "everywhere".to_owned(),
            Self::All(kind) => format!("all-{}", kind.type_key()),
            Self::Instance { kind, name } => format!("{}-{name}", kind.type_key()),
            Self::AllModules => "all-modules".to_owned(),
            Self::ModuleType(module_type) => format!("module-{module_type}"),
            Self::Popups => "popups".to_owned(),
            Self::Launcher => "launcher".to_owned(),
        }
    }
}

/// A line of the tree on the left: a place, or the title of a group of places.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WhereItem {
    /// `None` for a title (`Bars`, `Docks`, `Modules`, `More`).
    pub place: Option<Place>,
    pub label: String,
    /// `0` for a place of the first level and a title, `1` for a place under a title. The tree never
    /// goes deeper than [`WHERE_DEPTH`] levels.
    pub depth: usize,
}

/// The number of levels the tree may show (three at most).
pub const WHERE_DEPTH: usize = 3;

/// A line of the list of a place.
#[derive(Clone, Debug, PartialEq)]
pub enum AllRow {
    /// The title of a group: a section of the page, or a part of the Theme (`Items › Attention`).
    Group(String),
    /// A row of the configuration, with the place it writes.
    Config(Box<PageRow>),
    /// A Theme setting, as `Every value` builds it.
    Theme(Box<EveryRow>),
}

impl AllRow {
    /// The registry id of the setting; `None` for a title.
    pub fn id(&self) -> Option<&str> {
        match self {
            Self::Group(_) => None,
            Self::Config(row) => Some(row.row.field.id.as_str()),
            Self::Theme(row) => Some(row.row.id.as_str()),
        }
    }
}

/// The help of a row, shown in the `Why this value` pane (not under its label in the list): the
/// registry description of the setting. A setting of the advanced level may still carry its engine
/// author's text: it shows only when it passes the wording rule of the registry
/// (`crates/loof-registry/build_support/wording.rs`, mirrored by [`plain_words`]); otherwise the
/// setting has no help rather than raw text.
pub fn help_of<'a>(registry: &'a Registry, id: &str) -> Option<&'a str> {
    let param = registry.param(id)?;
    help_of_param(param)
}

fn help_of_param(param: &Param) -> Option<&str> {
    let text = param
        .description
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())?;
    if param.level == "advanced" && !plain_words(text) {
        return None;
    }
    Some(text)
}

/// The wording rule of the registry descriptions, as
/// `crates/loof-registry/build_support/wording.rs` states it: no decision, ticket, engine word
/// (`CSS`, `GPUI`, `WebView`, `DWM`, `HTML`), `alpha`, `legacy`
/// or `used to`. The build checks the Theme descriptions with it; the screen checks again what it
/// shows, the configuration's included, which the build leaves out for now.
pub fn plain_words(text: &str) -> bool {
    let words: Vec<&str> = text
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '#' || c == '-'))
        .filter(|word| !word.is_empty())
        .collect();
    let lower = text.to_lowercase();
    if lower.contains("used to") {
        return false;
    }
    for (index, word) in words.iter().enumerate() {
        let bare = word.trim_matches('-');
        if ["CSS", "GPUI", "WebView", "WebView2", "DWM", "HTML"].contains(&bare)
            || bare.eq_ignore_ascii_case("alpha")
            || bare.eq_ignore_ascii_case("legacy")
            || bare.starts_with("TASK-")
        {
            return false;
        }
        if bare == "ADR"
            && words
                .get(index + 1)
                .is_some_and(|next| next.starts_with(|c: char| c.is_ascii_digit()))
        {
            return false;
        }
        if let Some(digits) = bare.strip_prefix("ADR-")
            && digits.starts_with(|c: char| c.is_ascii_digit())
        {
            return false;
        }
        if let Some(digits) = bare.strip_prefix('#')
            && digits.len() >= 2
            && digits.chars().all(|c| c.is_ascii_digit())
        {
            return false;
        }
    }
    true
}

/// Where a value of the stack comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// A layer of the composition: a layer of the Library, or the own look of an object (`This dock
    /// only`).
    Layer(String),
    /// The user's change of the Theme: the value of the Theme draft where it is not what gloof ships.
    Change,
    /// The Theme as it ships (or as it is, for a Theme gloof does not ship).
    Theme,
    /// A row of the configuration at this place (`This dock only`, `All docks`).
    Config(Target),
    /// gloof's default: the registry's, or the product's for the configuration.
    Default,
}

/// A line of the stack of `Why this value`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StackLine {
    pub source: Source,
    /// `This dock only`, `Layer Wide dock`, `All docks`, `Theme Nord`, `gloof's default`.
    pub label: String,
    /// What the source writes; `None`: nothing ([`NOT_SET`]).
    pub value: Option<ReadableValue>,
    /// The value that wins.
    pub used: bool,
    /// The source is switched off: it would write this value if it were on.
    pub off: bool,
    /// `Reset to 40 px`: the source wins once what is above it is removed. `None` on the line that
    /// is used, on a line with no value and on a source that is off.
    pub reset: Option<String>,
}

/// `Why this value` of one setting at one place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WhyStack {
    /// The registry id: the one place it shows, muted, to be copied.
    pub id: String,
    pub setting: String,
    /// Where the value is read: `Bottom dock`, `All docks`.
    pub place: String,
    pub help: Option<String>,
    /// What the setting is now.
    pub value: ReadableValue,
    /// The sources, the one that would win first, gloof's default last.
    pub lines: Vec<StackLine>,
}

impl WhyStack {
    /// The line that wins.
    pub fn used(&self) -> Option<&StackLine> {
        self.lines.iter().find(|line| line.used)
    }
}

/// The kind of a source in the `Layers` view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerKind {
    Theme,
    AddOn,
    /// The own look of objects (`This dock only`): a layer aimed at instances only.
    Object(ObjectKind),
}

impl LayerKind {
    /// What the line says it is.
    pub fn words(self) -> String {
        match self {
            Self::Theme => "Theme".to_owned(),
            Self::AddOn => "Theme layer".to_owned(),
            Self::Object(kind) => kind.this_only(),
        }
    }
}

/// A source of the `Layers` view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayerLine {
    /// `None` for the Theme.
    pub id: Option<String>,
    pub name: String,
    pub kind: LayerKind,
    /// How many values it writes.
    pub values: usize,
    /// Its switch; `None` for the Theme, which has none.
    pub enabled: Option<bool>,
    pub can_move_up: bool,
    pub can_move_down: bool,
    /// The Library holds it: it can be exported (a layer started here has to be saved first).
    pub exportable: bool,
    /// `Delete` asks first: its values exist nowhere else.
    pub delete_asks: bool,
    /// The composition lists it. A layer of this desktop that it does not list is off, after the
    /// others: its switch adds it back, its `Delete` deletes it from the disk.
    pub listed: bool,
}

/// A line of the content of a source in `Layers`: a setting and its value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentLine {
    pub key: String,
    pub setting: String,
    pub value: ReadableValue,
}

/// `1 value`, `3 values`.
pub fn values_words(count: usize) -> String {
    crate::layer_mode::plural(count, "value")
}

/// `212 settings`.
pub fn settings_words(count: usize) -> String {
    crate::layer_mode::plural(count, "setting")
}

/// `items` without the keys a Bar or a Dock keeps for a module ([`placed_module`]) that `keeps`
/// refuses, and without the titles of the parts left empty.
fn without_placed_modules(items: Vec<EveryItem>, keeps: impl Fn(&str) -> bool) -> Vec<EveryItem> {
    let mut out: Vec<EveryItem> = Vec::with_capacity(items.len());
    let mut group: Option<String> = None;
    for item in items {
        match item {
            EveryItem::Group(path) => group = Some(path),
            EveryItem::Row(row) => {
                if placed_module(&row.row.id).is_some() && !keeps(&row.row.id) {
                    continue;
                }
                if let Some(path) = group.take() {
                    out.push(EveryItem::Group(path));
                }
                out.push(EveryItem::Row(row));
            }
        }
    }
    out
}

/// The keys of the Theme read at the place, the configuration's first: how many settings the list
/// of a place holds, for its head.
pub fn count_rows(rows: &[AllRow]) -> usize {
    rows.iter().filter(|row| row.id().is_some()).count()
}

/// A layer of the Library in front of its name: `Layer Wide dock`. A name that already starts with
/// the word (`Layer`, `Layer 2`: what a new layer is called until it is renamed) is said once.
pub(crate) fn layer_words(name: &str) -> String {
    if name == "Layer" || name.starts_with("Layer ") {
        name.to_owned()
    } else {
        format!("Layer {name}")
    }
}

impl SettingsModel {
    // -- The places ---------------------------------------------------------------------------

    /// How the screen names a place.
    pub fn place_title(&self, place: &Place) -> String {
        match place {
            Place::Changes => "Your changes".to_owned(),
            Place::Layers => "Layers".to_owned(),
            Place::Everywhere => "Everywhere".to_owned(),
            Place::All(kind) => kind.all_words(),
            Place::Instance { kind, name } => self.object_title(*kind, name),
            Place::AllModules => "All modules".to_owned(),
            Place::ModuleType(module_type) => self.module_title(module_type),
            Place::Popups => "Popups".to_owned(),
            Place::Launcher => "Launcher".to_owned(),
        }
    }

    /// A Bar or a Dock by its name on the screen (`Top bar`).
    pub(crate) fn object_title(&self, kind: ObjectKind, name: &str) -> String {
        objects::instance_title_on(self.registry(), self.config().draft(), kind, name, &[])
    }

    /// A module type by its label (`Date & time`).
    fn module_title(&self, module_type: &str) -> String {
        self.group_title(&crate::your_changes::Group::Module(module_type.to_owned()))
    }

    /// The module types placed on the desktop, in the order of the objects and the zones, once each.
    fn placed_module_types(&self) -> Vec<String> {
        let config = self.config().draft();
        let mut types: Vec<String> = Vec::new();
        for kind in [ObjectKind::StatusBar, ObjectKind::Dock] {
            for name in self.instance_names_of(kind) {
                for zone in Zone::ALL {
                    for occurrence in objects::occurrences(config, kind, &name, zone) {
                        if !types.contains(&occurrence.module_type) {
                            types.push(occurrence.module_type);
                        }
                    }
                }
            }
        }
        types
    }

    /// The tree on the left: `Your changes`, `Layers`, `Everywhere`, then the Bars, the
    /// Docks, the modules (all of them, then each type placed on the desktop) and `More` (the popups,
    /// the Launcher), each under its title. `current` stays in the tree even when nothing names it
    /// any more (a module type no object holds, opened by `Search settings`).
    pub fn all_settings_where(&self, current: &Place) -> Vec<WhereItem> {
        let place = |place: Place, depth: usize| WhereItem {
            label: self.place_title(&place),
            place: Some(place),
            depth,
        };
        let title = |label: &str| WhereItem {
            place: None,
            label: label.to_owned(),
            depth: 0,
        };
        let mut items = vec![
            place(Place::Changes, 0),
            place(Place::Layers, 0),
            place(Place::Everywhere, 0),
        ];
        for kind in [ObjectKind::StatusBar, ObjectKind::Dock] {
            items.push(title(kind.plural()));
            items.push(place(Place::All(kind), 1));
            for name in self.instance_names_of(kind) {
                items.push(place(Place::Instance { kind, name }, 1));
            }
        }
        items.push(title("Modules"));
        items.push(place(Place::AllModules, 1));
        let mut types = self.placed_module_types();
        if let Place::ModuleType(module_type) = current
            && !types.contains(module_type)
        {
            types.push(module_type.clone());
        }
        let mut types: Vec<(String, String)> = types
            .into_iter()
            .map(|module_type| (self.module_title(&module_type), module_type))
            .collect();
        types.sort();
        for (_, module_type) in types {
            items.push(place(Place::ModuleType(module_type), 1));
        }
        items.push(title("More"));
        items.push(place(Place::Popups, 1));
        items.push(place(Place::Launcher, 1));
        items
    }
    // -- The rows of a place --------------------------------------------------------------------

    /// The list of a place (`filter`: words in any order, found in the label, the help, the value or
    /// the section): its configuration rows by section as its page holds them, then every Theme key
    /// under its node, by part. `tree` is the registry's tree, which the view keeps
    /// ([`owned_tree`]). Empty for the two views.
    pub fn place_rows(&self, place: &Place, tree: &[RootInfo], filter: &str) -> Vec<AllRow> {
        let Some(selection) = place.selection() else {
            return Vec::new();
        };
        let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
        let matches = |haystack: &str| {
            let haystack = haystack.to_lowercase();
            words.iter().all(|word| haystack.contains(word.as_str()))
        };
        let mut rows: Vec<AllRow> = Vec::new();
        if let Some(page) = self.object_page(&selection) {
            for section in &page.sections {
                if matches!(
                    section.section,
                    Section::Contents
                        | Section::Appearance
                        | Section::Animations
                        | Section::Defaults
                        | Section::OnDesktop
                ) {
                    continue;
                }
                let title = section.section.title().to_owned();
                let kept: Vec<&PageRow> = section
                    .rows
                    .iter()
                    .filter(|row| {
                        let field = &row.row.field;
                        matches(&format!(
                            "{} {} {}",
                            field.label,
                            field.description.as_deref().unwrap_or_default(),
                            title
                        ))
                    })
                    .collect();
                if kept.is_empty() {
                    continue;
                }
                rows.push(AllRow::Group(title));
                // The same order as the page: by name, a row under the one it depends on.
                // This screen lists every setting: a row that does not apply now stays, greyed.
                let kept = crate::object_page::family_order(
                    kept,
                    |row| row.row.field.key.clone(),
                    |row| row.row.field.parent.clone(),
                    |row| crate::object_page::page_label(&row.row.field.label),
                );
                rows.extend(
                    kept.into_iter()
                        .map(|(_, row)| AllRow::Config(Box::new(row.clone()))),
                );
            }
        }
        if !self.appearance_available() || self.registry().params().is_empty() {
            return rows;
        }
        let input = self.look_input_at(&selection);
        for item in self.theme_items(place, &selection, &input, tree, filter) {
            rows.push(match item {
                EveryItem::Group(path) => AllRow::Group(path),
                EveryItem::Row(row) => AllRow::Theme(row),
            });
        }
        // A part of a group that only the filter on the help finds: the help is the screen's.
        if !words.is_empty() {
            self.add_help_matches(&mut rows, &input, tree, place, &selection, &matches);
        }
        rows
    }

    /// The Theme rows the filter finds by their help alone (`Every value` filters on the label, the
    /// key, the value and the source), under the title of their part.
    fn add_help_matches(
        &self,
        rows: &mut Vec<AllRow>,
        input: &crate::theme_editor::look::LookInput<'_>,
        tree: &[RootInfo],
        place: &Place,
        selection: &Selection,
        matches: &dyn Fn(&str) -> bool,
    ) {
        let registry = self.registry();
        let every = self.theme_items(place, selection, input, tree, "");
        let shown: std::collections::HashSet<String> = rows
            .iter()
            .filter_map(|row| row.id().map(str::to_owned))
            .collect();
        let mut group: Option<String> = None;
        let mut added: Vec<AllRow> = Vec::new();
        for item in every {
            match item {
                EveryItem::Group(path) => group = Some(path),
                EveryItem::Row(row) => {
                    if shown.contains(&row.row.id) {
                        continue;
                    }
                    let help = help_of(registry, &row.row.id).unwrap_or_default();
                    if help.is_empty() || !matches(help) {
                        continue;
                    }
                    if let Some(path) = group.take() {
                        added.push(AllRow::Group(path));
                    }
                    added.push(AllRow::Theme(row));
                }
            }
        }
        rows.extend(added);
    }

    /// The Theme lines of a place, by part: `Every value` of its node. What a Bar or a Dock keeps
    /// for a module (`bar.modules.tray`, `dock.modules.applications.indicators`,
    /// the variations of a module) is the module's: its type lists it after its own keys, under the
    /// words of its page (`In a Bar`, `In a Dock`), read as `All bars` / `All docks` read it, and
    /// `All bars` / `All docks` no longer list it. One Bar or one Dock lists such a key only when its
    /// own appearance writes it (`This bar only`, `This dock only`, an unsaved value included): the
    /// module's place reads the Theme only, and that value would be seen nowhere else.
    fn theme_items(
        &self,
        place: &Place,
        selection: &Selection,
        input: &crate::theme_editor::look::LookInput<'_>,
        tree: &[RootInfo],
        filter: &str,
    ) -> Vec<EveryItem> {
        let items = match place {
            Place::Everywhere => {
                every_rows_of_foundations(input, tree, filter, EveryChips::default()).items
            }
            _ => {
                every_rows_at(
                    input,
                    tree,
                    place.theme_node().as_deref(),
                    filter,
                    EveryChips::default(),
                    level_of(selection, input.layer().map(|facts| facts.kind)).as_ref(),
                )
                .items
            }
        };
        match place {
            Place::All(_) => without_placed_modules(items, |_| false),
            Place::Instance { kind, name } => {
                let own = self
                    .own_layer(&crate::layer_mode::Host::new(*kind, name.clone()))
                    .map(|layer| self.layer_values(&layer));
                without_placed_modules(items, |id| {
                    own.is_some_and(|values| values.get(id).is_some())
                })
            }
            Place::ModuleType(module_type) => {
                let mut items = items;
                let segment = registry_module_segment(module_type);
                for (kind, word) in [
                    (ObjectKind::StatusBar, IN_A_STATUS_BAR),
                    (ObjectKind::Dock, IN_A_DOCK),
                ] {
                    let node = format!("{}.modules.{segment}", kind.theme_node());
                    if self.registry().node(&node).is_none() {
                        continue;
                    }
                    let object = Selection::new(Object::Type { kind });
                    let input = self.look_input_at(&object);
                    let view = every_rows_at(
                        &input,
                        tree,
                        Some(&node),
                        filter,
                        EveryChips::default(),
                        None,
                    );
                    let mut titled = false;
                    for item in view.items {
                        match item {
                            EveryItem::Group(path) => {
                                items.push(EveryItem::Group(format!("{word} \u{203a} {path}")));
                                titled = true;
                            }
                            row => {
                                if !titled {
                                    // The page's name of the part: `In a Bar › Size`.
                                    let head = match part_label(self.registry(), &node) {
                                        Some(label) => format!("{word} \u{203a} {label}"),
                                        None => word.to_owned(),
                                    };
                                    items.push(EveryItem::Group(head));
                                    titled = true;
                                }
                                items.push(row);
                            }
                        }
                    }
                }
                items
            }
            _ => items,
        }
    }

    /// The place `Why this value` reads a setting at: a key a Bar or a Dock keeps for a module,
    /// listed by the module's type, is read as `All bars` / `All docks` read it (the layers aimed at
    /// them included); any other at the place itself.
    fn reading_place(place: &Place, id: &str) -> Place {
        match (place, placed_module(id)) {
            (Place::ModuleType(_), Some((kind, _))) => Place::All(kind),
            _ => place.clone(),
        }
    }

    // -- Why this value -------------------------------------------------------------------------

    /// The layers of the composition that reach `place`, the one applied last first, each with
    /// whether it is on: `(id, on)`. A layer started here takes part like the others.
    fn layers_reaching_place(&self, place: &Place) -> Vec<(String, bool)> {
        let (kind, instance) = place.host();
        let reaches = |targets: Option<Vec<String>>| match targets {
            None => true,
            Some(list) => list.iter().any(|target| {
                instance == Some(target.as_str())
                    || target
                        .strip_prefix("type:")
                        .is_some_and(|ty| Some(ty) == kind.map(ObjectKind::type_key))
            }),
        };
        self.composition()
            .layer_slots()
            .iter()
            .rev()
            .filter(|slot| !self.layers().is_removed(&slot.id))
            .filter(|slot| reaches(self.layer_targets(&slot.id)))
            .map(|slot| (slot.id.clone(), slot.enabled))
            .collect()
    }

    /// How the stack and the `Layers` view name a layer: the own look of an object is `This dock
    /// only` on that object's place and the object's name elsewhere; any other layer is a layer of
    /// the Library.
    pub fn layer_kind(&self, id: &str) -> LayerKind {
        let targets = self.layer_targets(id).unwrap_or_default();
        if targets.is_empty() || targets.iter().any(|target| target.starts_with("type:")) {
            return LayerKind::AddOn;
        }
        [ObjectKind::Dock, ObjectKind::StatusBar]
            .into_iter()
            .find(|kind| {
                let names = self.instance_names_of(*kind);
                targets.iter().all(|target| names.contains(target))
            })
            .map_or(LayerKind::AddOn, LayerKind::Object)
    }

    /// `Why this value` of a change of the recap: the stack of the value where the change
    /// applies, the own look of an object on that object, a value of the Theme where its key is
    /// read. `None` for a change that is no value of the Theme.
    pub fn recap_why(&self, id: &crate::recap::RecapId) -> Option<WhyStack> {
        use crate::recap::RecapId;
        match id {
            RecapId::ThemeValue(key) => self.why_stack(&Place::of_key(key), key),
            RecapId::LayerValue { layer, key } => {
                let place = match (
                    self.layer_kind(layer),
                    self.layer_targets(layer).unwrap_or_default().as_slice(),
                ) {
                    (LayerKind::Object(kind), [name]) => Place::Instance {
                        kind,
                        name: name.clone(),
                    },
                    _ => Place::of_key(key),
                };
                self.why_stack(&place, key)
            }
            _ => None,
        }
    }

    /// The name of a layer on the screen: `Layer Wide dock`, or the objects it is the own look of
    /// (`Bottom dock`).
    pub fn layer_title(&self, id: &str) -> String {
        match self.layer_kind(id) {
            LayerKind::Object(kind) => self
                .layer_targets(id)
                .unwrap_or_default()
                .iter()
                .map(|name| self.object_title(kind, name))
                .collect::<Vec<_>>()
                .join(", "),
            _ => layer_words(&self.layer_name(id)),
        }
    }

    /// The label of a layer in the stack of `place`: `This dock only` for the own look of the object
    /// of the place, else [`Self::layer_title`].
    fn layer_label(&self, id: &str, place: &Place) -> String {
        if let (LayerKind::Object(kind), Place::Instance { name, .. }) =
            (self.layer_kind(id), place)
            && self.layer_targets(id).unwrap_or_default() == [name.clone()]
        {
            return kind.this_only();
        }
        self.layer_title(id)
    }

    /// The name of the Theme under the layers: `Theme Nord`.
    pub fn theme_title(&self) -> String {
        format!("Theme {}", self.base_theme_name())
    }

    /// Who the user's change of the Theme is for, by the root of the key: `All docks`, `All Clock
    /// modules`, `All popups`, `Everywhere`.
    fn change_words(&self, key: &str) -> String {
        use crate::your_changes::{Group, theme_group};
        match theme_group(key) {
            Group::Kind(kind) => kind.all_words(),
            Group::Module(module_type) if module_type == "common" => "All modules".to_owned(),
            Group::Module(module_type) => {
                all_modules_words(&self.module_title(config_module_type(&module_type)))
            }
            Group::Popups => "All popups".to_owned(),
            Group::Launcher => "Launcher".to_owned(),
            Group::Instance { .. } | Group::Theme => "Everywhere".to_owned(),
        }
    }

    /// `Why this value` of the Theme setting `id` at `place`: one line per source, the
    /// one that would win first: the layers that reach the place (the own look of the object, the
    /// layers of the Library, in the reverse order they apply), the user's change of the Theme, the
    /// Theme, then gloof's default. `None` for an unknown setting or a view.
    pub fn why_stack(&self, place: &Place, id: &str) -> Option<WhyStack> {
        let place = &Self::reading_place(place, id);
        let selection = place.selection()?;
        let registry = self.registry();
        let param = registry.param(id).filter(|param| param.in_theme_editor())?;
        let input = self.look_input_at(&selection);
        let stacked = input.stacked().clone();
        let read = |raw: Option<&String>| readable(registry, &stacked, id, raw);
        let mut lines: Vec<StackLine> = Vec::new();
        for (layer, on) in self.layers_reaching_place(place) {
            if let Some(raw) = self.layer_values(&layer).get(id) {
                lines.push(StackLine {
                    label: self.layer_label(&layer, place),
                    source: Source::Layer(layer),
                    value: Some(read(Some(raw))),
                    used: false,
                    off: !on,
                    reset: None,
                });
            }
        }
        let empty = Values::new();
        let (draft, _) = self.base_values().unwrap_or((&empty, &empty));
        let theme_value = draft.get(id);
        match self.base_reference() {
            Some(reference) if reference.get(id) != theme_value => {
                // A change that takes out a key the Theme ships writes gloof's default:
                // it is the value, and `Reset to…` of the Theme under it brings the key back.
                lines.push(StackLine {
                    source: Source::Change,
                    label: self.change_words(id),
                    value: Some(read(theme_value)),
                    used: false,
                    off: false,
                    reset: None,
                });
                lines.push(StackLine {
                    source: Source::Theme,
                    label: self.theme_title(),
                    value: reference.get(id).map(|raw| read(Some(raw))),
                    used: false,
                    // As it ships, it is under the change: it does not take part while the change
                    // is there.
                    off: false,
                    reset: None,
                });
            }
            _ => lines.push(StackLine {
                source: Source::Theme,
                label: self.theme_title(),
                value: theme_value.map(|raw| read(Some(raw))),
                used: false,
                off: false,
                reset: None,
            }),
        }
        lines.push(StackLine {
            source: Source::Default,
            label: DEFAULT_WORDS.to_owned(),
            value: Some(read(None)),
            used: false,
            off: false,
            reset: None,
        });
        // The Theme as it ships is the value only while nobody changed it.
        let changed = lines.iter().any(|line| line.source == Source::Change);
        let candidate = |line: &StackLine| {
            !line.off && line.value.is_some() && !(changed && line.source == Source::Theme)
        };
        let used = lines
            .iter()
            .position(|line| candidate(line) || line.source == Source::Default);
        if let Some(used) = used {
            lines[used].used = true;
            // A change that takes the key out already reads gloof's default: its line has nothing
            // to bring back.
            let removed = lines[used].source == Source::Change && theme_value.is_none();
            for line in lines.iter_mut().skip(used + 1) {
                if removed && line.source == Source::Default {
                    continue;
                }
                if !line.off
                    && let Some(value) = &line.value
                {
                    line.reset = Some(format!("Reset to {}", value.text));
                }
            }
        }
        Some(WhyStack {
            id: id.to_owned(),
            setting: row_label(registry, id),
            place: self.place_title(place),
            help: help_of_param(param).map(str::to_owned),
            value: read(stacked.get(id)),
            lines,
        })
    }

    /// `Reset to…` on the line of `source`: what is above it no longer writes the
    /// setting, so that it wins; the Theme as it ships takes its value back, gloof's default leaves
    /// the Theme without one. One gesture, as unsaved changes.
    pub fn reset_to(
        &mut self,
        place: &Place,
        id: &str,
        source: &Source,
    ) -> Result<(), ResetRefused> {
        let Some(stack) = self.why_stack(place, id) else {
            return Ok(());
        };
        let Some(at) = stack.lines.iter().position(|line| line.source == *source) else {
            return Ok(());
        };
        let theme_too = matches!(source, Source::Theme | Source::Default);
        if theme_too {
            self.open_base()?;
        }
        for line in &stack.lines[..at] {
            if line.off || line.value.is_none() {
                continue;
            }
            if let Source::Layer(layer) = &line.source {
                self.edit_layer_values(layer, |values| {
                    values.remove(id);
                });
            }
        }
        match source {
            Source::Theme => {
                let reference = self
                    .base_reference()
                    .and_then(|reference| reference.get(id))
                    .cloned();
                let mut values = self.theme().values().clone();
                match reference {
                    Some(value) => values.insert(id.to_owned(), value),
                    None => values.remove(id),
                };
                self.theme_mut().set_values(values);
            }
            Source::Default => {
                let mut values = self.theme().values().clone();
                values.remove(id);
                self.theme_mut().set_values(values);
            }
            _ => {}
        }
        Ok(())
    }

    /// The places a configuration row is read from, the one it writes first, named by the one ladder
    /// of the Theme side ([`Self::layer_label`], [`Self::change_words`]): an object (`This dock only`),
    /// then all of its kind (`All docks`); a placed module (`This dock only`, the scope of its
    /// object), then `defaults.<kind>.modules` (`All docks`), then `defaults.modules` (`All Clock
    /// modules`); gloof's default comes last, added by the caller.
    fn config_chain(&self, target: &Target) -> Vec<(Target, String)> {
        match target {
            Target::Instance(kind, _) => vec![
                (target.clone(), kind.this_only()),
                (Target::TypeDefaults(*kind), kind.all_words()),
            ],
            Target::TypeDefaults(kind) => vec![(target.clone(), kind.all_words())],
            Target::Occurrence {
                kind,
                name,
                zone,
                index,
            } => {
                let module_type =
                    objects::occurrence_at(self.config().draft(), *kind, name, *zone, *index)
                        .map(|occurrence| occurrence.module_type)
                        .unwrap_or_default();
                let label = self.module_title(&module_type);
                vec![
                    (target.clone(), kind.this_only()),
                    (
                        Target::KindModuleDefaults {
                            kind: *kind,
                            module_type: module_type.clone(),
                        },
                        kind.all_words(),
                    ),
                    (
                        Target::ModuleDefaults(module_type),
                        all_modules_words(&label),
                    ),
                ]
            }
            Target::KindModuleDefaults { kind, module_type } => {
                let label = self.module_title(module_type);
                vec![
                    (target.clone(), kind.all_words()),
                    (
                        Target::ModuleDefaults(module_type.clone()),
                        all_modules_words(&label),
                    ),
                ]
            }
            Target::ModuleDefaults(module_type) => {
                let label = self.module_title(module_type);
                vec![(target.clone(), all_modules_words(&label))]
            }
        }
    }

    /// `Why this value` of a row of the configuration: the object, all of its kind, gloof's default.
    pub fn config_why(&self, place: &Place, row: &PageRow) -> Option<WhyStack> {
        let registry = self.registry();
        let field = &row.row.field;
        let config = self.config().draft();
        let schema = self.config_schema();
        let text = |value: &serde_json::Value| ReadableValue {
            text: field.display(value),
            swatch: None,
        };
        let mut lines: Vec<StackLine> = self
            .config_chain(&row.target)
            .into_iter()
            .map(|(target, label)| {
                let explicit = fields_in(registry, schema, config, &target)
                    .into_iter()
                    .find(|own| own.key == field.key)
                    .and_then(|own| own.explicit);
                StackLine {
                    source: Source::Config(target),
                    label,
                    value: explicit.as_ref().map(text),
                    used: false,
                    off: false,
                    reset: None,
                }
            })
            .collect();
        let default = registry.param(&field.id).and_then(objects::product_default);
        lines.push(StackLine {
            source: Source::Default,
            label: DEFAULT_WORDS.to_owned(),
            value: default.as_ref().map(text),
            used: false,
            off: false,
            reset: None,
        });
        let used = lines
            .iter()
            .position(|line| line.value.is_some() || line.source == Source::Default);
        if let Some(used) = used {
            lines[used].used = true;
            for line in lines.iter_mut().skip(used + 1) {
                if let Some(value) = &line.value {
                    line.reset = Some(format!("Reset to {}", value.text));
                }
            }
        }
        Some(WhyStack {
            id: field.id.clone(),
            setting: field.label.clone(),
            place: self.place_title(place),
            help: {
                let description = registry
                    .param(&field.id)
                    .and_then(help_of_param)
                    .map(str::to_owned)
                    .or_else(|| field.description.clone());
                // The hint of the row follows the description: the row itself carries no help.
                match (description, &field.hint) {
                    (Some(description), Some(hint)) => Some(format!("{description} {hint}")),
                    (Some(text), None) => Some(text),
                    (None, hint) => hint.clone(),
                }
            },
            value: field.effective().map(text).unwrap_or(ReadableValue {
                text: NOT_SET.to_owned(),
                swatch: None,
            }),
            lines,
        })
    }

    /// `Reset to…` on a line of a configuration row: the places above it no longer hold the key.
    pub fn reset_config_to(&mut self, row: &PageRow, source: &Source) {
        let chain = self.config_chain(&row.target);
        let at = match source {
            Source::Config(target) => chain.iter().position(|(own, _)| own == target),
            Source::Default => Some(chain.len()),
            _ => None,
        };
        let Some(at) = at else {
            return;
        };
        let key = row.row.field.key.clone();
        for (target, _) in chain.into_iter().take(at) {
            self.write_option(&target, &key, None);
        }
    }

    // -- Layers ---------------------------------------------------------------------------------

    /// The `Layers` view: the Theme, then the layers of the
    /// composition in the order they apply (the last one wins), each with what it writes, its
    /// switch (the Theme has none), its moves, its export and its removal.
    /// Then the layers of this desktop the composition does not list, off.
    pub fn layers_view(&self) -> Vec<LayerLine> {
        let library = self.library();
        let empty = Values::new();
        let (theme, _) = self.base_values().unwrap_or((&empty, &empty));
        let mut lines = vec![LayerLine {
            id: None,
            name: self.base_theme_name(),
            kind: LayerKind::Theme,
            values: theme.len(),
            enabled: None,
            can_move_up: false,
            can_move_down: false,
            exportable: self
                .active_theme_id()
                .is_some_and(|id| library.is_some_and(|library| library.theme(id).is_some())),
            delete_asks: false,
            listed: true,
        }];
        let slots: Vec<&crate::drafts::LayerSlot> = self
            .composition()
            .layer_slots()
            .iter()
            .filter(|slot| !self.layers().is_removed(&slot.id))
            .collect();
        let count = slots.len();
        for (index, slot) in slots.into_iter().enumerate() {
            let kind = self.layer_kind(&slot.id);
            let values = self.layer_setting_count(&slot.id);
            lines.push(LayerLine {
                name: match kind {
                    LayerKind::Object(_) => self.layer_title(&slot.id),
                    _ => self.layer_name(&slot.id),
                },
                kind,
                values,
                enabled: Some(slot.enabled),
                can_move_up: index > 0,
                can_move_down: index + 1 < count,
                exportable: !self.layers().is_started(&slot.id)
                    && library.is_some_and(|library| library.theme(&slot.id).is_some()),
                delete_asks: values > 0
                    && (matches!(kind, LayerKind::Object(_))
                        || self.layer_lost_when_removed(&slot.id)),
                id: Some(slot.id.clone()),
                listed: true,
            });
        }
        // The layers of this desktop the composition does not list (`Remove` took them off, or they
        // came in by import): off, at the end, as the `Layers` tab of the Library showed them.
        let composition = self.composition();
        let unlisted: Vec<String> = library
            .map(|library| {
                library
                    .themes
                    .iter()
                    .filter(|entry| entry.is_layer() && !composition.lists_layer(&entry.id))
                    .filter(|entry| !self.layers().is_removed(&entry.id))
                    .map(|entry| entry.id.clone())
                    .collect()
            })
            .unwrap_or_default();
        for id in unlisted {
            lines.push(LayerLine {
                name: self.layer_name(&id),
                kind: self.layer_kind(&id),
                values: self.layer_setting_count(&id),
                enabled: Some(false),
                can_move_up: false,
                can_move_down: false,
                exportable: true,
                delete_asks: true,
                id: Some(id),
                listed: false,
            });
        }
        lines
    }

    /// What a source of `Layers` writes, line by line, in the order of the registry's keys: the
    /// Theme's own values (`None`) or a layer's.
    pub fn layer_content(&self, id: Option<&str>) -> Vec<ContentLine> {
        let registry = self.registry();
        let empty = Values::new();
        let values = match id {
            None => self.base_values().map_or(&empty, |(draft, _)| draft),
            Some(id) => self.layer_values(id),
        };
        let stacked = self.look_input().stacked().clone();
        values
            .iter()
            .filter(|(key, _)| registry.param(key).is_some())
            .map(|(key, raw)| ContentLine {
                key: key.clone(),
                setting: row_label(registry, key),
                value: readable(registry, &stacked, key, Some(raw)),
            })
            .collect()
    }

    /// `Move up` / `Move down` of a layer: one step in the order. `false` when it cannot move.
    pub fn move_layer(&mut self, id: &str, up: bool) -> bool {
        let Some(at) = self.layer_position(id) else {
            return false;
        };
        let to = if up { at.checked_sub(1) } else { Some(at + 1) };
        to.is_some_and(|to| self.move_layer_to(id, to))
    }

    /// Drag and drop of a layer: it takes the position `to` among the layers listed (0 is the first
    /// layer under the Theme). `false` when it is not listed, already there, or `to` is past the end.
    pub fn move_layer_to(&mut self, id: &str, to: usize) -> bool {
        let slots: Vec<String> = self
            .composition()
            .layer_slots()
            .iter()
            .map(|slot| slot.id.clone())
            .collect();
        let visible: Vec<usize> = slots
            .iter()
            .enumerate()
            .filter(|(_, slot)| !self.layers().is_removed(slot))
            .map(|(index, _)| index)
            .collect();
        let Some(at) = visible.iter().position(|index| slots[*index] == id) else {
            return false;
        };
        if at == to || to >= visible.len() {
            return false;
        }
        self.composition_mut().move_slot(visible[at], visible[to]);
        true
    }

    /// The position of a layer among the layers listed, if it is one.
    fn layer_position(&self, id: &str) -> Option<usize> {
        self.composition()
            .layer_slots()
            .iter()
            .filter(|slot| !self.layers().is_removed(&slot.id))
            .position(|slot| slot.id == id)
    }

    /// The switch of a layer.
    pub fn switch_layer(&mut self, id: &str, on: bool) -> bool {
        // A layer the composition does not list comes back at the end, on.
        if on && !self.composition().lists_layer(id) {
            return self.composition_add_layer(id);
        }
        self.composition_mut().set_layer_enabled(id, on)
    }

    /// `Delete` of a layer: the own look of an object goes, its values with it; a layer of the
    /// Library leaves the desktop and stays in the Library, where `Add from Library` finds it
    /// again.
    pub fn delete_layer(&mut self, id: &str) -> bool {
        match self.layer_kind(id) {
            LayerKind::Object(_) => self.remove_layer(id),
            _ => self.remove_from_composition(id),
        }
    }

    /// `Reset` on a line of the content of a source: the Theme takes back what gloof ships for the
    /// key; a layer no longer writes it (a shipped layer takes back its own value).
    pub fn reset_layer_value(&mut self, id: Option<&str>, key: &str) -> Result<(), ResetRefused> {
        let doc = match id {
            None => DocKey::Theme,
            Some(id) => DocKey::Layer(id.to_owned()),
        };
        self.reset_change(&ChangePlace::Theme {
            doc,
            key: key.to_owned(),
        })
    }

    // -- Your changes by layer ------------------------------------------------------------------

    /// `Your changes` grouped `By layer`: the same lines, by the source that writes
    /// them: the Theme's own changed values, each layer in the order they apply, then the
    /// configuration ([`CONFIGURATION`]).
    pub fn changes_by_layer<'a>(&self, changes: &'a YourChanges) -> Vec<(String, Vec<&'a Change>)> {
        let mut groups: Vec<(String, Vec<&'a Change>)> = Vec::new();
        let theme: Vec<&Change> = changes
            .changes
            .iter()
            .filter(|change| {
                matches!(
                    &change.place,
                    ChangePlace::Theme {
                        doc: DocKey::Theme,
                        ..
                    }
                )
            })
            .collect();
        if !theme.is_empty() {
            groups.push((self.theme_title(), theme));
        }
        for slot in self.composition().layer_slots() {
            let of: Vec<&Change> = changes
                .changes
                .iter()
                .filter(|change| {
                    matches!(&change.place, ChangePlace::Theme { doc: DocKey::Layer(id), .. } if *id == slot.id)
                })
                .collect();
            if !of.is_empty() {
                groups.push((self.layer_title(&slot.id), of));
            }
        }
        let config: Vec<&Change> = changes
            .changes
            .iter()
            .filter(|change| {
                matches!(
                    change.place,
                    ChangePlace::Config { .. } | ChangePlace::Launcher { .. }
                )
            })
            .collect();
        if !config.is_empty() {
            groups.push((CONFIGURATION.to_owned(), config));
        }
        groups
    }
}

/// The tree of the registry the lists read: build it once and keep it.
pub fn all_settings_tree(registry: &Registry) -> Vec<RootInfo> {
    owned_tree(registry, TreeLevel::Advanced)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wording_rule_refuses_what_the_registry_refuses() {
        assert!(plain_words(
            "How long the pointer must be away before the dock hides."
        ));
        assert!(!plain_words("Mirrors ADR 330 for the frame."));
        assert!(!plain_words("See #343."));
        assert!(!plain_words("Set in TASK-62."));
        assert!(!plain_words("The CSS opacity."));
        assert!(!plain_words("The alpha of the tint."));
        assert!(!plain_words("This used to be a legacy key."));
        // A colour in hex is no issue reference, a bare ADR no decision.
        assert!(plain_words("A colour such as #1e1e2e, or ADR alone."));
    }

    #[test]
    fn a_place_reads_as_the_page_it_writes_as() {
        let dock = Place::Instance {
            kind: ObjectKind::Dock,
            name: "main".into(),
        };
        let selection = dock.selection().unwrap();
        assert_eq!(selection.scope(), Scope::Here);
        assert_eq!(Place::of_selection(&selection), dock);
        assert_eq!(
            Place::of_selection(&selection.clone().with_scope(Scope::All)),
            Place::All(ObjectKind::Dock)
        );
        assert_eq!(Place::of_selection(&Selection::root()), Place::Everywhere);
        assert_eq!(
            Place::of_selection(&Selection::new(Object::Composition)),
            Place::Layers
        );
        assert_eq!(Place::Changes.selection(), None);
        assert_eq!(Place::Layers.selection(), None);
    }

    #[test]
    fn a_key_lands_on_the_place_that_lists_it() {
        assert_eq!(
            Place::of_key("dock.items.icon-size"),
            Place::All(ObjectKind::Dock)
        );
        assert_eq!(
            Place::of_key("bar.background.color"),
            Place::All(ObjectKind::StatusBar)
        );
        assert_eq!(
            Place::of_key("modules.common.chip.radius"),
            Place::AllModules
        );
        assert_eq!(
            Place::of_key("modules.tray.icon-size"),
            Place::ModuleType("systray".into())
        );
        // What a Bar or a Dock keeps for a module is the module's; what all the
        // modules share there, and the Dock's text, are the object's.
        for (key, module_type) in [
            ("bar.modules.tray.icon-size", "systray"),
            ("dock.modules.tray.icon-size", "systray"),
            ("bar.modules.applications.icon-size", "applications"),
            (
                "dock.modules.applications.indicators.focus.color",
                "applications",
            ),
            ("dock.modules.separator.width", "separator"),
        ] {
            assert_eq!(
                Place::of_key(key),
                Place::ModuleType(module_type.into()),
                "{key}"
            );
        }
        assert_eq!(
            Place::of_key("bar.modules.common.radius"),
            Place::All(ObjectKind::StatusBar)
        );
        assert_eq!(
            Place::of_key("dock.modules.text.size"),
            Place::All(ObjectKind::Dock)
        );
        assert_eq!(Place::of_key("surfaces.flyout.frame.radius"), Place::Popups);
        assert_eq!(Place::of_key("launcher.background.color"), Place::Launcher);
        assert_eq!(Place::of_key("palette.primary.500"), Place::Everywhere);
        assert_eq!(Place::of_key("shell.background.color"), Place::Everywhere);
    }

    #[test]
    fn the_way_back_names_the_page() {
        assert_eq!(back_words("Bottom dock"), "\u{2039} Back to Bottom dock");
    }
}
