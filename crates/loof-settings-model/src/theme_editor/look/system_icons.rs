//! The icons of the System menu and of Start: the lines `Icons` of their Look faces and the
//! `Actions` group of the System menu.
//!
//! Three keys of the Theme say what each draws:
//!
//! * `modules.system-menu.icon` and `.icon.pack`: the button. They are the keys of any module's icon
//!   ([`super::module_icons`]), the segment being `system-menu`; the pack is also the one the
//!   actions follow, and a free icon leaves the actions on the pack of the Theme.
//! * `modules.system-menu.action-icon.<id>`: one free icon of one action, `lock`, `sleep`,
//!   `sign-out`, `restart` and `shutdown`. Without it the action draws the role `system.<id>` of the
//!   pack of the System menu. Parent first: choosing leaves the System menu, and
//!   `Follow System menu again` removes the key.
//! * `modules.start.icon`: the Start button's free icon. No pack draws Start: without the key it
//!   draws `gloof:windows-colored`, and the line is never inherited.
//!
//! Everything here is a pure function of the draft, tested without a window.

use super::level::level_key;
use super::module_icons::{ICON_MODULES, ICON_ONLY};
use super::row::RowMark;
use crate::carve::{Object, Reach, Selection};
use crate::engine::{self, EngineResult, Values};
use crate::registry::Registry;
use crate::state::SettingsModel;
use loof_style::IconPack;

pub use super::module_icons::{
    KeyWrite, ModuleIcon, module_icon, module_icon_ops, module_icon_writes, page_writes,
};

/// The segment of the System menu in the Theme (`modules.system-menu.<rest>`).
pub const SYSTEM_MENU: &str = "system-menu";

/// The segment of Start in the Theme.
pub const START: &str = "start";

/// What Start draws without a key: the Windows mark in the colour of the Theme.
pub const START_DEFAULT_KEY: &str = "gloof:windows-colored";

/// What the line of Start says without a key.
pub const START_DEFAULT_NAME: &str = "Windows colored";

/// What the page says over the icons of the actions while the menu draws no icon.
pub const SHOW_ICONS_OFF: &str = "Hidden in the menu: Show icons is off.";

/// The word that leads to the option from [`SHOW_ICONS_OFF`].
pub const SHOW_ICONS_LINK: &str = "Show icons";

/// One action of the System menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Action {
    /// The id of its key, `modules.system-menu.action-icon.<id>`, and of its role, `system.<id>`.
    pub id: &'static str,
    pub name: &'static str,
}

/// The actions of the System menu, in the order of the menu.
pub const ACTIONS: [Action; 5] = [
    Action {
        id: "lock",
        name: "Lock",
    },
    Action {
        id: "sleep",
        name: "Sleep",
    },
    Action {
        id: "sign-out",
        name: "Sign out",
    },
    Action {
        id: "restart",
        name: "Restart",
    },
    Action {
        id: "shutdown",
        name: "Shut down",
    },
];

/// The action of `id`.
pub fn action_of(id: &str) -> Option<&'static Action> {
    ACTIONS.iter().find(|action| action.id == id)
}

/// The key of the free icon of the action `id`.
pub fn action_key(id: &str) -> String {
    format!("modules.{SYSTEM_MENU}.action-icon.{id}")
}

/// The key of Start's free icon.
pub fn start_key() -> String {
    format!("modules.{START}.icon")
}

// ── The roles, as the catalogue icons the packs draw ─────────────────────────────────────────────

/// The roles of the System menu, the button first: what a pack row shows.
pub const MENU_ROLES: [&str; 6] = [
    "power",
    "system.lock",
    "system.sleep",
    "system.sign-out",
    "system.restart",
    "system.shutdown",
];

/// The icon a pack draws for `role` (`power`, `system.lock`…), as a free-icon key: the table of
/// `loof_style::icons`. Under gloof it is the drawing or the pictogram of gloof's own.
pub fn role_icon(pack: IconPack, role: &str) -> Option<&'static str> {
    Some(match (pack, role) {
        (IconPack::Gloof, "power") => "gloof:gloof-power",
        (IconPack::Gloof, "system.lock") => "gloof:lock",
        (IconPack::Gloof, "system.sleep") => "gloof:sleep",
        (IconPack::Gloof, "system.sign-out") => "gloof:sign-out",
        (IconPack::Gloof, "system.restart") => "gloof:restart",
        (IconPack::Gloof, "system.shutdown") => "gloof:shutdown",
        (IconPack::Lucide, "power" | "system.shutdown") => "lucide:power",
        (IconPack::Lucide, "system.lock") => "lucide:lock",
        (IconPack::Lucide, "system.sleep") => "lucide:moon",
        (IconPack::Lucide, "system.sign-out") => "lucide:log-out",
        (IconPack::Lucide, "system.restart") => "lucide:rotate-cw",
        (IconPack::Fluent, "power" | "system.shutdown") => "fluent:power",
        (IconPack::Fluent, "system.lock") => "fluent:lock-closed",
        (IconPack::Fluent, "system.sleep") => "fluent:weather-moon",
        (IconPack::Fluent, "system.sign-out") => "fluent:sign-out",
        (IconPack::Fluent, "system.restart") => "fluent:arrow-clockwise",
        (IconPack::Phosphor, "power" | "system.shutdown") => "phosphor:power",
        (IconPack::Phosphor, "system.lock") => "phosphor:lock",
        (IconPack::Phosphor, "system.sleep") => "phosphor:moon",
        (IconPack::Phosphor, "system.sign-out") => "phosphor:sign-out",
        (IconPack::Phosphor, "system.restart") => "phosphor:arrow-clockwise",
        _ => return None,
    })
}

/// The role of the action `id`: `system.<id>`.
pub fn action_role(id: &str) -> String {
    format!("system.{id}")
}

/// Every icon a pack row of the System menu's modal already draws (the power and the five actions of
/// each pack): the cells of the obvious icons do not repeat them.
pub fn pack_row_icons() -> Vec<&'static str> {
    IconPack::ALL
        .into_iter()
        .flat_map(|pack| {
            MENU_ROLES
                .iter()
                .filter_map(move |role| role_icon(pack, role))
        })
        .collect()
}

/// The free icons the modal of the System menu's button offers first, drawings of gloof's own.
pub const BUTTON_DRAWINGS: [&str; 4] = [
    "gloof:windows",
    "gloof:windows-colored",
    "gloof:gloofy",
    "gloof:gloof-power",
];

/// The free icons the modal of Start offers first.
pub const START_DRAWINGS: [&str; 3] = ["gloof:windows", "gloof:windows-colored", "gloof:gloofy"];

/// The icons the modal of an action offers first: the role icon of each pack, gloof's pictogram
/// first.
pub fn action_first(id: &str) -> Vec<&'static str> {
    let role = action_role(id);
    IconPack::ALL
        .into_iter()
        .filter_map(|pack| role_icon(pack, &role))
        .collect()
}

/// The words the registry declares for the icons of the action `id`, Start or the button: the
/// source of `Suggested for <name>`.
pub fn action_keywords<'a>(registry: &'a Registry, id: &str) -> Vec<&'a str> {
    keywords_of(registry, &action_key(id))
}

/// The words the registry declares for Start's icon.
pub fn start_keywords(registry: &Registry) -> Vec<&str> {
    keywords_of(registry, &start_key())
}

fn keywords_of<'a>(registry: &'a Registry, key: &str) -> Vec<&'a str> {
    registry
        .param(key)
        .map(|param| param.keywords.iter().map(String::as_str).collect())
        .unwrap_or_default()
}

// ── The pack the menu draws ──────────────────────────────────────────────────────────────────────

/// The pack the System menu draws from: its own when the button has one, else Foundations'. A free
/// icon of the button leaves the actions on the pack of the Theme.
pub fn system_menu_pack(values: &Values, foundations: IconPack) -> IconPack {
    match module_icon(values, SYSTEM_MENU) {
        ModuleIcon::Pack(pack) => IconPack::parse(&pack).unwrap_or(foundations),
        _ => foundations,
    }
}

// ── The icon of an action ────────────────────────────────────────────────────────────────────────

/// What an action draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActionIcon {
    /// Its role in the pack of the System menu: the key is not written.
    Follow,
    /// One free icon, `"<pack>:<name>"`.
    Free(String),
}

/// What the action `id` draws in `values`. A free icon that names nothing of the catalogues is
/// ignored, as the Bar ignores it.
pub fn action_icon(values: &Values, id: &str) -> ActionIcon {
    free_icon(values, &action_key(id)).map_or(ActionIcon::Follow, ActionIcon::Free)
}

fn free_icon(values: &Values, key: &str) -> Option<String> {
    values
        .get(key)
        .map(|text| text.trim().trim_matches('"'))
        .filter(|text| loof_style::IconKey::parse(text).is_some())
        .map(str::to_owned)
}

/// The document after the action `id` draws `choice`.
pub fn action_icon_writes(
    registry: &Registry,
    values: &Values,
    id: &str,
    choice: &ActionIcon,
) -> EngineResult<Values> {
    let key = action_key(id);
    match choice {
        ActionIcon::Follow => Ok(engine::reset(values, &key)),
        ActionIcon::Free(icon) => engine::set_value(registry, values, &key, icon),
    }
}

/// `Follow System menu again`: the key of the action is removed, in one step.
pub fn follow_system_menu_again(registry: &Registry, values: &Values, id: &str) -> Values {
    action_icon_writes(registry, values, id, &ActionIcon::Follow).unwrap_or_else(|_| values.clone())
}

// ── The icon of Start ────────────────────────────────────────────────────────────────────────────

/// What Start draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartIcon {
    /// `gloof:windows-colored`: the key is not written.
    Default,
    /// One free icon, `"<pack>:<name>"`.
    Free(String),
}

/// What Start draws in `values`.
pub fn start_icon(values: &Values) -> StartIcon {
    free_icon(values, &start_key()).map_or(StartIcon::Default, StartIcon::Free)
}

/// The key Start draws, whichever way it was chosen.
pub fn start_icon_key(values: &Values) -> String {
    match start_icon(values) {
        StartIcon::Default => START_DEFAULT_KEY.to_owned(),
        StartIcon::Free(key) => key,
    }
}

/// The document after Start draws `choice`: the default removes the key.
pub fn start_icon_writes(
    registry: &Registry,
    values: &Values,
    choice: &StartIcon,
) -> EngineResult<Values> {
    let key = start_key();
    match choice {
        StartIcon::Default => Ok(engine::reset(values, &key)),
        StartIcon::Free(icon) => engine::set_value(registry, values, &key, icon),
    }
}

// ── The lines ────────────────────────────────────────────────────────────────────────────────────

impl SettingsModel {
    /// The level the lines `Icons` of the page of `selection` write: the variation of the object a
    /// module is placed in, the root anywhere else ([`super::level::level_of`]).
    pub fn icons_reach(selection: &Selection) -> Option<Reach> {
        super::level::level_of(selection, None)
    }

    /// The Theme as the page of `selection` reads the lines `Icons`: in the own appearance of an
    /// object (`This dock only`) its values over the Theme's, then the variation of the module's
    /// object in place of each root ([`icons_as_seen`]).
    pub fn icons_seen(&self, selection: &Selection) -> Values {
        let input = self.look_input_at(selection);
        let values = if input.in_layer() {
            input.stacked().clone()
        } else {
            self.theme().values().clone()
        };
        icons_as_seen(
            self.registry(),
            &values,
            Self::icons_reach(selection).as_ref(),
        )
    }

    /// [`Self::icons_seen`] for what was saved: the baseline of the Theme, and of the own appearance.
    pub fn icons_seen_saved(&self, selection: &Selection) -> Values {
        let mut saved = self.theme().baseline_values().clone();
        if let Some(mode) = self.layer_mode(selection) {
            saved.extend(self.layer_saved_values(&mode.id).clone());
        }
        icons_as_seen(
            self.registry(),
            &saved,
            Self::icons_reach(selection).as_ref(),
        )
    }

    /// The Theme keys a line `Icons` writes on the page of `selection`, given the root keys `roots` it
    /// is made of (`modules.vol.icon`, `modules.vol.icon.pack`): the variation of the page's level
    /// where the registry has one.
    pub fn icons_keys(&self, selection: &Selection, roots: &[String]) -> Vec<String> {
        let reach = Self::icons_reach(selection);
        let mut keys: Vec<String> = Vec::new();
        for root in roots {
            let key = match &reach {
                Some(reach) => level_key(self.registry(), reach, root),
                None => root.clone(),
            };
            if self.registry().param(&key).is_some() && !keys.contains(&key) {
                keys.push(key);
            }
        }
        keys
    }

    /// `ops`, which name root keys, on the keys the page of `selection` writes.
    pub fn icons_writes(&self, selection: &Selection, ops: Vec<KeyWrite>) -> Vec<KeyWrite> {
        let in_layer = self.layer_mode(selection).is_some();
        page_writes(
            self.registry(),
            self.theme().values(),
            Self::icons_reach(selection).as_ref(),
            in_layer,
            ops,
        )
    }
}

/// What an action writes for `choice`, on its root key (see [`super::module_icons::page_writes`]).
pub fn action_icon_ops(id: &str, choice: &ActionIcon) -> Vec<KeyWrite> {
    let key = action_key(id);
    match choice {
        ActionIcon::Follow => vec![(key, None)],
        ActionIcon::Free(icon) => vec![(key, Some(icon.clone()))],
    }
}

/// What Start writes for `choice`, on its root key.
pub fn start_icon_ops(choice: &StartIcon) -> Vec<KeyWrite> {
    match choice {
        StartIcon::Default => vec![(start_key(), None)],
        StartIcon::Free(icon) => vec![(start_key(), Some(icon.clone()))],
    }
}

/// Every root key a line `Icons` of these pages reads and writes: the icon and the pack of each
/// module that draws a glyph and of the System menu, Start's icon, and the five actions.
fn line_keys(registry: &Registry) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for kind in ICON_MODULES
        .iter()
        .chain(&ICON_ONLY)
        .copied()
        .chain([SYSTEM_MENU])
    {
        keys.push(format!("modules.{kind}.icon"));
        keys.push(format!("modules.{kind}.icon.pack"));
    }
    keys.push(start_key());
    keys.extend(ACTIONS.iter().map(|action| action_key(action.id)));
    keys.retain(|key| registry.param(key).is_some());
    keys
}

/// `values` as the page that writes at `reach` reads the lines `Icons`: each root key carries the value
/// of the variation of that level when it holds one, else its own (the variation follows the root
/// until it is written). So the readers of a line (`module_icon`, `action_icon`, `start_icon`) stay
/// on the root keys, whatever the page. `None`: the page of a type, which reads the roots.
pub fn icons_as_seen(registry: &Registry, values: &Values, reach: Option<&Reach>) -> Values {
    let mut seen = values.clone();
    let Some(reach) = reach else {
        return seen;
    };
    for root in line_keys(registry) {
        let page = level_key(registry, reach, &root);
        if page != root
            && let Some(value) = values.get(&page)
        {
            seen.insert(root, value.clone());
        }
    }
    seen
}

/// What a line `Icons` of these pages says besides its value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconLine {
    /// The id the line goes by: `system-menu`, an action's id, `start`.
    pub id: &'static str,
    /// `Icons`, or the name of the action.
    pub label: &'static str,
    /// The value is written here (the trigger is solid), not inherited (dashed). Start is always
    /// written: it has no parent.
    pub own: bool,
    pub mark: RowMark,
    /// The parent a written value no longer follows, shown with the unlink mark; `None` when the
    /// value is inherited, and for Start, which has none.
    pub parent: Option<&'static str>,
}

fn mark_of(changed: bool, own: bool) -> RowMark {
    if changed {
        RowMark::Unsaved
    } else if own {
        RowMark::Changed
    } else {
        RowMark::None
    }
}

/// The line `Icons` of the System menu's button, in `values` against what was `saved`.
pub fn button_line(values: &Values, saved: &Values) -> IconLine {
    let choice = module_icon(values, SYSTEM_MENU);
    let own = choice != ModuleIcon::Follow;
    IconLine {
        id: SYSTEM_MENU,
        label: "Icons",
        own,
        mark: mark_of(choice != module_icon(saved, SYSTEM_MENU), own),
        parent: own.then_some("Theme"),
    }
}

/// The five lines of the `Actions` group, in the order of the menu.
pub fn action_lines(values: &Values, saved: &Values) -> Vec<IconLine> {
    ACTIONS
        .iter()
        .map(|action| {
            let choice = action_icon(values, action.id);
            let own = choice != ActionIcon::Follow;
            IconLine {
                id: action.id,
                label: action.name,
                own,
                mark: mark_of(choice != action_icon(saved, action.id), own),
                parent: own.then_some("System menu"),
            }
        })
        .collect()
}

/// The line `Icons` of Start: never inherited, so its trigger is solid whatever it draws.
pub fn start_line(values: &Values, saved: &Values) -> IconLine {
    let choice = start_icon(values);
    IconLine {
        id: START,
        label: "Icons",
        own: true,
        mark: mark_of(choice != start_icon(saved), choice != StartIcon::Default),
        parent: None,
    }
}

// ── Why ──────────────────────────────────────────────────────────────────────────────────────────

/// The line that says what an action inherits: no value of its own.
pub fn action_follows(name: &str, pack: &str) -> String {
    format!("{name} follows the System menu, which draws {pack}.")
}

// ── The System menu page ─────────────────────────────────────────────────────────────────────────

impl SettingsModel {
    /// Whether the page of `selection` is the System menu's: its type, or one of its places.
    pub fn is_system_menu_page(selection: &Selection) -> bool {
        matches!(
            selection.object(),
            Object::ModuleType { module_type } | Object::Module { module_type, .. }
                if module_type == "system_menu"
        )
    }

    /// Whether the System menu of the page `selection` is on draws no icon in its menu: its option
    /// `Show icons` is off. Read from the configuration draft each frame, as the funnel's cache
    /// does not follow it. `false` on any other page.
    pub fn system_menu_icons_hidden(&self, selection: &Selection) -> bool {
        if !Self::is_system_menu_page(selection) {
            return false;
        }
        let Some(target) = super::funnel::module_options_target(selection, "system_menu") else {
            return false;
        };
        let Some(field) = crate::options::field_in(
            self.registry(),
            self.config_schema(),
            self.config().draft(),
            &target,
            "icons",
        ) else {
            return false;
        };
        let on = field.explicit.as_ref().or(field.inherited.as_ref());
        on.is_some_and(|value| {
            crate::objects::loosely_equal(value, &serde_json::Value::Bool(false))
        })
    }
}
