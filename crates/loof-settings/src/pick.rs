//! Pick in Carve: the editor points at the desktop and the desktop
//! answers.
//!
//! The `Pick` toggle of Carve's header starts it ([`Shell::toggle_pick`]): the shell then outlines
//! the part under the pointer in the **accent of the edited Theme** (`palette.primary.500`, resolved
//! to hex, [`accent_hex`]), takes the plain clicks and gives `Shift`+click to the desktop. What
//! comes back:
//!
//! - A **click** (`pick.select`) selects: [`Selection::from_chain`] reads the chain of registry nodes
//!   under the pointer as the levels of the funnel, and a click inside the current selection goes
//!   one level narrower ([`funnel_level`]): the object, then the module, then its chip. The shell is
//!   told what to outline for it ([`Shell::pick_show`]).
//! - The **wheel** and `↑` `↓` (`pick.walk`) walk the chain under the pointer instead:
//!   toward the child with the wheel up and `↑`, toward the parent with the wheel down and `↓`. Settings
//!   keeps the chain the shell last told ([`Hovered`]), bounds the walk by its levels and tells the
//!   shell the level reached (`settings.pick.walked`), which outlines it and names it by its thread;
//!   the click that follows selects that level. Another chain, a click or the pointer leaving starts
//!   again.
//! - A **drop** (`pick.drop`) moves a module to a zone, puts it in standby or removes it, by the tile
//!   it was let go on (a drag sends no `Select`: the selection after it is the plan's):
//!   [`SettingsModel::apply_drop`] writes the configuration draft, a toast says it in a sentence with
//!   its cost and offers `Undo` ([`Shell::module_gesture`]), and the recap lists it with every other
//!   change. Nothing is saved. A drag let go on nothing is cancelled by the shell and never arrives.
//!
//! What the shell is asked to outline follows Carve, not the other way round: [`Shell::sync_pick`]
//! compares what the selection and the scope tool call for with what
//! the shell was last told, and sends the difference. The selection, the scope (`Only this Dock` ·
//! `All Docks`, dashed) are outlined without a gesture of their own. During a drag the host paints
//! its own hot zone.
//!
//! - A **place** (`pick.placed`) puts a Module on a zone: a module of the one `Add` sheet (the
//!   root's, every module there is, or an object's, what it takes), `Add` on a Module type of the
//!   Library (the zones of every object that takes it) or a module in standby (a row of the sheet, or
//!   `Place` on its banner: it moves there and is shown again) starts
//!   [`Placing`], a state of Pick, which lights Pick if it was off and puts it back when the Place
//!   ends. Like a new object, the column folds to one line (`Placing Battery · Click a zone ·
//!   Cancel`, [`Shell::sync_fold`]) so that it hides no zone, and the shell is told what is carried
//!   ([`Show::carry`]): it follows the pointer with a ghost, outlines the objects that take the
//!   module, opens the zones of the one the pointer comes within 44 px of, and tells the click on a
//!   zone, or in the margin around. [`SettingsModel::apply_place`] writes the draft, the module
//!   appears and plays its outline once ([`Show::fresh`]), Carve unfolds on its `Options`, and the
//!   toast offers `Undo`, as for a drop. The keyboard walks the zones (`Tab`, `Shift+Tab`, the
//!   arrows) and `Enter` puts it there. An object with no module takes the first one in the Center
//!   at once, without a Place. The shell tells a right click as `pick.cancel`; `Esc` (first the
//!   Place, then Pick), `Cancel`, another selection, the panel of the Library closing, the end of
//!   Pick and a page that is not Carve any more all end it here.
//!
//! - A **new object** (`pick.edge_placed`): `Dock` and `Status bar` of the `Add` sheet start a Place
//!   of an object ([`ObjectPlacing`]). The column folds to one line (`Placing Dock · Click an edge ·
//!   Cancel`, [`Shell::sync_fold`]) and the layer of the desktop ([`Shell::sync_layer`] sends it) follows
//!   the pointer with a ghost; within reach of an edge the ghost takes its footprint, in `info` when the
//!   edge is free and in `danger` (with its occupant) when it is not. A click on a free edge writes the
//!   object into the draft and Carve opens on its `Options`; its footprint stays on the layer, `◆ New`,
//!   until `Save` or `Discard`. `Esc`, `Cancel` and a right click on the layer end the Place and write
//!   nothing; the arrows and `Tab` walk the free edges and `Enter` puts the object on the one the
//!   keyboard stands on. Like a Place, it lights Pick when it was off and puts it back when it ends;
//!   the layer lives on with its drafts, the core empties it when this window closes.
//!
//! In the full window (`Extended`) Pick and Place work the same, from the page Carve. The window
//! does not fold: the line of a Place is the foot of the page ([`Shell::place_foot`]), and the window stands
//! above the Docks and the Bars while something is placed, so that the layer of the desktop, which lies just
//! beneath it, covers them without covering `Cancel` ([`Shell::sync_fold`]). `Esc` reaches Pick through the
//! hotkey there too, but only while Pick is on ([`Shell::sync_hotkey`]); another page of Settings ends
//! everything the editor asked of the desktop ([`Shell::carve_page_left`]).
//!
//! Pick ends with `Esc` (in the window, or by hotkey while Carve is behind another window), with the
//! toggle, when the column is minimized (`H`, `-`), when Carve is left or when the editor is not Carve any
//! more: the shell gives the clicks back. The keys and the header button are in
//! [`crate::carve::pick`].
//!
//! [`SettingsModel::apply_drop`]: loof_settings_model::SettingsModel::apply_drop
//! [`SettingsModel::apply_place`]: loof_settings_model::SettingsModel::apply_place
//! [`Show::carry`]: loof_ipc::pick::PickEvent::Show
//! [`Show::fresh`]: loof_ipc::pick::PickEvent::Show

use std::time::Duration;

use gpui::{
    AnyElement, App, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Rgba,
    SharedString, Styled, Window, actions, div, px,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::pose::Bezier;
use loof_gpui_kit::toast::ToastKind;
use loof_gpui_kit::tokens::{Tokens, tokens};
use loof_ipc::pick::{
    Accepts, Chain, DropTarget, PickEvent, Place, SampleKind, Side, Target, method,
};
use loof_settings_model::SettingsModel;
use loof_settings_model::carve::{Face, Object, Selection};
use loof_settings_model::carve_pick::{
    DropPlan, DropRefusal, DropRequest, Fate, PickLevel, PlacePlan, PlaceRequest, click_level,
    levels, scope_targets, thread, walk as walk_level, zone_of_target, zone_targets,
};
use loof_settings_model::nav::{self, ObjectKind};
use loof_settings_model::objects::{self, Zone};
use loof_settings_model::options::{AddModules, EdgePlace, Scope, default_zone};
use loof_settings_model::overview::Edge;
use serde_json::Value;

use crate::app::Shell;
use crate::carve::pick as keys;

actions!(loof_settings, [TogglePick]);

/// How long the toast of a gesture on a module offers `Undo`.
const UNDO_LIFETIME: Duration = Duration::from_secs(12);

/// What a gesture on a module says and leaves selected.
pub(crate) struct Gesture {
    line: String,
    selection: Selection,
}

/// What a gesture on a module leaves on screen.
#[derive(Clone, Copy)]
enum GestureLeaves {
    /// The page as it is (a chip of the band).
    Page,
    /// The module, on the face and the scope the page had.
    Module,
    /// The page of the module, on its options and for this object only (`Add a module`).
    ModulePage,
}

impl From<DropPlan> for Gesture {
    fn from(plan: DropPlan) -> Self {
        Self {
            line: plan.line(),
            selection: plan.selection(),
        }
    }
}

impl From<PlacePlan> for Gesture {
    fn from(plan: PlacePlan) -> Self {
        Self {
            line: plan.line(false),
            selection: plan.selection(),
        }
    }
}

/// The object the shell brings out for a selection: the Dock or the Status bar itself, or the one a
/// module belongs to. A type (`All Docks`), the Launcher, the popups and the Library are not objects of
/// the desktop.
pub(crate) fn focus_target(object: &Object) -> Option<Target> {
    let (kind, name) = match object {
        Object::Instance { kind, name } => (kind, name),
        Object::Module { kind, instance, .. } => (kind, instance),
        _ => return None,
    };
    Some(Target {
        node: kind.theme_node().to_owned(),
        instance: Some(name.clone()),
    })
}

/// What the page of `object` holds out besides it: under `All docks` on a Dock's page, every
/// other Dock (the shell keeps out those that hide by themselves), and whether the eye of the page
/// was turned off (`released` is that page), which lets everything hide as usual.
pub(crate) fn held_with(
    object: &Object,
    scope: Scope,
    docks: &[String],
    released: Option<&Object>,
) -> (Vec<Target>, bool) {
    let release = released == Some(object);
    let also = match object {
        Object::Instance {
            kind: ObjectKind::Dock,
            name,
        } if scope == Scope::All => docks
            .iter()
            .filter(|other| *other != name)
            .map(|other| Target {
                node: ObjectKind::Dock.theme_node().to_owned(),
                instance: Some(other.clone()),
            })
            .collect(),
        _ => Vec::new(),
    };
    (also, release)
}

/// What the shell is told to hold open for a page that samples `page`: nothing without a
/// sample; `release` keeps only the question of whether one could be shown (the eye off, `Hold to
/// compare`, `Select on desktop`).
pub(crate) fn sample_event(page: Option<(SampleKind, Option<u32>)>, release: bool) -> PickEvent {
    PickEvent::Sample {
        kind: page.map(|(kind, _)| kind),
        width: page.and_then(|(_, width)| width),
        release: page.is_some() && release,
    }
}

/// Whether a page that samples `kind` shows its eye, given what the shell last answered: the
/// Launcher always, a popup once the shell said a module of the desktop can show one of that kind.
pub(crate) fn sample_has_eye(
    kind: Option<SampleKind>,
    sampled: Option<(SampleKind, bool)>,
) -> bool {
    match kind {
        None => false,
        Some(SampleKind::Launcher) => true,
        Some(kind) => sampled == Some((kind, true)),
    }
}

/// The side of a screen the shell names an edge by.
pub(crate) fn side_of(edge: Edge) -> Side {
    match edge {
        Edge::Top => Side::Top,
        Edge::Bottom => Side::Bottom,
        Edge::Left => Side::Left,
        Edge::Right => Side::Right,
    }
}

fn edge_of(side: Side) -> Edge {
    match side {
        Side::Top => Edge::Top,
        Side::Bottom => Edge::Bottom,
        Side::Left => Edge::Left,
        Side::Right => Edge::Right,
    }
}

/// An edge as the shell is told of it: an edge where an object stands is `taken` and names it
/// (`Bottom · main-dock`). A footprint of the draft is not refused, whatever stands on its edge.
fn place_of(place: &EdgePlace, draft: bool) -> Place {
    let taken = !draft && !place.is_free();
    Place {
        kind: place.kind.type_key().to_owned(),
        monitor: place.monitor.clone(),
        edge: side_of(place.edge),
        thickness: place.thickness,
        insets: [place.insets.0, place.insets.1],
        label: if taken {
            format!("{} \u{b7} {}", place.label, place.taken_by.join(", "))
        } else {
            place.label.clone()
        },
        taken,
    }
}

/// How the column folds and unfolds (`.fold` of the prototype).
const FOLD_EASE: Bezier = Bezier([0.2, 0., 0., 1.]);

/// What the status line says.
pub const STATUS: &str =
    "Click a part of your desktop \u{b7} Shift+click to use it \u{b7} Esc ends";

/// What the status line says while the pointer stands on a part with levels to walk.
pub const STATUS_WALK: &str = "Click a part of your desktop \u{b7} Wheel or \u{2191} \u{2193} for \
                               its levels \u{b7} Shift+click to use it \u{b7} Esc ends";

/// The status line for a pointer on a chain of `levels` levels: the wheel and the arrows are told
/// only when there is more than one level to walk.
pub fn status_line(levels: usize) -> &'static str {
    if levels > 1 { STATUS_WALK } else { STATUS }
}

/// `Ctrl+Alt+P` toggles Pick while Carve has the keyboard.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([gpui::KeyBinding::new("ctrl-alt-p", TogglePick, None)]);
}

/// The click that made the selection: the narrowest place the shell outlines for it, which can be
/// narrower than the selection (`dock.items[firefox]` for the part `dock.items`).
#[derive(Debug, PartialEq)]
struct Clicked {
    selection: Selection,
    outline: Target,
}

/// What Settings knows of Pick.
#[derive(Debug, Default, PartialEq)]
pub struct Picking {
    pub active: bool,
    /// The accent `Start` carried.
    pub accent: Option<String>,
    clicked: Option<Clicked>,
    /// What the shell was last asked to outline.
    pub shown: Option<PickEvent>,
    /// The Module being placed by a click on a zone, while the Add sheet shows its card.
    pub(crate) placing: Option<Placing>,
    /// The new object whose edge the desktop is asked for.
    pub(crate) placing_object: Option<ObjectPlacing>,
    /// The module that has just been placed, for its outline to play once: told with the next
    /// `Show`.
    fresh: Option<Target>,
    /// Where each module type may be dragged to, and the draft it was read from: read again
    /// only when the draft changes, since a `Show` is built with every frame of Carve.
    accepts: Option<(Value, Vec<Accepts>)>,
    /// What lies under the pointer, as the shell last told it, and how far the wheel and the arrows
    /// have walked it.
    hovered: Option<Hovered>,
}

/// The chain under the pointer and the level the user has walked it to. Another chain, or the pointer
/// leaving every box, starts the walk again.
#[derive(Debug, PartialEq)]
struct Hovered {
    surface: String,
    chain: Chain,
    /// An index of the levels of the chain; `None` while nothing has been walked, which is the
    /// narrowest.
    walk: Option<usize>,
}

impl Hovered {
    /// Whether it is the chain `chain` of `surface`.
    fn is(&self, surface: &str, chain: &Chain) -> bool {
        self.surface == surface && self.chain == *chain
    }

    /// What the pointer is on after the shell told `chain` of `surface` (an empty chain is the pointer
    /// leaving that window). The same chain again keeps what was walked, another one starts again, and
    /// leaving a window the pointer is not in any more changes nothing.
    fn after_hover(current: Option<Self>, surface: String, chain: Chain) -> Option<Self> {
        if chain.is_empty() {
            return current.filter(|hovered| hovered.surface != surface);
        }
        match current {
            Some(hovered) if hovered.is(&surface, &chain) => Some(hovered),
            _ => Some(Self {
                surface,
                chain,
                walk: None,
            }),
        }
    }

    /// One step along `levels` (those of the chain), toward the child (`narrower`) or the parent. The
    /// level reached, when it is not the one the step started on: the ends hold.
    fn step(&mut self, levels: &[PickLevel], narrower: bool) -> Option<usize> {
        let last = levels.len().checked_sub(1)?;
        let before = self.walk.map_or(last, |at| at.min(last));
        let at = walk_level(levels, self.walk, narrower);
        self.walk = Some(at);
        (at != before).then_some(at)
    }

    /// The level a click on this chain selects, walked to once and not again.
    fn take_walk(&mut self) -> Option<usize> {
        self.walk.take()
    }
}

/// A new object to place (`Dock`, `Status bar`): the layer of the desktop waits for a click on one of
/// its edges.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ObjectPlacing {
    pub(crate) kind: ObjectKind,
    /// The place the keyboard stands on (an index of the edges told to the shell), until the pointer
    /// moves.
    keyboard: Option<usize>,
    /// Pick was on before: it stays on when the Place ends.
    pub(crate) pick_was_on: bool,
    /// `Move` of the page of an object (owner's review of 20 Nov): the object of that name moves
    /// to the edge clicked, instead of a new one being put there.
    pub(crate) moving: Option<String>,
}

impl ObjectPlacing {
    /// `Placing Dock` and `Click an edge`: the one line of the folded column.
    pub(crate) fn line(&self) -> (String, &'static str) {
        match &self.moving {
            Some(name) => (format!("Moving {name}"), "Click an edge"),
            None => (format!("Placing {}", self.kind.singular()), "Click an edge"),
        }
    }
}

/// What Settings keeps of the layer of the desktop, which outlives Pick (the footprints of a new
/// object stay until Save or Discard).
#[derive(Debug, Default, PartialEq)]
pub struct Layer {
    /// What the shell was last told: the layer, or the empty one that closed it.
    pub told: Option<PickEvent>,
    /// Carve's window is folded to one line while an object is placed.
    pub(crate) folded: bool,
    /// Numbers the folds, so that a newer one takes over from an older one still playing.
    generation: u64,
}

/// A Module to place: the objects whose zones take it and where the keyboard stands. It comes from
/// the `Add` sheet of an object or of the root, from a Module type of the Library (every object that takes it) or
/// from a module in standby (its own object; the click moves it and shows it again).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Placing {
    /// What was selected when the Place began: another selection, or another face, ends it.
    object: Object,
    face: Face,
    from: PlaceFrom,
    /// The Status bars and Docks whose zones are lit, in the order `Tab` walks them.
    objects: Vec<(ObjectKind, String)>,
    /// The one of `objects` the keyboard stands on.
    at: usize,
    module_type: String,
    /// The module's name, as the card and the pill at the pointer say it.
    label: String,
    /// The zone the keyboard stands on, painted hot where the pointer is not.
    zone: Zone,
    /// The selected module: a zone it is in takes the new one right after it.
    after: Option<(Zone, usize)>,
    /// Where the module is in standby, when the Place is to move it and show it again.
    standby: Option<(Zone, usize)>,
    /// Where the module stands on its object (`home`), when the Place is the `Move` of its page:
    /// it goes from there to the zone clicked, on its object or on another one.
    moving: Option<(Zone, usize)>,
    /// The object the selection is in: a toast names any other (`… of Dock main`).
    home: Option<String>,
    /// Pick was on before: it stays on when the Place ends.
    pick_was_on: bool,
    /// The button that carries it from `Add a module` was let go and the desktop asked where it
    /// lands: asked once, whatever hears the button.
    released: bool,
}

/// Where a Place was asked, and so what keeps it going.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlaceFrom {
    /// The `Add` sheet of the selected object: the Place lives as long as the sheet and the selection.
    Sheet,
    /// The `Add` sheet of the root, which offers every object and every module: the same life.
    Everywhere,
    /// The banner of a module in standby: the Place lives as long as the selection and its face.
    Banner,
    /// A Module type of the Library: the Place lives as long as the panel.
    Library,
    /// `Move` of the `Placement` of a placed module (owner's third review of 20 Nov): the Place
    /// lives as long as the module's page.
    Move,
    /// A row of `Add a module` (or `Drag to place` of its detail), dragged out of the window:
    /// the Place lives as long as the sheet and the button held. The column does not fold under the
    /// pointer, the module lands on any object that takes it, and its page opens.
    Tray,
}

impl Placing {
    /// `Placing Battery` and `Click a zone`: the one line of the folded column.
    pub(crate) fn line(&self) -> (String, &'static str) {
        let verb = if self.moving.is_some() {
            "Moving"
        } else {
            "Placing"
        };
        (format!("{verb} {}", self.label), "Click a zone")
    }

    /// The module's name.
    pub(crate) fn label(&self) -> &str {
        &self.label
    }

    /// The object the keyboard stands on.
    fn keyboard(&self) -> Option<&(ObjectKind, String)> {
        self.objects.get(self.at)
    }
}

/// The target of `zone` among the three [`zone_targets`] lists.
fn zone_target_at(targets: &[Target], zone: Zone) -> Option<Target> {
    let at = Zone::ALL.iter().position(|other| *other == zone)?;
    targets.get(at).cloned()
}

/// Where `delta` steps from the zone `zone` of the object `at` lead, along the three zones of each
/// of `count` objects, wrapping.
fn step_stop(count: usize, (at, zone): (usize, Zone), delta: isize) -> (usize, Zone) {
    let zones = Zone::ALL.len() as isize;
    let here = Zone::ALL
        .iter()
        .position(|other| *other == zone)
        .unwrap_or(0) as isize;
    let total = count.max(1) as isize * zones;
    let next = (at as isize * zones + here + delta).rem_euclid(total);
    ((next / zones) as usize, Zone::ALL[(next % zones) as usize])
}

/// The object of `selection` that holds it: the instance itself, or the one a module is in.
fn home_of(object: &Object) -> Option<String> {
    match object {
        Object::Instance { name, .. } => Some(name.clone()),
        Object::Module { instance, .. } => Some(instance.clone()),
        _ => None,
    }
}

/// Where a module put on `zone` by the keyboard goes: right after the selected module when it is in
/// that zone, else at the end of the zone (`len` modules).
fn keyboard_position(after: Option<(Zone, usize)>, zone: Zone, len: usize) -> usize {
    match after {
        Some((at, index)) if at == zone => index + 1,
        _ => len,
    }
}

/// `#rrggbb`, or `#rrggbbaa` when the colour is not opaque: the form `pick.start` accepts.
pub fn accent_hex(color: Rgba) -> String {
    let byte = |value: f32| (value.clamp(0., 1.) * 255.).round() as u8;
    let (r, g, b, a) = (byte(color.r), byte(color.g), byte(color.b), byte(color.a));
    match a {
        255 => format!("#{r:02x}{g:02x}{b:02x}"),
        _ => format!("#{r:02x}{g:02x}{b:02x}{a:02x}"),
    }
}

impl Shell {
    /// Starts Pick, or ends it (`Select on desktop`, `Done`, `Ctrl+Alt+P`). Pick needs the editor
    /// beside the desktop: from the full window it folds it to the column first, and `Done` gives the
    /// full window back ([`Shell::select_on_desktop`]). It drops and places: it waits for the
    /// Keep or the Go back of a shared desktop.
    pub fn toggle_pick(&mut self, cx: &mut Context<Self>) {
        self.select_on_desktop(cx);
    }

    /// Starts Pick where the window is, if it is not on.
    pub(crate) fn begin_select(&mut self, cx: &mut Context<Self>) {
        if !self.picking.active {
            self.start_pick(cx);
        }
    }

    fn start_pick(&mut self, cx: &mut Context<Self>) {
        if !self.can_pick() {
            return;
        }
        let accent = accent_hex(tokens(cx).palette.primary_500);
        self.picking = Picking {
            active: true,
            accent: Some(accent.clone()),
            ..Picking::default()
        };
        self.pick_command(
            method::START,
            &PickEvent::Start {
                accent: Some(accent),
            },
            cx,
        );
        // Everything that is not the shell is dimmed while Pick is on; `End` takes it away.
        self.pick_command(
            method::VEIL,
            &PickEvent::Veil {
                visible: true,
                colour: Some(accent_hex(tokens(cx).colors.scrim.into())),
            },
            cx,
        );
        self.pick_show(cx);
        // In the full window, `Esc` reaches Pick through a hotkey while the desktop has the keyboard.
        self.sync_hotkey();
        cx.notify();
    }

    /// Ends Pick: the shell gives the clicks back and the outlines go. Nothing when it is off.
    pub fn end_pick(&mut self, cx: &mut Context<Self>) {
        if !self.picking.active {
            return;
        }
        // Ended by anything but `Done` (leaving, a change of form): no form to give back.
        self.select_return = None;
        self.picking = Picking::default();
        self.pick_command(method::END, &PickEvent::End, cx);
        // The hotkey of the full window goes with Pick, or it would take the `Esc` of every other
        // application.
        self.sync_hotkey();
        cx.notify();
    }

    /// A press in the page while `Select on desktop` is on: the person is back in Carve to set
    /// what they pointed at, and Pick ends by itself, without `Done`. The window keeps its form: it
    /// does not move under the hand. A Place is a gesture of its own, and ends by its own rules.
    pub(crate) fn settle_select(&mut self, cx: &mut Context<Self>) {
        let placing = self.picking.placing.is_some() || self.picking.placing_object.is_some();
        if self.picking.active && !placing {
            self.end_pick(cx);
        }
    }

    /// A change of form ends what the form had: Pick, the Place and the topmost of the full window
    /// that the Place asked for (the column is topmost on its own account, and the full window
    /// loses it by its own switch).
    pub(crate) fn end_gestures(&mut self, cx: &mut Context<Self>) {
        self.end_placing(cx);
        self.end_pick(cx);
        self.sync_fold(cx);
    }

    /// The page Carve is not shown any more in the full window (a page of Settings took its place):
    /// Pick and the Place end, the object brought out goes, and the quiet outline with it. Called from
    /// the render of that page, every frame, so it does nothing once it has done its work.
    pub(crate) fn carve_page_left(&mut self, cx: &mut Context<Self>) {
        if self.picking.active {
            self.end_placing(cx);
            self.end_pick(cx);
        }
        // The layer folds and unfolds with the placement, which no frame of Carve will now tell.
        if self.layer.folded {
            self.sync_layer(cx);
        }
        let brought_out = matches!(
            self.carve.entry.focus_sent,
            Some(PickEvent::Focus {
                target: Some(_),
                ..
            })
        );
        if brought_out {
            self.release_focus(cx);
        }
        // A popup or the Launcher held open for the page goes with it.
        self.release_sample(cx);
        self.release_compare(cx);
        if std::mem::take(&mut self.carve.entry.swept) {
            self.set_quiet_outline(false, cx);
        }
    }

    /// Sends a command of Pick to the core, which relays it to the shell.
    fn pick_command(&mut self, method: &'static str, event: &PickEvent, cx: &mut Context<Self>) {
        let mut params = event.to_payload();
        if let Some(fields) = params.as_object_mut() {
            fields.remove("action");
        }
        let params = match event {
            PickEvent::End => Value::Null,
            _ => params,
        };
        let call = self.client.call(method, params);
        cx.spawn(async move |_, _| {
            if let Err(error) = call.await {
                eprintln!("[loof-settings] pick: {error}");
            }
        })
        .detach();
    }

    // -----------------------------------------------------------------------------------------
    // What the shell outlines
    // -----------------------------------------------------------------------------------------

    /// What Carve calls for right now.
    fn wanted_show(&self, cx: &App) -> PickEvent {
        let selection = self.carve.selection();
        // The place the last click named, while the selection is still the one it made.
        let named = self
            .picking
            .clicked
            .as_ref()
            .filter(|clicked| {
                clicked.selection.object() == selection.object()
                    && clicked.selection.part() == selection.part()
            })
            .map(|clicked| clicked.outline.clone());
        let outline = named.or_else(|| keys::outline_target(selection));
        let scope = crate::carve::options::scope_of(&self.settings, selection);
        // A Place lights the zones of the object it goes to, the one the keyboard stands on apart,
        // and tells the shell what is carried; nothing else is dashed.
        if let Some(placing) = &self.picking.placing {
            let targets = placing
                .objects
                .iter()
                .flat_map(|(kind, name)| zone_targets(*kind, name))
                .collect();
            let hot = placing
                .keyboard()
                .and_then(|(kind, name)| zone_target_at(&zone_targets(*kind, name), placing.zone));
            return PickEvent::Show {
                selection: outline,
                scope: Vec::new(),
                targets,
                hot,
                carry: Some(placing.label.clone()),
                info: Some(accent_hex(tokens(cx).colors.info.into())),
                fresh: None,
                accepts: Vec::new(),
            };
        }
        // A module dragged out of its object is aimed at the zones of the others that take it, in
        // `info` like a Place's.
        let accepts = self
            .picking
            .accepts
            .as_ref()
            .map_or_else(Vec::new, |(_, accepts)| accepts.clone());
        PickEvent::Show {
            selection: outline,
            scope: scope_targets(selection, scope),
            targets: Vec::new(),
            hot: None,
            carry: None,
            info: (!accepts.is_empty()).then(|| accent_hex(tokens(cx).colors.info.into())),
            fresh: None,
            accepts,
        }
    }

    /// Reads where each module type may be dragged to when the draft is not the one it was last read
    /// from.
    fn refresh_accepts(&mut self) {
        let draft = self.settings.config().draft();
        if self
            .picking
            .accepts
            .as_ref()
            .is_some_and(|(seen, _)| seen == draft)
        {
            return;
        }
        let accepts = self
            .settings
            .module_accepts()
            .into_iter()
            .map(|(module, targets)| Accepts { module, targets })
            .collect();
        self.picking.accepts = Some((draft.clone(), accepts));
    }

    /// Tells the shell what to outline, when it is not what it was last told.
    pub(crate) fn pick_show(&mut self, cx: &mut Context<Self>) {
        if !self.picking.active {
            return;
        }
        self.refresh_accepts();
        let mut wanted = self.wanted_show(cx);
        // A module just placed plays its outline once: it is told with this `Show` and not again.
        if let (
            Some(fresh),
            PickEvent::Show {
                fresh: slot, info, ..
            },
        ) = (self.picking.fresh.take(), &mut wanted)
        {
            *slot = Some(fresh);
            info.get_or_insert_with(|| accent_hex(tokens(cx).colors.info.into()));
        }
        if self.picking.shown.as_ref() == Some(&wanted) {
            return;
        }
        self.pick_command(method::SHOW, &wanted, cx);
        self.picking.shown = Some(wanted);
    }

    // -----------------------------------------------------------------------------------------
    // The object selected, brought out
    // -----------------------------------------------------------------------------------------

    /// The Dock or the Status bar Carve has selected, or the one a selected module belongs to, as the
    /// shell is told to bring it out; none for any other selection, and none while Carve is not on the
    /// desktop (full Settings, the window going or hidden by `H`).
    fn wanted_focus(&self, cx: &App) -> Option<PickEvent> {
        let entry = &self.carve.entry;
        let on_desktop =
            self.on_carve_page() && self.frame.is_visible() && !entry.exiting && !entry.hidden_by_h;
        let selection = self.carve.selection();
        let target = on_desktop
            .then(|| focus_target(selection.object()))
            .flatten();
        let accent = target
            .is_some()
            .then(|| accent_hex(tokens(cx).palette.primary_500));
        // `All docks` on a Dock's page: every other Dock is held out too.
        let scope = crate::carve::options::scope_of(&self.settings, selection);
        let docks = nav::object_instances(self.settings.config().draft(), ObjectKind::Dock);
        let (also, release) = target.as_ref().map_or((Vec::new(), false), |_| {
            held_with(selection.object(), scope, &docks, entry.released.as_ref())
        });
        // The strip the Dock reserves, washed while its `Position` or `Visibility` is worked on
        // (owner's review of 23 Nov): not in `All settings`, not while the Dock is moved.
        let strip = target.is_some()
            && !self.all_is_open()
            && crate::carve::options::page::strip_wanted(
                crate::carve::options::page::is_strip_page(selection.object()),
                self.picking.placing_object.is_some(),
                self.carve
                    .page
                    .strip
                    .working_on(selection.object(), std::time::Instant::now()),
            );
        Some(PickEvent::Focus {
            target,
            accent,
            also,
            release,
            strip,
        })
    }

    /// Whether the page shows the eye (`Shown while you edit`): the page of a Dock that hides
    /// by itself; the `Popups` page when the desktop can show a popup of the surface its part edits;
    /// the Launcher's page when the draft turns it on as a card.
    pub(crate) fn page_holds_view(&self) -> bool {
        let selection = self.carve.selection();
        if let Object::Instance {
            kind: ObjectKind::Dock,
            name,
        } = selection.object()
        {
            return objects::dock_hides(
                self.settings.registry(),
                self.settings.config().draft(),
                name,
            );
        }
        let page = objects::page_sample(
            selection.object(),
            selection.part(),
            selection.reach(),
            self.settings.config().draft(),
        );
        sample_has_eye(page.map(|(kind, _)| kind), self.carve.entry.sampled)
    }

    /// The sample the page holds open on the desktop: a popup on the `Popups` page, the
    /// Launcher on its page, while the editor is on the desktop; released (asked only whether it
    /// could be shown) while its eye is off, `Hold to compare` is held or `Select on desktop` is on.
    fn wanted_sample(&self) -> PickEvent {
        let entry = &self.carve.entry;
        let on_desktop =
            self.on_carve_page() && self.frame.is_visible() && !entry.exiting && !entry.hidden_by_h;
        let selection = self.carve.selection();
        let page = on_desktop
            .then(|| {
                objects::page_sample(
                    selection.object(),
                    selection.part(),
                    selection.reach(),
                    self.settings.config().draft(),
                )
            })
            .flatten();
        let release = entry.released.as_ref() == Some(selection.object())
            || self.carve.compare.is_held()
            || self.picking.active;
        sample_event(page, release)
    }

    /// Tells the shell which sample to hold open, when it is not what it was last told.
    fn sync_sample(&mut self, cx: &mut Context<Self>) {
        let wanted = self.wanted_sample();
        self.send_sample(wanted, cx);
    }

    /// Lets go of the sample held open: Carve is leaving, or is not the editor any more.
    pub(crate) fn release_sample(&mut self, cx: &mut Context<Self>) {
        self.send_sample(sample_event(None, false), cx);
    }

    fn send_sample(&mut self, wanted: PickEvent, cx: &mut Context<Self>) {
        if self.carve.entry.sample_sent.as_ref() == Some(&wanted) {
            return;
        }
        // Nothing was ever held: nothing to let go of.
        if self.carve.entry.sample_sent.is_none() && wanted == sample_event(None, false) {
            return;
        }
        self.pick_command(method::SAMPLE, &wanted, cx);
        self.carve.entry.sample_sent = Some(wanted);
    }

    /// Whether what hides is held in view on this page: not once its eye was turned off.
    pub(crate) fn view_held(&self) -> bool {
        self.carve.entry.released.as_ref() != Some(self.carve.selection().object())
    }

    /// The eye of the page: held in view, or hidden as usual. The next frame tells the shell.
    pub(crate) fn toggle_view_held(&mut self, cx: &mut Context<Self>) {
        let object = self.carve.selection().object().clone();
        self.carve.entry.released = if self.view_held() { Some(object) } else { None };
        cx.notify();
    }

    /// Tells the shell which object to bring out, when it is not the one it was last told. Called with
    /// every frame of Carve, and by what takes the object away.
    pub(crate) fn sync_focus(&mut self, cx: &mut Context<Self>) {
        // A page left forgets its eye: coming back holds what hides in view again.
        if self
            .carve
            .entry
            .released
            .as_ref()
            .is_some_and(|released| released != self.carve.selection().object())
        {
            self.carve.entry.released = None;
        }
        let wanted = self.wanted_focus(cx);
        self.send_focus(wanted, cx);
        // What hides is shown while its page is open, popups and Launcher.
        self.sync_sample(cx);
    }

    /// Lets go of the object brought out, and of the sample held open: Carve is leaving, or is not
    /// the editor any more.
    pub(crate) fn release_focus(&mut self, cx: &mut Context<Self>) {
        self.release_sample(cx);
        self.carve.entry.released = None;
        self.send_focus(
            Some(PickEvent::Focus {
                target: None,
                accent: None,
                also: Vec::new(),
                release: false,
                strip: false,
            }),
            cx,
        );
    }

    fn send_focus(&mut self, wanted: Option<PickEvent>, cx: &mut Context<Self>) {
        let Some(wanted) = wanted else {
            return;
        };
        if self.carve.entry.focus_sent.as_ref() == Some(&wanted) {
            return;
        }
        self.pick_command(method::FOCUS, &wanted, cx);
        self.carve.entry.focus_sent = Some(wanted);
    }

    /// Called with every frame of Carve: brings the outlines of the shell in line with the
    /// selection and the scope.
    pub(crate) fn sync_pick(&mut self, cx: &mut Context<Self>) {
        if !self.picking.active {
            return;
        }
        self.keep_place(cx);
        if !self.picking.active {
            return;
        }
        self.pick_show(cx);
    }

    // -----------------------------------------------------------------------------------------
    // Place
    // -----------------------------------------------------------------------------------------

    /// A click on a row of `Add to Dock main`: the desktop is asked where the module goes.
    /// Place is a state of Pick: Pick is lit when it was off, and the column folds to one line. `false`
    /// when there is nothing to ask the desktop (Carve is not the compact editor, the object is one
    /// the draft has just added, which the desktop does not show before Save, or it holds no module
    /// at all, where the first one can only go in the Center): the caller adds the module straight
    /// away.
    pub(crate) fn begin_place(
        &mut self,
        plan: &AddModules,
        module_type: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(entry) = plan.entry(module_type) else {
            return false;
        };
        if !self.can_pick()
            || self.settings.is_new_instance(plan.kind, &plan.instance)
            || self.holds_no_module(plan.kind, &plan.instance)
        {
            return false;
        }
        let placing = self.placing_of(
            PlaceFrom::Sheet,
            vec![(plan.kind, plan.instance.clone())],
            module_type,
            entry.label.clone(),
            entry.zone,
        );
        self.lay_place(
            Placing {
                after: plan.after,
                ..placing
            },
            window,
            cx,
        );
        true
    }

    /// A row of `Add a module`, or the `Drag to place` of its detail, dragged past the threshold:
    /// the module is carried, the zones of every object that takes it open under the
    /// pointer, and letting go of the button ([`Shell::release_tray_carry`]) puts it where the
    /// pointer stands. `false` when the desktop cannot be asked (Carve is not on the desktop, no
    /// object on it takes the module).
    pub(crate) fn begin_tray_carry(
        &mut self,
        plan: Option<&AddModules>,
        module_type: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.can_pick() {
            return false;
        }
        let mut objects = self.library_add(module_type).unwrap_or_default();
        // The object of the page first, when it takes the module and the desktop shows it.
        if let Some(plan) = plan.filter(|plan| plan.entry(module_type).is_some()) {
            let own = (plan.kind, plan.instance.clone());
            let own_shown = !self.settings.is_new_instance(plan.kind, &plan.instance)
                && !self.holds_no_module(plan.kind, &plan.instance);
            if own_shown {
                objects.retain(|object| *object != own);
                objects.insert(0, own);
            }
        }
        let Some(&(kind, _)) = objects.first() else {
            return false;
        };
        let placing = self.placing_of(
            PlaceFrom::Tray,
            objects,
            module_type,
            self.obj_module_label(module_type),
            default_zone(kind, module_type),
        );
        self.lay_place(placing, window, cx);
        true
    }

    /// `Place on Top bar` of the detail of `Add a module`: the module goes to the end of the
    /// zone `to` says, an unsaved change told by the toast and its `Undo`, and its page opens on the
    /// object ([`Shell::module_gesture_open`]).
    pub(crate) fn add_place_at_end(
        &mut self,
        module_type: &str,
        to: &loof_settings_model::module_picker::Destination,
        cx: &mut Context<Self>,
    ) {
        let request = PlaceRequest::new_module(&to.name, module_type, (to.zone, to.index));
        let elsewhere = home_of(self.carve.selection().object()).as_deref() != Some(&to.name);
        let before = self.settings.config().draft().clone();
        self.module_gesture_open(
            |settings| {
                settings
                    .apply_place(&request)
                    .map(|plan| Gesture {
                        line: plan.line(elsewhere),
                        selection: plan.selection(),
                    })
                    .map_err(|refusal| refusal.to_string())
            },
            cx,
        );
        if *self.settings.config().draft() != before {
            self.flash_module(cx);
        }
    }

    /// The button that carries a module from `Add a module` was let go: the desktop puts it where the
    /// pointer stands (`pick.placed`) or says there is no zone there (`pick.cancel`).
    pub(crate) fn release_tray_carry(&mut self, cx: &mut Context<Self>) {
        let Some(placing) = self
            .picking
            .placing
            .as_mut()
            .filter(|placing| placing.from == PlaceFrom::Tray && !placing.released)
        else {
            return;
        };
        placing.released = true;
        self.pick_command(method::RELEASE, &PickEvent::Release, cx);
    }

    /// Whether a module of `Add a module` is carried now.
    pub(crate) fn carries_from_tray(&self) -> bool {
        self.picking
            .placing
            .as_ref()
            .is_some_and(|placing| placing.from == PlaceFrom::Tray)
    }

    /// Whether the object holds no module in its draft, in any zone, standby included.
    pub(crate) fn holds_no_module(&self, kind: ObjectKind, instance: &str) -> bool {
        Zone::ALL.into_iter().all(|zone| {
            objects::occurrences(self.settings.config().draft(), kind, instance, zone).is_empty()
        })
    }

    /// `Add` on a Module type of the Library: the desktop is asked where it goes, among the zones of
    /// every object that takes it ([`Shell::library_add`]). `false` when there is nothing to click on.
    pub(crate) fn begin_library_place(
        &mut self,
        module_type: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.begin_catalog_place(PlaceFrom::Library, module_type, window, cx)
    }

    /// A Place of a module among the zones of every object that takes it, asked from `from`.
    fn begin_catalog_place(
        &mut self,
        from: PlaceFrom,
        module_type: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.can_pick() {
            return false;
        }
        let Ok(objects) = self.library_add(module_type) else {
            return false;
        };
        let kind = objects
            .first()
            .map_or(ObjectKind::StatusBar, |(kind, _)| *kind);
        let placing = self.placing_of(
            from,
            objects,
            module_type,
            self.obj_module_label(module_type),
            default_zone(kind, module_type),
        );
        self.lay_place(placing, window, cx);
        true
    }

    /// A module in standby, from `Place` on its banner or from a row of the `Add` sheet: the desktop is
    /// asked where it goes, among the zones of its own object; the click moves it there and shows it
    /// again. `false` when there is nothing to click on (Carve is not the compact editor, or the object
    /// is new).
    pub(crate) fn begin_standby_place(
        &mut self,
        object: &Object,
        from: PlaceFrom,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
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
        if !self.can_pick() || self.settings.is_new_instance(*kind, instance) {
            return false;
        }
        let placing = self.placing_of(
            from,
            vec![(*kind, instance.clone())],
            module_type,
            self.obj_module_label(module_type),
            *zone,
        );
        self.lay_place(
            Placing {
                after: Some((*zone, *index)),
                standby: Some((*zone, *index)),
                ..placing
            },
            window,
            cx,
        );
        true
    }

    /// `Move` of the `Placement` of a placed module (owner's third review of 20 Nov): the carry of
    /// the module on the desktop, as when it is dragged with `Select on desktop` on. The editor folds,
    /// the zones of every Bar and Dock that takes it light, its own first; a click puts it there (on
    /// its object or another one) as an unsaved change with the toast and its `Undo`, and its page
    /// comes back where it landed. The keyboard walks the zones (arrows, `Tab`) and `Enter` puts it at
    /// the end of the zone it stands on; `Esc` cancels. `false` when it cannot start.
    pub(crate) fn begin_move_module(
        &mut self,
        object: &Object,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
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
        if self.refuse_while_trying_on(cx)
            || !self.can_pick()
            || self.settings.is_new_instance(*kind, instance)
        {
            return false;
        }
        self.end_placing(cx);
        let own = (*kind, instance.clone());
        let mut objects = self.library_add(module_type).unwrap_or_default();
        objects.retain(|other| *other != own);
        objects.insert(0, own);
        let placing = self.placing_of(
            PlaceFrom::Move,
            objects,
            module_type,
            self.obj_module_label(module_type),
            *zone,
        );
        self.lay_place(
            Placing {
                moving: Some((*zone, *index)),
                ..placing
            },
            window,
            cx,
        );
        true
    }

    /// A Place on what is selected now, the keyboard on the first object.
    fn placing_of(
        &self,
        from: PlaceFrom,
        objects: Vec<(ObjectKind, String)>,
        module_type: &str,
        label: String,
        zone: Zone,
    ) -> Placing {
        let selection = self.carve.selection();
        Placing {
            object: selection.object().clone(),
            face: selection.face(),
            from,
            objects,
            at: 0,
            module_type: module_type.to_owned(),
            label,
            zone,
            after: None,
            standby: None,
            moving: None,
            home: home_of(selection.object()),
            pick_was_on: false,
            released: false,
        }
    }

    /// Starts `placing`: Pick is lit when it was off, and the shell is asked for the zones.
    fn lay_place(&mut self, mut placing: Placing, window: &mut Window, cx: &mut Context<Self>) {
        placing.pick_was_on = self.picking.active;
        if !placing.pick_was_on {
            self.start_pick(cx);
        }
        self.picking.placing = Some(placing);
        // The keys of Place (`Tab`, `Enter`, `Esc`) are Carve's root's: the search field is gone.
        window.focus(&self.root_focus);
        self.pick_show(cx);
        cx.notify();
    }

    /// Ends the Place, if there is one: Pick goes back to what it was, on when it was on.
    pub(crate) fn end_place(&mut self, cx: &mut Context<Self>) {
        let Some(placing) = self.picking.placing.take() else {
            return;
        };
        if placing.pick_was_on {
            self.pick_show(cx);
            cx.notify();
        } else {
            self.end_pick(cx);
        }
        if placing.from == PlaceFrom::Tray {
            self.add_carry_ended(cx);
        }
    }

    /// A Place ends with what it began on: the selection, the face and the Add sheet it came from, or
    /// the panel of the Library; or a Carve that is not compact any more.
    fn keep_place(&mut self, cx: &mut Context<Self>) {
        let Some(placing) = &self.picking.placing else {
            return;
        };
        let selection = self.carve.selection();
        let kept = match placing.from {
            PlaceFrom::Sheet | PlaceFrom::Everywhere | PlaceFrom::Tray => {
                *selection.object() == placing.object
                    && selection.face() == placing.face
                    && self.carve.options.add.as_ref() == Some(&placing.object)
            }
            PlaceFrom::Banner | PlaceFrom::Move => {
                *selection.object() == placing.object && selection.face() == placing.face
            }
            PlaceFrom::Library => self.carve.library,
        };
        if !self.on_carve_page() || !kept {
            self.end_place(cx);
        }
    }

    /// `Tab` (`delta` 1) or `Shift+Tab` (-1) during a Place: the keyboard moves to the next zone, and
    /// on to the next object after the last.
    pub(crate) fn place_step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(placing) = &mut self.picking.placing {
            (placing.at, placing.zone) =
                step_stop(placing.objects.len(), (placing.at, placing.zone), delta);
            self.pick_show(cx);
            cx.notify();
        }
    }

    /// `Enter` during a Place: the module goes to the zone the keyboard stands on.
    pub(crate) fn place_here(&mut self, cx: &mut Context<Self>) {
        let Some(placing) = &self.picking.placing else {
            return;
        };
        let Some((kind, surface)) = placing.keyboard() else {
            return;
        };
        let len =
            objects::occurrences(self.settings.config().draft(), *kind, surface, placing.zone)
                .len();
        let at = (
            placing.zone,
            keyboard_position(placing.after, placing.zone, len),
        );
        let surface = surface.clone();
        self.place_on(&surface, at, cx);
    }

    /// Puts the module being placed on a zone of `surface`, at `at`, and ends the Place: a refusal (a
    /// stale zone, a module the object no longer takes) is a toast and changes nothing, the sheet
    /// being back with what the object takes now. A module in standby moves there and is shown
    /// again; a module of the Library or of the root's sheet is selected on its `Options`, the panel
    /// having done its job.
    fn place_on(&mut self, surface: &str, at: (Zone, usize), cx: &mut Context<Self>) {
        let Some(placing) = self.picking.placing.take() else {
            return;
        };
        let elsewhere = placing.home.as_deref() != Some(surface);
        let before = self.settings.config().draft().clone();
        // `Move`: the module goes from where it stands, as a drag of it on the desktop does, and its
        // page follows it.
        if let (Some(from), Some(home)) = (placing.moving, placing.home.as_deref()) {
            let request = DropRequest {
                surface: home.to_owned(),
                module_type: placing.module_type.clone(),
                from,
                to: Some(at),
                to_surface: elsewhere.then(|| surface.to_owned()),
                fate: Fate::Zone,
            };
            self.module_gesture_told(
                |settings| {
                    settings
                        .apply_drop(&request)
                        .map(Into::into)
                        .map_err(|refusal| settings.drop_refusal_line(&request, refusal))
                },
                cx,
            );
            if placing.pick_was_on {
                self.pick_show(cx);
            } else {
                self.end_pick(cx);
            }
            if *self.settings.config().draft() != before {
                self.flash_module(cx);
            }
            return;
        }
        let request = match placing.standby {
            Some(from) => PlaceRequest::from_standby(surface, &placing.module_type, from, at),
            None => PlaceRequest::new_module(surface, &placing.module_type, at),
        };
        let write = |settings: &mut SettingsModel| {
            settings.apply_place(&request).map(|plan| Gesture {
                line: plan.line(elsewhere),
                selection: plan.selection(),
            })
        };
        // A module carried from `Add a module` opens its page, as `Place on …` does.
        if placing.from == PlaceFrom::Tray {
            self.module_gesture_open(|settings| write(settings).map_err(|e| e.to_string()), cx);
        } else {
            self.module_gesture_from(write, false, cx);
        }
        let written = *self.settings.config().draft() != before;
        // The Library and the root are not the module's: it opens on its page.
        if matches!(placing.from, PlaceFrom::Library | PlaceFrom::Everywhere)
            && matches!(self.carve.selection().object(), Object::Module { .. })
        {
            self.carve.library = false;
        }
        if placing.pick_was_on {
            self.pick_show(cx);
        } else {
            self.end_pick(cx);
        }
        // The module appears on the desktop: its outline plays once, Pick or not.
        if written {
            self.flash_module(cx);
        }
        if placing.from == PlaceFrom::Tray {
            self.add_carry_ended(cx);
        }
    }

    /// The module just added, which is selected, plays its outline once when the desktop shows it
    /// (`fresh`, 560 ms): not for a module of an object the draft has just added, which the desktop
    /// does not show before Save. Told with the next `Show` of Pick, or alone when Pick is off.
    pub(crate) fn flash_module(&mut self, cx: &mut Context<Self>) {
        let selection = self.carve.selection().clone();
        self.flash_selection(&selection, cx);
    }

    /// [`Self::flash_module`] for the module `selection` names, selected or not (a module of the
    /// tray lands without leaving the page of its object).
    pub(crate) fn flash_selection(&mut self, selection: &Selection, cx: &mut Context<Self>) {
        let Object::Module { kind, instance, .. } = selection.object() else {
            return;
        };
        if self.settings.is_new_instance(*kind, instance) {
            return;
        }
        let Some(target) = keys::outline_target(selection) else {
            return;
        };
        self.picking.fresh = Some(target.clone());
        if self.picking.active {
            self.pick_show(cx);
            return;
        }
        self.picking.fresh = None;
        let alone = PickEvent::Show {
            selection: None,
            scope: Vec::new(),
            targets: Vec::new(),
            hot: None,
            carry: None,
            info: Some(accent_hex(tokens(cx).colors.info.into())),
            fresh: Some(target),
            accepts: Vec::new(),
        };
        self.pick_command(method::SHOW, &alone, cx);
        self.picking.shown = Some(alone);
    }

    /// A click on a zone of the desktop while a Place carries a module.
    fn adopt_placed(&mut self, surface: &str, to: DropTarget, cx: &mut Context<Self>) {
        // A click told after the Place ended (it was cancelled while the event was on its way) is not
        // a Place, nor is one on an object that does not take the module.
        let Some(placing) = &self.picking.placing else {
            return;
        };
        if !placing.objects.iter().any(|(_, name)| name == surface) {
            return;
        }
        let zone = zone_of_target(&Target {
            node: to.node,
            instance: to.instance,
        });
        if let Some(zone) = zone {
            self.place_on(surface, (zone, to.index), cx);
        }
    }

    // -----------------------------------------------------------------------------------------
    // A new object
    // -----------------------------------------------------------------------------------------

    /// `Dock` or `Status bar` of the `Add` sheet: the desktop is asked on which edge the new
    /// object goes. Place is a state of Pick, lit when it was off; the column folds to one line
    /// (`Placing Dock · Click an edge · Cancel`) so that it hides no edge, and the layer of the desktop
    /// follows the pointer with a ghost of the object (the next frame tells the shell, so that it is not
    /// one more event on the heels of `Start`). `false` when Carve is not the compact editor, where
    /// there is no desktop to ask.
    pub(crate) fn begin_place_object(
        &mut self,
        kind: ObjectKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.can_pick() {
            return false;
        }
        self.end_place(cx);
        self.end_object_place(cx);
        let pick_was_on = self.picking.active;
        if !pick_was_on {
            self.start_pick(cx);
        }
        self.picking.placing_object = Some(ObjectPlacing {
            kind,
            keyboard: None,
            pick_was_on,
            moving: None,
        });
        // The keys of Place (arrows, `Tab`, `Enter`, `Esc`) are Carve's root's: the search field is gone.
        window.focus(&self.root_focus);
        cx.notify();
        true
    }

    /// `Move` of the `Position` of a Bar or a Dock (owner's review of 20 Nov): the gesture of a new
    /// object ([`Self::begin_place_object`]), for this one. The free edges of every screen light, the
    /// keyboard walks them (arrows, `Tab`, `Enter`), `Esc` cancels; a click moves the object there
    /// as an unsaved change, with the toast and its `Undo` of Home's map, and the page comes back.
    /// The edge it stands on is not free: a click there does nothing. `false` when it cannot start.
    pub(crate) fn begin_move_object(
        &mut self,
        kind: ObjectKind,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.refuse_while_trying_on(cx) || !self.begin_place_object(kind, window, cx) {
            return false;
        }
        if let Some(placing) = &mut self.picking.placing_object {
            placing.moving = Some(name.to_owned());
        }
        cx.notify();
        true
    }

    /// Moves the instance `name` to `edge` of the screen `monitor`, in the draft: what a drop on
    /// Home's map writes, said by the same toast with `Undo`.
    fn move_object(
        &mut self,
        kind: ObjectKind,
        name: &str,
        monitor: &str,
        edge: Edge,
        cx: &mut Context<Self>,
    ) {
        let monitors = self.objects.info.clone();
        let label = self
            .settings
            .edge_places(kind, &monitors)
            .into_iter()
            .find(|place| place.monitor == monitor && place.edge == edge)
            .map(|place| place.label)
            .unwrap_or_default();
        let before = self.settings.config().draft().clone();
        if let Some(placed) = self
            .settings
            .place_instance(kind, name, &monitors, monitor, edge)
        {
            let line = crate::home_gestures::placed_line(name, placed, &label);
            self.home_gesture_done(
                before,
                line,
                loof_settings_model::state::InstanceUndo::Draft,
                cx,
            );
        }
    }

    /// Ends the placement of a new object, if there is one: Pick goes back to what it was, on when it
    /// was on, and the column unfolds ([`Shell::sync_layer`]).
    pub(crate) fn end_object_place(&mut self, cx: &mut Context<Self>) {
        let Some(placing) = self.picking.placing_object.take() else {
            return;
        };
        // The layer is told first, so that it already holds the draft's footprints when Pick ends:
        // its windows go on from the Place to the draft without closing.
        self.sync_layer(cx);
        if placing.pick_was_on {
            self.pick_show(cx);
        } else {
            self.end_pick(cx);
        }
        cx.notify();
    }

    /// A placement of an object ends with the editor being Carve; `Pick` ending ends it with itself.
    fn keep_object_place(&mut self, cx: &mut Context<Self>) {
        if self.picking.placing_object.is_some() && !self.on_carve_page() {
            self.end_object_place(cx);
        }
    }

    /// The free places of the layer, in the order the keyboard walks them: the indices, in the list
    /// told to the shell, of the edges where nothing stands.
    fn free_places(&self, kind: ObjectKind) -> Vec<usize> {
        self.settings
            .edge_places(kind, &self.objects.info)
            .iter()
            .enumerate()
            .filter(|(_, place)| place.is_free())
            .map(|(index, _)| index)
            .collect()
    }

    /// An arrow or `Tab` (`delta` 1) or `Shift+Tab` (-1) while an object is placed: the keyboard moves
    /// to the next free place, wrapping. An occupied edge is not on the way: it cannot be chosen.
    pub(crate) fn place_object_step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(placing) = &self.picking.placing_object else {
            return;
        };
        let free = self.free_places(placing.kind);
        if free.is_empty() {
            return;
        }
        let at = placing
            .keyboard
            .and_then(|place| free.iter().position(|free| *free == place));
        let next = match at {
            Some(at) => (at as isize + delta).rem_euclid(free.len() as isize) as usize,
            None if delta > 0 => 0,
            None => free.len() - 1,
        };
        if let Some(placing) = &mut self.picking.placing_object {
            placing.keyboard = Some(free[next]);
        }
        cx.notify();
    }

    /// `Enter` while an object is placed: the object goes to the free place the keyboard stands on.
    pub(crate) fn place_object_here(&mut self, cx: &mut Context<Self>) {
        let Some(placing) = &self.picking.placing_object else {
            return;
        };
        let (kind, Some(index)) = (placing.kind, placing.keyboard) else {
            return;
        };
        let Some(place) = self
            .settings
            .edge_places(kind, &self.objects.info)
            .into_iter()
            .nth(index)
            .filter(EdgePlace::is_free)
        else {
            return;
        };
        self.put_object(kind, &place.monitor, place.edge, cx);
    }

    /// A click on a free place of the layer.
    fn adopt_edge_placed(&mut self, kind: &str, monitor: &str, edge: Side, cx: &mut Context<Self>) {
        // A click told after the placement ended (it was cancelled while the event was on its way) is
        // not one, nor is one on an edge that is not free any more.
        let Some(placing) = &self.picking.placing_object else {
            return;
        };
        if ObjectKind::of_type_key(kind) != Some(placing.kind) {
            return;
        }
        let (kind, edge) = (placing.kind, edge_of(edge));
        let free = self
            .settings
            .edge_places(kind, &self.objects.info)
            .iter()
            .any(|place| place.monitor == monitor && place.edge == edge && place.is_free());
        if free {
            self.put_object(kind, monitor, edge, cx);
        }
    }

    /// Writes the new object into the draft on `edge` of the screen `monitor` and selects it, on its
    /// `Options`. Nothing is saved: its footprint stays on the layer, `◆ New`, until `Save` or
    /// `Discard`. The placement ends, the column unfolds.
    fn put_object(&mut self, kind: ObjectKind, monitor: &str, edge: Edge, cx: &mut Context<Self>) {
        // `Move`: the object of the page goes there, and its page stays.
        let moving = self
            .picking
            .placing_object
            .as_ref()
            .and_then(|placing| placing.moving.clone());
        if let Some(name) = moving {
            self.move_object(kind, &name, monitor, edge, cx);
            self.end_object_place(cx);
            return;
        }
        let choices = self
            .settings
            .add_objects_plan(Some(kind), &self.objects.info);
        // The new object opens on its page.
        self.opt_add_object(&choices, kind, monitor, edge, cx);
        self.end_object_place(cx);
    }

    /// The right click on the layer or on a surface: nothing was written, the placement ends.
    fn adopt_cancel(&mut self, cx: &mut Context<Self>) {
        self.end_placing(cx);
    }

    // -----------------------------------------------------------------------------------------
    // The layer of the desktop
    // -----------------------------------------------------------------------------------------

    /// What the layer of the desktop is asked to say: the edges of the object being placed, the
    /// occupied ones refused, the one the keyboard stands on, and the footprints of the new objects of
    /// the draft. Colours are the edited Theme's: its `info` for a place that can receive, its `danger`
    /// for one in use, its primary for the draft.
    fn wanted_layer(&self, cx: &App) -> PickEvent {
        let t = tokens(cx);
        let hex = |colour: gpui::Hsla| Some(accent_hex(colour.into()));
        let monitors = &self.objects.info;
        let placing = self.picking.placing_object.as_ref();
        let places: Vec<EdgePlace> = placing.map_or_else(Vec::new, |placing| {
            self.settings.edge_places(placing.kind, monitors)
        });
        let drafts = if self.has_new_object() {
            self.settings.draft_places(monitors)
        } else {
            Vec::new()
        };
        PickEvent::Layer {
            // The ghost under the pointer: the object moved by its name, a new one by its kind.
            name: placing.map_or_else(String::new, |placing| {
                placing
                    .moving
                    .clone()
                    .unwrap_or_else(|| placing.kind.singular().to_owned())
            }),
            places: places.iter().map(|place| place_of(place, false)).collect(),
            drafts: drafts.iter().map(|place| place_of(place, true)).collect(),
            hot: placing
                .and_then(|placing| placing.keyboard)
                .filter(|hot| *hot < places.len()),
            under: Some(self.frame.hwnd() as i64).filter(|handle| *handle > 0),
            accent: Some(accent_hex(t.palette.primary_500)),
            info: hex(t.colors.info),
            danger: hex(t.colors.danger),
        }
    }

    /// The draft holds an object that the saved configuration does not.
    fn has_new_object(&self) -> bool {
        [ObjectKind::StatusBar, ObjectKind::Dock]
            .into_iter()
            .any(|kind| {
                let saved = nav::object_instances(self.settings.config().baseline(), kind);
                nav::object_instances(self.settings.config().draft(), kind)
                    .iter()
                    .any(|name| !saved.contains(name))
            })
    }

    /// Called with every frame of Carve, Pick or not: tells the shell what the layer of the desktop
    /// says when it is not what it was last told, and folds or unfolds the column with the placement.
    pub(crate) fn sync_layer(&mut self, cx: &mut Context<Self>) {
        self.keep_object_place(cx);
        let wanted = self.wanted_layer(cx);
        let silent = matches!(
            &wanted,
            PickEvent::Layer { places, drafts, .. } if places.is_empty() && drafts.is_empty()
        );
        // Nothing is said of a layer that was never asked for; an empty one is said once it closes.
        let told = self.layer.told.as_ref();
        if told != Some(&wanted) && !(told.is_none() && silent) {
            self.pick_command(method::LAYER, &wanted, cx);
            self.layer.told = Some(wanted);
        }
        self.sync_fold(cx);
    }

    /// The line of the folded column while something is placed: what, and what to click.
    pub(crate) fn fold_line(&self) -> Option<(String, &'static str)> {
        match (&self.picking.placing_object, &self.picking.placing) {
            (Some(object), _) => Some(object.line()),
            // A module dragged from `Add a module`: the sheet stays where the button was pressed.
            (None, Some(module)) if module.from == PlaceFrom::Tray => None,
            (None, Some(module)) => Some(module.line()),
            (None, None) => None,
        }
    }

    /// The Bar or the Dock `name` is being moved: `Move` of its page reads `Cancel`.
    pub(crate) fn is_moving_object(&self, kind: ObjectKind, name: &str) -> bool {
        self.picking
            .placing_object
            .as_ref()
            .is_some_and(|placing| placing.kind == kind && placing.moving.as_deref() == Some(name))
    }

    /// A placed module is being moved from its page: its `Move` reads `Cancel`.
    pub(crate) fn is_moving_module(&self) -> bool {
        self.picking
            .placing
            .as_ref()
            .is_some_and(|placing| placing.moving.is_some())
    }

    /// Ends the Place of a module or of a new object, whichever is going.
    pub(crate) fn end_placing(&mut self, cx: &mut Context<Self>) {
        self.end_place(cx);
        self.end_object_place(cx);
    }

    /// The folded column: `Placing Dock · Click an edge · Cancel`, `Placing Battery · Click a zone ·
    /// Cancel`, one line, in the window that [`Shell::sync_fold`] has made as small as it. `Cancel`
    /// and `Esc` end the Place.
    pub(crate) fn place_line(
        &mut self,
        t: &Tokens,
        (what, hint): (String, &'static str),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity();
        div()
            .id("carve-place-line")
            .size_full()
            .flex()
            .items_center()
            .gap(px(t.spacing.sm))
            .px(px(t.spacing.md))
            .child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .text_size(px(t.typography.small))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.text_strong)
                    .child(SharedString::from(what)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .ellipsis()
                    .text_size(px(t.typography.small))
                    .text_color(t.colors.text_muted)
                    .child(hint),
            )
            .child(
                Button::new("opt-place-cancel", "Cancel")
                    .small()
                    .key_hint("Esc")
                    .on_click(move |_, cx| entity.update(cx, |shell, cx| shell.end_placing(cx))),
            )
            .into_any_element()
    }

    /// The column is folded to one line while an object is placed, and unfolded otherwise.
    fn sync_fold(&mut self, cx: &mut Context<Self>) {
        let wanted = self.fold_line().is_some();
        if wanted == self.layer.folded {
            return;
        }
        self.layer.folded = wanted;
        // The full window does not fold (its line is the foot of the page, `Shell::place_foot`), but
        // the layer of the desktop lies just beneath it, so it must stand above the Docks and the
        // Bars for as long as something is placed.
        if self.is_extended() {
            let hwnd = self.frame.hwnd();
            if hwnd > 0 {
                cx.spawn(async move |this, cx| {
                    // A window that became the column meanwhile is topmost on its own account.
                    let still_full = this
                        .read_with(cx, |shell, _| shell.is_extended())
                        .unwrap_or(false);
                    if !still_full {
                        return;
                    }
                    crate::frame::pin_on_top(hwnd, wanted);
                    // The host sets the layer beneath the editor each time it is told: say it again
                    // now that the editor stands where it will, or the layer would stay on the
                    // wrong side of the Docks.
                    let _ = this.update(cx, |shell, cx| {
                        // An empty layer is not said twice: what was told stays told.
                        let told = shell.layer.told.take();
                        shell.sync_layer(cx);
                        if shell.layer.told.is_none() {
                            shell.layer.told = told;
                        }
                    });
                })
                .detach();
            }
            return;
        }
        let fold = if wanted {
            self.frame.fold()
        } else {
            self.frame.unfold()
        };
        self.layer.generation += 1;
        let generation = self.layer.generation;
        let reduced = crate::motion::reduced_motion();
        cx.spawn(async move |this, cx| {
            if let Some(fold) = fold {
                // A newer fold or unfold takes over from where the window is.
                let current = |cx: &mut gpui::AsyncApp| {
                    this.read_with(cx, |shell, _| shell.layer.generation == generation)
                        .unwrap_or(false)
                };
                let started = std::time::Instant::now();
                loop {
                    let elapsed = started.elapsed().as_secs_f32() * 1000.;
                    let progress = if reduced {
                        1.
                    } else {
                        (elapsed / crate::frame::FOLD_MS).min(1.)
                    };
                    if !current(cx) {
                        return;
                    }
                    fold.apply(FOLD_EASE.at(progress));
                    if progress >= 1. {
                        break;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(16))
                        .await;
                }
            }
            let _ = this.update(cx, |shell, _| shell.frame.settle_fold(wanted));
        })
        .detach();
    }

    // -----------------------------------------------------------------------------------------
    // What the shell says
    // -----------------------------------------------------------------------------------------

    /// A `pick` event of the core. Hovering is the shell's own business (it names the part under
    /// the pointer itself, Settings only keeps the chain to walk); a click selects and a drop writes
    /// the draft.
    pub fn adopt_pick_event(&mut self, payload: &Value, cx: &mut Context<Self>) {
        let Ok(event) = PickEvent::from_payload(payload) else {
            return;
        };
        // Whether the desktop can show the sample of the page, Pick on or not: the eye follows.
        if let PickEvent::Sampled { kind, available } = event {
            if self.carve.entry.sampled != Some((kind, available)) {
                self.carve.entry.sampled = Some((kind, available));
                cx.notify();
            }
            return;
        }
        if !self.picking.active {
            return;
        }
        // Pick needs the editor to answer it: an editor that is not Carve any more ends it.
        if !self.on_carve_page() {
            self.end_pick(cx);
            return;
        }
        match event {
            PickEvent::Hover { surface, chain } => self.adopt_hover(surface, chain),
            PickEvent::Walk {
                surface,
                chain,
                narrower,
            } => {
                self.walk_chain(&surface, &chain, narrower, cx);
            }
            PickEvent::Select { surface, chain } => self.adopt_select(&surface, &chain, cx),
            PickEvent::Drop {
                surface,
                from,
                to,
                to_surface,
                outside,
                standby,
            } => self.adopt_drop(
                &surface,
                &from,
                (to, to_surface.as_deref()),
                (outside, standby),
                cx,
            ),
            PickEvent::Placed { surface, to } => self.adopt_placed(&surface, to, cx),
            PickEvent::EdgePlaced {
                kind,
                monitor,
                edge,
            } => self.adopt_edge_placed(&kind, &monitor, edge, cx),
            PickEvent::Cancel => self.adopt_cancel(cx),
            _ => {}
        }
    }

    /// The pointer is on another chain, or on none: the walk starts again. The shell tells a chain
    /// once, so the same one again keeps what was walked.
    fn adopt_hover(&mut self, surface: String, chain: Chain) {
        let current = self.picking.hovered.take();
        self.picking.hovered = Hovered::after_hover(current, surface, chain);
    }

    /// One step along the levels of the chain under the pointer, toward the child (`narrower`) or the
    /// parent: the wheel (the shell tells it, with the chain it stood on) and `↑` `↓`. The shell is
    /// told the level reached to outline it and name it; at either end nothing moves and nothing is
    /// told. False for a chain with no level, which is no object of the desktop.
    pub(crate) fn walk_chain(
        &mut self,
        surface: &str,
        chain: &Chain,
        narrower: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let levels = levels(surface, chain);
        if levels.is_empty() {
            return false;
        }
        // The chain the step was made on is the one that counts, whatever was told before it.
        let current = self.picking.hovered.take();
        let Some(mut hovered) = Hovered::after_hover(current, surface.to_owned(), chain.clone())
        else {
            return false;
        };
        let reached = hovered.step(&levels, narrower);
        self.picking.hovered = Some(hovered);
        if let Some(at) = reached {
            let label = thread(&levels, at, &|id| self.carve_label_of(id));
            let told = PickEvent::Walked {
                surface: surface.to_owned(),
                chain: chain.clone(),
                target: levels[at].outline.clone(),
                label,
            };
            self.pick_command(method::WALKED, &told, cx);
        }
        true
    }

    /// `↑` (`narrower`, as the wheel up) and `↓`: a step along the chain under the pointer. False when the
    /// pointer is on no object, so that the keys keep walking the objects of Carve.
    pub(crate) fn walk_hovered(&mut self, narrower: bool, cx: &mut Context<Self>) -> bool {
        let Some((surface, chain)) = self
            .picking
            .hovered
            .as_ref()
            .map(|hovered| (hovered.surface.clone(), hovered.chain.clone()))
        else {
            return false;
        };
        self.walk_chain(&surface, &chain, narrower, cx)
    }

    /// A click: the selection becomes the level the user walked the chain to, else the level of the
    /// funnel the chain gives, on the face Carve is on. A chain that names no object changes nothing.
    fn adopt_select(&mut self, surface: &str, chain: &Chain, cx: &mut Context<Self>) {
        let levels = levels(surface, chain);
        let current = self.carve.selection().clone();
        // A walk is for one click: the next one starts from the funnel again.
        let walked = self
            .picking
            .hovered
            .as_mut()
            .filter(|hovered| hovered.is(surface, chain))
            .and_then(Hovered::take_walk);
        let at = click_level(&levels, Some(&current), walked);
        let Some(level) = levels.get(at) else {
            return;
        };
        let face = current.face();
        // Designated on the desktop: the page writes for this object only.
        let selection = level.selection.clone().with_face(face).designated();
        // Options shows the object, not its parts: it is the object that is outlined there.
        let shown = if face == Face::Options && level.selection.kept_part().is_some() {
            levels
                .iter()
                .rev()
                .find(|other| {
                    other.selection.object() == level.selection.object()
                        && other.selection.kept_part().is_none()
                })
                .unwrap_or(level)
        } else {
            level
        };
        let outline = shown.outline.clone();
        // Designated: its page stays in the column when Pick ends.
        self.note_designation();
        self.pick_select(selection, Some(outline), cx);
        self.tour_note_pointed(cx);
    }

    /// Puts Carve on `selection` and the outlines with it. `outline` is the place a click named.
    pub(crate) fn pick_select(
        &mut self,
        selection: Selection,
        outline: Option<Target>,
        cx: &mut Context<Self>,
    ) {
        // The object first: it closes what belonged to the one left (menu, rename, Add sheet).
        self.carve_select(selection.object().clone(), cx);
        self.carve.select(selection.clone());
        self.picking.clicked = outline.map(|outline| Clicked { selection, outline });
        self.pick_show(cx);
        cx.notify();
    }

    /// A module let go on a zone of its object or of another one (`to_surface`), on the Standby
    /// tile or on the Remove one (`outside`, `standby`): the draft is written, the module is selected
    /// where it landed, and the toast says what happened with `Undo`. An object that does not take the
    /// module is a toast that names it, and nothing is written.
    fn adopt_drop(
        &mut self,
        surface: &str,
        from: &Chain,
        (to, to_surface): (Option<DropTarget>, Option<&str>),
        (outside, standby): (bool, bool),
        cx: &mut Context<Self>,
    ) {
        let target = to.as_ref().map(|to| {
            let zone = Target {
                node: to.node.clone(),
                // The object the zone belongs to: the one `to_surface` names, else the zone's own.
                instance: to_surface
                    .map(str::to_owned)
                    .or_else(|| to.instance.clone()),
            };
            (zone, to.index)
        });
        let request = DropRequest::from_chain_fate(
            surface,
            from,
            target.as_ref().map(|(zone, index)| (zone, *index)),
            fate_of(outside, standby),
        );
        match request {
            Ok(request) => {
                let before = self.settings.config().draft().clone();
                self.module_gesture_told(
                    |settings| {
                        settings
                            .apply_drop(&request)
                            .map(Into::into)
                            .map_err(|refusal| settings.drop_refusal_line(&request, refusal))
                    },
                    cx,
                );
                // Arrived on another object, the module plays its outline once, as a Place does.
                if request.to_surface.is_some() && *self.settings.config().draft() != before {
                    self.flash_module(cx);
                }
            }
            Err(refusal) => self.toast(ToastKind::Info, refusal.to_string(), cx),
        }
    }

    /// Writes a gesture on a module into the draft, selects what it leaves selected and tells it in a
    /// toast with `Undo`, which gives the draft back as long as nothing else has changed it since. A
    /// refusal is a toast and changes nothing.
    pub(crate) fn module_gesture(
        &mut self,
        write: impl FnOnce(&mut SettingsModel) -> Result<Gesture, DropRefusal>,
        cx: &mut Context<Self>,
    ) {
        self.module_gesture_told(
            |settings| write(settings).map_err(|refusal| refusal.to_string()),
            cx,
        );
    }

    /// [`Self::module_gesture`] for a write that words its own refusal (a move that names the object
    /// that does not take the module).
    pub(crate) fn module_gesture_told(
        &mut self,
        write: impl FnOnce(&mut SettingsModel) -> Result<Gesture, String>,
        cx: &mut Context<Self>,
    ) {
        self.module_gesture_staying(write, false, cx);
    }

    /// [`Self::module_gesture`]; `stay`: the selection is left as it is (a gesture from the menu of
    /// a chip of the band, which does not leave the page of the object).
    pub(crate) fn module_gesture_from(
        &mut self,
        write: impl FnOnce(&mut SettingsModel) -> Result<Gesture, DropRefusal>,
        stay: bool,
        cx: &mut Context<Self>,
    ) {
        self.module_gesture_staying(
            |settings| write(settings).map_err(|refusal| refusal.to_string()),
            stay,
            cx,
        );
    }

    fn module_gesture_staying(
        &mut self,
        write: impl FnOnce(&mut SettingsModel) -> Result<Gesture, String>,
        stay: bool,
        cx: &mut Context<Self>,
    ) {
        let next = if stay {
            GestureLeaves::Page
        } else {
            GestureLeaves::Module
        };
        self.module_gesture_then(write, next, cx);
    }

    /// [`Self::module_gesture`] for a module added from `Add a module`: its page opens on its
    /// options, for this object only.
    pub(crate) fn module_gesture_open(
        &mut self,
        write: impl FnOnce(&mut SettingsModel) -> Result<Gesture, String>,
        cx: &mut Context<Self>,
    ) {
        self.module_gesture_then(write, GestureLeaves::ModulePage, cx);
    }

    fn module_gesture_then(
        &mut self,
        write: impl FnOnce(&mut SettingsModel) -> Result<Gesture, String>,
        leaves: GestureLeaves,
        cx: &mut Context<Self>,
    ) {
        let before = self.settings.config().draft().clone();
        let selection_before = self.carve.selection().clone();
        match write(&mut self.settings) {
            Err(line) => self.toast(ToastKind::Info, line, cx),
            Ok(gesture) => {
                self.changed(cx);
                let after = self.settings.config().draft().clone();
                let next = match leaves {
                    GestureLeaves::Page => None,
                    GestureLeaves::Module => Some(
                        gesture
                            .selection
                            .with_face(selection_before.face())
                            .with_scope(selection_before.scope()),
                    ),
                    GestureLeaves::ModulePage => Some(
                        gesture
                            .selection
                            .with_face(Face::Options)
                            .with_scope(Scope::Here),
                    ),
                };
                if let Some(next) = next {
                    self.pick_select(next, None, cx);
                }
                let weak = cx.weak_entity();
                self.toasts.update(cx, |toasts, cx| {
                    toasts.push_with_action(
                        ToastKind::Success,
                        gesture.line,
                        UNDO_LIFETIME,
                        "Undo",
                        move |_, cx| {
                            let (before, after, selection) =
                                (before.clone(), after.clone(), selection_before.clone());
                            let _ = weak.update(cx, |shell, cx| {
                                shell.undo_drop(&before, &after, selection, cx)
                            });
                        },
                        cx,
                    );
                });
            }
        }
    }

    /// `Undo` on the toast of a gesture on a module: the draft goes back to what it was, as long as
    /// nothing else has changed it since.
    pub(crate) fn undo_drop(
        &mut self,
        before: &Value,
        after: &Value,
        selection: Selection,
        cx: &mut Context<Self>,
    ) {
        if self.settings.config().draft() != after {
            self.toast(
                ToastKind::Info,
                "The configuration has changed since: that change can no longer be undone.",
                cx,
            );
            return;
        }
        self.settings.note_undo("module");
        self.settings.config_mut().set_draft(before.clone());
        self.changed(cx);
        self.pick_select(selection, None, cx);
    }

    // -----------------------------------------------------------------------------------------
    // The status line
    // -----------------------------------------------------------------------------------------

    /// The line under the header while Pick is on: what the pointer does now. A Place
    /// says its keys on its card, so the foot keeps the count and Save.
    pub fn pick_status_line(&self, t: &Tokens) -> Option<AnyElement> {
        (self.picking.active
            && self.picking.placing.is_none()
            && self.picking.placing_object.is_none())
        .then(|| {
            let walkable = self
                .picking
                .hovered
                .as_ref()
                .map_or(0, |hovered| levels(&hovered.surface, &hovered.chain).len());
            div()
                .ellipsis()
                .text_size(px(t.typography.small))
                .text_color(t.colors.text_muted)
                .child(status_line(walkable))
                .into_any_element()
        })
    }
}

/// What the shell's drop asks for: the Standby tile, the Remove one (`outside`), or a zone.
fn fate_of(outside: bool, standby: bool) -> Fate {
    match (standby, outside) {
        (true, _) => Fate::Standby,
        (false, true) => Fate::Remove,
        (false, false) => Fate::Zone,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Under `All docks` the page of a Dock holds every other Dock out too; `This dock only`
    /// and any other page hold none. The eye turned off on that page releases everything, and on
    /// another page it does not count.
    #[test]
    fn what_a_page_holds_out_follows_its_scope_and_its_eye() {
        let docks = vec!["main-dock".to_owned(), "dock-2".to_owned()];
        let dock = Object::instance(ObjectKind::Dock, "main-dock");
        let names = |held: &[Target]| -> Vec<String> {
            held.iter()
                .filter_map(|target| target.instance.clone())
                .collect()
        };
        let (also, release) = held_with(&dock, Scope::All, &docks, None);
        assert_eq!(names(&also), ["dock-2"]);
        assert!(also.iter().all(|target| target.node == "dock"));
        assert!(!release);
        let (also, _) = held_with(&dock, Scope::Here, &docks, None);
        assert!(also.is_empty(), "this dock only");
        let bar = Object::instance(ObjectKind::StatusBar, "main");
        assert!(held_with(&bar, Scope::All, &docks, None).0.is_empty());
        let (_, release) = held_with(&dock, Scope::All, &docks, Some(&dock));
        assert!(release, "the eye of this page is off");
        let (_, release) = held_with(&dock, Scope::All, &docks, Some(&bar));
        assert!(!release, "another page's eye");
    }

    /// A page that samples something asks the shell to hold it open, or, released (its eye
    /// off, `Hold to compare`, `Select on desktop`), only whether it could; a page that samples
    /// nothing lets go of everything.
    #[test]
    fn what_a_page_holds_open_and_when_it_is_released() {
        let flyout = Some((SampleKind::Flyout, None));
        assert_eq!(
            sample_event(flyout, false),
            PickEvent::Sample {
                kind: Some(SampleKind::Flyout),
                width: None,
                release: false,
            }
        );
        assert!(matches!(
            sample_event(flyout, true),
            PickEvent::Sample {
                kind: Some(SampleKind::Flyout),
                release: true,
                ..
            }
        ));
        let launcher = sample_event(Some((SampleKind::Launcher, Some(640))), false);
        assert!(matches!(
            launcher,
            PickEvent::Sample {
                width: Some(640),
                ..
            }
        ));
        // Another page, the editor hidden or gone: nothing, released or not.
        let nothing = PickEvent::Sample {
            kind: None,
            width: None,
            release: false,
        };
        assert_eq!(sample_event(None, false), nothing);
        assert_eq!(sample_event(None, true), nothing);
    }

    /// The eye of the Launcher's page shows as soon as it samples; that of the `Popups` page
    /// once the shell answered that a module of the desktop opens a popup of that kind.
    #[test]
    fn the_eye_shows_only_where_a_sample_can_be_shown() {
        assert!(!sample_has_eye(None, Some((SampleKind::Flyout, true))));
        assert!(sample_has_eye(Some(SampleKind::Launcher), None));
        assert!(
            !sample_has_eye(Some(SampleKind::Flyout), None),
            "not answered yet"
        );
        assert!(sample_has_eye(
            Some(SampleKind::Flyout),
            Some((SampleKind::Flyout, true))
        ));
        assert!(!sample_has_eye(
            Some(SampleKind::Panel),
            Some((SampleKind::Panel, false))
        ));
        assert!(
            !sample_has_eye(Some(SampleKind::Panel), Some((SampleKind::Flyout, true))),
            "an answer for another kind"
        );
    }

    /// A Dock or a Status bar, or the one a module belongs to, is brought out on the desktop; a
    /// type, the Launcher and the popups are not objects of it.
    #[test]
    fn only_an_object_of_the_desktop_is_brought_out() {
        let target = |object: &Object| focus_target(object).map(|t| (t.node, t.instance));
        assert_eq!(
            target(&Object::instance(ObjectKind::Dock, "dock-2")),
            Some(("dock".to_owned(), Some("dock-2".to_owned())))
        );
        assert_eq!(
            target(&Object::instance(ObjectKind::StatusBar, "main")),
            Some(("bar".to_owned(), Some("main".to_owned())))
        );
        assert_eq!(
            target(&Object::module(
                ObjectKind::Dock,
                "dock-2",
                Zone::Center,
                0,
                "applications"
            )),
            Some(("dock".to_owned(), Some("dock-2".to_owned())))
        );
        for object in [
            Object::Root,
            Object::Launcher,
            Object::Popups,
            Object::AllModules,
            Object::Type {
                kind: ObjectKind::Dock,
            },
        ] {
            assert_eq!(target(&object), None, "{object:?}");
        }
    }

    fn rgba(r: f32, g: f32, b: f32, a: f32) -> Rgba {
        Rgba { r, g, b, a }
    }

    #[test]
    fn the_accent_is_the_hex_the_shell_accepts() {
        let orchid = rgba(184. / 255., 83. / 255., 202. / 255., 1.);
        assert_eq!(accent_hex(orchid), "#b853ca");
        assert!(loof_ipc::pick::is_valid_accent(&accent_hex(orchid)));
        let glass = rgba(0., 0., 0., 0.5);
        assert_eq!(accent_hex(glass), "#00000080");
        assert!(loof_ipc::pick::is_valid_accent(&accent_hex(glass)));
        // Out of range channels are held at the ends.
        assert_eq!(accent_hex(rgba(2., -1., 0.5, 1.)), "#ff0080");
    }

    #[test]
    fn a_tile_names_the_fate_of_the_drop_and_a_zone_is_the_default() {
        assert_eq!(fate_of(false, true), Fate::Standby);
        assert_eq!(fate_of(true, false), Fate::Remove);
        assert_eq!(fate_of(false, false), Fate::Zone);
    }

    #[test]
    fn an_edge_and_the_side_the_shell_names_it_by_are_one_another() {
        for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
            assert_eq!(edge_of(side_of(edge)), edge);
        }
        assert_eq!(side_of(Edge::Left), Side::Left);
        assert_eq!(edge_of(Side::Bottom), Edge::Bottom);
    }

    fn edge_place(taken_by: &[&str], edge: Edge) -> EdgePlace {
        EdgePlace {
            kind: ObjectKind::Dock,
            monitor: "edid-b".into(),
            edge,
            thickness: 110.,
            insets: (44., 0.),
            label: "Screen 2 \u{b7} Right".into(),
            taken_by: taken_by.iter().map(|name| (*name).to_owned()).collect(),
        }
    }

    #[test]
    fn a_free_edge_is_told_to_the_shell_as_the_model_measures_it() {
        let told = place_of(&edge_place(&[], Edge::Right), false);
        assert_eq!(
            told,
            Place {
                kind: "dock".into(),
                monitor: "edid-b".into(),
                edge: Side::Right,
                thickness: 110.,
                insets: [44., 0.],
                label: "Screen 2 \u{b7} Right".into(),
                taken: false,
            }
        );
        // What the model offers is what the shell accepts.
        let event = PickEvent::Layer {
            name: "Dock".into(),
            places: vec![told],
            drafts: Vec::new(),
            hot: Some(0),
            under: Some(1),
            accent: Some(accent_hex(rgba(0.7, 0.3, 0.8, 1.))),
            info: Some("#4cc2ff".into()),
            danger: Some("#e5636b".into()),
        };
        assert!(PickEvent::from_payload(&event.to_payload()).is_ok());
        assert_eq!(
            ObjectKind::of_type_key(ObjectKind::Dock.type_key()),
            Some(ObjectKind::Dock)
        );
    }

    #[test]
    fn an_occupied_edge_is_refused_and_names_its_occupants_but_a_draft_is_not() {
        let taken = edge_place(&["main-dock", "side"], Edge::Bottom);
        let told = place_of(&taken, false);
        assert!(told.taken);
        assert_eq!(told.label, "Screen 2 \u{b7} Right \u{b7} main-dock, side");
        // The footprint of an object of the draft is its own: it is shown, not refused.
        let draft = place_of(&edge_place(&["new"], Edge::Bottom), true);
        assert!(!draft.taken);
        assert_eq!(draft.label, "Screen 2 \u{b7} Right");
    }

    #[test]
    fn the_folded_line_says_what_is_placed_and_what_to_click() {
        let placing = ObjectPlacing {
            kind: ObjectKind::StatusBar,
            keyboard: None,
            pick_was_on: false,
            moving: None,
        };
        assert_eq!(placing.line(), ("Placing Bar".to_owned(), "Click an edge"));
        // `Move` of the page of an object names it.
        let moving = ObjectPlacing {
            kind: ObjectKind::Dock,
            moving: Some("main-dock".to_owned()),
            ..placing
        };
        assert_eq!(
            moving.line(),
            ("Moving main-dock".to_owned(), "Click an edge")
        );
    }

    #[test]
    fn the_status_line_says_what_the_pointer_does() {
        assert!(STATUS.contains("Shift+click") && STATUS.ends_with("Esc ends"));
        // The wheel and the arrows are told only where there are levels to walk.
        assert_eq!(status_line(0), STATUS);
        assert_eq!(status_line(1), STATUS);
        assert_eq!(status_line(2), STATUS_WALK);
        assert!(
            STATUS_WALK.contains("Wheel or \u{2191} \u{2193}") && STATUS_WALK.ends_with("Esc ends")
        );
    }

    #[test]
    fn the_folded_line_of_a_module_says_what_is_placed_and_that_a_zone_is_clicked() {
        let placing = Placing {
            object: Object::instance(ObjectKind::Dock, "main"),
            face: Face::Options,
            from: PlaceFrom::Sheet,
            objects: vec![(ObjectKind::Dock, "main".to_owned())],
            at: 0,
            module_type: "battery".to_owned(),
            label: "Battery".to_owned(),
            zone: Zone::Center,
            after: None,
            standby: None,
            moving: None,
            home: None,
            pick_was_on: false,
            released: false,
        };
        assert_eq!(
            placing.line(),
            ("Placing Battery".to_owned(), "Click a zone")
        );
        // `Move` of the page of a module carries it from where it stands.
        let moving = Placing {
            from: PlaceFrom::Move,
            moving: Some((Zone::Center, 0)),
            home: Some("main".to_owned()),
            ..placing
        };
        assert_eq!(moving.line(), ("Moving Battery".to_owned(), "Click a zone"));
    }

    #[test]
    fn tab_walks_the_three_zones_and_wraps_both_ways() {
        assert_eq!(step_stop(1, (0, Zone::Start), 1), (0, Zone::Center));
        assert_eq!(step_stop(1, (0, Zone::Center), 1), (0, Zone::End));
        assert_eq!(step_stop(1, (0, Zone::End), 1), (0, Zone::Start));
        assert_eq!(step_stop(1, (0, Zone::Start), -1), (0, Zone::End));
        assert_eq!(step_stop(1, (0, Zone::Center), -1), (0, Zone::Start));
    }

    #[test]
    fn tab_goes_on_to_the_next_object_after_the_last_zone() {
        assert_eq!(step_stop(3, (0, Zone::End), 1), (1, Zone::Start));
        assert_eq!(step_stop(3, (1, Zone::End), 1), (2, Zone::Start));
        assert_eq!(step_stop(3, (2, Zone::End), 1), (0, Zone::Start));
        assert_eq!(step_stop(3, (0, Zone::Start), -1), (2, Zone::End));
        assert_eq!(step_stop(3, (1, Zone::Start), -1), (0, Zone::End));
    }

    #[test]
    fn enter_puts_the_module_after_the_selected_one_in_its_zone_else_at_the_end() {
        let after = Some((Zone::End, 1));
        assert_eq!(keyboard_position(after, Zone::End, 4), 2);
        assert_eq!(keyboard_position(after, Zone::Start, 3), 3);
        assert_eq!(keyboard_position(None, Zone::Center, 0), 0);
    }

    #[test]
    fn the_hot_zone_is_the_target_of_the_zone_the_keyboard_stands_on() {
        let targets = zone_targets(ObjectKind::Dock, "main");
        for (at, zone) in Zone::ALL.into_iter().enumerate() {
            assert_eq!(zone_target_at(&targets, zone), Some(targets[at].clone()));
        }
        assert_eq!(zone_target_at(&[], Zone::Start), None);
        let end = zone_target_at(&targets, Zone::End).expect("a target");
        assert_eq!(end.node, "dock.end");
        assert_eq!(end.instance.as_deref(), Some("main"));
    }

    fn link(node: &str, instance: Option<&str>) -> loof_ipc::pick::Link {
        loof_ipc::pick::Link {
            node: node.to_owned(),
            instance: instance.map(str::to_owned),
            bounds: None,
        }
    }

    /// The mark of an open window in the icon of an application: the Dock, its items, the module, its
    /// part and the mark.
    fn dot() -> Chain {
        vec![
            link(
                "dock.modules.applications.indicators.open-window",
                Some("1:1"),
            ),
            link("dock.modules.applications.indicators", None),
            link("dock.items", Some("firefox")),
            link("dock", Some("main-dock")),
        ]
    }

    #[test]
    fn a_walk_goes_from_the_narrowest_one_level_at_a_time_and_holds_at_both_ends() {
        let chain = dot();
        let levels = levels("main-dock", &chain);
        assert!(levels.len() >= 3, "{}", levels.len());
        let last = levels.len() - 1;
        let mut hovered = Hovered::after_hover(None, "main-dock".into(), chain).unwrap();
        // Nothing walked stands on the narrowest: toward the child there is nowhere to go.
        assert_eq!(hovered.step(&levels, true), None);
        assert_eq!(hovered.step(&levels, false), Some(last - 1));
        assert_eq!(hovered.step(&levels, true), Some(last));
        // All the way up, and then it holds: nothing is told for a step that goes nowhere.
        let mut told = Vec::new();
        for _ in 0..levels.len() + 2 {
            told.extend(hovered.step(&levels, false));
        }
        assert_eq!(told, (0..last).rev().collect::<Vec<_>>());
        assert_eq!(hovered.walk, Some(0));
        assert_eq!(hovered.step(&[], true), None);
    }

    #[test]
    fn another_chain_or_leaving_the_window_starts_the_walk_again() {
        let chain = dot();
        let levels = levels("main-dock", &chain);
        let mut hovered = Hovered::after_hover(None, "main-dock".into(), chain.clone()).unwrap();
        hovered.step(&levels, false);
        assert!(hovered.walk.is_some());
        // The shell tells a chain once: the same one again keeps the walk.
        let hovered = Hovered::after_hover(Some(hovered), "main-dock".into(), chain);
        assert!(
            hovered
                .as_ref()
                .is_some_and(|hovered| hovered.walk.is_some())
        );
        // Another chain: from the narrowest again.
        let other = vec![link("dock", Some("main-dock"))];
        let hovered = Hovered::after_hover(hovered, "main-dock".into(), other.clone());
        assert_eq!(hovered.as_ref().map(|hovered| hovered.walk), Some(None));
        // The same chain on another surface is another chain.
        let hovered = Hovered::after_hover(hovered, "second-dock".into(), other);
        assert_eq!(
            hovered.as_ref().map(|hovered| hovered.surface.as_str()),
            Some("second-dock")
        );
        // Leaving a window the pointer is in no more changes nothing; leaving the one it is in clears.
        let hovered = Hovered::after_hover(hovered, "main-dock".into(), Vec::new());
        assert!(hovered.is_some());
        assert_eq!(
            Hovered::after_hover(hovered, "second-dock".into(), Vec::new()),
            None
        );
    }

    #[test]
    fn a_click_takes_the_level_walked_to_once() {
        let chain = dot();
        let levels = levels("main-dock", &chain);
        let mut hovered = Hovered::after_hover(None, "main-dock".into(), chain).unwrap();
        hovered.step(&levels, false);
        hovered.step(&levels, false);
        let walked = hovered.take_walk();
        assert_eq!(walked, Some(levels.len() - 3));
        assert_eq!(click_level(&levels, None, walked), levels.len() - 3);
        // The next click is the funnel's again.
        assert_eq!(hovered.take_walk(), None);
        assert_eq!(click_level(&levels, None, hovered.take_walk()), 0);
    }
}
