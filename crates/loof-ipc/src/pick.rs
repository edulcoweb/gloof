//! IPC contract of Pick: Settings asks the shell which part of the desktop lies under
//! the pointer, and the shell draws the outlines the editor asks for.
//!
//! **Additive** (one topic, fifteen methods) → **no bump** of
//! [`PROTOCOL_VERSION`](crate::PROTOCOL_VERSION). Every later field has a serde default and is
//! skipped when empty, so a payload of the spike reads back unchanged and one without the new
//! fields is still understood.
//!
//! - Settings → core: [`method::START`], [`method::END`], [`method::SHOW`], [`method::SWEEP`],
//!   [`method::QUIET`], [`method::LAYER`], [`method::FOCUS`], [`method::WALKED`], [`method::VEIL`],
//!   [`method::RELEASE`], [`method::SAMPLE`]. The core relays each as a [`TOPIC_PICK`] event to
//!   every Bar, Dock and Popup connection.
//! - Host → core: [`method::HOVER`], [`method::SELECT`], [`method::DROP`], [`method::PLACED`],
//!   [`method::EDGE_PLACED`], [`method::CANCEL`], [`method::WALK`], [`method::SAMPLED`]. The core
//!   relays each as a [`TOPIC_PICK`] event to the Settings connection.
//!
//! The connection of a surface keeps its events in the order they were sent: an event of Pick never
//! replaces another one (a later `show` or `layer` replaces only the one just before it, when that
//! one is of the same action and nothing came between them).
//!
//! A [`Chain`] lists the registry nodes under the pointer, narrowest first
//! (`dock.items[firefox]` › `dock.items` › `dock[main-dock]`).

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Topic of the Pick stream, in both directions.
pub const TOPIC_PICK: &str = "pick";

pub mod method {
    /// Settings starts Pick: the shell outlines the part under the pointer and takes the clicks.
    /// `{ accent? }`, see [`super::PickEvent::Start`].
    pub const START: &str = "settings.pick.start";
    /// Settings ends Pick (Esc, the editor closes): the shell gives the clicks back.
    pub const END: &str = "settings.pick.end";
    /// Settings asks for outlines: `{ selection?, scope, targets, hot? }`, see
    /// [`super::PickEvent::Show`].
    pub const SHOW: &str = "settings.pick.show";
    /// Settings asks for the sweep that welcomes Carve on the desktop: `{ accent?, calling?,
    /// outline? }`, see [`super::PickEvent::Sweep`].
    pub const SWEEP: &str = "settings.pick.sweep";
    /// Settings shows or hides the quiet outline of the objects Carve edits (`Compare`, `H`, leaving
    /// Carve): `{ visible }`, see [`super::PickEvent::Quiet`].
    pub const QUIET: &str = "settings.pick.quiet";
    /// Settings says which Dock or Status bar Carve has selected, to bring it out on the desktop:
    /// `{ target? }`, see [`super::PickEvent::Focus`].
    pub const FOCUS: &str = "settings.pick.focus";
    /// Settings asks for the layer of the desktop: the places of an object being placed and the
    /// footprints of the new objects of the draft: `{ name, places, drafts, hot?, under?, accent?,
    /// info?, danger? }`, see [`super::PickEvent::Layer`].
    pub const LAYER: &str = "settings.pick.layer";
    /// The host tells what lies under the pointer, each time it changes: `{ surface, chain }`.
    pub const HOVER: &str = "pick.hover";
    /// The host tells what was clicked: `{ surface, chain }`.
    pub const SELECT: &str = "pick.select";
    /// The host tells that a module was dropped: `{ surface, from, to?, to_surface?, outside, standby }`, see
    /// [`super::PickEvent::Drop`].
    pub const DROP: &str = "pick.drop";
    /// The host tells that a zone was clicked while Settings carries something to place: `{ surface,
    /// to }`, see [`super::PickEvent::Placed`].
    pub const PLACED: &str = "pick.placed";
    /// The host tells that a free place of the layer was clicked: `{ kind, monitor, edge }`, see
    /// [`super::PickEvent::EdgePlaced`].
    pub const EDGE_PLACED: &str = "pick.edge_placed";
    /// The host tells that the user cancelled a placement on the layer (a right click): `{}`, see
    /// [`super::PickEvent::Cancel`].
    pub const CANCEL: &str = "pick.cancel";
    /// The host tells that the wheel went one step along the chain under the pointer: `{ surface,
    /// chain, narrower }`, see [`super::PickEvent::Walk`].
    pub const WALK: &str = "pick.walk";
    /// Settings tells which level of that chain the pointer now stands on, to outline and name:
    /// `{ surface, chain, target, label }`, see [`super::PickEvent::Walked`].
    pub const WALKED: &str = "settings.pick.walked";
    /// Settings dims what is not the shell while Pick is on: `{ visible, colour? }`, see
    /// [`super::PickEvent::Veil`].
    pub const VEIL: &str = "settings.pick.veil";
    /// Settings lets go of a module it carries from its tray: `{}`, see
    /// [`super::PickEvent::Release`].
    pub const RELEASE: &str = "settings.pick.release";
    /// Settings asks the shell to hold a sample of what hides open while its page is open:
    /// `{ kind?, width?, release? }`, see [`super::PickEvent::Sample`].
    pub const SAMPLE: &str = "settings.pick.sample";
    /// The host tells whether it can show a sample of that kind: `{ kind, available }`, see
    /// [`super::PickEvent::Sampled`].
    pub const SAMPLED: &str = "pick.sampled";
}

/// What a page of the editor holds open on the desktop while it is open: a popup of the
/// `Popups` page, on the surface its part edits, or the Launcher of its page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SampleKind {
    /// A real Flyout of a module of the desktop (the calendar of the clock, the volume…).
    Flyout,
    /// A real Panel of a module of the desktop (the notifications).
    Panel,
    /// A real Overlay of a module of the desktop (the notifications), shown smaller than the screen
    /// it would cover.
    Overlay,
    /// The Launcher, as a card on the desktop.
    Launcher,
}

/// Narrowest and widest Launcher card a `Sample` may ask for, in logical pixels.
pub const SAMPLE_WIDTH: std::ops::RangeInclusive<u32> = 200..=4096;

/// Longest `accent` accepted: `#rrggbbaa`.
pub const MAX_ACCENT_LEN: usize = 9;

/// Most links in the chain of a drop: a desktop is a handful of nodes deep.
pub const MAX_DROP_CHAIN: usize = 32;

/// Longest text of a drop (surface, node, instance), in bytes.
pub const MAX_DROP_TEXT: usize = 512;

/// Highest insertion index of a drop: a zone never holds that many modules.
pub const MAX_DROP_INDEX: usize = 4096;

/// Most objects Carve edits at once, as listed by `Sweep { outline }`: a desktop has a handful of
/// Bars and Docks.
pub const MAX_OUTLINE: usize = 32;

/// Most places, and most footprints of drafts, of one `Layer`: a handful of screens, four edges each.
pub const MAX_PLACES: usize = 32;

/// Longest label of a place, in bytes (`Screen 2 · Bottom · main-dock`).
pub const MAX_PLACE_LABEL: usize = 128;

/// Largest thickness or inset of a place, in logical pixels: far more than any screen.
pub const MAX_PLACE_EXTENT: f32 = 16_384.;

/// How far from an object, in logical pixels, a pointer carrying a module still opens its zones and
/// can place it ([`PickEvent::Show`]): the prototype's margin, 44 px, the size of a touch target.
pub const PLACE_REACH: f32 = 44.;

/// Most module types a `Show` says the objects for (`accepts`): a catalog is a few dozen.
pub const MAX_ACCEPTS: usize = 64;

/// Most zones of one module type in `accepts`: three a Status bar or a Dock, a handful of them.
pub const MAX_ACCEPT_TARGETS: usize = 3 * MAX_OUTLINE;

/// A side of a screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Top,
    Bottom,
    Left,
    Right,
}

/// An edge of a screen, as the footprint of the object that would sit there (`kind`: `dock` or
/// `bar`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub kind: String,
    /// The `monitor` value of the object it would be: `primary`, or the target of the core.
    pub monitor: String,
    pub edge: Side,
    /// How far it reaches from the edge, in logical pixels of its screen.
    pub thickness: f32,
    /// Along a side, the room left at its two ends by the bands the Status bars and Docks above
    /// and below reserve, in logical pixels. A place on the top or the bottom spans the screen.
    #[serde(default, skip_serializing_if = "is_unset")]
    pub insets: [f32; 2],
    /// What the layer says of it: `Bottom`, `Screen 2 · Bottom`, and the object that stands there
    /// when `taken` (`Bottom · main-dock`).
    pub label: String,
    /// An object already stands on this edge: the layer refuses it (the new one would stack, which
    /// the shell cannot do).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub taken: bool,
}

fn is_unset(insets: &[f32; 2]) -> bool {
    *insets == [0., 0.]
}

impl Place {
    /// Whether the texts are short and the sizes plausible.
    fn is_bounded(&self) -> bool {
        let extent = |value: f32| value.is_finite() && (0. ..=MAX_PLACE_EXTENT).contains(&value);
        self.kind.len() <= MAX_DROP_TEXT
            && self.monitor.len() <= MAX_DROP_TEXT
            && self.label.len() <= MAX_PLACE_LABEL
            && extent(self.thickness)
            && self.thickness > 0.
            && self.insets.into_iter().all(extent)
    }
}

/// Whether `accent` is a colour the shell may draw with: `#rrggbb` or `#rrggbbaa`, nothing else.
/// The accent is the Theme's own `primary` colour, resolved by Settings; the shell never parses
/// anything freer than this.
pub fn is_valid_accent(accent: &str) -> bool {
    matches!(accent.len(), 7 | MAX_ACCENT_LEN)
        && accent.starts_with('#')
        && accent[1..].bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// A point of the virtual desktop in physical pixels, the form of the `anchor` of
/// [`system::OpenSettings`](crate::system::OpenSettings): `{ x, y }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

impl Point {
    /// Whether both coordinates are within [`system::MAX_COORDINATE`](crate::system::MAX_COORDINATE).
    pub fn is_valid(self) -> bool {
        let range = -crate::system::MAX_COORDINATE..=crate::system::MAX_COORDINATE;
        range.contains(&self.x) && range.contains(&self.y)
    }
}

/// One registry node under the pointer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Link {
    /// A `node` id of the registry (`dock.items`, `modules.cpu.chip`).
    pub node: String,
    /// Which one, when the node has several on the desktop: an item key, a module slot, a Dock
    /// name. `None` for the node as a whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance: Option<String>,
    /// Where it is on screen, in logical pixels: `[x, y, width, height]`. `None` for a node with no
    /// box of its own (`dock.items` as a whole).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<[f32; 4]>,
}

/// The nodes under a point, narrowest first.
pub type Chain = Vec<Link>;

/// A node to outline, everywhere it appears (`instance: None`) or in one place.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Target {
    pub node: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance: Option<String>,
}

/// Where a dragged module landed: a drop zone (`bar.start`, a Dock) and the place among the
/// modules it holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DropTarget {
    /// The `node` of the zone, as in [`Target`].
    pub node: String,
    /// Which one, when the node has several on the desktop (a Bar or a Dock name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance: Option<String>,
    /// Insertion index among the modules of that zone, `0` first. The shell counts the modules it
    /// draws; Settings refuses an index its draft no longer has.
    pub index: usize,
}

impl DropTarget {
    /// Whether the texts are short and the index plausible.
    fn is_bounded(&self) -> bool {
        let short = |text: &str| text.len() <= MAX_DROP_TEXT;
        short(&self.node)
            && self.instance.as_deref().is_none_or(short)
            && self.index <= MAX_DROP_INDEX
    }
}

/// The zones of the objects that take a module type, for a module dragged from one object to
/// another: where it may be let go besides its own object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Accepts {
    /// The module type as the registry names it in the nodes of the desktop (`tray` for the
    /// `systray` of the configuration, `cpu`): what the shell reads from `modules.cpu.chip`.
    pub module: String,
    /// The zones of every object that takes it (`bar.start` of `main-bar`, `dock.end` of `main-dock`),
    /// the object it comes from included: the shell leaves that one out, it has its own drag.
    pub targets: Vec<Target>,
}

impl Accepts {
    /// Whether the texts are short and the list plausible.
    fn is_bounded(&self) -> bool {
        let short = |text: &str| text.len() <= MAX_DROP_TEXT;
        short(&self.module)
            && self.targets.len() <= MAX_ACCEPT_TARGETS
            && self
                .targets
                .iter()
                .all(|target| short(&target.node) && target.instance.as_deref().is_none_or(short))
    }
}

/// Payload of the [`TOPIC_PICK`] topic. Discriminated by `action`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum PickEvent {
    /// Core → host: Pick is on. `accent` is the colour of the outlines, `#rrggbb` or `#rrggbbaa`
    /// ([`is_valid_accent`]), taken from the Theme so that they read on it; without it the shell
    /// keeps its own.
    Start {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        accent: Option<String>,
    },
    /// Core → host: Pick is off; the outlines go.
    End,
    /// Core → host: the outlines the editor asks for, each list replacing the previous one.
    /// `selection` is drawn 2 px, `scope` dashed (the places a value applies), and
    /// `targets` as the drop zones of a placement. `hot` is the one of them the pointer is over
    /// during a drag; it is drawn apart.
    ///
    /// `carry` is the name of what Settings asks the user to place (`Battery`): while it is set the
    /// shell takes no drag and no select, shows the zone of `targets` under the pointer filled, the
    /// caret where the carried thing would go, and tells a click on a zone as [`Self::Placed`]. `hot`
    /// is then the zone the keyboard stands on, lit until the pointer moves.
    ///
    /// A carry reads the pointer from the system, once for the whole shell, not from the events of the
    /// windows. Far from every object that takes the carried thing, the Popup connection's layer (see
    /// [`Self::Layer`]) follows the pointer with a ghost named `carry` and outlines those objects (the
    /// owners of `targets`), lit nowhere else; within [`PLACE_REACH`] logical pixels of one, its zones open
    /// in `info` with a caret at the exact place, and a click there is told as [`Self::Placed`], from
    /// the window of the object or, in the margin around it, from the layer. `info` is the colour of
    /// all of it (`#rrggbb` or `#rrggbbaa`, [`is_valid_accent`]); without it the shell keeps the
    /// accent of `Start`.
    ///
    /// `fresh` is a module that has just been placed: its outline plays once (560 ms) when it first
    /// appears on the desktop, whether Pick is still on or not, and a later `Show` that names no
    /// `fresh` leaves the one playing be.
    ///
    /// `accepts` tells, for each module type of the draft, the zones of the objects that take
    /// it. A module dragged out of its object is aimed like a carried one at those of the other
    /// objects: they are outlined, and within [`PLACE_REACH`] of one its zones open; an object that is
    /// not listed for the type has neither. The list replaces the previous one; the shell asks nothing.
    Show {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selection: Option<Target>,
        #[serde(default)]
        scope: Vec<Target>,
        #[serde(default)]
        targets: Vec<Target>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hot: Option<Target>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        carry: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        info: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fresh: Option<Target>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        accepts: Vec<Accepts>,
    },
    /// Core → host: Carve opened on the desktop. Every Status bar and Dock (never a module) draws
    /// its outline once, in a sweep from the start of the desktop to its end, the screen of
    /// `calling` first, in `accent` (as for `Start`); the stroke then hands over to the quiet
    /// outline, which stays around the objects of `outline` until [`Self::Quiet`] hides it. The
    /// sweep plays once, lasts at most 300 ms, and draws no stroke under reduced motion (the quiet
    /// outline then shows at once); the shell times it, not Settings.
    Sweep {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        accent: Option<String>,
        /// Where the gesture began, in physical pixels of the virtual desktop (the `anchor` of
        /// `system.open_settings`): its screen is swept first. Without it, the screens are swept
        /// from the left.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        calling: Option<Point>,
        /// The objects Carve edits: a `bar` or a `dock` node, `instance` the surface name (any
        /// when `None`). They keep the quiet outline; empty, none does.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        outline: Vec<Target>,
    },
    /// Core → host: shows or hides the quiet outline the last `Sweep` set (`Compare` held, `H`:
    /// hidden; released, back: shown). Leaving Carve hides it too, and so does a Settings that
    /// closes. A show without a `Sweep` before it draws nothing.
    Quiet { visible: bool },
    /// Core → host: the object Carve has selected. `target` is a `bar` or a `dock` node and
    /// `instance` the surface name (any, when `None`, which brings out nothing: a type is not an
    /// object); without a `target` nothing is selected. The shell then **brings it out** on the
    /// desktop, Pick on or not, until a later `Focus` says otherwise, [`Self::Quiet`] hides it
    /// (`Compare` held, `H`, leaving Carve) or the Settings connection closes: a Dock that auto-hides
    /// stays out, a Dock with no module shows its footprint, and the object is marked by four neutral
    /// corners with a tag of its name (no accent, nothing that draws itself; the trace
    /// in the accent is Pick's). `accent` (`#rrggbb` or `#rrggbbaa`, [`is_valid_accent`]) is still
    /// checked and no longer read. It takes none of the clicks of the surface. The list never holds
    /// more than one object; the last `Focus` replaces the one before.
    ///
    /// `also` names the other Docks the page changes too (`All docks`): each one that
    /// auto-hides stays out as well, unmarked. `release` lets go of what is held out while the object
    /// stays marked (`Hidden as usual`): the Docks then hide as they would. Both absent, the event
    /// reads as before.
    ///
    /// `strip` (owner's review of 23 Nov) asks the shell to wash the strip of screen the object
    /// reserves: Settings sets it on the page of a Dock or of a Bar while the user works in
    /// its `Position` or `Visibility`; the shell only draws it, for either. Absent (an older
    /// Settings), no strip is washed; an older shell ignores it.
    Focus {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<Target>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        accent: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        also: Vec<Target>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        release: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        strip: bool,
    },
    /// Core → host: while Pick is on, everything that is not the shell is dimmed by a veil of
    /// `colour` (`#rrggbbaa`, [`is_valid_accent`]), beneath the Bars and the Docks, on every screen.
    /// `visible: false`, [`Self::End`] or a lost link take it away; a placement of a new object on
    /// an edge shows no veil.
    Veil {
        visible: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        colour: Option<String>,
    },
    /// Core → host: the button that carries a module (a `Show` with `carry`) was let go,
    /// outside the shell's windows, which never heard the press: the module lands where the pointer
    /// stands now, told as [`Self::Placed`], or, within reach of no zone, the carry is cancelled,
    /// told as [`Self::Cancel`]. Without a carry it does nothing.
    Release,
    /// Core → host: the Settings connection opened (`open`) or closed. While it is open the
    /// shell keeps the windows of the veil of `Select on desktop` ready, hidden, so that the first
    /// `Select on desktop` shows the veil at once; once it closes they go after a while. Never a
    /// command of Settings: the core alone tells it.
    Editor { open: bool },
    /// Core → host: while the page of something that hides is open, the shell holds a
    /// sample of it open so that its look is seen while it is edited: a real popup of `kind`
    /// (`Flyout`, `Panel`) of a module of a Bar, or the Launcher (`width`: its card, as the draft
    /// says). It opens without taking the foreground nor the keyboard, does not close on a lost
    /// activation or a click elsewhere, and gives way to a popup the user opens, coming back when
    /// that one closes. `release` (`Hidden as usual`) closes it and only asks whether it could be
    /// shown. Without a `kind`, nothing is held; a Settings that closes and a lost link let go too.
    /// Each one is answered by a [`Self::Sampled`].
    Sample {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<SampleKind>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<u32>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        release: bool,
    },
    /// Core → Settings: whether the shell can show a sample of `kind` (a module of a Bar
    /// opens a popup of that kind; the Launcher always can): the page shows its eye only then.
    Sampled { kind: SampleKind, available: bool },
    /// Core → Settings: what lies under the pointer on `surface`. An empty `chain` is the pointer
    /// leaving every box of the window.
    Hover { surface: String, chain: Chain },
    /// Core → Settings: what was clicked on `surface`.
    Select { surface: String, chain: Chain },
    /// Core → Settings: the user dropped a module that was dragged from `from` (its chain on
    /// `surface`). `to` is where it landed on a zone; `standby` tells that it was let go on the
    /// Standby tile, which asks to put it in standby, and `outside` that it was let go on the Remove
    /// tile (the name is the spike's), which asks to remove it. A drop is exactly one of the three;
    /// a drag that ends on none of them is cancelled and never sent.
    ///
    /// `to_surface` is the object the zone `to` belongs to when it is not `surface`: the module
    /// was let go on another Status bar or Dock. Absent, the zone is `surface`'s own (the drop of a
    /// shell that predates it reads back unchanged).
    Drop {
        surface: String,
        from: Chain,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<DropTarget>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to_surface: Option<String>,
        #[serde(default)]
        outside: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        standby: bool,
    },
    /// Core → Settings: while a `Show` carries something, the user clicked a zone of its `targets`
    /// on `surface`. `to.index` counts the modules of the configuration, those in standby
    /// included, as for a [`Self::Drop`]. A click anywhere else is not told.
    Placed { surface: String, to: DropTarget },
    /// Core → host: the layer of the desktop, which replaces the previous one. The shell keeps one
    /// transparent window a screen, opened once and shown only while there is something to say.
    ///
    /// `places` are the edges a new object (`name`: `Dock`, `Status bar`) could be put on, the
    /// `taken` ones included. While there are some, the layer takes the clicks and follows the
    /// pointer with a ghost of `name`; within reach of a place it takes that place's footprint, in the
    /// colour of `info` when it is free and of `danger` when it is `taken`. A click on a free place is
    /// told as [`Self::EdgePlaced`] and one on a taken place, or in the void, does nothing; a right
    /// click is told as [`Self::Cancel`]. `hot` is the place the keyboard stands on (an index of
    /// `places`); it is the one lit until the pointer moves.
    ///
    /// `drafts` are the footprints of the new objects of the draft (Save has not made them real),
    /// dashed in the `accent` and marked `◆ New`. With no `places` the layer lets every click through.
    /// Both lists empty: nothing to say, the windows are hidden.
    ///
    /// `under` is the handle of the editor's window: the layer stays just beneath it, so that it
    /// never covers it, and is not shown while it is unknown. The colours are `#rrggbb` or
    /// `#rrggbbaa` ([`is_valid_accent`]); without them the shell keeps its own. [`Self::End`] ends the
    /// placement (the `places` go) but keeps the `drafts`; a Settings that closes sends an empty
    /// layer.
    Layer {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        name: String,
        #[serde(default)]
        places: Vec<Place>,
        #[serde(default)]
        drafts: Vec<Place>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hot: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        under: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        accent: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        info: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        danger: Option<String>,
    },
    /// Core → Settings: the user clicked a free place of the layer: the object of `kind` goes on
    /// `edge` of the screen `monitor`.
    EdgePlaced {
        kind: String,
        monitor: String,
        edge: Side,
    },
    /// Core → Settings: the user cancelled the placement on the layer (a right click). Nothing was
    /// written. `Esc` and `Cancel` are heard by the editor itself.
    Cancel,
    /// Core → Settings: the wheel went one step along the `chain` under the pointer on
    /// `surface`, `narrower` toward the child (wheel up), else toward the parent. The shell takes the
    /// wheel from whatever lies under the pointer while Pick is on and nothing is dragged or placed;
    /// Settings keeps the level reached, which only it can bound (it alone knows which links of the
    /// chain mean something to the editor), and answers with [`Self::Walked`] when it moved. A step is
    /// a delta: a `walk` queued behind another one that has not been read yet takes its place.
    Walk {
        surface: String,
        chain: Chain,
        #[serde(default)]
        narrower: bool,
    },
    /// Core → host: the level of `chain` the user has walked to. While the pointer stays
    /// on that same `chain` of `surface`, the hover outlines `target` (the place the level stands for,
    /// as a click on it would outline it) and its pill says `label`, the thread from the widest level
    /// down to this one (`Dock › Applications › Indicators › Open window`). A `walked` for a chain
    /// the pointer has left is ignored.
    Walked {
        surface: String,
        chain: Chain,
        target: Target,
        label: String,
    },
}

/// Whether a chain is short and its texts are: a desktop is a handful of nodes deep.
fn chain_is_bounded(chain: &[Link]) -> bool {
    let short = |text: &str| text.len() <= MAX_DROP_TEXT;
    chain.len() <= MAX_DROP_CHAIN
        && chain
            .iter()
            .all(|link| short(&link.node) && link.instance.as_deref().is_none_or(short))
}

impl PickEvent {
    /// Serializes into the `payload` of a [`ToUi::Event`](crate::ToUi::Event) or the `params` of a
    /// command.
    pub fn to_payload(&self) -> Value {
        serde_json::to_value(self).expect("PickEvent is always serializable")
    }

    /// Rebuilds from a received `payload` (`Err` on an unknown shape or an out-of-bounds value,
    /// never a panic).
    pub fn from_payload(payload: &Value) -> Result<Self, serde_json::Error> {
        let event: Self = serde_json::from_value(payload.clone())?;
        event.validate().map_err(serde::de::Error::custom)?;
        Ok(event)
    }

    /// The bounds of the parts the shell or Settings acts on: an accent is a colour, a drop is
    /// short and lands in a zone with a plausible index.
    fn validate(&self) -> Result<(), &'static str> {
        match self {
            Self::Start { accent } => match accent {
                Some(accent) if !is_valid_accent(accent) => {
                    Err("accent must be #rrggbb or #rrggbbaa")
                }
                _ => Ok(()),
            },
            Self::Sweep {
                accent,
                calling,
                outline,
            } => {
                let short = |text: &str| text.len() <= MAX_DROP_TEXT;
                if accent
                    .as_deref()
                    .is_some_and(|accent| !is_valid_accent(accent))
                {
                    Err("accent must be #rrggbb or #rrggbbaa")
                } else if calling.is_some_and(|calling| !calling.is_valid()) {
                    Err("calling must be physical pixels of the virtual desktop")
                } else if outline.len() > MAX_OUTLINE
                    || !outline.iter().all(|target| {
                        short(&target.node) && target.instance.as_deref().is_none_or(short)
                    })
                {
                    Err("outline is out of bounds")
                } else {
                    Ok(())
                }
            }
            Self::Show {
                carry,
                info,
                fresh,
                accepts,
                ..
            } => {
                let short = |text: &str| text.len() <= MAX_DROP_TEXT;
                if carry.as_deref().is_some_and(|name| !short(name)) {
                    Err("carry is out of bounds")
                } else if accepts.len() > MAX_ACCEPTS || !accepts.iter().all(Accepts::is_bounded) {
                    Err("accepts is out of bounds")
                } else if info.as_deref().is_some_and(|info| !is_valid_accent(info)) {
                    Err("info must be #rrggbb or #rrggbbaa")
                } else if fresh.as_ref().is_some_and(|fresh| {
                    !short(&fresh.node) || !fresh.instance.as_deref().is_none_or(short)
                }) {
                    Err("fresh is out of bounds")
                } else {
                    Ok(())
                }
            }
            Self::Focus {
                target,
                accent,
                also,
                ..
            } => {
                let short = |text: &str| text.len() <= MAX_DROP_TEXT;
                let object = |target: &Target| {
                    short(&target.node)
                        && target.instance.as_deref().is_none_or(short)
                        && matches!(target.node.as_str(), "bar" | "dock")
                };
                if target.as_ref().is_some_and(|target| !object(target)) {
                    Err("focus names a bar or a dock")
                } else if also.len() > MAX_OUTLINE || !also.iter().all(object) {
                    Err("also names bars or docks")
                } else if accent
                    .as_deref()
                    .is_some_and(|accent| !is_valid_accent(accent))
                {
                    Err("accent must be #rrggbb or #rrggbbaa")
                } else {
                    Ok(())
                }
            }
            Self::Walk { surface, chain, .. } => {
                if surface.len() > MAX_DROP_TEXT || !chain_is_bounded(chain) {
                    Err("walk is out of bounds")
                } else {
                    Ok(())
                }
            }
            Self::Walked {
                surface,
                chain,
                target,
                label,
            } => {
                let short = |text: &str| text.len() <= MAX_DROP_TEXT;
                if !short(surface)
                    || !short(label)
                    || !chain_is_bounded(chain)
                    || !short(&target.node)
                    || !target.instance.as_deref().is_none_or(short)
                {
                    Err("walked is out of bounds")
                } else {
                    Ok(())
                }
            }
            Self::Placed { surface, to } => {
                if surface.len() > MAX_DROP_TEXT || !to.is_bounded() {
                    Err("placed is out of bounds")
                } else {
                    Ok(())
                }
            }
            Self::Layer {
                name,
                places,
                drafts,
                hot,
                under,
                accent,
                info,
                danger,
            } => {
                let colours = [accent, info, danger];
                if name.len() > MAX_DROP_TEXT
                    || places.len() > MAX_PLACES
                    || drafts.len() > MAX_PLACES
                    || !places.iter().chain(drafts).all(Place::is_bounded)
                    || hot.is_some_and(|hot| hot >= places.len())
                    || under.is_some_and(|under| under <= 0)
                {
                    Err("layer is out of bounds")
                } else if colours
                    .into_iter()
                    .flatten()
                    .any(|colour| !is_valid_accent(colour))
                {
                    Err("colours must be #rrggbb or #rrggbbaa")
                } else {
                    Ok(())
                }
            }
            Self::EdgePlaced { kind, monitor, .. } => {
                if kind.len() > MAX_DROP_TEXT || monitor.len() > MAX_DROP_TEXT {
                    Err("edge_placed is out of bounds")
                } else {
                    Ok(())
                }
            }
            Self::Drop {
                surface,
                from,
                to,
                to_surface,
                outside,
                standby,
            } => {
                let short = |text: &str| text.len() <= MAX_DROP_TEXT;
                let chain_ok = chain_is_bounded(from);
                let to_ok = to.as_ref().is_none_or(DropTarget::is_bounded);
                let to_surface_ok = to_surface.as_deref().is_none_or(short);
                if !short(surface) || !chain_ok || !to_ok || !to_surface_ok {
                    Err("drop is out of bounds")
                } else if to_surface.is_some() && to.is_none() {
                    Err("a drop names another object only with the zone it landed on")
                } else if usize::from(to.is_some()) + usize::from(*outside) + usize::from(*standby)
                    != 1
                {
                    Err("a drop is on a zone, in standby or outside: exactly one")
                } else {
                    Ok(())
                }
            }
            Self::Veil { colour, .. } => match colour {
                Some(colour) if !is_valid_accent(colour) => {
                    Err("colour must be #rrggbb or #rrggbbaa")
                }
                _ => Ok(()),
            },
            Self::Sample { kind, width, .. } => match (kind, width) {
                (_, Some(width)) if !SAMPLE_WIDTH.contains(width) => Err("width is out of bounds"),
                (Some(SampleKind::Launcher) | None, _) | (_, None) => Ok(()),
                _ => Err("only the Launcher has a width"),
            },
            _ => Ok(()),
        }
    }

    /// The event the core relays for a command of Settings or of the host, `None` for any other
    /// method. `params` of every method but `settings.pick.end` are the fields of the matching
    /// variant.
    pub fn from_command(method: &str, params: &Value) -> Option<Result<Self, serde_json::Error>> {
        let action = match method {
            method::START => "start",
            method::END => "end",
            method::SHOW => "show",
            method::SWEEP => "sweep",
            method::QUIET => "quiet",
            method::FOCUS => "focus",
            method::WALK => "walk",
            method::WALKED => "walked",
            method::HOVER => "hover",
            method::SELECT => "select",
            method::DROP => "drop",
            method::PLACED => "placed",
            method::LAYER => "layer",
            method::EDGE_PLACED => "edge_placed",
            method::CANCEL => "cancel",
            method::VEIL => "veil",
            method::RELEASE => "release",
            method::SAMPLE => "sample",
            method::SAMPLED => "sampled",
            _ => return None,
        };
        let mut payload = match params {
            Value::Object(fields) => fields.clone(),
            _ => serde_json::Map::new(),
        };
        payload.insert("action".into(), Value::from(action));
        Some(Self::from_payload(&Value::Object(payload)))
    }

    /// Whether the core relays it to Settings (`hover`, `select`, `drop`, `placed`, `edge_placed`,
    /// `cancel`, `walk`) rather than to the shell.
    pub fn for_settings(&self) -> bool {
        matches!(
            self,
            Self::Hover { .. }
                | Self::Select { .. }
                | Self::Walk { .. }
                | Self::Drop { .. }
                | Self::Placed { .. }
                | Self::EdgePlaced { .. }
                | Self::Cancel
                | Self::Sampled { .. }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ToUi;

    fn chain() -> Chain {
        vec![
            Link {
                node: "dock.items".into(),
                instance: Some("firefox".into()),
                bounds: Some([800., 1020., 48., 48.]),
            },
            Link {
                node: "dock.items".into(),
                instance: None,
                bounds: None,
            },
            Link {
                node: "dock".into(),
                instance: Some("main-dock".into()),
                bounds: Some([600., 1010., 720., 68.]),
            },
        ]
    }

    #[test]
    fn a_select_roundtrips_in_its_envelope() {
        let event = PickEvent::Select {
            surface: "main-dock".into(),
            chain: chain(),
        };
        let message = ToUi::event(TOPIC_PICK, 1, event.to_payload());
        let back: ToUi = serde_json::from_str(&serde_json::to_string(&message).unwrap()).unwrap();
        let ToUi::Event { topic, payload, .. } = back else {
            panic!("expected an event");
        };
        assert_eq!(topic, "pick");
        assert_eq!(PickEvent::from_payload(&payload).unwrap(), event);
    }

    #[test]
    fn each_method_becomes_the_event_the_core_relays() {
        let start = PickEvent::from_command(method::START, &Value::Null);
        assert_eq!(start.unwrap().unwrap(), PickEvent::Start { accent: None });
        let hover = serde_json::json!({ "surface": "main-dock", "chain": chain() });
        let hover = PickEvent::from_command(method::HOVER, &hover)
            .unwrap()
            .unwrap();
        assert!(hover.for_settings());
        let show = serde_json::json!({ "scope": [{ "node": "dock" }, { "node": "bar" }] });
        let PickEvent::Show {
            selection,
            scope,
            targets,
            hot,
            carry,
            info,
            fresh,
            accepts,
        } = PickEvent::from_command(method::SHOW, &show)
            .unwrap()
            .unwrap()
        else {
            panic!("expected show");
        };
        assert_eq!(
            (
                selection,
                scope.len(),
                targets.len(),
                hot,
                carry,
                info,
                fresh,
                accepts.len()
            ),
            (None, 2, 0, None, None, None, None, 0)
        );
        assert!(PickEvent::from_command("dock.pin", &Value::Null).is_none());
        // A hover without its chain is refused, not guessed.
        let broken = serde_json::json!({ "surface": "main-dock" });
        assert!(
            PickEvent::from_command(method::HOVER, &broken)
                .unwrap()
                .is_err()
        );
    }

    fn target(node: &str) -> Target {
        Target {
            node: node.into(),
            instance: None,
        }
    }

    fn drop_event(to: Option<DropTarget>, outside: bool, standby: bool) -> PickEvent {
        PickEvent::Drop {
            surface: "main-dock".into(),
            from: chain(),
            to,
            to_surface: None,
            outside,
            standby,
        }
    }

    /// What the shell sent before Start carried an accent, Show a hot zone and Pick a sweep or a
    /// drop: those payloads still read, and write back unchanged.
    #[test]
    fn a_payload_of_the_spike_still_reads_and_writes_back_unchanged() {
        use serde_json::json;
        let start = json!({ "action": "start" });
        let event = PickEvent::from_payload(&start).unwrap();
        assert_eq!(event, PickEvent::Start { accent: None });
        assert_eq!(event.to_payload(), start);
        let show = json!({
            "action": "show",
            "selection": { "node": "dock", "instance": "main-dock" },
            "scope": [{ "node": "dock" }],
            "targets": [{ "node": "bar.start" }],
        });
        let event = PickEvent::from_payload(&show).unwrap();
        let PickEvent::Show { hot, targets, .. } = &event else {
            panic!("expected show");
        };
        assert_eq!((hot, targets.len()), (&None, 1));
        assert_eq!(event.to_payload(), show);
        // A payload of a newer sender with a field this build does not know is read, not refused.
        let newer = json!({ "action": "start", "accent": "#a78bfa", "pulse": true });
        assert!(PickEvent::from_payload(&newer).is_ok());
    }

    #[test]
    fn start_sweep_and_show_carry_the_new_fields() {
        use serde_json::json;
        let start = PickEvent::from_command(method::START, &json!({ "accent": "#A78BFA" }))
            .unwrap()
            .unwrap();
        assert_eq!(
            start,
            PickEvent::Start {
                accent: Some("#A78BFA".into())
            }
        );
        assert!(!start.for_settings());
        assert_eq!(PickEvent::from_payload(&start.to_payload()).unwrap(), start);

        let sweep = PickEvent::from_command(method::SWEEP, &json!({ "accent": "#a78bfa80" }))
            .unwrap()
            .unwrap();
        assert!(
            matches!(&sweep, PickEvent::Sweep { accent: Some(accent), .. } if accent == "#a78bfa80")
        );
        assert!(!sweep.for_settings(), "the sweep goes to the shell");
        assert_eq!(sweep.to_payload()["action"], "sweep");
        let plain = PickEvent::from_command(method::SWEEP, &Value::Null)
            .unwrap()
            .unwrap();
        assert_eq!(
            plain,
            PickEvent::Sweep {
                accent: None,
                calling: None,
                outline: Vec::new()
            }
        );
        assert_eq!(plain.to_payload(), json!({ "action": "sweep" }));

        let show = PickEvent::Show {
            selection: Some(target("dock")),
            scope: Vec::new(),
            targets: vec![target("bar.start"), target("bar.end")],
            hot: Some(target("bar.end")),
            carry: Some("Battery".into()),
            info: Some("#4cc2ff".into()),
            fresh: Some(target("modules.battery.chip")),
            accepts: vec![Accepts {
                module: "bat".into(),
                targets: vec![target("bar.start")],
            }],
        };
        assert_eq!(PickEvent::from_payload(&show.to_payload()).unwrap(), show);
        let from_params = PickEvent::from_command(
            method::SHOW,
            &json!({ "targets": [{ "node": "bar.start" }], "hot": { "node": "bar.start" } }),
        )
        .unwrap()
        .unwrap();
        assert!(matches!(from_params, PickEvent::Show { hot: Some(_), .. }));
    }

    #[test]
    fn the_sweep_says_where_carve_was_called_and_which_objects_it_edits() {
        use serde_json::json;
        let params = json!({
            "accent": "#c887d3",
            "calling": { "x": -1500, "y": 40 },
            "outline": [{ "node": "dock", "instance": "main-dock" }, { "node": "bar" }],
        });
        let sweep = PickEvent::from_command(method::SWEEP, &params)
            .unwrap()
            .unwrap();
        let PickEvent::Sweep {
            calling, outline, ..
        } = &sweep
        else {
            panic!("expected sweep");
        };
        assert_eq!(*calling, Some(Point { x: -1500, y: 40 }));
        assert_eq!(outline.len(), 2);
        assert!(!sweep.for_settings(), "the sweep goes to the shell");
        let mut wire = params.clone();
        wire["action"] = json!("sweep");
        assert_eq!(sweep.to_payload(), wire);
        assert_eq!(PickEvent::from_payload(&wire).unwrap(), sweep);
        // Beyond the virtual desktop, or too many objects: refused.
        for bad in [
            json!({ "calling": { "x": 100_001, "y": 0 } }),
            json!({ "calling": { "x": 0, "y": -100_001 } }),
            json!({ "outline": vec![json!({ "node": "dock" }); MAX_OUTLINE + 1] }),
            json!({ "outline": [{ "node": "x".repeat(MAX_DROP_TEXT + 1) }] }),
        ] {
            assert!(
                PickEvent::from_command(method::SWEEP, &bad)
                    .unwrap()
                    .is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn quiet_shows_or_hides_the_outline_and_goes_to_the_shell() {
        use serde_json::json;
        for visible in [true, false] {
            let quiet = PickEvent::from_command(method::QUIET, &json!({ "visible": visible }))
                .unwrap()
                .unwrap();
            assert_eq!(quiet, PickEvent::Quiet { visible });
            assert!(!quiet.for_settings());
            assert_eq!(
                quiet.to_payload(),
                json!({ "action": "quiet", "visible": visible })
            );
        }
        // `visible` is required: a bare quiet says nothing.
        assert!(
            PickEvent::from_command(method::QUIET, &Value::Null)
                .unwrap()
                .is_err()
        );
    }

    #[test]
    fn focus_names_one_object_or_none_and_goes_to_the_shell() {
        use serde_json::json;
        let focus = PickEvent::from_command(
            method::FOCUS,
            &json!({ "target": { "node": "dock", "instance": "dock-2" }, "accent": "#a78bfa" }),
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            focus,
            PickEvent::Focus {
                target: Some(Target {
                    node: "dock".into(),
                    instance: Some("dock-2".into()),
                }),
                accent: Some("#a78bfa".into()),
                also: Vec::new(),
                release: false,
                strip: false,
            }
        );
        assert!(!focus.for_settings());
        assert_eq!(
            focus.to_payload(),
            json!({
                "action": "focus",
                "target": { "node": "dock", "instance": "dock-2" },
                "accent": "#a78bfa",
            })
        );
        // Nothing selected: no field at all, and an old shell that reads `{}` reads nothing.
        let none = PickEvent::from_command(method::FOCUS, &Value::Null)
            .unwrap()
            .unwrap();
        assert_eq!(
            none,
            PickEvent::Focus {
                target: None,
                accent: None,
                also: Vec::new(),
                release: false,
                strip: false,
            }
        );
        assert_eq!(none.to_payload(), json!({ "action": "focus" }));
        // A Bar or a Dock only, with bounded names.
        for bad in [
            json!({ "target": { "node": "dock.items" } }),
            json!({ "target": { "node": "modules.cpu.chip", "instance": "x" } }),
            json!({ "target": { "node": "bar", "instance": "x".repeat(MAX_DROP_TEXT + 1) } }),
            json!({ "target": { "node": "bar" }, "accent": "red; calc" }),
        ] {
            assert!(
                PickEvent::from_command(method::FOCUS, &bad)
                    .unwrap()
                    .is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn an_accent_is_a_hex_colour_and_nothing_else() {
        use serde_json::json;
        for good in ["#a78bfa", "#A78BFA", "#a78bfa80", "#000000", "#ffffffff"] {
            assert!(is_valid_accent(good), "{good}");
        }
        for bad in [
            "",
            "#",
            "a78bfa",
            "#a78bf",
            "#a78bfa8",
            "#a78bfa800",
            "#a78bfg",
            "#fff",
            "red",
            "rgb(1,2,3)",
            "#a78bfa; x",
            "#a78bfé",
            "# 78bfa",
        ] {
            assert!(!is_valid_accent(bad), "{bad:?}");
            for action in ["start", "sweep"] {
                let payload = json!({ "action": action, "accent": bad });
                assert!(
                    PickEvent::from_payload(&payload).is_err(),
                    "{action} {bad:?}"
                );
            }
        }
        // The wrong type is refused too.
        assert!(PickEvent::from_payload(&json!({ "action": "start", "accent": 7 })).is_err());
    }

    #[test]
    fn a_drop_roundtrips_in_its_envelope_and_goes_to_settings() {
        let on_zone = drop_event(
            Some(DropTarget {
                node: "bar.start".into(),
                instance: Some("top".into()),
                index: 2,
            }),
            false,
            false,
        );
        let outside = drop_event(None, true, false);
        let standby = drop_event(None, false, true);
        for event in [on_zone, outside, standby] {
            assert!(event.for_settings());
            let message = ToUi::event(TOPIC_PICK, 1, event.to_payload());
            let back: ToUi =
                serde_json::from_str(&serde_json::to_string(&message).unwrap()).unwrap();
            let ToUi::Event { payload, .. } = back else {
                panic!("expected an event");
            };
            assert_eq!(payload["action"], "drop");
            assert_eq!(PickEvent::from_payload(&payload).unwrap(), event);
        }
        // The host's command is the event's fields.
        let params = serde_json::json!({
            "surface": "main-dock",
            "from": chain(),
            "to": { "node": "dock", "instance": "main-dock", "index": 0 },
        });
        let event = PickEvent::from_command(method::DROP, &params)
            .unwrap()
            .unwrap();
        let PickEvent::Drop {
            to,
            outside,
            standby,
            ..
        } = event
        else {
            panic!("expected drop");
        };
        assert_eq!(
            (to.map(|to| to.index), outside, standby),
            (Some(0), false, false)
        );
        // A drop without its chain or its surface is refused, not guessed.
        for broken in [
            serde_json::json!({ "surface": "main-dock", "outside": true }),
            serde_json::json!({ "from": chain(), "outside": true }),
            serde_json::json!({ "surface": "main-dock", "from": chain(), "to": { "node": "dock" } }),
        ] {
            assert!(
                PickEvent::from_command(method::DROP, &broken)
                    .unwrap()
                    .is_err(),
                "{broken}"
            );
        }
    }

    #[test]
    fn a_drop_is_bounded_and_is_one_thing() {
        let zone = |index: usize| {
            Some(DropTarget {
                node: "bar.start".into(),
                instance: None,
                index,
            })
        };
        let roundtrip = |event: &PickEvent| PickEvent::from_payload(&event.to_payload());
        assert!(roundtrip(&drop_event(zone(MAX_DROP_INDEX), false, false)).is_ok());
        assert!(roundtrip(&drop_event(zone(MAX_DROP_INDEX + 1), false, false)).is_err());
        // Two of the three say two things, and none says nothing.
        assert!(roundtrip(&drop_event(zone(0), true, false)).is_err());
        assert!(roundtrip(&drop_event(zone(0), false, true)).is_err());
        assert!(roundtrip(&drop_event(None, true, true)).is_err());
        assert!(roundtrip(&drop_event(None, false, false)).is_err());
        let long = "x".repeat(MAX_DROP_TEXT + 1);
        let PickEvent::Drop { from, .. } = drop_event(None, true, false) else {
            unreachable!()
        };
        let mut long_surface = drop_event(None, true, false);
        if let PickEvent::Drop { surface, .. } = &mut long_surface {
            *surface = long.clone();
        }
        assert!(roundtrip(&long_surface).is_err());
        let too_deep = PickEvent::Drop {
            surface: "main-dock".into(),
            from: vec![from[0].clone(); MAX_DROP_CHAIN + 1],
            to: None,
            to_surface: None,
            outside: true,
            standby: false,
        };
        assert!(roundtrip(&too_deep).is_err());
        let mut long_node = from.clone();
        long_node[0].node = long;
        let event = PickEvent::Drop {
            surface: "main-dock".into(),
            from: long_node,
            to: None,
            to_surface: None,
            outside: true,
            standby: false,
        };
        assert!(roundtrip(&event).is_err());
    }

    /// A module let go on another object names it; one that was not still reads, as the same
    /// object, and writes back without the field.
    #[test]
    fn a_drop_on_another_object_names_it_and_the_others_do_not() {
        use serde_json::json;
        let zone = Some(DropTarget {
            node: "dock.end".into(),
            instance: Some("side-dock".into()),
            index: 1,
        });
        let mut far = drop_event(zone.clone(), false, false);
        if let PickEvent::Drop { to_surface, .. } = &mut far {
            *to_surface = Some("side-dock".into());
        }
        let wire = far.to_payload();
        assert_eq!(wire["to_surface"], "side-dock");
        assert_eq!(PickEvent::from_payload(&wire).unwrap(), far);
        assert!(far.for_settings());
        // The command of the host is the fields of the event.
        let params = json!({
            "surface": "main-dock",
            "from": chain(),
            "to": { "node": "dock.end", "instance": "side-dock", "index": 1 },
            "to_surface": "side-dock",
        });
        assert_eq!(
            PickEvent::from_command(method::DROP, &params)
                .unwrap()
                .unwrap(),
            far
        );
        // The drop of a shell that predates it is the same object's and writes back as it came.
        let near = drop_event(zone, false, false);
        assert!(near.to_payload().get("to_surface").is_none());
        // Another object only with the zone it landed on, and a short name.
        let mut tile = drop_event(None, false, true);
        if let PickEvent::Drop { to_surface, .. } = &mut tile {
            *to_surface = Some("side-dock".into());
        }
        assert!(PickEvent::from_payload(&tile.to_payload()).is_err());
        let mut long = far.clone();
        if let PickEvent::Drop { to_surface, .. } = &mut long {
            *to_surface = Some("x".repeat(MAX_DROP_TEXT + 1));
        }
        assert!(PickEvent::from_payload(&long.to_payload()).is_err());
    }

    /// The zones of the objects that take a module type: bounded, and absent when empty.
    #[test]
    fn a_show_says_which_objects_take_each_module_type_and_is_bounded() {
        use serde_json::json;
        let params = json!({
            "accepts": [{
                "module": "tray",
                "targets": [
                    { "node": "bar.start", "instance": "main-bar" },
                    { "node": "dock.end", "instance": "main-dock" },
                ],
            }],
        });
        let show = PickEvent::from_command(method::SHOW, &params)
            .unwrap()
            .unwrap();
        let PickEvent::Show { accepts, .. } = &show else {
            panic!("expected show");
        };
        assert_eq!(accepts.len(), 1);
        assert_eq!(accepts[0].module, "tray");
        assert_eq!(accepts[0].targets.len(), 2);
        assert_eq!(PickEvent::from_payload(&show.to_payload()).unwrap(), show);
        let plain = PickEvent::from_command(method::SHOW, &json!({}))
            .unwrap()
            .unwrap();
        assert!(plain.to_payload().get("accepts").is_none());
        let entry = |module: &str, count: usize| json!({ "module": module, "targets": vec![json!({ "node": "bar.start" }); count] });
        let refused = |accepts: Value| {
            PickEvent::from_command(method::SHOW, &json!({ "accepts": accepts }))
                .unwrap()
                .is_err()
        };
        assert!(!refused(json!([entry("bat", MAX_ACCEPT_TARGETS)])));
        assert!(refused(json!([entry("bat", MAX_ACCEPT_TARGETS + 1)])));
        assert!(refused(json!(vec![entry("bat", 1); MAX_ACCEPTS + 1])));
        assert!(refused(json!([entry(&"x".repeat(MAX_DROP_TEXT + 1), 1)])));
        assert!(refused(
            json!([{ "module": "bat", "targets": [{ "node": "x".repeat(MAX_DROP_TEXT + 1) }] }])
        ));
    }

    /// What the shell sent before the Standby tile: a drop without `standby` still reads (as
    /// false), and a drop that is not in standby writes back without it.
    #[test]
    fn a_drop_of_the_spike_has_no_standby_and_a_standby_drop_says_it_alone() {
        use serde_json::json;
        let on_zone = json!({
            "action": "drop",
            "surface": "main-dock",
            "from": chain(),
            "to": { "node": "dock.end", "instance": "main-dock", "index": 1 },
            "outside": false,
        });
        let event = PickEvent::from_payload(&on_zone).unwrap();
        assert!(matches!(event, PickEvent::Drop { standby: false, .. }));
        assert_eq!(event.to_payload(), on_zone);
        let params = json!({ "surface": "main-dock", "from": chain(), "standby": true });
        let event = PickEvent::from_command(method::DROP, &params)
            .unwrap()
            .unwrap();
        assert!(event.for_settings());
        assert_eq!(event, drop_event(None, false, true));
        let wire = event.to_payload();
        assert_eq!(wire["standby"], true);
        assert_eq!(wire["outside"], false);
        assert!(wire.get("to").is_none());
    }

    /// A `Show` that carries something says its name and no more; one that does not writes back
    /// without the field, as the shell sent it before.
    #[test]
    fn a_show_carries_the_name_of_what_is_placed_and_is_bounded() {
        use serde_json::json;
        let params = json!({
            "targets": [{ "node": "dock.end", "instance": "main-dock" }],
            "hot": { "node": "dock.end", "instance": "main-dock" },
            "carry": "Battery",
        });
        let show = PickEvent::from_command(method::SHOW, &params)
            .unwrap()
            .unwrap();
        let PickEvent::Show { carry, .. } = &show else {
            panic!("expected show");
        };
        assert_eq!(carry.as_deref(), Some("Battery"));
        assert!(!show.for_settings(), "a show goes to the shell");
        assert_eq!(PickEvent::from_payload(&show.to_payload()).unwrap(), show);
        let plain = PickEvent::from_command(method::SHOW, &json!({ "targets": [] }))
            .unwrap()
            .unwrap();
        assert!(plain.to_payload().get("carry").is_none());
        let long = json!({ "carry": "x".repeat(MAX_DROP_TEXT + 1) });
        assert!(
            PickEvent::from_command(method::SHOW, &long)
                .unwrap()
                .is_err()
        );
    }

    /// The colour of a carry and the module that just appeared are the Theme's and a registry node:
    /// a hex colour, a short name, and nothing written when there is none.
    #[test]
    fn a_show_names_the_colour_of_a_carry_and_the_module_that_just_appeared() {
        use serde_json::json;
        let show = PickEvent::from_command(
            method::SHOW,
            &json!({
                "carry": "Battery",
                "info": "#4cc2ff",
                "fresh": { "node": "modules.battery.chip", "instance": "2:1" },
            }),
        )
        .unwrap()
        .unwrap();
        assert_eq!(PickEvent::from_payload(&show.to_payload()).unwrap(), show);
        let plain = PickEvent::from_command(method::SHOW, &json!({}))
            .unwrap()
            .unwrap();
        let wire = plain.to_payload();
        assert!(wire.get("info").is_none() && wire.get("fresh").is_none());
        for bad in ["", "red", "#fff", "#4cc2f", "rgb(1,2,3)", "#4cc2ff; x"] {
            let params = json!({ "info": bad });
            assert!(
                PickEvent::from_command(method::SHOW, &params)
                    .unwrap()
                    .is_err(),
                "{bad:?}"
            );
        }
        let long = "x".repeat(MAX_DROP_TEXT + 1);
        for fresh in [
            json!({ "node": long }),
            json!({ "node": "modules.battery.chip", "instance": long }),
        ] {
            let params = json!({ "fresh": fresh });
            assert!(
                PickEvent::from_command(method::SHOW, &params)
                    .unwrap()
                    .is_err(),
                "{params}"
            );
        }
    }

    #[test]
    fn a_placed_roundtrips_in_its_envelope_and_goes_to_settings() {
        use serde_json::json;
        let placed = PickEvent::Placed {
            surface: "main-dock".into(),
            to: DropTarget {
                node: "dock.end".into(),
                instance: Some("main-dock".into()),
                index: 3,
            },
        };
        assert!(placed.for_settings());
        let message = ToUi::event(TOPIC_PICK, 1, placed.to_payload());
        let back: ToUi = serde_json::from_str(&serde_json::to_string(&message).unwrap()).unwrap();
        let ToUi::Event { payload, .. } = back else {
            panic!("expected an event");
        };
        assert_eq!(payload["action"], "placed");
        assert_eq!(PickEvent::from_payload(&payload).unwrap(), placed);
        // The host's command is the event's fields.
        let params = json!({
            "surface": "main-dock",
            "to": { "node": "dock.end", "instance": "main-dock", "index": 3 },
        });
        let event = PickEvent::from_command(method::PLACED, &params)
            .unwrap()
            .unwrap();
        assert_eq!(event, placed);
        // Without its zone or its surface, or out of bounds: refused, not guessed.
        let zone = |index: usize| json!({ "node": "dock.end", "index": index });
        for broken in [
            json!({ "surface": "main-dock" }),
            json!({ "to": zone(0) }),
            json!({ "surface": "main-dock", "to": zone(MAX_DROP_INDEX + 1) }),
            json!({ "surface": "x".repeat(MAX_DROP_TEXT + 1), "to": zone(0) }),
            json!({ "surface": "main-dock", "to": { "node": "x".repeat(MAX_DROP_TEXT + 1), "index": 0 } }),
        ] {
            assert!(
                PickEvent::from_command(method::PLACED, &broken)
                    .unwrap()
                    .is_err(),
                "{broken}"
            );
        }
        let edge = json!({ "surface": "main-dock", "to": zone(MAX_DROP_INDEX) });
        assert!(
            PickEvent::from_command(method::PLACED, &edge)
                .unwrap()
                .is_ok()
        );
    }

    fn place(monitor: &str, edge: Side) -> Place {
        Place {
            kind: "dock".into(),
            monitor: monitor.into(),
            edge,
            thickness: 40.,
            insets: [0., 0.],
            label: "Top".into(),
            taken: false,
        }
    }

    fn layer(places: Vec<Place>, drafts: Vec<Place>, hot: Option<usize>) -> PickEvent {
        PickEvent::Layer {
            name: "Dock".into(),
            places,
            drafts,
            hot,
            under: None,
            accent: None,
            info: None,
            danger: None,
        }
    }

    #[test]
    fn the_layer_of_the_desktop_roundtrips_and_goes_to_the_shell() {
        use serde_json::json;
        let params = json!({
            "name": "Dock",
            "places": [
                { "kind": "dock", "monitor": "primary", "edge": "top", "thickness": 110.0,
                  "label": "Top" },
                { "kind": "dock", "monitor": "edid:DEL-1", "edge": "left", "thickness": 110.0,
                  "insets": [40.0, 0.0], "label": "Screen 2 · Left · main-dock", "taken": true },
            ],
            "drafts": [
                { "kind": "bar", "monitor": "primary", "edge": "bottom", "thickness": 40.0,
                  "label": "New" },
            ],
            "hot": 0,
            "under": 66_000,
            "accent": "#c887d3",
            "info": "#4cc2ff",
            "danger": "#e5636b80",
        });
        let layer = PickEvent::from_command(method::LAYER, &params)
            .unwrap()
            .unwrap();
        assert!(!layer.for_settings(), "the layer is the shell's");
        let PickEvent::Layer {
            name,
            places,
            drafts,
            hot,
            under,
            info,
            ..
        } = &layer
        else {
            panic!("expected a layer");
        };
        assert_eq!((name.as_str(), places.len(), drafts.len()), ("Dock", 2, 1));
        assert_eq!((*hot, *under), (Some(0), Some(66_000)));
        assert_eq!(info.as_deref(), Some("#4cc2ff"));
        assert_eq!((places[0].taken, places[1].taken), (false, true));
        assert_eq!(places[0].insets, [0., 0.]);
        assert_eq!(places[1].edge, Side::Left);
        // What is written reads back, and a free place without insets writes neither.
        assert_eq!(PickEvent::from_payload(&layer.to_payload()).unwrap(), layer);
        let wire = layer.to_payload();
        assert!(wire["places"][0].get("insets").is_none());
        assert!(wire["places"][0].get("taken").is_none());
        // An empty layer is nothing to say, and writes nothing else.
        let none = PickEvent::from_command(method::LAYER, &json!({}))
            .unwrap()
            .unwrap();
        assert_eq!(
            none.to_payload(),
            json!({ "action": "layer", "places": [], "drafts": [] })
        );
    }

    #[test]
    fn the_layer_is_bounded() {
        use serde_json::json;
        let roundtrip = |event: &PickEvent| PickEvent::from_payload(&event.to_payload());
        let one = place("primary", Side::Top);
        assert!(roundtrip(&layer(vec![one.clone()], vec![one.clone()], Some(0))).is_ok());
        let full = vec![one.clone(); MAX_PLACES];
        assert!(roundtrip(&layer(full.clone(), full, None)).is_ok());
        assert!(roundtrip(&layer(vec![one.clone(); MAX_PLACES + 1], Vec::new(), None)).is_err());
        assert!(roundtrip(&layer(Vec::new(), vec![one.clone(); MAX_PLACES + 1], None)).is_err());
        // `hot` names a place that is there, `under` a window handle.
        assert!(roundtrip(&layer(vec![one.clone()], Vec::new(), Some(1))).is_err());
        assert!(roundtrip(&layer(Vec::new(), vec![one.clone()], Some(0))).is_err());
        let under = |under: i64| match layer(vec![one.clone()], Vec::new(), None) {
            PickEvent::Layer {
                name,
                places,
                drafts,
                ..
            } => PickEvent::Layer {
                name,
                places,
                drafts,
                hot: None,
                under: Some(under),
                accent: None,
                info: None,
                danger: None,
            },
            _ => unreachable!(),
        };
        assert!(roundtrip(&under(1)).is_ok());
        assert!(roundtrip(&under(0)).is_err());
        assert!(roundtrip(&under(-4)).is_err());
        // The sizes are finite, positive for the thickness, and within a screen's reach.
        let sized = |change: &dyn Fn(&mut Place)| {
            let mut place = one.clone();
            change(&mut place);
            roundtrip(&layer(vec![place], Vec::new(), None))
        };
        assert!(sized(&|place| place.thickness = MAX_PLACE_EXTENT).is_ok());
        assert!(sized(&|place| place.insets = [MAX_PLACE_EXTENT, 0.]).is_ok());
        assert!(sized(&|place| place.thickness = 0.).is_err());
        assert!(sized(&|place| place.thickness = -1.).is_err());
        assert!(sized(&|place| place.thickness = MAX_PLACE_EXTENT + 1.).is_err());
        assert!(sized(&|place| place.insets = [0., -2.]).is_err());
        assert!(sized(&|place| place.insets = [0., MAX_PLACE_EXTENT + 1.]).is_err());
        assert!(sized(&|place| place.monitor = "x".repeat(MAX_DROP_TEXT + 1)).is_err());
        assert!(sized(&|place| place.kind = "x".repeat(MAX_DROP_TEXT + 1)).is_err());
        assert!(sized(&|place| place.label = "x".repeat(MAX_PLACE_LABEL + 1)).is_err());
        // A side the desktop does not have, or a size that is not a number, is not read at all.
        let bad_side = json!({ "action": "layer", "places": [
            { "kind": "dock", "monitor": "primary", "edge": "middle", "thickness": 40.0,
              "label": "x" }] });
        assert!(PickEvent::from_payload(&bad_side).is_err());
        let bad_size = json!({ "action": "layer", "places": [
            { "kind": "dock", "monitor": "primary", "edge": "top", "thickness": "tall",
              "label": "x" }] });
        assert!(PickEvent::from_payload(&bad_size).is_err());
        let long = json!({ "action": "layer", "name": "x".repeat(MAX_DROP_TEXT + 1) });
        assert!(PickEvent::from_payload(&long).is_err());
    }

    /// The colours of the layer are the Theme's, resolved by Settings: a hex colour and nothing else.
    #[test]
    fn the_colours_of_the_layer_are_hex_colours_and_nothing_else() {
        use serde_json::json;
        for colour in ["accent", "info", "danger"] {
            for good in ["#4cc2ff", "#E5636B", "#e5636b80"] {
                let payload = json!({ "action": "layer", colour: good });
                assert!(PickEvent::from_payload(&payload).is_ok(), "{colour} {good}");
            }
            for bad in ["", "red", "#fff", "#4cc2f", "rgb(1,2,3)", "#4cc2ff; x"] {
                let payload = json!({ "action": "layer", colour: bad });
                assert!(
                    PickEvent::from_payload(&payload).is_err(),
                    "{colour} {bad:?}"
                );
            }
        }
    }

    #[test]
    fn a_click_on_a_place_and_a_cancel_are_told_to_settings_alone() {
        use serde_json::json;
        let placed = PickEvent::EdgePlaced {
            kind: "dock".into(),
            monitor: "edid:DEL-1".into(),
            edge: Side::Bottom,
        };
        assert!(placed.for_settings());
        let message = ToUi::event(TOPIC_PICK, 1, placed.to_payload());
        let back: ToUi = serde_json::from_str(&serde_json::to_string(&message).unwrap()).unwrap();
        let ToUi::Event { payload, .. } = back else {
            panic!("expected an event");
        };
        assert_eq!(payload["action"], "edge_placed");
        assert_eq!(payload["edge"], "bottom");
        assert_eq!(PickEvent::from_payload(&payload).unwrap(), placed);
        // The host's command is the event's fields.
        let params = json!({ "kind": "dock", "monitor": "edid:DEL-1", "edge": "bottom" });
        let event = PickEvent::from_command(method::EDGE_PLACED, &params)
            .unwrap()
            .unwrap();
        assert_eq!(event, placed);
        // Without its edge, its screen or its kind: refused, not guessed.
        for broken in [
            json!({ "kind": "dock", "monitor": "primary" }),
            json!({ "kind": "dock", "edge": "top" }),
            json!({ "monitor": "primary", "edge": "top" }),
            json!({ "kind": "dock", "monitor": "x".repeat(MAX_DROP_TEXT + 1), "edge": "top" }),
        ] {
            assert!(
                PickEvent::from_command(method::EDGE_PLACED, &broken)
                    .unwrap()
                    .is_err(),
                "{broken}"
            );
        }
        // A cancel says nothing more than that.
        let cancel = PickEvent::from_command(method::CANCEL, &Value::Null)
            .unwrap()
            .unwrap();
        assert_eq!(cancel, PickEvent::Cancel);
        assert!(cancel.for_settings());
        assert_eq!(cancel.to_payload(), json!({ "action": "cancel" }));
    }

    /// A step of the wheel goes to Settings, the level it reached comes back to the shell.
    #[test]
    fn a_step_along_the_chain_goes_to_settings_and_the_level_reached_comes_back() {
        use serde_json::json;
        let walk = PickEvent::Walk {
            surface: "main-dock".into(),
            chain: chain(),
            narrower: true,
        };
        assert!(walk.for_settings());
        let mut params = walk.to_payload();
        params.as_object_mut().unwrap().remove("action");
        assert_eq!(
            PickEvent::from_command(method::WALK, &params)
                .unwrap()
                .unwrap(),
            walk
        );
        // A step toward the parent is the default: only `narrower` is told.
        let wider = json!({ "action": "walk", "surface": "main-dock", "chain": [] });
        assert_eq!(
            PickEvent::from_payload(&wider).unwrap(),
            PickEvent::Walk {
                surface: "main-dock".into(),
                chain: Vec::new(),
                narrower: false
            }
        );
        let walked = PickEvent::Walked {
            surface: "main-dock".into(),
            chain: chain(),
            target: Target {
                node: "dock".into(),
                instance: Some("main-dock".into()),
            },
            label: "Dock \u{203a} Applications".into(),
        };
        assert!(!walked.for_settings(), "the shell hears it");
        let payload = walked.to_payload();
        assert_eq!(payload["action"], "walked");
        assert_eq!(PickEvent::from_payload(&payload).unwrap(), walked);
        // Bounded like a drop: a chain too long, a label too long.
        let link = Link {
            node: "dock".into(),
            instance: None,
            bounds: None,
        };
        let too_long = PickEvent::Walk {
            surface: "x".into(),
            chain: vec![link; MAX_DROP_CHAIN + 1],
            narrower: false,
        };
        assert!(PickEvent::from_payload(&too_long.to_payload()).is_err());
        let mut payload = walked.to_payload();
        payload["label"] = json!("x".repeat(MAX_DROP_TEXT + 1));
        assert!(PickEvent::from_payload(&payload).is_err());
    }

    #[test]
    fn focus_holds_other_docks_out_and_can_let_go() {
        use serde_json::json;
        let focus = PickEvent::from_command(
            method::FOCUS,
            &json!({
                "target": { "node": "dock", "instance": "main-dock" },
                "also": [{ "node": "dock", "instance": "dock-2" }],
                "release": true,
            }),
        )
        .unwrap()
        .unwrap();
        let PickEvent::Focus {
            also,
            release,
            strip,
            ..
        } = &focus
        else {
            panic!("expected a focus");
        };
        assert_eq!(also.len(), 1);
        assert!(*release);
        // An older Settings says nothing of the strip: none is washed.
        assert!(!*strip);
        assert_eq!(PickEvent::from_payload(&focus.to_payload()).unwrap(), focus);
        // The strip asked for (owner's review of 23 Nov) goes there and back; not asked, the field
        // is not written, so an older shell reads the event as before.
        let asked = PickEvent::from_command(
            method::FOCUS,
            &json!({ "target": { "node": "dock", "instance": "main-dock" }, "strip": true }),
        )
        .unwrap()
        .unwrap();
        assert!(matches!(asked, PickEvent::Focus { strip: true, .. }));
        assert_eq!(asked.to_payload()["strip"], json!(true));
        assert_eq!(PickEvent::from_payload(&asked.to_payload()).unwrap(), asked);
        assert!(focus.to_payload().get("strip").is_none());
        // `also` names Bars and Docks only, and a handful of them.
        let bad = json!({ "also": [{ "node": "modules.cpu", "instance": "x" }] });
        assert!(
            PickEvent::from_command(method::FOCUS, &bad)
                .unwrap()
                .is_err()
        );
        let many: Vec<Value> = (0..=MAX_OUTLINE)
            .map(|at| json!({ "node": "dock", "instance": format!("d{at}") }))
            .collect();
        let bad = json!({ "also": many });
        assert!(
            PickEvent::from_command(method::FOCUS, &bad)
                .unwrap()
                .is_err()
        );
    }

    #[test]
    fn veil_and_release_go_to_the_shell() {
        use serde_json::json;
        let veil = PickEvent::from_command(
            method::VEIL,
            &json!({ "visible": true, "colour": "#00000099" }),
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            veil,
            PickEvent::Veil {
                visible: true,
                colour: Some("#00000099".into()),
            }
        );
        assert!(!veil.for_settings());
        assert_eq!(PickEvent::from_payload(&veil.to_payload()).unwrap(), veil);
        let bad = json!({ "visible": true, "colour": "black" });
        assert!(
            PickEvent::from_command(method::VEIL, &bad)
                .unwrap()
                .is_err()
        );
        let release = PickEvent::from_command(method::RELEASE, &Value::Null)
            .unwrap()
            .unwrap();
        assert_eq!(release, PickEvent::Release);
        assert!(!release.for_settings());
        assert_eq!(release.to_payload(), json!({ "action": "release" }));
    }

    /// A sample goes to the shell, its answer to Settings; only the Launcher has a width, and
    /// a bare `sample` lets go of everything.
    #[test]
    fn a_sample_goes_to_the_shell_and_its_answer_to_settings() {
        use serde_json::json;
        let sample = |params: Value| PickEvent::from_command(method::SAMPLE, &params).unwrap();
        let launcher = sample(json!({ "kind": "launcher", "width": 560 })).unwrap();
        assert_eq!(
            launcher,
            PickEvent::Sample {
                kind: Some(SampleKind::Launcher),
                width: Some(560),
                release: false,
            }
        );
        assert!(!launcher.for_settings());
        assert_eq!(
            PickEvent::from_payload(&launcher.to_payload()).unwrap(),
            launcher
        );
        let nothing = sample(Value::Null).unwrap();
        assert_eq!(nothing.to_payload(), json!({ "action": "sample" }));
        let released = sample(json!({ "kind": "panel", "release": true })).unwrap();
        assert!(matches!(
            released,
            PickEvent::Sample {
                kind: Some(SampleKind::Panel),
                release: true,
                ..
            }
        ));
        assert!(sample(json!({ "kind": "flyout", "width": 560 })).is_err());
        assert!(sample(json!({ "kind": "launcher", "width": 10 })).is_err());
        assert!(sample(json!({ "kind": "overlay" })).is_ok());
        assert!(sample(json!({ "kind": "overlay", "width": 560 })).is_err());
        assert!(sample(json!({ "kind": "dialog" })).is_err());
        let answer = PickEvent::from_command(
            method::SAMPLED,
            &json!({ "kind": "flyout", "available": true }),
        )
        .unwrap()
        .unwrap();
        assert!(answer.for_settings());
        assert_eq!(
            PickEvent::from_payload(&answer.to_payload()).unwrap(),
            answer
        );
    }
}
