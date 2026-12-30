//! The icon of one module: the `Icons` line of its Look face and the modal it opens.
//!
//! The line says what the module draws its glyph from: Foundations' pack (a dashed, inherited
//! trigger), a pack of its own, or one free icon. Its name is the target of the window of the line,
//! as the other rows': choosing an icon leaves the Theme, and the window offers
//! `Reset to Theme`, which removes both keys of the module in one step.
//!
//! The modal is the kit's [`ModuleIconModal`]: a search over the six thousand icons of Lucide,
//! Phosphor and Fluent, a filter by pack, the pinned row `Foundations`, then `Suggested for
//! <Module>` (the packs with their states, then the obvious icons, found by the keywords the
//! registry declares for the module), then every icon by pack. The choices are ids: `follow`,
//! `pack:<pack>` and `icon:<pack>:<name>`. **Nothing is written before OK**: a choice writes the
//! draft as a gesture left open, which the desktop previews, and `OK` makes one step of it.
//!
//! The lines of the list are built when the query or the filter changes (a search over the three
//! packs takes about 4 ms), never per frame; the cells are drawn on the fly, and their drawings are
//! kept for the life of the modal only.
//!
//! The data of the columns is built by the pure functions of this file, tested without a window.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::{
    AnyElement, Context, Entity, Hsla, IntoElement, ParentElement, SharedString, Styled,
    Subscription, Window, div, prelude::*, px,
};
use loof_gpui_kit::icon_modal::{IconArt, IconSession, ModalRow, StateCell};
use loof_gpui_kit::module_icon_modal::{
    CELLS_PER_LINE, ChipArt, ModalLine, ModuleFooter, ModuleIconModal, ModuleRight, Who,
};
use loof_gpui_kit::text_input::{TextInput, TextInputEvent};
use loof_gpui_kit::tokens::{Tokens, tokens};
use loof_icons::Pack;
use loof_settings_model::theme_editor::look::{ModuleIcon, RowMark, icon_keywords, module_icon};
use loof_style::IconPack;
use loof_style::artwork::{ArtworkColors, GloofIcon};
use loof_style::icons::IconRole;

use super::icons_modal::{
    DATETIME, MODULES, ModuleIcons, Offer, SYSTEM_MENU, art, ink, is_stand_in, pack_name,
};
use super::row_view::layout;
use super::system_icons;
use crate::app::Shell;
use loof_settings_model::theme_editor::look::system_icons::{self as model, action_icon};

/// The placeholder of the search field.
pub(crate) const SEARCH_PLACEHOLDER: &str = "Find an icon by name or tag";

/// The accent of the Theme, the primary in which the Bar draws gloof's drawings when `Icon color`
/// is `auto`.
const ACCENT: &str = "palette.accent.rest";

/// How many obvious icons `Suggested for <Module>` shows.
pub(crate) const SUGGESTED: usize = 24;

/// How many results of each keyword the suggestions take before the next keyword's.
const PER_KEYWORD: usize = 6;

/// The pack filter of the list: every pack, or one.
pub(crate) const FILTERS: [(&str, &str); 5] = [
    ("all", "All"),
    ("gloof", "gloof"),
    ("lucide", "Lucide"),
    ("fluent", "Fluent"),
    ("phosphor", "Phosphor"),
];

/// The icon packs a filter reads: the catalogues. gloof has no catalogue of its own: its free icons
/// are listed apart ([`gloof_hits`]) under the filters `All` and `gloof`.
pub(crate) fn filter_packs(filter: &str) -> Vec<Pack> {
    match filter {
        "all" => Pack::ALL.to_vec(),
        other => Pack::from_id(other).into_iter().collect(),
    }
}

/// Whether the filter lets the free icons of gloof through.
pub(crate) fn filter_has_gloof(filter: &str) -> bool {
    matches!(filter, "all" | "gloof")
}

/// What an icon modal edits: a module's icon, the System menu's button, one of its actions, or Start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    /// A module the packs draw (`cpu`, `net`…).
    Module(&'static str),
    /// The System menu's button: a pack, which the actions follow, or a free icon.
    SystemMenu,
    /// One action of the System menu, by the id of its key (`sign-out`).
    Action(&'static str),
    /// Start: one free icon, never a pack.
    Start,
}

impl Target {
    /// The id the line, its trigger and its window go by: the module's kind, `system-menu`, the action's
    /// id, `start`.
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Module(kind) => kind,
            Self::SystemMenu => model::SYSTEM_MENU,
            Self::Action(id) => id,
            Self::Start => model::START,
        }
    }

    /// The Theme key the gesture of the modal is on.
    pub(crate) fn property(self) -> String {
        match self {
            Self::Module(kind) => format!("modules.{kind}.icon"),
            Self::SystemMenu => format!("modules.{}.icon", model::SYSTEM_MENU),
            Self::Action(id) => model::action_key(id),
            Self::Start => model::start_key(),
        }
    }

    /// The target the id of a line stands for.
    pub(crate) fn of_id(id: &str) -> Option<Self> {
        if let Some(module) = MODULES
            .iter()
            .chain(std::iter::once(&DATETIME))
            .find(|module| module.kind == id)
        {
            return Some(Self::Module(module.kind));
        }
        if id == model::SYSTEM_MENU {
            return Some(Self::SystemMenu);
        }
        if id == model::START {
            return Some(Self::Start);
        }
        model::action_of(id).map(|action| Self::Action(action.id))
    }
}

/// The module `kind`, if a pack or a free icon draws its glyph, or it takes an icon (Date & time):
/// the modules of the Bar, Date & time and the System menu's button.
pub(crate) fn module_of(kind: &str) -> Option<&'static ModuleIcons> {
    MODULES
        .iter()
        .chain(std::iter::once(&DATETIME))
        .find(|module| module.kind == kind)
        .or_else(|| (kind == model::SYSTEM_MENU).then_some(&SYSTEM_MENU))
}

/// The modules with an `Icons` line, in the order of the Bar, then of a Dock (the four it holds):
/// the neighbours the right column shows the module between, where it is placed.
const BAR_ORDER: [&str; 9] = [
    "cpu",
    "ram",
    "disk",
    "net",
    "vol",
    "notifications",
    "media",
    "weather",
    "datetime",
];
const DOCK_ORDER: [&str; 4] = ["vol", "media", "weather", "datetime"];

/// Nothing: Date & time without an icon.
fn no_art() -> IconArt {
    IconArt::new(String::new(), "0 0 24 24")
}

/// The id of a choice in the modal.
pub(crate) fn choice_id(choice: &ModuleIcon) -> String {
    match choice {
        ModuleIcon::Follow => "follow".to_owned(),
        ModuleIcon::Pack(pack) => format!("pack:{pack}"),
        ModuleIcon::Free(key) => format!("icon:{key}"),
    }
}

/// The choice an id stands for.
pub(crate) fn choice_of(id: &str) -> ModuleIcon {
    if let Some(pack) = id.strip_prefix("pack:") {
        ModuleIcon::Pack(pack.to_owned())
    } else if let Some(key) = id.strip_prefix("icon:") {
        ModuleIcon::Free(key.to_owned())
    } else {
        ModuleIcon::Follow
    }
}

fn pack_of_key(key: &str) -> IconPack {
    key.split(':')
        .next()
        .and_then(IconPack::parse)
        .unwrap_or_default()
}

/// What an icon is called: its name (a drawing of gloof's own goes by the name Settings gives it).
pub(crate) fn icon_name(key: &str) -> &str {
    if let Some(icon) = key.strip_prefix("gloof:").and_then(GloofIcon::parse) {
        return icon.name();
    }
    key.split_once(':').map_or(key, |(_, name)| name)
}

fn licence_of(pack: IconPack) -> &'static str {
    match pack {
        IconPack::Lucide => "ISC",
        IconPack::Gloof => "",
        _ => "MIT",
    }
}

/// The drawing of a free icon, in the 24-unit box and in `color`: `None` for a key the catalogues do
/// not hold. A drawing of gloof's own that takes the colour of the Theme takes `color` as well.
pub(crate) fn free_art(key: &str, color: Hsla) -> Option<IconArt> {
    free_art_with(key, color, color)
}

/// [`free_art`] with the ink of the icons of a pack and the primary colour of the drawings of gloof
/// apart: what `Icon color` leaves on `auto` (the text, and the accent).
pub(crate) fn free_art_with(key: &str, ink_color: Hsla, primary: Hsla) -> Option<IconArt> {
    if let Some(icon) = key.strip_prefix("gloof:").and_then(GloofIcon::parse) {
        let (hex, opacity) = ink(ink_color);
        let (primary_hex, primary_opacity) = ink(primary);
        let colors = ArtworkColors {
            primary: primary_hex,
            primary_opacity,
            ..ArtworkColors::default()
        };
        let (body, view_box) = icon.drawing(&colors, &hex, opacity);
        return Some(IconArt::new(body, view_box));
    }
    let svg = loof_icons::svg_by_key(key)?;
    let (hex, opacity) = ink(ink_color);
    Some(IconArt::new(
        loof_style::icons::free_body(&svg, &hex, opacity),
        "0 0 24 24",
    ))
}

/// What a free icon is, for the right column: the name, where it comes from, its tags.
pub(crate) fn free_who(key: &str) -> Who {
    let pack = pack_of_key(key);
    if let Some(icon) = key.strip_prefix("gloof:").and_then(GloofIcon::parse) {
        return Who {
            name: icon.name().to_owned(),
            source: format!(
                "gloof \u{b7} {}",
                if icon.is_drawing() {
                    "drawing"
                } else {
                    "pictogram"
                }
            ),
            detail: icon.tags().replace(' ', ", "),
        };
    }
    let tags = loof_icons::Pack::from_id(pack.key())
        .and_then(|pack| {
            loof_icons::Catalog::load(pack)
                .icons()
                .find(|icon| icon.name == icon_name(key))
                .map(|icon| icon.tags.replace(',', ", "))
        })
        .filter(|tags| !tags.is_empty());
    Who {
        name: icon_name(key).to_owned(),
        source: format!("{} \u{b7} {}", pack_name(pack), licence_of(pack)),
        detail: tags.unwrap_or_else(|| "No tags".to_owned()),
    }
}

/// The drawing of a choice for the state `role` of `module`, in the pack `shared` Foundations gives.
fn choice_art(
    module: &ModuleIcons,
    choice: &ModuleIcon,
    role: IconRole,
    shared: IconPack,
    color: Hsla,
) -> IconArt {
    match choice {
        // Date & time follows nothing: no icon.
        ModuleIcon::Follow if module.offer == Offer::Icon => no_art(),
        ModuleIcon::Follow => art(shared, role, color),
        ModuleIcon::Pack(pack) => art(IconPack::parse(pack).unwrap_or(shared), role, color),
        ModuleIcon::Free(key) => {
            free_art(key, color).unwrap_or_else(|| art(shared, module.strip, color))
        }
    }
}

/// The obvious icons of a module: the best results of each of its keywords, in the order of the
/// keywords, without repeats, among `allowed` (the icons the query and the filter let through) when
/// given; at most [`SUGGESTED`].
#[cfg(test)]
pub(crate) fn suggested(
    keywords: &[&str],
    packs: &[Pack],
    allowed: Option<&HashSet<String>>,
) -> Vec<String> {
    suggested_skipping(keywords, packs, allowed, &HashSet::new())
}

/// [`suggested`] without the icons of `skip`: what the list shows already, above.
pub(crate) fn suggested_skipping(
    keywords: &[&str],
    packs: &[Pack],
    allowed: Option<&HashSet<String>>,
    skip: &HashSet<String>,
) -> Vec<String> {
    let mut seen: HashSet<String> = skip.clone();
    let mut found = Vec::new();
    for keyword in keywords {
        let mut taken = 0;
        for hit in loof_icons::search(keyword, packs) {
            if taken == PER_KEYWORD || found.len() == SUGGESTED {
                break;
            }
            let key = hit.key();
            if allowed.is_some_and(|allowed| !allowed.contains(&key)) || !seen.insert(key.clone()) {
                continue;
            }
            found.push(key);
            taken += 1;
        }
    }
    found
}

/// Every icon of the catalogues the query and the filter let through, best first when there is a
/// query, by pack and by name otherwise.
pub(crate) fn hits(query: &str, packs: &[Pack]) -> Vec<String> {
    if query.trim().is_empty() {
        packs
            .iter()
            .flat_map(|pack| loof_icons::Catalog::load(*pack).icons())
            .map(|icon| icon.key())
            .collect()
    } else {
        loof_icons::search(query, packs)
            .into_iter()
            .map(|icon| icon.key())
            .collect()
    }
}

/// The free icons of gloof (`gloof:windows`, `gloof:lock`...) the query lets through, searched by name
/// and by tag the way the catalogues are: every word of the query must be in one of them, the name
/// that is the query first, then the names that start with it. All of them, in the order of the
/// catalogue, without a query.
pub(crate) fn gloof_hits(query: &str) -> Vec<String> {
    let lowered = query.to_lowercase();
    let terms: Vec<&str> = lowered
        .split(|c: char| c.is_whitespace() || c == '-' || c == '_')
        .filter(|term| !term.is_empty())
        .collect();
    let joined = terms.join("-");
    let mut found: Vec<(u8, usize, String)> = GloofIcon::ALL
        .iter()
        .enumerate()
        .filter_map(|(index, icon)| {
            let key = icon.key();
            if terms.is_empty() {
                return Some((0, index, format!("gloof:{key}")));
            }
            let haystack = format!("{} {} {}", key, icon.name().to_lowercase(), icon.tags());
            let words: Vec<&str> = haystack
                .split(|c: char| c.is_whitespace() || c == '-')
                .collect();
            if !terms.iter().all(|term| haystack.contains(term)) {
                return None;
            }
            let rank = if key == joined {
                0
            } else if key.starts_with(&joined) {
                1
            } else if terms.iter().all(|term| words.contains(term)) {
                2
            } else {
                3
            };
            Some((rank, index, format!("gloof:{key}")))
        })
        .collect();
    found.sort();
    found.into_iter().map(|(_, _, key)| key).collect()
}

/// Every icon the query and the filter let through, the free icons of gloof first.
pub(crate) fn all_hits(query: &str, filter: &str) -> Vec<String> {
    let mut all = if filter_has_gloof(filter) {
        gloof_hits(query)
    } else {
        Vec::new()
    };
    all.extend(hits(query, &filter_packs(filter)));
    all
}

fn cells(keys: &[String]) -> Vec<ModalLine> {
    keys.chunks(CELLS_PER_LINE)
        .map(|chunk| ModalLine::Cells(chunk.iter().map(|key| format!("icon:{key}")).collect()))
        .collect()
}

fn thousands(count: usize) -> String {
    let digits = count.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// The glyphs a pack row shows: the states of the module, the three that tell a network apart.
fn pack_row_roles(module: &ModuleIcons) -> Vec<IconRole> {
    if module.kind == "net" {
        vec![IconRole::Wifi3, IconRole::Ethernet, IconRole::WifiOff]
    } else {
        module.states.iter().map(|(role, _)| *role).collect()
    }
}

/// The pinned row: the module follows the pack of the Theme; Date & time shows `None`, its text
/// alone.
pub(crate) fn pinned_row(module: &ModuleIcons, shared: IconPack, color: Hsla) -> ModalRow {
    if module.offer == Offer::Icon {
        return ModalRow {
            id: "follow".to_owned(),
            glyphs: Vec::new(),
            name: "None".to_owned(),
            hint: Some("Text only".to_owned()),
        };
    }
    ModalRow {
        id: "follow".to_owned(),
        glyphs: vec![art(shared, module.strip, color)],
        name: "Theme".to_owned(),
        hint: Some(pack_name(shared).to_owned()),
    }
}

/// What the list under the pinned row is made of, for any purpose of the modal.
pub(crate) struct ListSpec<'a> {
    /// What `Suggested for <name>` is for, and what the packs' rows are searched for beside their
    /// own name (`gloof pack system menu`).
    pub name: &'a str,
    pub keywords: &'a [&'a str],
    /// The packs as rows, each with the roles it shows: none for an action and for Start.
    pub pack_rows: Vec<(IconPack, Vec<IconRole>)>,
    /// The icons shown first, as cells, when the query and the filter let them through: the drawings
    /// of gloof for a button, the role icon of each pack for an action.
    pub first: Vec<String>,
    /// The icons the pack rows draw already: the obvious icons do not repeat them.
    pub drawn: HashSet<String>,
    /// The icons of the catalogues and of gloof are listed: not for a module a pack alone draws
    /// (Media, Weather).
    pub icons: bool,
}

/// The lines of the list for `query` and `filter`: `Suggested for <Module>` (the packs with their
/// states, then the obvious icons), then the icons of each pack. The message when nothing matches.
pub(crate) fn build_lines(
    module: &ModuleIcons,
    keywords: &[&str],
    query: &str,
    filter: &str,
    color: Hsla,
) -> (Vec<ModalLine>, Option<String>) {
    // A pack-only module lists no icon of the catalogues; Date & time lists no pack.
    let spec = ListSpec {
        name: module.name,
        keywords,
        pack_rows: IconPack::ALL
            .into_iter()
            .filter(|_| module.offer != Offer::Icon)
            .map(|pack| (pack, pack_row_roles(module)))
            .collect(),
        first: Vec::new(),
        drawn: HashSet::new(),
        icons: module.offer != Offer::Packs,
    };
    build_lines_for(&spec, query, filter, color)
}

/// [`build_lines`] for any purpose: the pack rows, the cells shown first and the icons the rows
/// draw already come with `spec`.
pub(crate) fn build_lines_for(
    spec: &ListSpec,
    query: &str,
    filter: &str,
    color: Hsla,
) -> (Vec<ModalLine>, Option<String>) {
    let packs = filter_packs(filter);
    let words: Vec<String> = query
        .to_lowercase()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let all = if spec.icons {
        all_hits(query, filter)
    } else {
        Vec::new()
    };
    let allowed: HashSet<String> = all.iter().cloned().collect();
    // Shown first, when the query and the filter let them through.
    let first: Vec<String> = spec
        .first
        .iter()
        .filter(|key| allowed.contains(*key))
        .cloned()
        .collect();
    let skip: HashSet<String> = first.iter().chain(&spec.drawn).cloned().collect();
    let mut obvious = first.clone();
    if spec.icons {
        obvious.extend(suggested_skipping(
            spec.keywords,
            &packs,
            (!words.is_empty()).then_some(&allowed),
            &skip,
        ));
    }
    // The packs as rows: the gloof pack and those the filter keeps, unless the query is about
    // something else than the pack and the module.
    let pack_rows: Vec<ModalRow> = spec
        .pack_rows
        .iter()
        .filter(|(pack, _)| filter == "all" || filter == pack.key())
        .filter(|(pack, _)| {
            let haystack = format!("{} pack {}", pack.key(), spec.name.to_lowercase());
            words.iter().all(|word| haystack.contains(word.as_str()))
        })
        .map(|(pack, roles)| ModalRow {
            id: format!("pack:{}", pack.key()),
            glyphs: roles.iter().map(|role| art(*pack, *role, color)).collect(),
            name: pack_name(*pack).to_owned(),
            hint: None,
        })
        .collect();
    let mut lines = Vec::new();
    if !pack_rows.is_empty() || !obvious.is_empty() {
        lines.push(ModalLine::Title {
            text: format!("Suggested for {}", spec.name),
            count: None,
        });
        lines.extend(pack_rows.into_iter().map(ModalLine::Row));
        lines.extend(cells(&obvious));
    }
    let taken: HashSet<&String> = obvious.iter().collect();
    // The free icons of gloof, then the catalogues, each under the name of its pack.
    let groups = std::iter::once(("gloof", "gloof"))
        .filter(|_| filter_has_gloof(filter))
        .chain(packs.iter().map(|pack| (pack.id(), pack_label(*pack))));
    for (id, label) in groups {
        let rest: Vec<String> = all
            .iter()
            .filter(|key| key.starts_with(&format!("{id}:")) && !taken.contains(key))
            .cloned()
            .collect();
        if rest.is_empty() {
            continue;
        }
        lines.push(ModalLine::Title {
            text: label.to_owned(),
            count: Some(thousands(rest.len())),
        });
        lines.extend(cells(&rest));
    }
    let empty = lines.is_empty().then(|| {
        if words.is_empty() {
            "No icon in this pack.".to_owned()
        } else {
            format!("No icon matches \u{201c}{}\u{201d}.", query.trim())
        }
    });
    (lines, empty)
}

fn pack_label(pack: Pack) -> &'static str {
    match pack {
        Pack::Lucide => "Lucide",
        Pack::Phosphor => "Phosphor",
        Pack::Fluent => "Fluent",
    }
}

/// What a free icon takes away from a module, in words (`signal strength, Ethernet and offline`).
fn lost_states(kind: &str) -> Option<&'static str> {
    match kind {
        "net" => Some("signal strength, Ethernet and offline"),
        "vol" => Some("the low and muted speakers"),
        "notifications" => Some("the unread bell"),
        _ => None,
    }
}

/// The right column for the choice `shown`: the module between its neighbours, on the bar or in the
/// Dock where it is placed (`dock`), what the choice is, and the icon in every state.
/// `neighbours` is each module's current choice.
pub(crate) fn rendering(
    module: &ModuleIcons,
    shown: &str,
    shared: IconPack,
    neighbours: &dyn Fn(&str) -> ModuleIcon,
    dock: bool,
    color: Hsla,
) -> ModuleRight {
    let choice = choice_of(shown);
    // A Date & time with no icon draws nothing: it is no neighbour to show.
    let order: Vec<&str> = if dock {
        &DOCK_ORDER[..]
    } else {
        &BAR_ORDER[..]
    }
    .iter()
    .copied()
    .filter(|kind| {
        *kind == module.kind
            || module_of(kind).is_none_or(|other| other.offer != Offer::Icon)
            || neighbours(kind) != ModuleIcon::Follow
    })
    .collect();
    let position = order
        .iter()
        .position(|kind| *kind == module.kind)
        .unwrap_or_default();
    let first = position.saturating_sub(1).min(order.len() - 3);
    let chips = order[first..first + 3]
        .iter()
        .filter_map(|kind| module_of(kind))
        .map(|other| {
            let focus = other.kind == module.kind;
            let own = if focus {
                choice.clone()
            } else {
                neighbours(other.kind)
            };
            ChipArt {
                art: choice_art(other, &own, other.strip, shared, color),
                focus,
            }
        })
        .collect();
    let who = match &choice {
        ModuleIcon::Follow if module.offer == Offer::Icon => Who {
            name: "None".to_owned(),
            source: "Text only".to_owned(),
            detail: format!("{} shows its text alone.", module.name),
        },
        ModuleIcon::Follow => Who {
            name: "Theme".to_owned(),
            source: format!("{}, every state", pack_name(shared)),
            detail: "Follows the pack of every module.".to_owned(),
        },
        ModuleIcon::Pack(pack) => {
            let pack = IconPack::parse(pack).unwrap_or(shared);
            let lacks = module
                .states
                .iter()
                .any(|(role, _)| is_stand_in(pack, *role));
            Who {
                name: pack_name(pack).to_owned(),
                source: "Pack icons, every state".to_owned(),
                detail: if lacks {
                    "One state is drawn by gloof.".to_owned()
                } else {
                    "Each state has its own drawing.".to_owned()
                },
            }
        }
        ModuleIcon::Free(key) => free_who(key),
    };
    let free = matches!(choice, ModuleIcon::Free(_));
    let pack = match &choice {
        ModuleIcon::Pack(pack) => IconPack::parse(pack).unwrap_or(shared),
        _ => shared,
    };
    let multiple = module.states.len() > 1;
    let states = multiple.then(|| {
        module
            .states
            .iter()
            .map(|(role, label)| StateCell {
                art: choice_art(module, &choice, *role, shared, color),
                label: (*label).to_owned(),
                fallback: !free && is_stand_in(pack, *role),
            })
            .collect::<Vec<_>>()
    });
    let says = if module.offer == Offer::Icon {
        Some(format!("Drawn before the text of {}.", module.name))
    } else if !multiple {
        Some(format!("{} has one state.", module.name))
    } else if free {
        Some(match lost_states(module.kind) {
            Some(lost) => format!("One icon for every state: {lost} are no longer drawn."),
            None => "One icon for every state.".to_owned(),
        })
    } else {
        None
    };
    let legend = (!free
        && multiple
        && module
            .states
            .iter()
            .any(|(role, _)| is_stand_in(pack, *role)))
    .then(|| "Drawn by gloof".to_owned());
    ModuleRight {
        title: if dock { "In the Dock" } else { "On the bar" }.to_owned(),
        dock,
        chips,
        menu: Vec::new(),
        who,
        states_title: "In every state".to_owned(),
        states,
        says,
        legend,
    }
}

/// The footer: `Every <Module> · Icons`, and the value, which is the price when the choice leaves
/// Foundations (`Leaves the Theme · other modules keep Lucide`), no extra step.
pub(crate) fn footer(
    module: &ModuleIcons,
    start: &str,
    now: &str,
    shared: IconPack,
) -> ModuleFooter {
    let (before_choice, now_choice) = (choice_of(start), choice_of(now));
    let leaving = before_choice == ModuleIcon::Follow && now_choice != ModuleIcon::Follow;
    // Date & time follows no Foundations: its value is its icon, or none.
    let (value, sentence) = if module.offer == Offer::Icon {
        (
            match &now_choice {
                ModuleIcon::Free(key) => icon_name(key).to_owned(),
                _ => "none".to_owned(),
            },
            false,
        )
    } else if leaving {
        (
            format!(
                "Leaves the Theme \u{b7} other modules keep {}",
                pack_name(shared)
            ),
            true,
        )
    } else if now_choice == ModuleIcon::Follow {
        if before_choice == ModuleIcon::Follow {
            (format!("foundations \u{b7} {}", shared.key()), false)
        } else {
            (
                format!("Follows the Theme again \u{b7} {}", pack_name(shared)),
                true,
            )
        }
    } else {
        (
            now.trim_start_matches("pack:")
                .trim_start_matches("icon:")
                .to_owned(),
            false,
        )
    };
    ModuleFooter {
        name: format!("Every {} \u{b7} Icons", module.name),
        value,
        sentence,
    }
}

/// What a line `Icons` of a page is made of: its target, its words and marks, the glyph and the value
/// its trigger shows.
pub(crate) struct RowView {
    pub target: Target,
    pub line: model::IconLine,
    /// What the trigger draws before its value; an empty body draws nothing (Date & time, no icon).
    pub glyph: IconArt,
    pub value: String,
    /// The page is a module's in a Dock: the modal shows it there.
    pub dock: bool,
    /// The value not its own is inherited, and the trigger is dashed; Date & time inherits nothing,
    /// so its trigger stays solid.
    pub follows: bool,
}

/// The modal while it is open.
pub(crate) struct ModuleIconsModal {
    pub target: Target,
    /// The module opened from is in a Dock: the right column shows it there.
    pub dock: bool,
    pub session: IconSession,
    pub search: Entity<TextInput>,
    pub filter: String,
    /// The lines of the list, for `built_for`; the message when there are none.
    pub lines: Rc<Vec<ModalLine>>,
    pub empty: Option<String>,
    pub built_for: Option<(String, String)>,
    /// The drawings of the cells shown so far: kept while the modal is open, released with it.
    pub art: Rc<RefCell<HashMap<String, Option<IconArt>>>>,
    _subscription: Subscription,
}

impl std::fmt::Debug for ModuleIconsModal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModuleIconsModal")
            .field("target", &self.target)
            .field("session", &self.session)
            .field("filter", &self.filter)
            .finish_non_exhaustive()
    }
}

impl Shell {
    /// The module's `Icons` line was activated: the modal opens on what the module draws now.
    pub(crate) fn look_module_icons_open(
        &mut self,
        kind: &'static str,
        dock: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.look_icons_open_target(Target::Module(kind), dock, window, cx);
    }

    /// The id of what `target` draws now, the choice the modal opens on.
    fn look_icons_current(&self, target: Target) -> String {
        let values = &self.settings.icons_seen(self.carve.selection());
        match target {
            Target::Module(kind) => choice_id(&module_icon(values, kind)),
            Target::SystemMenu => choice_id(&system_icons::current_button(values)),
            Target::Action(id) => system_icons::action_choice_id(&action_icon(values, id)),
            Target::Start => system_icons::start_choice_id(&system_icons::current_start(values)),
        }
    }

    /// A line of the page was activated: the modal of its purpose opens on what it draws now. `dock`:
    /// the line is on the page of a module in a Dock, which the right column shows there.
    pub(crate) fn look_icons_open_target(
        &mut self,
        target: Target,
        dock: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.look.module_icons.is_some() {
            return;
        }
        self.look_at();
        let current = self.look_icons_current(target);
        let search = cx.new(|cx| TextInput::new(cx).with_placeholder(SEARCH_PLACEHOLDER));
        let subscription = cx.subscribe_in(
            &search,
            window,
            |shell, input, event: &TextInputEvent, window, cx| match event {
                TextInputEvent::Changed => cx.notify(),
                TextInputEvent::Submitted => shell.look_module_icons_first(window, cx),
                TextInputEvent::Cancelled => {
                    if input.read(cx).value().is_empty() {
                        shell.look_module_icons_cancel(window, cx);
                    } else {
                        input.update(cx, |input, cx| input.set_value("", cx));
                    }
                }
            },
        );
        self.look.module_icons = Some(ModuleIconsModal {
            target,
            dock,
            session: IconSession::open(current),
            search,
            filter: "all".to_owned(),
            lines: Rc::new(Vec::new()),
            empty: None,
            built_for: None,
            art: Rc::new(RefCell::new(HashMap::new())),
            _subscription: subscription,
        });
        cx.notify();
    }

    /// A choice: the draft shows it, and so does the desktop. Nothing is final before OK.
    pub(crate) fn look_module_icons_pick(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(modal) = self.look.module_icons.as_mut() else {
            return;
        };
        let target = modal.target;
        if modal.session.choose(id) {
            self.look_at();
            if !self.edit_allowed(&target.property(), "", cx) {
                return;
            }
            match super::actions::icon_choice_now(&mut self.settings, &mut self.look, target, id) {
                Ok(()) => self.changed(cx),
                Err(error) => self.toast(loof_gpui_kit::toast::ToastKind::Error, error, cx),
            }
        }
        cx.notify();
    }

    /// Enter in the search: the first result is chosen.
    fn look_module_icons_first(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let first = self.look.module_icons.as_ref().and_then(|modal| {
            modal.lines.iter().find_map(|line| match line {
                ModalLine::Row(row) => Some(row.id.clone()),
                ModalLine::Cells(ids) => ids.first().cloned(),
                ModalLine::Title { .. } => None,
            })
        });
        if let Some(id) = first {
            self.look_module_icons_pick(&id, cx);
        }
    }

    pub(crate) fn look_module_icons_hover(&mut self, id: &str, on: bool, cx: &mut Context<Self>) {
        if let Some(modal) = self.look.module_icons.as_mut() {
            modal.session.hover(id, on);
            cx.notify();
        }
    }

    pub(crate) fn look_module_icons_filter(&mut self, filter: &str, cx: &mut Context<Self>) {
        if let Some(modal) = self.look.module_icons.as_mut() {
            modal.filter = filter.to_owned();
            cx.notify();
        }
    }

    pub(crate) fn look_module_icons_clear(&mut self, cx: &mut Context<Self>) {
        if let Some(modal) = self.look.module_icons.as_ref() {
            modal
                .search
                .clone()
                .update(cx, |input, cx| input.set_value("", cx));
        }
        if let Some(modal) = self.look.module_icons.as_mut() {
            modal.filter = "all".to_owned();
        }
        cx.notify();
    }

    /// OK: the choice is a step of the history; the choice the modal opened with leaves none.
    pub(crate) fn look_module_icons_ok(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(modal) = self.look.module_icons.take() else {
            return;
        };
        let property = modal.target.property();
        match modal.session.ok() {
            loof_gpui_kit::icon_modal::Closed::Chosen(_) => self.look_commit(&property, cx),
            loof_gpui_kit::icon_modal::Closed::Unchanged => {
                self.look_cancel_gesture(cx);
            }
        }
        loof_gpui_kit::svg_image::clear_cache();
        window.focus(&self.root_focus);
        cx.notify();
    }

    /// Cancel, Escape, a click outside: the draft is as the modal found it.
    pub(crate) fn look_module_icons_cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(modal) = self.look.module_icons.take() else {
            return;
        };
        let _previewing = modal.session.cancel();
        self.look_cancel_gesture(cx);
        loof_gpui_kit::svg_image::clear_cache();
        window.focus(&self.root_focus);
        cx.notify();
    }

    /// `Reset to Theme`, from the window of the line: both keys of the module leave the draft, in one step.
    pub(crate) fn look_module_icons_follow_again(
        &mut self,
        kind: &'static str,
        cx: &mut Context<Self>,
    ) {
        self.look_at();
        let property = format!("modules.{kind}.icon");
        if !self.edit_allowed(&property, "", cx) {
            return;
        }
        match super::actions::module_icon_now(
            &mut self.settings,
            &mut self.look,
            kind,
            &ModuleIcon::Follow,
        ) {
            Ok(()) => {
                self.look_commit(&property, cx);
                self.changed(cx);
            }
            Err(error) => self.toast(loof_gpui_kit::toast::ToastKind::Error, error, cx),
        }
        cx.notify();
    }

    /// What the icons of `target` are painted in: its `Icon color`, resolved in the draft (a colour
    /// paints the icons of a pack and the drawings of gloof alike). On `auto`, the icons of a pack keep
    /// the text, and the drawings of gloof take the accent of the draft (`palette.accent.rest`, the
    /// primary the Bar draws them in), so that a change of accent shows in the modal at once. An
    /// action of the System menu keeps the text: Icon color does not reach the menu.
    pub(crate) fn look_inks(&self, target: Target, t: &Tokens) -> system_icons::Inks {
        let text = t.colors.text;
        let segment = match target {
            Target::Module(kind) => kind,
            Target::SystemMenu => model::SYSTEM_MENU,
            Target::Start => model::START,
            Target::Action(_) => return system_icons::Inks::one(text),
        };
        let color_of = |id: &str| {
            self.settings
                .param_value(id)
                .ok()
                .and_then(|value| loof_gpui_kit::color::color_of(&value))
        };
        let key = loof_settings_model::theme_editor::look::icon_color_key(segment);
        if self.settings.registry().param(&key).is_none() {
            return system_icons::Inks::one(text);
        }
        match color_of(&key) {
            Some(color) => system_icons::Inks::one(color.into()),
            None => system_icons::Inks {
                ink: text,
                primary: color_of(ACCENT).map_or(t.colors.primary_500, Into::into),
            },
        }
    }

    /// The modal, over the window, while it is open. The lines are rebuilt when the query or the
    /// filter changed.
    pub(crate) fn look_module_icons_modal(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let t = tokens(cx);
        let color = t.colors.text;
        let target = self.look.module_icons.as_ref()?.target;
        let query = self
            .look
            .module_icons
            .as_ref()?
            .search
            .read(cx)
            .value()
            .to_owned();
        let shared = self
            .settings
            .param_value("icons.pack")
            .ok()
            .and_then(|value| IconPack::parse(&value))
            .unwrap_or_default();
        let draft = self.settings.icons_seen(self.carve.selection());
        let inks = self.look_inks(target, &t);
        let words: Vec<String> = {
            let registry = self.settings.registry();
            let found: Vec<&str> = match target {
                Target::Module(kind) => icon_keywords(registry, kind),
                Target::SystemMenu => icon_keywords(registry, model::SYSTEM_MENU),
                Target::Action(id) => model::action_keywords(registry, id),
                Target::Start => model::start_keywords(registry),
            };
            found.into_iter().map(str::to_owned).collect()
        };
        let module = match target {
            Target::Module(kind) => Some(module_of(kind)?),
            _ => None,
        };
        let trigger = self
            .look
            .module_icons_triggers
            .borrow()
            .get(target.id())
            .copied()
            .unwrap_or_default();
        let modal = self.look.module_icons.as_mut()?;
        let built_for = (query.clone(), modal.filter.clone());
        if modal.built_for.as_ref() != Some(&built_for) {
            let keywords: Vec<&str> = words.iter().map(String::as_str).collect();
            let (lines, empty) = match module {
                Some(module) => build_lines(module, &keywords, &query, &modal.filter, color),
                None => build_lines_for(
                    &system_icons::list_spec(target, &keywords),
                    &query,
                    &modal.filter,
                    color,
                ),
            };
            modal.lines = Rc::new(lines);
            modal.empty = empty;
            modal.built_for = Some(built_for);
        }
        let (session, dock) = (&modal.session, modal.dock);
        let (shown, selected) = (session.shown().to_owned(), session.selected().to_owned());
        let (title, subtitle, pinned, right, footer) = match (target, module) {
            (Target::Module(_), Some(module)) => {
                let neighbours = move |other: &str| module_icon(&draft, other);
                (
                    format!("Icons for {}", module.name),
                    None,
                    pinned_row(module, shared, color),
                    rendering(module, &shown, shared, &neighbours, dock, color),
                    footer(module, session.start(), &selected, shared),
                )
            }
            _ => {
                let (title, subtitle) = system_icons::title(target);
                let right = match target {
                    Target::Action(id) => {
                        system_icons::right_action(id, &shown, &draft, shared, color)
                    }
                    Target::Start => system_icons::right_start(&shown, shared, inks, color),
                    _ => system_icons::right_button(&shown, &draft, shared, inks, color),
                };
                (
                    title,
                    subtitle,
                    system_icons::pinned(target, &draft, shared, inks, color),
                    right,
                    system_icons::footer(target, &selected, &draft, shared),
                )
            }
        };
        let art_cache = modal.art.clone();
        let cell_art = move |id: &str| {
            art_cache
                .borrow_mut()
                .entry(id.to_owned())
                .or_insert_with(|| id.strip_prefix("icon:").and_then(|key| inks.free(key)))
                .clone()
        };
        let element = ModuleIconModal::new(
            "module-icons-modal",
            title,
            modal.search.clone(),
            pinned,
            modal.lines.clone(),
            selected,
            right,
            footer,
            cell_art,
        )
        .subtitle(subtitle)
        .anchored_to(trigger)
        .filters(
            FILTERS
                .iter()
                .map(|(id, label)| ((*id).to_owned(), (*label).to_owned()))
                .collect(),
            modal.filter.clone(),
        )
        .empty(modal.empty.clone());
        let (pick, hover, filter, clear, ok, cancel) = (
            cx.entity(),
            cx.entity(),
            cx.entity(),
            cx.entity(),
            cx.entity(),
            cx.entity(),
        );
        Some(
            element
                .on_pick(move |id, _, cx| {
                    let id = id.to_owned();
                    pick.update(cx, |shell, cx| shell.look_module_icons_pick(&id, cx));
                })
                .on_hover(move |id, on, _, cx| {
                    hover.update(cx, |shell, cx| shell.look_module_icons_hover(id, on, cx));
                })
                .on_filter(move |id, _, cx| {
                    let id = id.to_owned();
                    filter.update(cx, |shell, cx| shell.look_module_icons_filter(&id, cx));
                })
                .on_clear(move |_, cx| {
                    clear.update(cx, |shell, cx| shell.look_module_icons_clear(cx));
                })
                .on_ok(move |window, cx| {
                    ok.update(cx, |shell, cx| shell.look_module_icons_ok(window, cx));
                })
                .on_cancel(move |window, cx| {
                    cancel.update(cx, |shell, cx| shell.look_module_icons_cancel(window, cx));
                })
                .into_any_element(),
        )
    }

    /// The `Icons` line of a module's page: its name, the target of its window, and the trigger that
    /// shows what the module draws and opens the modal.
    pub(crate) fn look_module_icons_row(
        &mut self,
        t: &Tokens,
        kind: &'static str,
        dock: bool,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let module = module_of(kind)?;
        // Date & time has no parent to leave: its icon is set or not, and nothing explains it.
        let follows = module.offer != Offer::Icon;
        let c = t.colors;
        let seen = self.settings.icons_seen(self.carve.selection());
        let saved_seen = self.settings.icons_seen_saved(self.carve.selection());
        let values = &seen;
        let choice = module_icon(values, kind);
        let shared = self
            .settings
            .param_value("icons.pack")
            .ok()
            .and_then(|value| IconPack::parse(&value))
            .unwrap_or_default();
        let target = Target::of_id(kind)?;
        let line = if target == Target::SystemMenu {
            model::button_line(values, &saved_seen)
        } else {
            let saved = module_icon(&saved_seen, kind);
            let own = choice != ModuleIcon::Follow;
            model::IconLine {
                id: kind,
                label: "Icons",
                own,
                mark: if choice != saved {
                    RowMark::Unsaved
                } else if own {
                    RowMark::Changed
                } else {
                    RowMark::None
                },
                parent: (own && follows).then_some("Theme"),
            }
        };
        let (glyph, value) = if target == Target::SystemMenu {
            let inks = self.look_inks(target, t);
            (
                system_icons::button_art(&choice, shared, inks, c.text),
                system_icons::button_value(&choice, shared),
            )
        } else {
            let name = match &choice {
                ModuleIcon::Follow if !follows => "None".to_owned(),
                ModuleIcon::Follow => pack_name(shared).to_owned(),
                ModuleIcon::Pack(pack) => {
                    pack_name(IconPack::parse(pack).unwrap_or(shared)).to_owned()
                }
                ModuleIcon::Free(key) => icon_name(key).to_owned(),
            };
            (
                choice_art(module, &choice, module.strip, shared, c.text),
                name,
            )
        };
        Some(self.look_icon_line(
            t,
            RowView {
                target,
                line,
                glyph,
                value,
                dock,
                follows,
            },
            scale,
            cx,
        ))
    }

    /// One line `Icons` of a page, whatever it edits: its name, the target of its window, and
    /// the trigger that shows what it draws and opens the modal. An inherited value has a dashed trigger; a value of its own, a solid one.
    pub(crate) fn look_icon_line(
        &mut self,
        t: &Tokens,
        view: RowView,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let RowView {
            target,
            line,
            glyph,
            value,
            dock,
            follows,
        } = view;
        let c = t.colors;
        let (id, own) = (target.id(), line.own);
        // The name of the line is the target of its window on every page: the window
        // says where the value comes from and what the line would take back.
        let named = self.look_icons_target(t, target, &line, value.to_string(), cx);
        // Date & time without an icon draws nothing before its value.
        let drawn = (!glyph.body.is_empty()).then(|| {
            gpui::img(loof_gpui_kit::svg_image::svg_image(
                &glyph.body,
                &glyph.view_box,
                15.,
                15.,
                scale,
            ))
            .flex_none()
            .size(px(15.))
        });
        let open = self
            .look
            .module_icons
            .as_ref()
            .is_some_and(|modal| modal.target == target);
        let bounds = self.look.module_icons_triggers.clone();
        let trigger = div()
            .id(SharedString::from(format!("look-icons-trigger-{id}")))
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(28.))
            .px(px(8.))
            .border_1()
            .rounded(px(t.radii.control))
            .when(own, |trigger| trigger.border_color(c.control_border_rest))
            // Dashed: inherited from the Theme. Date & time inherits nothing.
            .when(!own && follows, |trigger| {
                trigger.border_dashed().border_color(c.control_border_rest)
            })
            .when(!own && !follows, |trigger| {
                trigger.border_color(c.control_border_rest)
            })
            .when(open, |trigger| trigger.border_color(c.primary_400))
            .bg(c.control_bg)
            .cursor_pointer()
            .hover(move |style| style.bg(c.control_bg_hover))
            .text_size(px(t.typography.body))
            .text_color(if own { c.text } else { c.text_muted })
            .child(
                gpui::canvas(
                    move |area, _, _| {
                        bounds.borrow_mut().insert(id, area);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .children(drawn)
            // A button that opens a window: no chevron, which says "unfolds in place" everywhere
            // else.
            .child(SharedString::from(value.to_string()))
            .tab_index(0)
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.look_icons_open_target(target, dock, window, cx);
            }))
            .on_key_down(
                cx.listener(move |shell, event: &gpui::KeyDownEvent, window, cx| {
                    if loof_gpui_kit::interaction::event_is_activation(event) {
                        cx.stop_propagation();
                        shell.look_icons_open_target(target, dock, window, cx);
                    }
                }),
            );
        let trigger = loof_gpui_kit::focus::focus_ring(trigger, t);
        div()
            .id(SharedString::from(format!("look-icons-row-{id}")))
            .relative()
            .flex()
            .items_center()
            .gap(px(layout::GAP))
            .min_h(px(36.))
            .border_b_1()
            .border_color(c.border_subtle)
            // As wide as its name: the column would stretch the target to the trigger.
            .child(div().flex_1().min_w_0().flex().child(named))
            .child(trigger)
            .into_any_element()
    }

    /// The name of the line of `target`, as the target of its window: its one sign and, on a click,
    /// where its value comes from and what it would take back. On the page of
    /// an object or of a module placed in it, the keys are the ones the page writes
    /// ([`SettingsModel::icons_keys`]) and what the line would be worth without its own value is the
    /// Theme's choice, said as the line says its value. Elsewhere (a module type, the System menu)
    /// the page writes the root keys: a line with a value of its own names the `parent` it left
    /// (`Theme`, `System menu`) and offers to follow it again. A line with nothing to say is its label.
    /// A line changed since the last save says so, and its window offers `Undo`.
    fn look_icons_target(
        &mut self,
        t: &Tokens,
        target: Target,
        line: &model::IconLine,
        value: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (label, parent) = (line.label.to_owned(), line.parent);
        let unsaved = line.mark == RowMark::Unsaved;
        let selection = self.carve.selection().clone();
        let level = self.settings.look_level_name(&selection);
        let on_object = super::row_view::on_object_page(selection.object());
        // The keys the page writes for the line: the roots on the page of a module type, the
        // variation of the level on the page of an object.
        let roots: Vec<String> = match target {
            Target::Module(_) | Target::SystemMenu => {
                let icon = target.property();
                vec![format!("{icon}.pack"), icon]
            }
            Target::Action(_) | Target::Start => vec![target.property()],
        };
        let keys = self.settings.icons_keys(&selection, &roots);
        // `Undo` of the line: its keys go back to what was saved, whichever gesture came last.
        let fact = unsaved.then(|| loof_settings_model::row_window::UnsavedFact {
            was: None,
            now: None,
            born_own: !self.settings.look_keys_saved(&selection, &keys),
        });
        let undo: Option<crate::carve::row_window::real::UndoRun> = unsaved.then(|| {
            let (selection, keys) = (selection.clone(), keys.clone());
            std::rc::Rc::new(move |shell: &mut Shell, cx: &mut Context<Shell>| {
                shell.look_restore_saved(&selection, &keys, cx);
            }) as crate::carve::row_window::real::UndoRun
        });
        let (mark, run): (_, crate::carve::row_window::real::MarkRun) = if on_object {
            let parent_value = self.look_icons_parent_value(target, &selection);
            // A line with nothing to say of its inheritance is still the target of its window, drawn
            // as the name of any row of the page: no sign, and the window says what the line is.
            let mark = self
                .settings
                .keys_mark(&selection, &keys, parent_value.as_deref());
            (
                mark,
                std::rc::Rc::new(move |shell, act, cx| shell.look_mark_act(&keys, act, cx)),
            )
        } else {
            // What the parent gives: the pack of the Theme for a module and for the button; an
            // action follows the System menu, whose pack its page already shows on the line above.
            let parent_value = match target {
                Target::Module(_) | Target::SystemMenu => {
                    Some(pack_name(self.look_shared_pack()).to_owned())
                }
                Target::Action(_) | Target::Start => None,
            };
            let mark = parent.and_then(|parent| {
                loof_settings_model::inherit_mark::InheritMark::of(
                    Some(loof_settings_model::inherit_mark::own_note(
                        &level,
                        parent,
                        parent_value.as_deref(),
                    )),
                    Vec::new(),
                )
            });
            (
                mark,
                std::rc::Rc::new(move |shell, act, cx| {
                    if *act != loof_settings_model::inherit_mark::MarkAct::UseParent {
                        return;
                    }
                    match target {
                        Target::Module(kind) => shell.look_module_icons_follow_again(kind, cx),
                        Target::SystemMenu => {
                            shell.look_module_icons_follow_again(model::SYSTEM_MENU, cx);
                        }
                        Target::Action(id) => shell.look_action_follow_again(id, cx),
                        Target::Start => {}
                    }
                }),
            )
        };
        let window = loof_settings_model::row_window::RowWindow::from_parts(
            loof_settings_model::row_window::RowParts {
                name: label,
                crumb: format!("{level} › Appearance"),
                level,
                value: Some(value),
                inherit: mark,
                unsaved: fact,
                ..Default::default()
            },
        );
        self.marked_row_target_with_undo(
            t,
            SharedString::from(format!("rw-icons-{}", target.id())),
            window,
            run,
            undo,
            cx,
        )
    }

    /// What the line of `target` shows when the page holds nothing of its own: the Theme's choice, in
    /// the words of the line. `None` for an action and for Start, which have no pack to name.
    fn look_icons_parent_value(
        &self,
        target: Target,
        selection: &loof_settings_model::carve::Selection,
    ) -> Option<String> {
        let registry = self.settings.registry();
        let reach = loof_settings_model::SettingsModel::icons_reach(selection);
        let theme = model::icons_as_seen(registry, self.settings.theme().values(), reach.as_ref());
        let shared = self.look_shared_pack();
        let kind = match target {
            Target::Module(kind) => kind,
            Target::SystemMenu => model::SYSTEM_MENU,
            Target::Action(_) | Target::Start => return None,
        };
        Some(match module_icon(&theme, kind) {
            ModuleIcon::Follow
                if module_of(kind).is_some_and(|module| module.offer == Offer::Icon) =>
            {
                "None".to_owned()
            }
            ModuleIcon::Follow => pack_name(shared).to_owned(),
            ModuleIcon::Pack(pack) => {
                pack_name(IconPack::parse(&pack).unwrap_or(shared)).to_owned()
            }
            ModuleIcon::Free(key) => icon_name(&key).to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::hsla;

    fn white() -> Hsla {
        hsla(0., 0., 1., 1.)
    }

    fn net() -> &'static ModuleIcons {
        module_of("net").unwrap()
    }

    const NET_WORDS: [&str; 5] = ["wifi", "network", "signal", "ethernet", "globe"];

    fn titles(lines: &[ModalLine]) -> Vec<String> {
        lines
            .iter()
            .filter_map(|line| match line {
                ModalLine::Title { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_suggestions_come_from_the_keywords_of_the_module() {
        let packs = Pack::ALL.to_vec();
        let found = suggested(&NET_WORDS, &packs, None);
        assert!(!found.is_empty() && found.len() <= SUGGESTED, "{found:?}");
        assert!(found.iter().any(|key| key.ends_with(":wifi")), "{found:?}");
        // No repeats.
        let unique: HashSet<&String> = found.iter().collect();
        assert_eq!(unique.len(), found.len());
        // Every suggestion is an icon of the catalogues.
        assert!(
            found
                .iter()
                .all(|key| loof_icons::svg_by_key(key).is_some())
        );
        // Other keywords, other icons; no keyword, no suggestion.
        let volume = suggested(&["volume", "speaker"], &packs, None);
        assert_ne!(volume, found);
        assert!(suggested(&[], &packs, None).is_empty());
        // The filter narrows them to one pack.
        let phosphor = suggested(&NET_WORDS, &[Pack::Phosphor], None);
        assert!(phosphor.iter().all(|key| key.starts_with("phosphor:")));
        // The registry declares them (not this crate).
        let registry =
            loof_settings_model::registry::Registry::from_value(&loof_registry::Registry.to_json())
                .unwrap();
        assert!(icon_keywords(&registry, "net").contains(&"wifi"));
    }

    #[test]
    fn the_list_without_a_query_suggests_first_then_lists_every_pack() {
        let (lines, empty) = build_lines(net(), &NET_WORDS, "", "all", white());
        assert!(empty.is_none());
        assert_eq!(
            titles(&lines),
            [
                "Suggested for Network",
                "gloof",
                "Lucide",
                "Phosphor",
                "Fluent"
            ]
        );
        // The packs come first, with their states, then the cells.
        let rows: Vec<&str> = lines
            .iter()
            .filter_map(|line| match line {
                ModalLine::Row(row) => Some(row.id.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            rows,
            ["pack:gloof", "pack:lucide", "pack:fluent", "pack:phosphor"]
        );
        assert!(matches!(lines[1], ModalLine::Row(_)));
        // Every icon is on the list exactly once: the obvious ones are not repeated under their pack.
        let mut seen = HashSet::new();
        for line in &lines {
            if let ModalLine::Cells(ids) = line {
                assert!(ids.len() <= CELLS_PER_LINE);
                for id in ids {
                    assert!(seen.insert(id.clone()), "{id} twice");
                }
            }
        }
        // The catalogues, and the nine free icons of gloof.
        let total: usize = Pack::ALL
            .iter()
            .map(|pack| loof_icons::Catalog::load(*pack).len())
            .sum();
        assert_eq!(seen.len(), total + GloofIcon::ALL.len());
    }

    #[test]
    fn a_query_and_a_filter_narrow_the_list() {
        let (all, _) = build_lines(net(), &NET_WORDS, "wifi", "all", white());
        let (phosphor, _) = build_lines(net(), &NET_WORDS, "wifi", "phosphor", white());
        let count = |lines: &[ModalLine]| -> usize {
            lines
                .iter()
                .map(|line| match line {
                    ModalLine::Cells(ids) => ids.len(),
                    _ => 0,
                })
                .sum()
        };
        assert!(count(&phosphor) > 0 && count(&phosphor) < count(&all));
        for line in &phosphor {
            if let ModalLine::Cells(ids) = line {
                assert!(ids.iter().all(|id| id.starts_with("icon:phosphor:")));
            }
        }
        // The suggestions of a query are among its results.
        let ModalLine::Cells(first) = all
            .iter()
            .find(|line| matches!(line, ModalLine::Cells(_)))
            .unwrap()
        else {
            unreachable!()
        };
        assert!(first.iter().all(|id| id.contains("wifi")), "{first:?}");
        // gloof has no catalogue: under its filter, its pack row and its free icons.
        let (gloof_only, _) = build_lines(net(), &NET_WORDS, "", "gloof", white());
        assert_eq!(
            titles(&gloof_only),
            ["Suggested for Network", "gloof"],
            "the pack row and the nine free icons of gloof"
        );
        let ids: Vec<String> = gloof_only
            .iter()
            .flat_map(|line| match line {
                ModalLine::Cells(ids) => ids.clone(),
                _ => Vec::new(),
            })
            .collect();
        assert_eq!(ids.len(), GloofIcon::ALL.len());
        assert!(ids.iter().all(|id| id.starts_with("icon:gloof:")));
        // Nothing matches: the message, and no line.
        let (none, empty) = build_lines(net(), &NET_WORDS, "qqzzxx", "all", white());
        assert!(none.is_empty());
        assert_eq!(
            empty.as_deref(),
            Some("No icon matches \u{201c}qqzzxx\u{201d}.")
        );
    }

    #[test]
    fn the_footer_says_the_price_of_leaving_foundations() {
        let net = net();
        let leaving = footer(net, "follow", "icon:phosphor:wifi-high", IconPack::Lucide);
        assert_eq!(leaving.name, "Every Network \u{b7} Icons");
        assert_eq!(
            leaving.value,
            "Leaves the Theme \u{b7} other modules keep Lucide"
        );
        assert!(leaving.sentence);
        // A pack of its own is a way out as well.
        let pack = footer(net, "follow", "pack:fluent", IconPack::Lucide);
        assert!(pack.value.starts_with("Leaves the Theme"));
        // Already out: no price, the value in mono.
        let moved = footer(
            net,
            "pack:fluent",
            "icon:phosphor:wifi-high",
            IconPack::Lucide,
        );
        assert_eq!(moved.value, "phosphor:wifi-high");
        assert!(!moved.sentence);
        // Back to Foundations.
        let back = footer(net, "pack:fluent", "follow", IconPack::Lucide);
        assert_eq!(back.value, "Follows the Theme again \u{b7} Lucide");
        let same = footer(net, "follow", "follow", IconPack::Lucide);
        assert_eq!(same.value, "foundations \u{b7} lucide");
        assert!(!same.sentence);
    }

    #[test]
    fn a_free_icon_replaces_every_state_and_the_column_says_so() {
        let neighbours = |_: &str| ModuleIcon::Follow;
        let free = rendering(
            net(),
            "icon:phosphor:wifi-high",
            IconPack::Lucide,
            &neighbours,
            false,
            white(),
        );
        let states = free.states.as_ref().expect("the network has states");
        assert_eq!(states.len(), 8);
        // The same drawing in every state, none circled.
        assert!(
            states
                .iter()
                .all(|cell| cell.art == states[0].art && !cell.fallback)
        );
        assert_eq!(
            free.says.as_deref(),
            Some(
                "One icon for every state: signal strength, Ethernet and offline are no longer drawn."
            )
        );
        assert_eq!(free.who.name, "wifi-high");
        assert!(free.who.source.starts_with("Phosphor"));
        assert_eq!(free.chips.len(), 3);
        assert_eq!(free.chips.iter().filter(|chip| chip.focus).count(), 1);
        // A pack: its own drawings in every state, Fluent's Ethernet included (its plug).
        let fluent = rendering(
            net(),
            "pack:fluent",
            IconPack::Lucide,
            &neighbours,
            false,
            white(),
        );
        let states = fluent.states.as_ref().unwrap();
        assert!(states.iter().all(|cell| !cell.fallback));
        assert!(states[0].art != states[4].art);
        assert!(fluent.says.is_none() && fluent.legend.is_none());
        // A module with one state says it.
        let cpu = rendering(
            module_of("cpu").unwrap(),
            "follow",
            IconPack::Gloof,
            &neighbours,
            false,
            white(),
        );
        assert!(cpu.states.is_none());
        assert_eq!(cpu.says.as_deref(), Some("CPU has one state."));
    }

    #[test]
    fn a_choice_is_an_id_and_back() {
        for choice in [
            ModuleIcon::Follow,
            ModuleIcon::Pack("fluent".into()),
            ModuleIcon::Free("lucide:wifi".into()),
        ] {
            assert_eq!(choice_of(&choice_id(&choice)), choice);
        }
        assert_eq!(choice_id(&ModuleIcon::Follow), "follow");
    }

    #[test]
    fn date_and_time_offers_none_then_the_icons_and_no_pack() {
        let module = module_of("datetime").expect("Date & time has an Icons line");
        let pinned = pinned_row(module, IconPack::Lucide, white());
        assert_eq!(
            (pinned.id.as_str(), pinned.name.as_str()),
            ("follow", "None")
        );
        assert!(pinned.glyphs.is_empty());
        let (lines, empty) = build_lines(module, &["clock", "calendar"], "", "all", white());
        assert!(empty.is_none());
        // No pack row: a pack draws no Date & time.
        assert!(!lines.iter().any(|line| matches!(line, ModalLine::Row(_))));
        assert_eq!(titles(&lines)[0], "Suggested for Date & time");
        let first = lines
            .iter()
            .find_map(|line| match line {
                ModalLine::Cells(ids) => ids.first().cloned(),
                _ => None,
            })
            .expect("a suggestion");
        assert!(first.contains("clock"), "{first}");
        // The column and the footer: no icon, the text alone; then the icon chosen.
        let neighbours = |_: &str| ModuleIcon::Follow;
        let none = rendering(
            module,
            "follow",
            IconPack::Lucide,
            &neighbours,
            false,
            white(),
        );
        assert_eq!(none.who.name, "None");
        assert!(none.states.is_none());
        assert_eq!(
            footer(module, "follow", "follow", IconPack::Lucide).value,
            "none"
        );
        let clock = footer(module, "follow", "icon:lucide:clock", IconPack::Lucide);
        assert_eq!((clock.value.as_str(), clock.sentence), ("clock", false));
    }

    #[test]
    fn media_and_weather_offer_their_packs_and_no_free_icon() {
        for kind in ["media", "weather"] {
            let module = module_of(kind).expect(kind);
            let (lines, _) = build_lines(module, &[], "", "all", white());
            assert!(
                !lines.iter().any(|line| matches!(line, ModalLine::Cells(_))),
                "{kind}"
            );
            let rows = lines
                .iter()
                .filter(|line| matches!(line, ModalLine::Row(_)))
                .count();
            assert_eq!(rows, IconPack::ALL.len(), "{kind}");
            let neighbours = |_: &str| ModuleIcon::Follow;
            let shown = rendering(
                module,
                "pack:lucide",
                IconPack::Gloof,
                &neighbours,
                false,
                white(),
            );
            let states = shown.states.expect("several states");
            assert_eq!(states.len(), module.states.len());
            assert!(states.iter().all(|cell| !cell.fallback), "{kind}");
        }
    }

    #[test]
    fn a_module_in_a_dock_is_shown_between_the_modules_a_dock_holds() {
        let neighbours = |_: &str| ModuleIcon::Follow;
        let vol = module_of("vol").unwrap();
        let bar = rendering(vol, "follow", IconPack::Lucide, &neighbours, false, white());
        let dock = rendering(vol, "follow", IconPack::Lucide, &neighbours, true, white());
        assert!(!bar.dock && dock.dock);
        assert_eq!(dock.chips.len(), 3);
        // In a Dock, Volume opens the strip: it is the first module a Dock holds.
        assert!(dock.chips[0].focus);
        assert!(bar.chips[1].focus);
    }
}
