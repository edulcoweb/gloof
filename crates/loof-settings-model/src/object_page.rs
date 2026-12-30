//! The page of an object: one page per Bar, Dock and
//! placed module, and per « all of the kind » page, in place of the two faces `Look` and `Options`.
//!
//! ```text
//! Changes apply to all docks.        [ All docks · This dock only ]   one scope, sticky, for the page
//! v Position            This dock only                                what only exists per object:
//!     Bottom edge · Screen 2   Move…                                  always this object
//! v Visibility                                                        the configuration rows, by meaning
//! > Size
//! > Modules                                                           the modules, `Add a module`
//! > Appearance                                                        the Theme: the short list, the parts
//! > Animations                                                        the Effects
//! ```
//!
//! What this module decides, with no window: the sections of an object and their order
//! ([`sections_of`]), the section of a configuration row ([`option_section`]), the one scope of the
//! page ([`PageScope`]: what it says, what it offers, what applies) and the rows of each section
//! with the place each one writes ([`ObjectPage`]). The view adds what is not a configuration row:
//! the name, the band of the modules, the Theme funnel, the Effects.
//!
//! # The scope
//!
//! One choice for the whole page, the configuration and the Theme alike: `All docks` (the type
//! defaults, the Theme) or `This dock only` (the instance, the object's own layer). The page opens on
//! all of them (« parent first »), except when the object was designated on the desktop
//! ([`crate::carve::Selection::designated`]). With a single object of its kind there is nothing to
//! choose: the page says `Changes apply to all docks.` and writes the defaults.
//!
//! The rows that only exist per object (the edge, the screen, the name) are always shown and always
//! write the object itself, whatever the scope: they are the `Position` section, whose title says
//! `This dock only` once.
//!
//! # Cost
//!
//! [`SettingsModel::object_page`] builds two plans of the configuration at most (the place the scope
//! writes, and the instance for `Position`): the same work as the `Options` face did each frame.

use serde_json::Value;

use crate::carve::{Object, Selection, all_modules_words, module_noun, this_module_only};
use crate::nav::{self, ObjectKind};
use crate::objects::{self, UNGROUPED_OPTIONS, Zone};
use crate::options::{OptionsPlan, PlanField, Scope, Target};
use crate::state::SettingsModel;

/// A section of the page of an object, by meaning.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    /// What only exists per object: where it stands (its edge and its screen), which the view says
    /// in one line with `Move`.
    Position,
    /// A Dock's `Visibility` and what it decides (delays, the reserved strip).
    Visibility,
    /// The thickness, the reserved space of a Bar.
    Size,
    /// The modules of the object and `Add a module`: the section `Modules`.
    Contents,
    /// The Theme of the object: its short list and its parts.
    Appearance,
    /// The Effects of a Dock.
    Animations,
    /// Where a placed module stands: its zone and its rank.
    Placement,
    /// A group of a module's options, as the registry groups them (`What it shows`).
    Group(String),
    /// What a module type starts with, wherever it is placed: the first section of the
    /// page of a module type. It holds no row itself: its groups and its `Appearance` follow it in the
    /// page's order, up to [`Section::OnDesktop`], and are its sub-sections ([`ObjectPage::defaults_parts`]).
    Defaults,
    /// Where a module type is placed and what each place keeps of its own, the second section of the
    /// page of a module type ([`crate::module_desktop`]). It holds no configuration row.
    OnDesktop,
}

impl Section {
    /// The title of the section, in sentence case.
    pub fn title(&self) -> &str {
        match self {
            Self::Position => "Position",
            Self::Visibility => "Visibility",
            Self::Size => "Size",
            Self::Contents => "Modules",
            Self::Appearance => "Appearance",
            Self::Animations => "Effects",
            Self::Placement => "Placement",
            Self::Group(title) => title,
            Self::Defaults => "Defaults",
            Self::OnDesktop => "On desktop",
        }
    }

    /// A stable key: what the view remembers folded and what an identifier is made of.
    pub fn key(&self) -> String {
        match self {
            Self::Group(title) => format!("group-{}", slug(title)),
            other => other.title().to_lowercase(),
        }
    }
}

/// `What it shows` → `what-it-shows`.
fn slug(title: &str) -> String {
    title
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect()
}

/// The title of the group of a module's options that the registry leaves without one: the word
/// `Options` is no word of the page any more.
pub const UNGROUPED_TITLE: &str = "Settings";

/// The keys of the configuration that only exist per object: they are always written to the object
/// itself.
pub const PER_OBJECT_KEYS: [&str; 2] = ["monitor", "edge"];

/// The keys of a Dock's `Visibility` section: `Visibility` itself (and `on_top`, should it ever be a
/// row of its own rather than one of the positions of `Visibility`), `Reserve screen space` and the
/// `Reserved space` it decides, then what `Auto-hide` decides. Named by their keys only: a key the
/// configuration does not have yet is no row, and lands nowhere.
const VISIBILITY_KEYS: [&str; 10] = [
    objects::VISIBILITY,
    "on_top",
    "reserves_space",
    "reserved",
    "auto_hide_delay",
    "auto_hide_wake",
    "auto_hide_wake_delay",
    "collapsed_hint",
    "collapsed_hint_width",
    "collapsed_hint_fixed_width",
];

/// The keys of a Bar's `Visibility` section: `Auto-hide`, then what it decides. A Bar has no
/// place under the windows and no handle; its `Reserved space` stays with its thickness.
const BAR_VISIBILITY_KEYS: [&str; 4] = [
    "auto_hide",
    "auto_hide_delay",
    "auto_hide_wake",
    "auto_hide_wake_delay",
];

/// The order of the rows of a Bar or a Dock within `section`: the screen before the edge,
/// `Visibility` before what it decides, the thickness before the reserve that follows it. A key it
/// does not know comes after, in the registry's order.
fn key_rank(section: &Section, key: &str) -> usize {
    let order: &[&str] = match section {
        Section::Position => &PER_OBJECT_KEYS,
        Section::Visibility => &VISIBILITY_KEYS,
        _ => &["thickness", "reserves_space", "reserved"],
    };
    // A Bar's own switch, which a Dock folds into `Visibility`, comes first.
    if *section == Section::Visibility && key == "auto_hide" {
        return 0;
    }
    order
        .iter()
        .position(|own| *own == key)
        .unwrap_or(usize::MAX)
}

/// The section a configuration row of a Bar or a Dock belongs to, by its key.
pub fn option_section(kind: ObjectKind, key: &str) -> Section {
    if PER_OBJECT_KEYS.contains(&key) {
        return Section::Position;
    }
    match kind {
        ObjectKind::Dock if VISIBILITY_KEYS.contains(&key) => Section::Visibility,
        ObjectKind::StatusBar if BAR_VISIBILITY_KEYS.contains(&key) => Section::Visibility,
        _ => Section::Size,
    }
}

/// The sections of the page of `object`, in order: the fixed ones of a Bar or a Dock, the
/// placement of a module, then the groups of its options (`groups`, in the registry's order), then
/// its appearance. Empty for an object with no such page.
pub fn sections_of(object: &Object, groups: &[String]) -> Vec<Section> {
    let module = |placed: bool| {
        let mut sections = Vec::new();
        if placed {
            sections.push(Section::Placement);
        }
        sections.extend(groups.iter().cloned().map(Section::Group));
        sections.push(Section::Appearance);
        // The Effects are `Animations` on every page that has some.
        sections.push(Section::Animations);
        sections
    };
    match object {
        Object::Type { kind } | Object::Instance { kind, .. } => match kind {
            ObjectKind::Dock => vec![
                Section::Position,
                Section::Visibility,
                Section::Size,
                Section::Contents,
                Section::Appearance,
                Section::Animations,
            ],
            ObjectKind::StatusBar => vec![
                Section::Position,
                Section::Visibility,
                Section::Size,
                Section::Contents,
                Section::Appearance,
                Section::Animations,
            ],
        },
        Object::Module { .. } => module(true),
        // Two sections of the first level: the defaults, whose groups and appearance
        // follow in this list as its sub-sections, then where the module is placed.
        Object::ModuleType { .. } => {
            let mut sections = vec![Section::Defaults];
            sections.extend(module(false));
            sections.push(Section::OnDesktop);
            sections
        }
        _ => Vec::new(),
    }
}

/// The scope of the page: what it says, what it offers, what applies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageScope {
    /// The scope the writes go to: `Here` only when it is asked for and there are others of the
    /// kind.
    pub scope: Scope,
    /// The selector, all of them first (`All docks` · `This dock only`); empty with a single object
    /// of the kind, and on a page of all of a kind.
    pub choices: Vec<(Scope, String)>,
    /// The notice of the scope row: `Changes apply to all docks.`, and what becomes of an object
    /// that has its own value.
    pub sentence: String,
}

/// The label a configuration row reads on the page of an object, under its scope sentence: the
/// defaults of all of a kind read as the object's own rows (`Default reserved space` is `Reserved
/// space`: the sentence `Changes apply to all docks.` already says it), and the words of the redesign
/// (`Anchor edge` is `Edge`, `Monitor` is `Screen`).
pub fn page_label(label: &str) -> String {
    let label = label
        .strip_prefix("Default ")
        .map(|rest| {
            let mut chars = rest.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(chars).collect()
            })
        })
        .unwrap_or_else(|| label.to_owned());
    match label.as_str() {
        "Anchor edge" => "Edge".to_owned(),
        "Monitor" => "Screen".to_owned(),
        _ => label,
    }
}
/// A Theme key of the module type whose registry segment is `segment`: `modules.cpu.…`, or its
/// variation for one kind of object, `bar.modules.cpu.…`, `dock.modules.cpu.…`.
fn module_key_of(key: &str, segment: &str) -> bool {
    let rest = key
        .strip_prefix("bar.")
        .or_else(|| key.strip_prefix("dock."))
        .unwrap_or(key);
    rest.strip_prefix("modules.")
        .and_then(|rest| rest.strip_prefix(segment))
        .is_some_and(|rest| rest.starts_with('.'))
}

/// `All Battery modules` in the middle of a sentence: `all Battery modules`.
fn lowered(words: &str) -> String {
    let mut chars = words.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_lowercase().chain(chars).collect()
    })
}

/// How many modules of `module_type` are placed on the desktop, every object and zone together.
fn placed_count(config: &Value, module_type: &str) -> usize {
    [ObjectKind::StatusBar, ObjectKind::Dock]
        .into_iter()
        .flat_map(|kind| {
            nav::object_instances(config, kind)
                .into_iter()
                .map(move |name| (kind, name))
        })
        .map(|(kind, name)| {
            Zone::ALL
                .iter()
                .flat_map(|zone| objects::occurrences(config, kind, &name, *zone))
                .filter(|occurrence| occurrence.module_type == module_type)
                .count()
        })
        .sum()
}

/// The scope of the page of `selection` on `config`; `module_label` names a module type
/// (`bat` → `Battery`). `None` for an object with no such page.
pub fn page_scope(
    config: &Value,
    selection: &Selection,
    module_label: &dyn Fn(&str) -> String,
) -> Option<PageScope> {
    let object = selection.object();
    let (count, all, here, sentence_all, this_one, other_one) = match object {
        Object::Type { kind } | Object::Instance { kind, .. } => {
            let singular = kind.singular().to_lowercase();
            (
                nav::object_instances(config, *kind).len(),
                kind.all_words(),
                kind.this_only(),
                lowered(&kind.all_words()),
                format!("this {singular}"),
                format!("The other {singular} keeps"),
            )
        }
        // A placed module takes the scope of its object: opened from the page of the
        // Docks it writes what every Dock gives this module, opened from a Dock the placed module.
        // With a single Dock, its page writes for all the Docks, and so do its modules.
        Object::Module { kind, .. } => (
            nav::object_instances(config, *kind).len(),
            kind.all_words(),
            kind.this_only(),
            lowered(&kind.all_words()),
            format!("this {}", kind.singular().to_lowercase()),
            // Its object alone: nothing more to say of the others.
            String::new(),
        ),
        Object::ModuleType { module_type } => {
            let label = module_label(module_type);
            (
                placed_count(config, module_type),
                all_modules_words(&label),
                this_module_only(&label),
                lowered(&all_modules_words(&label)),
                format!("this {}", module_noun(&label)),
                format!("The other {} keeps", module_noun(&label)),
            )
        }
        _ => return None,
    };
    let own = object.has_own_scope();
    let many = own && count >= 2;
    let scope = if many && selection.scope() == Scope::Here {
        Scope::Here
    } else {
        Scope::All
    };
    // The page of all the Docks says what a Dock set on its own page does: it keeps its value.
    let keeps = match object {
        Object::Type { kind } | Object::Instance { kind, .. } if many => Some(format!(
            " A {} keeps what is set on its own page.",
            kind.singular().to_lowercase()
        )),
        _ => None,
    };
    let sentence = match scope {
        Scope::All => format!(
            "Changes apply to {sentence_all}.{}",
            keeps.unwrap_or_default()
        ),
        Scope::Here if other_one.is_empty() => format!("Changes apply to {this_one} only."),
        Scope::Here if count == 2 => {
            format!("Changes apply to {this_one} only. {other_one} following {sentence_all}.")
        }
        Scope::Here => {
            format!("Changes apply to {this_one} only. The others keep following {sentence_all}.")
        }
    };
    Some(PageScope {
        scope,
        choices: if many {
            vec![(Scope::All, all), (Scope::Here, here)]
        } else {
            Vec::new()
        },
        sentence,
    })
}

/// Where a Bar or a Dock stands, as the `Position` of its page says it (owner's review of 20 Nov):
/// `Bottom edge`, or `Bottom edge · Screen 2` where there are several screens. An object whose
/// screen is missing says so; one that is off (in standby) or unknown has no line: its banner speaks.
pub fn place_line(
    map: &crate::overview::ScreenMap,
    kind: ObjectKind,
    name: &str,
) -> Option<String> {
    use crate::overview::Edge;
    let is_it = |object: &&crate::overview::MapObject| object.kind == kind && object.name == name;
    if map.offscreen.iter().any(|object| is_it(&object)) {
        return Some("Its screen is not connected".to_owned());
    }
    let object = map.objects.iter().find(is_it)?;
    let edge = match object.edge {
        Edge::Top => "Top edge",
        Edge::Bottom => "Bottom edge",
        Edge::Left => "Left edge",
        Edge::Right => "Right edge",
    };
    Some(match map.monitors.get(object.monitor) {
        Some(monitor) if map.monitors.len() > 1 => {
            format!("{edge} \u{b7} Screen {}", monitor.number)
        }
        _ => edge.to_owned(),
    })
}

/// Where a placed module stands, as the `Placement` of its page says it (owner's third review of
/// 20 Nov): the object's displayed name `object`, then its zone and its rank, `Top bar · Center · 2
/// of 3`. On a Dock, whose modules stand around its applications, the side of them it is on, `Bottom
/// dock · After the applications`, with its rank on that side when it is not alone there; a zone of
/// the Dock that holds no applications is said as a Bar's.
pub fn module_place_line(
    config: &Value,
    kind: ObjectKind,
    instance: &str,
    object: &str,
    zone: Zone,
    index: usize,
) -> String {
    let held = objects::occurrences(config, kind, instance, zone);
    let rank = |at: usize, of: usize| format!("{} of {}", at + 1, of.max(at + 1));
    let applications = (kind == ObjectKind::Dock)
        .then(|| {
            held.iter()
                .position(|occurrence| occurrence.module_type == "applications")
        })
        .flatten();
    match applications {
        Some(apps) if index != apps => {
            let (side, at, of) = if index < apps {
                ("Before the applications", index, apps)
            } else {
                (
                    "After the applications",
                    index - apps - 1,
                    held.len() - apps - 1,
                )
            };
            if of > 1 {
                format!("{object} \u{b7} {side} \u{b7} {}", rank(at, of))
            } else {
                format!("{object} \u{b7} {side}")
            }
        }
        _ => format!(
            "{object} \u{b7} {} \u{b7} {}",
            zone.label(),
            rank(index, held.len())
        ),
    }
}

/// The rows of a section in the order a page lists them: by name, and a row that depends on
/// another one right under it, as its child, its own children under it in turn. Each row comes with
/// its depth (0 for a row that depends on none of the section). `key`, `parent` and `label` read a
/// row; a parent that is not in `rows` leaves its child at the first level.
pub fn family_order<T>(
    rows: Vec<T>,
    key: impl Fn(&T) -> String,
    parent: impl Fn(&T) -> Option<String>,
    label: impl Fn(&T) -> String,
) -> Vec<(usize, T)> {
    let keys: Vec<String> = rows.iter().map(&key).collect();
    let mut left: Vec<(String, Option<String>, String, T)> = rows
        .into_iter()
        .map(|row| {
            let parent = parent(&row).filter(|parent| keys.contains(parent));
            (key(&row), parent, label(&row).to_lowercase(), row)
        })
        .collect();
    left.sort_by(|a, b| a.2.cmp(&b.2));
    type Left<T> = Vec<(String, Option<String>, String, T)>;
    fn place<T>(under: Option<&str>, depth: usize, left: &mut Left<T>, out: &mut Vec<(usize, T)>) {
        while let Some(at) = left.iter().position(|row| row.1.as_deref() == under) {
            let (key, _, _, row) = left.remove(at);
            out.push((depth, row));
            place(Some(&key), depth + 1, left, out);
        }
    }
    let mut out: Vec<(usize, T)> = Vec::with_capacity(left.len());
    place(None, 0, &mut left, &mut out);
    // Two rows that would depend on each other are left over: they come last, at the first level.
    out.extend(left.into_iter().map(|row| (0, row.3)));
    out
}

/// A row of the configuration on the page, with the place it writes.
#[derive(Clone, Debug, PartialEq)]
pub struct PageRow {
    pub row: PlanField,
    pub target: Target,
}

/// A section of the page and its configuration rows (the view adds what is not one).
#[derive(Clone, Debug, PartialEq)]
pub struct PageSection {
    pub section: Section,
    pub rows: Vec<PageRow>,
}

/// A configuration row of a module that a part of its Theme hosts: the indicators of
/// `Applications` are set where they are drawn, in `Appearance › Indicators`, each in its part. The
/// row stays a configuration row (same key, same place written, same mark and `Undo`): only its place
/// on the page changes, so it is listed in `Appearance` and the group of the registry that held it
/// says nothing more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hosted {
    /// The Theme node of the part that hosts it (`dock.modules.applications.indicators.counter`).
    pub part: &'static str,
    /// The key of the option in `gloof.toml`; it does not change.
    pub key: &'static str,
    /// The label of the row in its part, when the part's own title makes the registry's redundant
    /// (`Style` in `Counter`). `None`: the registry's.
    pub label: Option<&'static str>,
    /// The row is the switch of the part's title, not a row of it.
    pub title_switch: bool,
}

/// What a part of the Theme hosts: its title switch, then its rows (key, label).
struct Hosting {
    module_type: &'static str,
    part: &'static str,
    switch: Option<&'static str>,
    rows: &'static [(&'static str, Option<&'static str>)],
}

/// The parts that host configuration rows.
const HOSTING: [Hosting; 3] = [
    Hosting {
        module_type: "applications",
        part: "dock.modules.applications.indicators.open-window",
        switch: Some("show_open_indicator"),
        rows: &[("hide_open_indicator_when_focused", None)],
    },
    Hosting {
        module_type: "applications",
        part: "dock.modules.applications.indicators.counter",
        switch: Some("show_window_counter"),
        rows: &[
            ("window_counter", Some("Style")),
            ("window_counter_from_one", Some("From one window")),
        ],
    },
    // The part is shared by a Bar and a Dock (no `dock.` prefix): the whole group `Window list`.
    Hosting {
        module_type: "applications",
        part: "modules.applications.previews",
        switch: Some("preview"),
        rows: &[("preview_layout", None), ("preview_thumbnails", None)],
    },
];

impl Hosting {
    /// What it hosts, the title switch first.
    fn entries(&self) -> impl Iterator<Item = Hosted> + '_ {
        let switch = self.switch.map(|key| Hosted {
            part: self.part,
            key,
            label: None,
            title_switch: true,
        });
        let rows = self.rows.iter().map(|(key, label)| Hosted {
            part: self.part,
            key,
            label: *label,
            title_switch: false,
        });
        switch.into_iter().chain(rows)
    }
}

/// A configuration row is changed when its value differs from the one it inherits: an
/// instance from `All docks`, the defaults from the product, a placed module from its module
/// defaults. The edge and the screen of an object are its place, not a change. What `Your changes`
/// of `All settings` lists, and what `Reset` takes back.
pub fn row_changed(field: &objects::Field) -> bool {
    field.differs_from_inherited() && !PER_OBJECT_KEYS.contains(&field.key.as_str())
}

/// What the page of an object shows of the configuration, section by section.
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectPage {
    pub scope: PageScope,
    /// The plan of the place the scope writes: its target, its placement, its scopes.
    pub plan: OptionsPlan,
    /// Every section of the object, in order, each with its rows (possibly none).
    pub sections: Vec<PageSection>,
    /// The configuration rows that a part of the Theme hosts ([`Hosted`]), in the order of the part.
    /// Their rows are listed in `Appearance`; the view draws each in its part.
    pub hosted: Vec<Hosted>,
}

impl ObjectPage {
    /// The rows that the part `part` hosts, its title switch first, each with its place.
    pub fn hosted_rows(&self, part: &str) -> Vec<(&Hosted, &PageRow)> {
        let Some(appearance) = self.section(&Section::Appearance) else {
            return Vec::new();
        };
        self.hosted
            .iter()
            .filter(|hosted| hosted.part == part)
            .filter_map(|hosted| {
                appearance
                    .rows
                    .iter()
                    .find(|row| row.row.field.key == hosted.key)
                    .map(|row| (hosted, row))
            })
            .collect()
    }

    /// The sub-sections of `Defaults` on the page of a module type: its groups, then its `Appearance`.
    /// Empty on any other page.
    pub fn defaults_parts(&self) -> &[PageSection] {
        let Some(from) = self
            .sections
            .iter()
            .position(|own| own.section == Section::Defaults)
        else {
            return &[];
        };
        let rest = &self.sections[from + 1..];
        let end = rest
            .iter()
            .position(|own| own.section == Section::OnDesktop)
            .unwrap_or(rest.len());
        &rest[..end]
    }

    /// The section `section`, if the object has it.
    pub fn section(&self, section: &Section) -> Option<&PageSection> {
        self.sections.iter().find(|own| own.section == *section)
    }

    /// The section that holds the setting `id` of the registry (`dock.auto-hide-delay`,
    /// `dock.defaults.thickness`), where `Search settings` lands: the row of its key, a Dock's two
    /// switches being its `Visibility`.
    pub fn section_of_param(
        &self,
        registry: &crate::registry::Registry,
        id: &str,
    ) -> Option<&Section> {
        let key = registry.param(id).map(objects::key_of)?;
        self.section_of_key(&key).or_else(|| {
            matches!(key.as_str(), "auto_hide" | "reserves_space" | "on_top")
                .then(|| self.section_of_key(objects::VISIBILITY))
                .flatten()
        })
    }

    /// The section that holds the configuration row `key`, if the page shows it.
    pub fn section_of_key(&self, key: &str) -> Option<&Section> {
        self.sections
            .iter()
            .find(|own| own.rows.iter().any(|row| row.row.field.key == key))
            .map(|own| &own.section)
    }
}

/// The section a selection lands on when the page opens: a part of the Theme is in `Appearance`;
/// the object itself opens at the top of its page. An old selection on `Options` is its object.
pub fn landing_section(selection: &Selection) -> Option<Section> {
    (selection.object().has_object_page() && selection.part().is_some())
        .then_some(Section::Appearance)
}

impl SettingsModel {
    /// The label of a module type, as the catalog gives it (`bat` → `Battery`).
    pub(crate) fn module_label_of(&self, module_type: &str) -> String {
        self.config_schema()
            .module_definition(module_type)
            .map_or_else(|| module_type.to_owned(), |module| module.label.clone())
    }

    /// `Reset this module on Top bar`: every value of its own the placed module `object` has on its
    /// object goes, as unsaved changes: the options of the occurrence and its own appearance (the
    /// keys of its type in the object's own appearance). `false` when there was nothing to remove.
    pub fn reset_module_here(&mut self, object: &Object) -> bool {
        let Object::Module {
            kind,
            instance,
            zone,
            index,
            module_type,
        } = object
        else {
            return false;
        };
        let target = Target::Occurrence {
            kind: *kind,
            name: instance.clone(),
            zone: *zone,
            index: *index,
        };
        let own: Vec<String> = crate::options::fields_in(
            self.registry(),
            self.config_schema(),
            self.config().draft(),
            &target,
        )
        .into_iter()
        .filter(|field| field.explicit.is_some())
        .map(|field| field.key)
        .collect();
        let mut changed = !own.is_empty();
        for key in own {
            self.write_option(&target, &key, None);
        }
        let host = crate::layer_mode::Host::new(*kind, instance.clone());
        if let Some(layer) = self.own_layer(&host) {
            let segment = crate::carve::registry_module_segment(module_type);
            let keys: Vec<String> = self
                .layer_values(&layer)
                .keys()
                .filter(|key| module_key_of(key, segment))
                .cloned()
                .collect();
            if !keys.is_empty() {
                changed = true;
                self.edit_layer_values(&layer, |values| {
                    for key in &keys {
                        values.remove(key);
                    }
                });
            }
        }
        changed
    }
    /// The scope of the page of `selection` ([`page_scope`]) on the configuration draft.
    pub fn page_scope(&self, selection: &Selection) -> Option<PageScope> {
        page_scope(self.config().draft(), selection, &|module_type| {
            self.module_label_of(module_type)
        })
    }

    /// The page of the object of `selection`: its scope and its configuration rows by section.
    /// `None` for an object with no such page.
    pub fn object_page(&self, selection: &Selection) -> Option<ObjectPage> {
        let scope = self.page_scope(selection)?;
        let object = selection.object().clone();
        let plan = self.options_plan(selection, scope.scope);
        // The rows that only exist per object come from the object itself, whatever the scope.
        let per_object = match &object {
            Object::Instance { .. } if scope.scope == Scope::All => {
                Some(self.options_plan(selection, Scope::Here))
            }
            _ => None,
        };
        // The rows a part of the Theme hosts: a group that held nothing else is not a section.
        let hosted = self.hosted_in(&object, &plan);
        let is_hosted = |key: &str| hosted.iter().any(|own| own.key == key);
        let title_of = |section: &crate::options::OptionsSection| {
            if section.title == UNGROUPED_OPTIONS {
                UNGROUPED_TITLE.to_owned()
            } else {
                section.title.clone()
            }
        };
        let groups: Vec<String> = match object {
            Object::Module { .. } | Object::ModuleType { .. } => plan
                .sections
                .iter()
                .filter(|section| {
                    section.fields.is_empty()
                        || section.fields.iter().any(|row| !is_hosted(&row.field.key))
                })
                .map(title_of)
                .collect(),
            _ => Vec::new(),
        };
        let mut sections: Vec<PageSection> = sections_of(&object, &groups)
            .into_iter()
            .map(|section| PageSection {
                section,
                rows: Vec::new(),
            })
            .collect();
        let mut put = |section: Section, row: &PlanField, target: &Target| {
            if let Some(own) = sections.iter_mut().find(|own| own.section == section) {
                own.rows.push(PageRow {
                    row: row.clone(),
                    target: target.clone(),
                });
            }
        };
        match (&object, &plan.target) {
            (Object::Type { kind } | Object::Instance { kind, .. }, Some(target)) => {
                if let Some(per_object) = &per_object
                    && let Some(own) = &per_object.target
                {
                    for row in per_object.fields() {
                        if PER_OBJECT_KEYS.contains(&row.field.key.as_str()) {
                            put(Section::Position, row, own);
                        }
                    }
                }
                for row in plan.fields() {
                    let key = row.field.key.as_str();
                    // On the page of an object, its own edge stands in `Position`: the default edge
                    // of the kind (for the objects to come) is the page of all of them.
                    if per_object.is_some() && PER_OBJECT_KEYS.contains(&key) {
                        continue;
                    }
                    put(option_section(*kind, key), row, target);
                }
            }
            (Object::Module { .. } | Object::ModuleType { .. }, Some(target)) => {
                for section in &plan.sections {
                    let title = title_of(section);
                    for row in &section.fields {
                        if is_hosted(&row.field.key) {
                            put(Section::Appearance, row, target);
                        } else {
                            put(Section::Group(title.clone()), row, target);
                        }
                    }
                }
            }
            _ => {}
        }
        // Within a section of a Bar or a Dock, the rows keep the order of meaning: the screen before
        // the edge, `Visibility` before what it decides, the thickness before the reserve that
        // follows it.
        if object.kind().is_some() {
            for own in &mut sections {
                let section = own.section.clone();
                own.rows
                    .sort_by_key(|row| key_rank(&section, &row.row.field.key));
            }
        }
        Some(ObjectPage {
            scope,
            plan,
            sections,
            hosted,
        })
    }

    /// The options of `object` that a part of its Theme hosts, for the options `plan` holds:
    /// only when that part is on the page (the Theme is available and the registry has the part), so
    /// that an option never loses the only place it is set in.
    fn hosted_in(&self, object: &Object, plan: &OptionsPlan) -> Vec<Hosted> {
        let Some(module_type) = object.module_type_key() else {
            return Vec::new();
        };
        if !self.appearance_available() || object.theme_node().is_none() {
            return Vec::new();
        }
        HOSTING
            .iter()
            .filter(|hosting| {
                hosting.module_type == module_type && self.registry().node(hosting.part).is_some()
            })
            .flat_map(Hosting::entries)
            .filter(|hosted| plan.field(hosted.key).is_some())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::carve::Face;
    use crate::state::Snapshot;

    const DOCK: ObjectKind = ObjectKind::Dock;
    const BAR: ObjectKind = ObjectKind::StatusBar;

    fn registry_json() -> Value {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/registry.json");
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    fn config() -> Value {
        json!({
            "defaults": { "dock": { "thickness": 96 } },
            "surface": [
                { "type": "bar", "name": "top", "edge": "top", "start": ["start"], "center": [],
                  "end": ["bat", "datetime"] },
                { "type": "dock", "name": "main-dock", "edge": "bottom", "thickness": 120.0,
                  "start": [], "center": ["applications", "bat"], "end": [] },
                { "type": "dock", "name": "side-dock", "edge": "left" }
            ]
        })
    }

    fn model_with(config: Value) -> SettingsModel {
        let mut model = SettingsModel::new();
        model
            .adopt_snapshot(&Snapshot {
                revision: "sha256:config".to_owned(),
                config,
                registry: registry_json(),
                appearance: json!({ "available": false }),
                effects: json!({ "available": false }),
            })
            .expect("valid snapshot");
        model
    }

    fn model() -> SettingsModel {
        model_with(config())
    }

    fn dock() -> Selection {
        Selection::new(Object::instance(DOCK, "main-dock"))
    }

    fn bar() -> Selection {
        Selection::new(Object::instance(BAR, "top"))
    }

    fn keys(page: &ObjectPage, section: &Section) -> Vec<String> {
        page.section(section)
            .map(|own| {
                own.rows
                    .iter()
                    .map(|row| row.row.field.key.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    // -- The scope -------------------------------------------------------------------------------

    #[test]
    fn a_page_opens_on_all_of_its_kind_and_on_this_one_when_designated() {
        let model = model();
        let from_the_column = model.page_scope(&dock()).unwrap();
        assert_eq!(from_the_column.scope, Scope::All);
        assert_eq!(
            from_the_column.sentence,
            "Changes apply to all docks. A dock keeps what is set on its own page."
        );
        assert_eq!(
            from_the_column.choices,
            [
                (Scope::All, "All docks".to_owned()),
                (Scope::Here, "This dock only".to_owned())
            ]
        );
        let designated = model.page_scope(&dock().designated()).unwrap();
        assert_eq!(designated.scope, Scope::Here);
        assert_eq!(
            designated.sentence,
            "Changes apply to this dock only. The other dock keeps following all docks."
        );
    }

    #[test]
    fn with_a_single_object_of_its_kind_there_is_no_choice_and_it_writes_all_of_them() {
        let model = model();
        // One Bar: designated or not, the page writes the defaults of the Bars.
        for selection in [bar(), bar().designated()] {
            let scope = model.page_scope(&selection).unwrap();
            assert_eq!(scope.scope, Scope::All);
            assert!(scope.choices.is_empty());
            assert_eq!(scope.sentence, "Changes apply to all bars.");
            let page = model.object_page(&selection).unwrap();
            assert_eq!(page.plan.target, Some(Target::TypeDefaults(BAR)));
        }
        // A type or a module type has no `This … only`.
        let mut docks = Selection::new(Object::Type { kind: DOCK });
        assert!(!docks.set_scope(Scope::Here));
        assert!(model.page_scope(&docks).unwrap().choices.is_empty());
    }

    #[test]
    fn one_scope_drives_the_configuration_and_the_theme() {
        let model = model();
        let all = model.object_page(&dock()).unwrap();
        assert_eq!(all.plan.target, Some(Target::TypeDefaults(DOCK)));
        let here = model.object_page(&dock().designated()).unwrap();
        assert_eq!(
            here.plan.target,
            Some(Target::Instance(DOCK, "main-dock".into()))
        );
        // The Theme side reads the same scope: no layer is written for all of them, and for this one
        // only the first write asks for one (the object has none yet).
        assert_eq!(model.layer_mode(&dock()), None);
        assert!(!model.needs_own_layer(&dock()));
        assert!(model.needs_own_layer(&dock().designated()));
        // The window of a row names the Dock then, as the sentence of the page does.
        assert_ne!(model.look_level_name(&dock().designated()), "All docks");
        assert_eq!(model.look_level_name(&dock()), "All docks");
        // The page of all the Docks never does.
        assert!(!model.needs_own_layer(&Selection::new(Object::Type { kind: DOCK })));
    }

    #[test]
    fn a_placed_module_takes_the_scope_of_its_object() {
        let model = model();
        // Two Docks: the module opened from the page of the Docks writes what every Dock gives it,
        // the module opened in its Dock writes the placed module. The way says it: no choice.
        let on_dock = Selection::new(Object::module(DOCK, "main-dock", Zone::Center, 1, "bat"));
        let in_all = on_dock.clone().with_scope(Scope::All);
        let scope = model.page_scope(&in_all).unwrap();
        assert_eq!(scope.scope, Scope::All);
        assert_eq!(scope.sentence, "Changes apply to all docks.");
        assert_eq!(
            model.object_page(&in_all).unwrap().plan.target,
            Some(Target::KindModuleDefaults {
                kind: DOCK,
                module_type: "bat".into()
            })
        );
        let scope = model.page_scope(&on_dock).unwrap();
        assert_eq!(scope.scope, Scope::Here);
        assert_eq!(scope.sentence, "Changes apply to this dock only.");
        assert_eq!(
            model.object_page(&on_dock).unwrap().plan.target,
            Some(Target::Occurrence {
                kind: DOCK,
                name: "main-dock".into(),
                zone: Zone::Center,
                index: 1
            })
        );
        // A single Bar: its page writes for all the Bars, and so do its modules.
        let battery = Selection::new(Object::module(BAR, "top", Zone::End, 0, "bat"));
        let scope = model.page_scope(&battery).unwrap();
        assert_eq!(scope.scope, Scope::All);
        assert_eq!(scope.sentence, "Changes apply to all bars.");
        assert_eq!(
            model.object_page(&battery).unwrap().plan.target,
            Some(Target::KindModuleDefaults {
                kind: BAR,
                module_type: "bat".into()
            })
        );
    }

    #[test]
    fn the_rows_of_all_docks_read_as_the_rows_of_a_dock() {
        assert_eq!(page_label("Default reserved space"), "Reserved space");
        assert_eq!(page_label("Default auto-hide delay"), "Auto-hide delay");
        assert_eq!(page_label("Default anchor edge"), "Edge");
        assert_eq!(page_label("Anchor edge"), "Edge");
        assert_eq!(page_label("Monitor"), "Screen");
        assert_eq!(page_label("Thickness"), "Thickness");
    }
    #[test]
    fn reset_this_module_removes_its_own_values_on_its_object_and_nothing_else() {
        let mut model = model();
        let clock = Object::module(BAR, "top", Zone::End, 1, "datetime");
        let target = Target::Occurrence {
            kind: BAR,
            name: "top".into(),
            zone: Zone::End,
            index: 1,
        };
        let field = crate::options::fields_in(
            model.registry(),
            model.config_schema(),
            model.config().draft(),
            &target,
        )
        .into_iter()
        .find(|field| field.effective().is_some())
        .expect("an option of the clock");
        let value = field.effective().cloned();
        model.write_option(&target, &field.key, value);
        assert!(
            crate::options::fields_in(
                model.registry(),
                model.config_schema(),
                model.config().draft(),
                &target,
            )
            .iter()
            .any(|own| own.key == field.key && own.explicit.is_some()),
            "written on the occurrence"
        );
        let host = crate::layer_mode::Host::new(BAR, "top");
        let layer = model.start_layer(&host);
        let segment = crate::carve::registry_module_segment("datetime").to_owned();
        let mine = [
            format!("modules.{segment}.icon.color"),
            format!("bar.modules.{segment}.gap"),
        ];
        model.edit_layer_values(&layer, |values| {
            for key in &mine {
                values.insert(key.clone(), "1".into());
            }
            values.insert("bar.background.color".into(), "#000000".into());
        });
        assert!(model.reset_module_here(&clock));
        let left = crate::options::fields_in(
            model.registry(),
            model.config_schema(),
            model.config().draft(),
            &target,
        );
        assert!(left.iter().all(|field| field.explicit.is_none()));
        let values = model.layer_values(&layer);
        assert!(mine.iter().all(|key| !values.contains_key(key)));
        assert!(values.contains_key("bar.background.color"), "the Bar's own");
        // Nothing left: nothing to do.
        assert!(!model.reset_module_here(&clock));
        assert!(!module_key_of("modules.datetimex.gap", "datetime"));
        assert!(module_key_of("dock.modules.datetime.gap", "datetime"));
    }
    #[test]
    fn a_change_of_scope_is_the_same_page_for_the_history() {
        use crate::history::{History, Page, Stop};
        use crate::route::{Element, Route};
        let stop =
            |selection: Selection| Stop::new(Page::Carve, Route::new(Element::Carve), selection);
        let mut history = History::new(stop(dock()));
        assert!(dock().same_page(&dock().designated()));
        assert!(!dock().same_page(&bar()));
        assert!(
            !history.note(stop(dock().designated())),
            "no step for a scope"
        );
        assert!(history.note(stop(bar())), "another object is another place");
    }

    #[test]
    fn the_scope_follows_the_object_to_its_modules_and_back_and_not_to_another() {
        let mut at = dock().designated();
        at.select_object(Object::module(
            DOCK,
            "main-dock",
            Zone::Center,
            0,
            "applications",
        ));
        assert_eq!(at.scope(), Scope::Here, "its module");
        assert!(at.up());
        assert_eq!(at.object(), &Object::instance(DOCK, "main-dock"));
        assert_eq!(at.scope(), Scope::Here, "back on the Dock");
        at.select_object(Object::instance(DOCK, "side-dock"));
        assert_eq!(at.scope(), Scope::All, "another Dock opens on all of them");
    }

    // -- Position --------------------------------------------------------------------------------

    #[test]
    fn the_rows_of_one_object_always_write_the_object() {
        let model = model();
        for selection in [dock(), dock().designated()] {
            let page = model.object_page(&selection).unwrap();
            let position = page.section(&Section::Position).unwrap();
            let keys: Vec<&str> = position
                .rows
                .iter()
                .map(|row| row.row.field.key.as_str())
                .collect();
            assert!(keys.contains(&"edge"), "{selection:?}: {keys:?}");
            for row in &position.rows {
                assert_eq!(
                    row.target,
                    Target::Instance(DOCK, "main-dock".into()),
                    "{selection:?}"
                );
            }
            // No other section repeats the edge.
            assert_eq!(
                page.sections
                    .iter()
                    .filter(|own| own.rows.iter().any(|row| row.row.field.key == "edge"))
                    .count(),
                1
            );
        }
        // The rows of the kind's defaults go to the defaults under `All docks`.
        let page = model.object_page(&dock()).unwrap();
        assert!(
            page.sections
                .iter()
                .filter(|own| own.section != Section::Position)
                .flat_map(|own| &own.rows)
                .all(|row| row.target == Target::TypeDefaults(DOCK))
        );
    }

    #[test]
    fn position_says_the_edge_and_the_screen_only_when_there_are_several() {
        use crate::overview::{Edge, MapMonitor, MapObject, Rect, ScreenMap};
        let rect = Rect {
            x: 0.,
            y: 0.,
            width: 1.,
            height: 1.,
        };
        let screen = |number: usize| MapMonitor {
            number,
            label: format!("Display {number}"),
            primary: number == 1,
            target: if number == 1 {
                "primary".to_owned()
            } else {
                format!("screen-{number}")
            },
            rect,
        };
        let dock = |name: &str, monitor: usize| MapObject {
            name: name.to_owned(),
            kind: DOCK,
            monitor,
            edge: Edge::Bottom,
            rect,
            reserves: false,
            draft: false,
        };
        let mut map = ScreenMap {
            aspect: 16. / 9.,
            monitors: vec![screen(1)],
            objects: vec![dock("main-dock", 0)],
            offscreen: Vec::new(),
            standby: Vec::new(),
        };
        assert_eq!(
            place_line(&map, DOCK, "main-dock").as_deref(),
            Some("Bottom edge")
        );
        map.monitors.push(screen(2));
        map.objects.push(dock("side-dock", 1));
        assert_eq!(
            place_line(&map, DOCK, "side-dock").as_deref(),
            Some("Bottom edge \u{b7} Screen 2")
        );
        // A Bar of the same name is another object.
        assert_eq!(place_line(&map, BAR, "main-dock"), None);
        map.offscreen.push(dock("lost-dock", 0));
        assert_eq!(
            place_line(&map, DOCK, "lost-dock").as_deref(),
            Some("Its screen is not connected")
        );
    }

    // -- The sections ----------------------------------------------------------------------------

    #[test]
    fn a_dock_and_a_bar_have_their_sections_by_meaning() {
        let model = model();
        let titles = |page: &ObjectPage| -> Vec<String> {
            page.sections
                .iter()
                .map(|own| own.section.title().to_owned())
                .collect()
        };
        let dock = model.object_page(&dock().designated()).unwrap();
        assert_eq!(
            titles(&dock),
            [
                "Position",
                "Visibility",
                "Size",
                "Modules",
                "Appearance",
                "Effects"
            ]
        );
        assert!(keys(&dock, &Section::Position).contains(&"monitor".to_owned()));
        assert_eq!(keys(&dock, &Section::Visibility)[0], objects::VISIBILITY);
        assert!(keys(&dock, &Section::Visibility).contains(&"auto_hide_delay".to_owned()));
        // `Reserve screen space`, where it is a row of its own, follows `Visibility`, and `Reserved
        // space` follows it, before what `Auto-hide` decides.
        let visibility = keys(&dock, &Section::Visibility);
        let at = |key: &str| visibility.iter().position(|own| own == key);
        if let Some(reserves) = at("reserves_space") {
            assert_eq!(reserves, 1, "{visibility:?}");
            assert!(at("reserved").is_none_or(|reserved| reserved == reserves + 1));
            assert!(at("auto_hide_delay").is_some_and(|delay| delay > reserves));
        }
        assert_eq!(keys(&dock, &Section::Size), ["thickness"]);
        let bar = model.object_page(&bar()).unwrap();
        assert_eq!(
            titles(&bar),
            [
                "Position",
                "Visibility",
                "Size",
                "Modules",
                "Appearance",
                "Effects"
            ]
        );
        // A Bar auto-hides like a Dock: its switch first, then what it decides.
        assert_eq!(keys(&bar, &Section::Visibility)[0], "auto_hide");
        assert!(!keys(&bar, &Section::Visibility).contains(&"reserved".to_owned()));
        assert_eq!(keys(&bar, &Section::Size), ["thickness", "reserved"]);
        assert_eq!(bar.section_of_key("reserved"), Some(&Section::Size));
        // Behaviour and appearance on one page: the Theme has its section next to the rows.
        assert!(dock.section(&Section::Appearance).is_some());
        assert!(bar.section(&Section::Appearance).is_some());
    }

    #[test]
    fn a_module_has_its_placement_its_groups_then_its_appearance() {
        let model = model();
        let clock = Selection::new(Object::module(BAR, "top", Zone::End, 1, "datetime"));
        let page = model.object_page(&clock).unwrap();
        let sections: Vec<&Section> = page.sections.iter().map(|own| &own.section).collect();
        assert_eq!(sections.first(), Some(&&Section::Placement));
        // Its Effects are `Animations`, after its appearance, as on a Dock.
        assert_eq!(
            sections[sections.len() - 2..],
            [&Section::Appearance, &Section::Animations]
        );
        assert!(sections.len() > 3, "{sections:?}");
        // The word `Options` is not a section of the page.
        assert!(
            page.sections
                .iter()
                .all(|own| own.section.title() != "Options")
        );
        // Every row of the plan is in a section.
        let shown: usize = page.sections.iter().map(|own| own.rows.len()).sum();
        assert_eq!(shown, page.plan.fields().count());
        // The page of all the Clocks has no placement.
        let all = model
            .object_page(&Selection::new(Object::module_type("datetime")))
            .unwrap();
        assert!(all.section(&Section::Placement).is_none());
    }

    // -- Old selections and search ---------------------------------------------------------------

    #[test]
    fn an_old_selection_on_options_opens_the_page_and_a_part_opens_in_appearance() {
        let old: Selection = serde_json::from_value(json!({
            "object": { "instance": { "kind": "dock", "name": "main-dock" } },
            "part": null,
            "state": null,
            "face": "options"
        }))
        .expect("an old selection");
        assert_eq!(old, dock());
        assert_eq!(old.face(), Face::Look);
        assert_eq!(landing_section(&old), None, "the top of the page");
        let part: Selection = serde_json::from_value(json!({
            "object": { "instance": { "kind": "dock", "name": "main-dock" } },
            "part": "dock.items",
            "state": null,
            "face": "look"
        }))
        .expect("an old selection on a part");
        assert_eq!(part.part(), Some("dock.items"));
        assert_eq!(landing_section(&part), Some(Section::Appearance));
        // A scope it cannot have reads as all of them.
        let docks: Selection = serde_json::from_value(json!({
            "object": { "type": { "kind": "dock" } },
            "part": null, "state": null, "face": "options", "scope": "here"
        }))
        .expect("a type");
        assert_eq!(docks.scope(), Scope::All);
        // What is written back reads the same.
        let designated = dock().designated();
        let again: Selection =
            serde_json::from_value(serde_json::to_value(&designated).unwrap()).unwrap();
        assert_eq!(again, designated);
    }

    #[test]
    fn a_search_result_on_an_option_finds_its_section() {
        let model = model();
        let page = model.object_page(&dock()).unwrap();
        assert_eq!(
            page.section_of_key("auto_hide_delay"),
            Some(&Section::Visibility)
        );
        assert_eq!(page.section_of_key("thickness"), Some(&Section::Size));
        assert_eq!(page.section_of_key("edge"), Some(&Section::Position));
        assert_eq!(page.section_of_key("nothing"), None);
        // By the id of the registry, whichever place it is written in; a Dock's switches are its
        // `Visibility`.
        let registry = model.registry();
        assert_eq!(
            page.section_of_param(registry, "dock.thickness"),
            Some(&Section::Size)
        );
        assert_eq!(
            page.section_of_param(registry, "dock.auto-hide"),
            Some(&Section::Visibility)
        );
    }

    #[test]
    fn a_placed_module_says_its_object_its_zone_and_its_rank() {
        let config = config();
        assert_eq!(
            module_place_line(&config, BAR, "top", "Top bar", Zone::End, 0),
            "Top bar \u{b7} End \u{b7} 1 of 2"
        );
        assert_eq!(
            module_place_line(&config, BAR, "top", "Top bar", Zone::Start, 0),
            "Top bar \u{b7} Start \u{b7} 1 of 1"
        );
        // On a Dock, the side of the applications it stands on.
        assert_eq!(
            module_place_line(&config, DOCK, "main-dock", "Bottom dock", Zone::Center, 1),
            "Bottom dock \u{b7} After the applications"
        );
        let crowded = json!({
            "surface": [
                { "type": "dock", "name": "main-dock", "edge": "bottom",
                  "center": ["cpu", "applications", "bat", "datetime"] }
            ]
        });
        assert_eq!(
            module_place_line(&crowded, DOCK, "main-dock", "Dock", Zone::Center, 0),
            "Dock \u{b7} Before the applications"
        );
        assert_eq!(
            module_place_line(&crowded, DOCK, "main-dock", "Dock", Zone::Center, 3),
            "Dock \u{b7} After the applications \u{b7} 2 of 2"
        );
    }
}
