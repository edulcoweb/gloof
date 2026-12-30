//! The Settings Library: cards, sheets and lifecycle of installed
//! packages, without GPUI.
//!
//! The Library manages the **presence** of packages: browse, import, export, duplicate,
//! delete, restore. It edits nothing. The usage and settings of an installed item live in
//! Carve (primary action **Customize**, **Edit defaults** of a Module, "Used in" rows), which
//! keeps their draft; lifecycle actions are
//! **immediate**, outside the draft, and say so in their confirmation.
//!
//! | Need | Where |
//! | --- | --- |
//! | Rows of a tab, filtered and grouped (type, then provenance) | [`groups`] |
//! | Square preview of a Theme, traits line, what a layer changes | [`preview`] |
//! | Side-panel sheet of an item | [`sheet`] |
//! | Tab counters, availability of a tab | [`count`], [`availability`] |
//! | Setups: the library, its cards and sheets | [`setups`], [`SetupLibrary`] |
//! | Immediate actions: requests and responses | [`actions`] (via `SettingsModel::package_request`) |
//!
//! Everything here is derived from the model state ([`SettingsModel`]): the Theme library, the
//! Effects catalog received from the core, the installed Modules, the Setups and the configuration.
//! Effects and Modules keep their core JSON shape (`serde_json::Value`): the model reads only the
//! fields the cards need.

pub mod actions;
mod colors;
mod effects;
pub mod modules;
pub mod preview;
mod setups;
mod themes;

use crate::carve::Selection;
use crate::route::{Element, LibraryTab, Route};
use crate::state::SettingsModel;

pub use colors::{LayerFootprint, PreviewColors};
pub(crate) use modules::placed_types;
pub use modules::{InstalledModule, ModuleLibrary};
pub use preview::{LIBRARY_PREVIEW, LayerReach, Status, ThemePreview, ThemeTraits, theme_traits};
pub use setups::{SetupLibrary, remix_text};

/// The quick usage filter of a grid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum UsageFilter {
    #[default]
    All,
    InUse,
    Unused,
}

impl UsageFilter {
    pub const ALL: [UsageFilter; 3] = [Self::All, Self::InUse, Self::Unused];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::InUse => "In use",
            Self::Unused => "Unused",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::InUse => "in-use",
            Self::Unused => "unused",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|filter| filter.id() == id)
    }

    fn keeps(self, state: &CardState) -> bool {
        match self {
            Self::All => true,
            Self::InUse => state.is_in_use(),
            Self::Unused => !state.is_in_use(),
        }
    }
}

/// Search and filter of a grid.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub search: String,
    pub usage: UsageFilter,
}

impl Query {
    pub fn matches_text<'a>(&self, fields: impl IntoIterator<Item = &'a str>) -> bool {
        let needle = self.search.trim().to_lowercase();
        needle.is_empty()
            || fields
                .into_iter()
                .any(|field| field.to_lowercase().contains(&needle))
    }
}

/// The preview drawing of a row.
#[derive(Clone, Debug, PartialEq)]
pub enum Visual {
    /// Thumbnail projected from the real Theme tokens (shell background, Bar, Flyout, Dock).
    /// For a layer, the tokens are those of the active base Theme with the layer applied, and
    /// `layer` says which parts it touches (the rest is dimmed).
    Theme {
        preview: ThemePreview,
        layer: Option<LayerReach>,
    },
    /// Provisional pictogram of an Effect (mockup 4, choice 14), depending on the surfaces it
    /// targets.
    Effect { targets: Vec<String> },
    /// Provisional pictogram of a Module.
    Module { id: String, installed: bool },
    /// A Setup: its look and the sketch of its layout, drawn together. Both come from the analysis
    /// of the Setup and are `None` until the view has asked the core for it; `has_preview` says that
    /// the archive carries a picture of its own.
    Setup {
        has_preview: bool,
        look: Option<ThemePreview>,
        sketch: Option<crate::setup::LayoutSketch>,
        /// What it holds, by name: the card's traits say it, its tooltip lists the names.
        contents: Option<crate::setup_contents::SetupContents>,
    },
}

/// The usage state of a card (active, used in N objects, unused).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CardState {
    /// Active: « Active · base », « Active · layer 2 ».
    Active(String),
    /// Used in N objects.
    UsedIn(usize),
    /// Used in N kinds of popup (the Presentations: Flyouts, Panels, Overlays), not N objects.
    UsedInPopups(usize),
    Unused,
}

impl CardState {
    pub fn label(&self) -> String {
        match self {
            Self::Active(label) => label.clone(),
            Self::UsedIn(1) => "Used in 1 object".to_owned(),
            Self::UsedIn(count) => format!("Used in {count} objects"),
            Self::UsedInPopups(1) => "Used in 1 popup kind".to_owned(),
            Self::UsedInPopups(count) => format!("Used in {count} popup kinds"),
            Self::Unused => "Unused".to_owned(),
        }
    }

    pub fn is_in_use(&self) -> bool {
        !matches!(self, Self::Unused)
    }
}

/// A card label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tag {
    BuiltIn,
    Layer,
    Installed,
}

impl Tag {
    pub fn label(self) -> &'static str {
        match self {
            Self::BuiltIn => "Built in",
            Self::Layer => "Theme layer",
            Self::Installed => "Installed",
        }
    }
}

/// Where an action of the Library leads: nothing here is a page of Settings that
/// edits, the editor is Carve.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Destination {
    /// Carve, on this selection.
    Carve(Selection),
    /// Carve's `Look` on a Theme document: the Theme becomes the base of the composition first (or
    /// a layer is added), so that `Look` edits what the desktop shows.
    Theme(String),
    /// A route, resolved where it lives now: a Library tab or sheet, an object of the desktop.
    Route(Route),
}

impl From<Route> for Destination {
    fn from(route: Route) -> Self {
        Self::Route(route)
    }
}

/// What the body of a row opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Primary {
    /// **Customize**: opens the Theme in `Look`, or the page of the Effect in Carve.
    Customize(Destination),
    /// A Module: its sheet, which says where it is used and leads to its default values.
    Details,
    /// A Setup: **Try on**, a draft of the whole desktop with `Keep` and `Go back`.
    TryOn(String),
}

impl Primary {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Customize(_) => "Customize",
            Self::Details => "Details",
            Self::TryOn(_) => "Try on",
        }
    }

    /// The words of the pencil of a row of `tab`. In Settings (`panel` false) the pencil says where
    /// it leads, `Carve this Theme`; the panel of Carve is already in Carve and keeps `Customize`.
    pub fn edit_words(&self, tab: LibraryTab, panel: bool) -> &'static str {
        match self {
            // A Theme, a layer and an Effect open on their page, from the panel too.
            Self::Customize(_)
                if matches!(
                    tab,
                    LibraryTab::Themes | LibraryTab::Layers | LibraryTab::Effects
                ) =>
            {
                carve_this(tab).unwrap_or("Customize")
            }
            Self::Customize(_) if !panel => carve_this(tab).unwrap_or("Customize"),
            _ => self.label(),
        }
    }
}

/// The words of the button of an Effect that leads to its page.
pub const OPEN_IN_EFFECTS: &str = "Open in Effects";

/// A Theme or a layer opens on the page `Theme`, where it is previewed and chosen: the Library
/// changes nothing of the composition (owner's decision of 6 Dec).
pub const OPEN_IN_THEME: &str = "Open in Theme";

/// The words of a gesture that leaves the Library for Carve to edit the item of `tab`: `Open in
/// Theme` (a Theme or a layer, owner's decision of 6 Dec), `Open in Effects`, `Customize Module`. A
/// Setup is not carved.
pub fn carve_this(tab: LibraryTab) -> Option<&'static str> {
    match tab {
        LibraryTab::Themes | LibraryTab::Layers => Some(OPEN_IN_THEME),
        // An Effect is turned on and set on its page of `Effects` (design review of 5 Dec).
        LibraryTab::Effects => Some(OPEN_IN_EFFECTS),
        LibraryTab::Modules => Some("Customize Module"),
        LibraryTab::Setups => None,
    }
}

/// A Library row (a model "card": the view draws it as a full-width row, square preview,
/// identity, state and actions on a single axis).
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub tab: LibraryTab,
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    /// "by gloof", otherwise nothing.
    pub author: Option<String>,
    /// The line under the name: author and provenance ("by you · created from Gloof"), otherwise
    /// "by <author>".
    pub byline: Option<String>,
    /// The traits line ("Glass · Rounded · Floating Dock", "Changes Dock frame · 1 setting",
    /// "Docks · Status bars"). It also serves as a search target.
    pub traits: Vec<String>,
    /// The description of the preview for assistive technologies (a Theme: its traits, its
    /// tone and its accent).
    pub description: Option<String>,
    pub visual: Visual,
    pub state: CardState,
    pub tags: Vec<Tag>,
    pub primary: Primary,
}

impl Card {
    /// The line under the name on a row of the list. A card that the group `Built into gloof` holds
    /// does not say `by gloof` again; what follows it (`Remix of …`, `the factory Theme`)
    /// stays.
    pub fn row_byline(&self) -> Option<String> {
        let byline = self.byline.as_deref()?;
        if self.author.as_deref() != Some("gloof") {
            return Some(byline.to_owned());
        }
        match byline.strip_prefix("by gloof") {
            Some("") => None,
            Some(rest) => Some(rest.strip_prefix(" · ").unwrap_or(byline).to_owned()),
            None => Some(byline.to_owned()),
        }
    }
}

/// One section per type (the Layers tab has one that says what a layer is): the provenance groups are arranged inside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Section {
    pub title: &'static str,
    pub hint: &'static str,
    /// What the section says when it has no item (and nothing filters the list).
    pub empty: Option<&'static str>,
}

/// A provenance group ("Yours", "Built into gloof", "Imported"…), under its type section
/// if there is one.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub section: Option<Section>,
    pub title: &'static str,
    pub hint: Option<&'static str>,
    pub cards: Vec<Card>,
    /// What the empty group says: it then stays displayed (under the filled groups of its section)
    /// as long as nothing filters the list. Without text, an empty group disappears.
    pub empty: Option<&'static str>,
}

/// What a tab offers for an action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Offer {
    /// The action does not exist for this item: the button is not shown.
    Hidden,
    Enabled,
    /// Shown but refused, with the reason (tooltip and sheet note).
    Blocked(String),
}

impl Offer {
    pub fn is_enabled(&self) -> bool {
        matches!(self, Self::Enabled)
    }

    pub fn is_shown(&self) -> bool {
        !matches!(self, Self::Hidden)
    }
}

/// The lifecycle of a package: everything is immediate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lifecycle {
    pub export: Offer,
    pub duplicate: Offer,
    pub restore: Offer,
    pub delete: Offer,
}

impl Lifecycle {
    pub(crate) fn none() -> Self {
        Self {
            export: Offer::Hidden,
            duplicate: Offer::Hidden,
            restore: Offer::Hidden,
            delete: Offer::Hidden,
        }
    }

    pub fn any_shown(&self) -> bool {
        self.export.is_shown()
            || self.duplicate.is_shown()
            || self.restore.is_shown()
            || self.delete.is_shown()
    }

    /// The one reason the sheet shows under its lifecycle actions: Delete's when it is
    /// blocked, otherwise the first blocked action's, in the order of the buttons.
    pub fn reason(&self) -> Option<&str> {
        [&self.delete, &self.export, &self.duplicate, &self.restore]
            .into_iter()
            .find_map(|offer| match offer {
                Offer::Blocked(reason) => Some(reason.as_str()),
                _ => None,
            })
    }
}

/// The sheet's main action, or the one beside it. The main one leads to the section that
/// owns the item, since the Library edits nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SheetAction {
    /// **Customize**: Carve at the item (a Theme on `Look`, an Effect on its page).
    Customize(Destination),
    /// **Edit defaults**: the defaults of a built-in Module, in Carve.
    EditDefaults(Route),
    /// **Try on**: a Setup becomes a draft of the desktop; the shell previews what is live.
    TryOn { id: String },
}

impl SheetAction {
    pub fn label(&self) -> String {
        match self {
            Self::Customize(_) => "Customize".to_owned(),
            Self::EditDefaults(_) => "Edit defaults".to_owned(),
            Self::TryOn { .. } => "Try on".to_owned(),
        }
    }

    /// The label of the button of the sheet of an item of `tab`: in Settings (`panel` false) what
    /// leads to Carve says so (`Carve this Effect`); the panel of Carve keeps `Customize` and
    /// `Edit defaults`.
    pub fn label_in(&self, tab: LibraryTab, panel: bool) -> String {
        match self {
            // The page of an Effect is in `Effects`, from the panel too.
            Self::Customize(_) if tab == LibraryTab::Effects => OPEN_IN_EFFECTS.to_owned(),
            Self::Customize(_) if matches!(tab, LibraryTab::Themes | LibraryTab::Layers) => {
                OPEN_IN_THEME.to_owned()
            }
            Self::Customize(_) | Self::EditDefaults(_) if !panel => {
                carve_this(tab).map_or_else(|| self.label(), str::to_owned)
            }
            _ => self.label(),
        }
    }

    /// The action opens another page (rather than acting in place).
    pub fn navigates(&self) -> bool {
        matches!(self, Self::Customize(_) | Self::EditDefaults(_))
    }
}

/// A notice that takes the main action's place when there is none to offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SheetNotice {
    pub title: &'static str,
    pub text: &'static str,
}

/// An installed Module is stored but not displayed: nothing to set up yet.
pub const INSTALLED_MODULE_SHEET_NOTICE: SheetNotice = SheetNotice {
    title: "Stored, not displayed yet",
    text: "gloof cannot run installed Modules until the Modules SDK is available.",
};

/// What a « Used in » row points to, for its pictogram.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsageKind {
    /// The Theme composition (a base).
    Composition,
    /// The Theme composition, as a layer.
    Layer,
    /// A document being edited.
    Editor,
    StatusBar,
    Dock,
    NotificationPanel,
    /// A popup surface (Flyouts, Panels, Overlays): where an Effect on the `surfaces` target applies.
    Presentations,
    /// Objects › Module defaults.
    Defaults,
}

/// Where a « Used in » row jumps: a place, and the Module occurrence to select there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsageLink {
    /// « Open Main bar »: the accessible name of the jump.
    pub label: String,
    pub destination: Destination,
    /// The occurrence (zone, index in the draft) the Status bar or Dock page selects.
    pub select: Option<(crate::objects::Zone, usize)>,
}

impl UsageLink {
    pub(crate) fn new(label: impl Into<String>, destination: impl Into<Destination>) -> Self {
        Self {
            label: label.into(),
            destination: destination.into(),
            select: None,
        }
    }
}

/// One row of « Used in »: a place, clickable as a whole when it has a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Usage {
    pub kind: UsageKind,
    /// « Main bar », « Your Theme composition ».
    pub text: String,
    /// « end zone », « layer 2 », « added, not saved yet ».
    pub detail: Option<String>,
    /// The row tells a draft change not saved yet (drawn in `info`).
    pub pending: bool,
    pub link: Option<UsageLink>,
}

impl Usage {
    pub(crate) fn new(kind: UsageKind, text: impl Into<String>) -> Self {
        Self {
            kind,
            text: text.into(),
            detail: None,
            pending: false,
            link: None,
        }
    }

    pub(crate) fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub(crate) fn pending(mut self, detail: impl Into<String>) -> Self {
        self.pending = true;
        self.detail(detail)
    }

    pub(crate) fn link(mut self, link: UsageLink) -> Self {
        self.link = Some(link);
        self
    }
}

/// The « Used in » zone: one row per place, or, when there is none, one sentence and the way to
/// use the item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsedIn {
    pub rows: Vec<Usage>,
    /// « Not placed in any Status bar. »
    pub empty: String,
    /// « Open Status bars ».
    pub empty_link: Option<UsageLink>,
}

/// The side-panel sheet of an item, in the order it is drawn: header (preview, name,
/// role), primary action (or notice), Used in, Details (folded), lifecycle, provenance. An empty
/// area is not drawn. **No editable setting**.
#[derive(Clone, Debug, PartialEq)]
pub struct Sheet {
    pub card: Card,
    /// One line under the name: what the item is for.
    pub role: Option<String>,
    pub primary: Option<SheetAction>,
    /// Beside the main action: Activate, for a base Theme the draft does not use.
    pub secondary: Option<SheetAction>,
    /// In place of a main action there is none to offer (an installed Module).
    pub notice: Option<SheetNotice>,
    /// `None`: the notion does not apply, the zone is not drawn.
    pub used_in: Option<UsedIn>,
    /// Label, value pairs, the identifier last: folded by default.
    pub details: Vec<(String, String)>,
    pub lifecycle: Lifecycle,
    /// « by Mira K. · v2.1.0 · Imported from a file », « Built into gloof · v1.0.0 ».
    pub provenance: String,
}

/// The provenance line: its parts joined by « · », empty ones left out.
pub(crate) fn provenance_line(parts: impl IntoIterator<Item = Option<String>>) -> String {
    parts
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// « Built into gloof », said once, in the provenance line only.
pub(crate) const BUILT_INTO_GLOOF: &str = "Built into gloof";

/// « by Mira K. », or the author as it describes itself (« Nord / gloof adaptation »).
pub(crate) fn by_author(author: &str) -> String {
    if author.contains('/') {
        author.to_owned()
    } else {
        format!("by {author}")
    }
}

/// The role line from a description, or `fallback` when there is none.
pub(crate) fn role_of(description: Option<&str>, fallback: &[String]) -> Option<String> {
    description
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
        .or_else(|| (!fallback.is_empty()).then(|| fallback.join(" · ")))
}

/// A tab may lack a source: the reason is then displayed in place of the grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Availability {
    Ready,
    Unavailable(String),
}

pub fn availability(model: &SettingsModel, tab: LibraryTab) -> Availability {
    match tab {
        LibraryTab::Themes | LibraryTab::Layers => themes::availability(model),
        LibraryTab::Effects => effects::availability(model),
        LibraryTab::Modules => modules::availability(model),
        LibraryTab::Setups => setups::availability(model),
    }
}

/// The number of items in a tab (tab counter).
pub fn count(model: &SettingsModel, tab: LibraryTab) -> usize {
    match tab {
        LibraryTab::Themes | LibraryTab::Layers => themes::count(model, tab),
        LibraryTab::Effects => effects::count(model),
        LibraryTab::Modules => modules::count(model),
        LibraryTab::Setups => setups::count(model),
    }
}

impl Query {
    /// Nothing filters the list: neither search nor usage filter.
    pub fn is_neutral(&self) -> bool {
        self.search.trim().is_empty() && self.usage == UsageFilter::All
    }
}

/// The rows of a tab, filtered by `query` and arranged in groups.
///
/// An empty group disappears, unless it has an empty-state text and nothing filters the list: it
/// then goes under the filled groups of its section ("Yours", empty, under "Built into gloof",
/// the design system's library rule).
pub fn groups(model: &SettingsModel, tab: LibraryTab, query: &Query) -> Vec<Group> {
    let groups = match tab {
        LibraryTab::Themes | LibraryTab::Layers => themes::groups(model, tab, query),
        LibraryTab::Effects => effects::groups(model, query),
        LibraryTab::Modules => modules::groups(model, query),
        LibraryTab::Setups => setups::groups(model, query),
    };
    let neutral = query.is_neutral();
    let kept: Vec<Group> = groups
        .into_iter()
        .map(|mut group| {
            group.cards.retain(|card| query.usage.keeps(&card.state));
            group
        })
        .filter(|group| !group.cards.is_empty() || (neutral && group.empty.is_some()))
        .collect();
    // In each section, the filled groups first, in their order; then the empty ones.
    let mut ordered: Vec<Group> = Vec::with_capacity(kept.len());
    let mut index = 0;
    while index < kept.len() {
        let section = kept[index].section;
        let end = kept[index..]
            .iter()
            .position(|group| group.section != section)
            .map_or(kept.len(), |offset| index + offset);
        let run = &kept[index..end];
        ordered.extend(run.iter().filter(|group| !group.cards.is_empty()).cloned());
        ordered.extend(run.iter().filter(|group| group.cards.is_empty()).cloned());
        index = end;
    }
    ordered
}

/// The sheet of an item, `None` if it no longer exists.
pub fn sheet(model: &SettingsModel, tab: LibraryTab, id: &str) -> Option<Sheet> {
    match tab {
        LibraryTab::Themes | LibraryTab::Layers => themes::sheet(model, id),
        LibraryTab::Effects => effects::sheet(model, id),
        LibraryTab::Modules => modules::sheet(model, id),
        LibraryTab::Setups => setups::sheet(model, id),
    }
}

/// The name of an item, for the breadcrumb and confirmations.
pub fn item_name(model: &SettingsModel, tab: LibraryTab, id: &str) -> Option<String> {
    sheet(model, tab, id).map(|sheet| sheet.card.name)
}

/// The tab that holds an item. The old routes named a layer under `themes` (`library/themes/<layer>`,
/// before the Library had a `Layers` tab): they lead to the tab the item lives in now. Any
/// other pair is returned as it is.
pub fn tab_of_item(model: &SettingsModel, tab: LibraryTab, id: &str) -> LibraryTab {
    if tab != LibraryTab::Themes {
        return tab;
    }
    match model.library().and_then(|library| library.theme(id)) {
        Some(theme) if theme.is_layer() => LibraryTab::Layers,
        _ => tab,
    }
}

/// A route of the Library as it is read today: the sheet of a layer opens on the `Layers` tab, even
/// when the route is an old one that names the `Themes` tab. Any other route is returned as it is.
pub fn canonical_route(model: &SettingsModel, route: Route) -> Route {
    let Element::Library {
        tab,
        item: Some(id),
    } = route.element()
    else {
        return route;
    };
    let canonical = tab_of_item(model, *tab, id);
    if canonical == *tab {
        return route;
    }
    let (node, usage) = (route.node().map(str::to_owned), route.usage());
    let mut moved = item_route(canonical, id);
    if let Some(node) = node {
        moved = moved.with_node(node);
    }
    if let Some(usage) = usage {
        moved = moved.with_usage(usage);
    }
    moved
}

/// The route of an item's sheet (`item` of the Library route).
pub fn item_route(tab: LibraryTab, id: &str) -> Route {
    Route::new(Element::Library {
        tab,
        item: Some(id.to_owned()),
    })
}

/// The route of a tab, without a sheet.
pub fn tab_route(tab: LibraryTab) -> Route {
    Route::new(Element::Library { tab, item: None })
}

/// The route of a tab with its usage filter set: Home's cards lead to `In use` of their object.
pub fn tab_route_filtered(tab: LibraryTab, usage: UsageFilter) -> Route {
    tab_route(tab).with_usage(usage)
}

/// "Main dock, Side dock", for lists in messages.
pub(crate) fn join_names(names: &[String]) -> String {
    names.join(", ")
}

/// The traits line of an Effect or a Module: the surfaces it targets, without duplicates
/// ("Docks", "Status bars").
pub(crate) fn surfaces_of(kinds: &[String]) -> Vec<String> {
    let mut labels: Vec<String> = Vec::new();
    for kind in kinds {
        let label = surface_label(kind).to_owned();
        if !labels.contains(&label) {
            labels.push(label);
        }
    }
    labels
}

/// The surfaces a package targets: "Status bars · Docks".
pub(crate) fn surface_label(kind: &str) -> &'static str {
    match kind {
        "bar" => "Bars",
        "dock" => "Docks",
        "notification_panel" => "Notification panel",
        "surfaces" => "Flyouts · Panels · Overlays",
        _ => "Other",
    }
}
