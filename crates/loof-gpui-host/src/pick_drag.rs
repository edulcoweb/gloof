//! Dragging a module while Pick is on (Carve).
//!
//! A press on a module of a Status bar or a Dock, with Pick on, may become a drag: past
//! [`THRESHOLD`] pixels the module comes off, a ghost of it follows the pointer in the window it was
//! picked up in, the zones of its object show as dashed boxes with the one under the pointer filled,
//! and a caret says where it would land among the modules of that zone. Two tiles, the
//! [`Shelf`], come with it: `Standby` and `Remove`, each with its glyph, in the margin of a Dock or in the widest empty
//! stretch of a Bar. Released over a zone, the drag is told to Settings as `pick.drop` (`Drop {
//! surface, from, to }`); released on a tile, as `standby` or `outside` (the removal). A release
//! anywhere else, and `Esc`, cancel it and say nothing. The host writes nothing: the editor turns the
//! drop into a draft, or refuses it.
//!
//! A press that does not move stays a select: the module is only held until the release, then
//! [`Release::Click`] gives back the chain to select. That keeps the funnel of the selection from
//! going one level down every time a drag starts on an already selected module.
//!
//! The state machine below is pure: it reads the boxes of the last painted frame ([`Spot`]s) and the
//! pointer, and answers what to paint and what to send. Nothing animates: the ghost is at the pointer
//! on every move and gone on the release, so reduced motion changes nothing.

use gpui::{App, BorderStyle, Bounds, Hsla, PaintQuad, Window, point, px, size};
use loof_ipc::pick::{Chain, DropTarget};

use crate::pick::{BARE_DOCK, HOT_FILL, Spot, slot_of};

/// How far the pointer travels from the press before the press becomes a drag, in logical pixels.
pub const THRESHOLD: f32 = 6.;

/// How far past the object the pointer of a drag may go and still be over it: a drop that just misses
/// an edge still lands. A module carried to a zone has the wider [`REACH`]: it has no button held to
/// aim with, and the zones open for it before the pointer is over them.
const SLACK: f32 = 8.;

/// How far from the object a pointer carrying a module opens its zones and can place it, in logical
/// pixels ([`loof_ipc::pick::PLACE_REACH`]).
pub(crate) const REACH: f32 = loof_ipc::pick::PLACE_REACH;

/// Size of a tile of the shelf, on the 4 px grid of the design system: a 14 px glyph and the word at
/// 11 px, with 16 px of room at each end. In a band thinner than a tile it gives way to the band.
const TILE: (f32, f32) = (104., 32.);

/// Gap between two tiles, and between the shelf and the capsule it leans on (`--sp-2`).
const TILE_GAP: f32 = 8.;

/// Room kept around a tile inside a band that is thinner than it (`--sp-1`).
const TILE_INSET: f32 = 4.;

/// Radius of a tile: the `lg` radius of the design system, a tile being a control and not a zone.
const TILE_RADIUS: f32 = 12.;

/// Opacity of the dark base under a tile, so that its word reads on any desktop.
const TILE_BASE: f32 = 0.55;

/// Gap between the caret and the module it stands next to.
const CARET_GAP: f32 = 3.;

/// Thickness of the caret.
const CARET: f32 = 2.;

/// A box in window coordinates, as plain numbers: the state machine needs no GPUI types.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Rect {
    fn of(bounds: Bounds<gpui::Pixels>) -> Self {
        Self {
            left: f32::from(bounds.left()),
            top: f32::from(bounds.top()),
            right: f32::from(bounds.right()),
            bottom: f32::from(bounds.bottom()),
        }
    }

    /// A window of that size, at the origin of its own coordinates.
    pub fn of_size(size: gpui::Size<gpui::Pixels>) -> Self {
        Self {
            left: 0.,
            top: 0.,
            right: f32::from(size.width),
            bottom: f32::from(size.height),
        }
    }

    /// The box that spans `along` on the axis and `across` on the other (`x` is the axis when
    /// `horizontal`).
    fn spanning(horizontal: bool, (start, end): (f32, f32), (top, bottom): (f32, f32)) -> Self {
        if horizontal {
            Self {
                left: start,
                right: end,
                top,
                bottom,
            }
        } else {
            Self {
                top: start,
                bottom: end,
                left: top,
                right: bottom,
            }
        }
    }

    pub fn bounds(self) -> Bounds<gpui::Pixels> {
        Bounds::new(
            point(px(self.left), px(self.top)),
            size(px(self.width()), px(self.height())),
        )
    }

    pub fn width(self) -> f32 {
        self.right - self.left
    }

    pub fn height(self) -> f32 {
        self.bottom - self.top
    }

    fn contains(self, (x, y): (f32, f32)) -> bool {
        (self.left..self.right).contains(&x) && (self.top..self.bottom).contains(&y)
    }

    fn union(self, other: Self) -> Self {
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    fn moved(self, (dx, dy): (f32, f32)) -> Self {
        Self {
            left: self.left + dx,
            top: self.top + dy,
            right: self.right + dx,
            bottom: self.bottom + dy,
        }
    }

    /// Distance from the point to the box, `0` inside it.
    fn distance(self, (x, y): (f32, f32)) -> f32 {
        let dx = (self.left - x).max(x - self.right).max(0.);
        let dy = (self.top - y).max(y - self.bottom).max(0.);
        dx.hypot(dy)
    }

    /// The middle of the box.
    pub fn centre(self) -> (f32, f32) {
        ((self.left + self.right) / 2., (self.top + self.bottom) / 2.)
    }

    /// Start, end and centre along an axis (`x` when `horizontal`).
    fn along(self, horizontal: bool) -> (f32, f32, f32) {
        let (start, end) = if horizontal {
            (self.left, self.right)
        } else {
            (self.top, self.bottom)
        };
        (start, end, (start + end) / 2.)
    }
}

/// A drop zone of the object, as the drag lays it out.
#[derive(Clone, Debug, PartialEq)]
pub struct Zone {
    /// The registry node of the zone (`bar.start`, `dock.end`) and which object it belongs to.
    pub node: String,
    pub instance: Option<String>,
    /// 0 Start, 1 Center, 2 End: the first number of the slot of a module.
    pub ordinal: usize,
    /// The room the zone takes: what it holds, or, when it holds nothing, all the free room between
    /// its neighbours.
    pub rect: Rect,
    /// Along the axis, where the first module of an empty zone would appear: against the start of
    /// the object for Start, in the middle of it for Center, against its end for End (the caret
    /// stands there, not in the middle of all the room the zone takes).
    pub anchor: f32,
}

/// A module placed in a zone: the slot `zone:index` its instance names.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Placed {
    ordinal: usize,
    index: usize,
    rect: Rect,
}

/// What the drag knows of the object it is in: its extent, its zones and its modules, all from the
/// boxes the surface tagged in its last painted frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    /// The object as the pointer must stay in it to drop on one of its zones.
    pub object: Option<Rect>,
    /// What the capsules of the object paint, without its zones: the band of a Bar, the capsule of a
    /// Dock. A Dock with nothing in it paints none: its footprint stands for it.
    pub(crate) capsule: Option<Rect>,
    /// Whether the object is a Dock, which has a margin to hold a shelf; a Bar has its band alone.
    pub(crate) dock: bool,
    /// Whether the modules are laid along `x` (a Bar, a Dock on a top or bottom edge).
    pub horizontal: bool,
    pub zones: Vec<Zone>,
    modules: Vec<Placed>,
    /// What each zone that holds something fills, from its first box to its last: the room the shelf
    /// leaves alone.
    occupied: Vec<Rect>,
}

impl Layout {
    pub fn of(spots: &[Spot]) -> Self {
        // A Dock with nothing in it paints no capsule and has no box to tell its zones by: its
        // footprint is its one zone, the Center, wherever it is clicked (the first module of a Dock
        // goes in the middle of it).
        if let Some(bare) = spots
            .iter()
            .find(|spot| spot.target_only && spot.node == BARE_DOCK)
        {
            let footprint = Rect::of(bare.bounds);
            return Self {
                object: Some(footprint),
                capsule: Some(footprint),
                dock: true,
                horizontal: footprint.width() >= footprint.height(),
                zones: vec![Zone {
                    node: "dock.center".to_owned(),
                    instance: bare.instance.clone(),
                    ordinal: 1,
                    rect: footprint,
                    anchor: footprint.along(footprint.width() >= footprint.height()).2,
                }],
                modules: Vec::new(),
                occupied: Vec::new(),
            };
        }
        let capsules: Vec<Rect> = spots
            .iter()
            .filter(|spot| !spot.target_only && matches!(spot.node.as_str(), "bar" | "dock"))
            .map(|spot| Rect::of(spot.bounds))
            .collect();
        let raw: Vec<(&Spot, usize)> = spots
            .iter()
            .filter(|spot| spot.target_only)
            .filter_map(|spot| Some((spot, zone_ordinal(&spot.node)?)))
            .collect();
        let capsule = capsules.iter().copied().reduce(Rect::union);
        let slots = raw
            .iter()
            .map(|(spot, _)| Rect::of(spot.bounds))
            .reduce(Rect::union);
        let horizontal = capsule.or(slots).is_none_or(|r| r.width() >= r.height());
        // The cross extent of a zone is its object's. The object spans its capsules across it and, along
        // the axis, its capsules and the room its zones are laid out in (the headroom of a Dock is not
        // the Dock).
        let cross = capsule.or(slots);
        let object = cross.map(|cross| {
            slots.map_or(cross, |slots| {
                let (start, end, _) = slots.along(horizontal);
                if horizontal {
                    Rect {
                        left: cross.left.min(start),
                        right: cross.right.max(end),
                        ..cross
                    }
                } else {
                    Rect {
                        top: cross.top.min(start),
                        bottom: cross.bottom.max(end),
                        ..cross
                    }
                }
            })
        });
        // What each zone holds: the boxes (modules, applications) whose middle is in its room.
        let holders: Vec<Rect> = spots
            .iter()
            .filter(|spot| !spot.target_only && !matches!(spot.node.as_str(), "bar" | "dock"))
            .map(|spot| Rect::of(spot.bounds))
            .collect();
        let held: Vec<Option<(f32, f32)>> = raw
            .iter()
            .map(|(spot, _)| {
                let (start, end, _) = Rect::of(spot.bounds).along(horizontal);
                holders
                    .iter()
                    .map(|holder| holder.along(horizontal))
                    .filter(|(_, _, middle)| (start..=end).contains(middle))
                    .fold(None, |held: Option<(f32, f32)>, (from, to, _)| {
                        Some(held.map_or((from, to), |(a, b)| (a.min(from), b.max(to))))
                    })
            })
            .collect();
        let (band_start, band_end) = object.map_or((0., 0.), |object| {
            let (start, end, _) = object.along(horizontal);
            (start, end)
        });
        // A zone that holds something keeps what it fills. A zone that holds nothing takes all the free
        // room between the zones that do, or the ends of the band; those that follow one another share
        // it, in the order of the band.
        let mut order: Vec<usize> = (0..raw.len()).collect();
        order.sort_by_key(|&at| raw[at].1);
        let mut along = vec![(0., 0.); raw.len()];
        let (mut at, mut before) = (0, band_start);
        while at < order.len() {
            if let Some(held) = held[order[at]] {
                along[order[at]] = held;
                before = held.1;
                at += 1;
                continue;
            }
            let run = order[at..]
                .iter()
                .take_while(|&&zone| held[zone].is_none())
                .count();
            let after = order
                .get(at + run)
                .and_then(|&zone| held[zone])
                .map_or(band_end, |(start, _)| start);
            let (from, to) = (before.min(after), before.max(after));
            let share = (to - from) / run as f32;
            for (rank, &zone) in order[at..at + run].iter().enumerate() {
                along[zone] = (from + share * rank as f32, from + share * (rank + 1) as f32);
            }
            at += run;
        }
        let across = |(start, end): (f32, f32)| {
            cross.map(|cross| {
                if horizontal {
                    Rect {
                        left: start,
                        right: end,
                        top: cross.top,
                        bottom: cross.bottom,
                    }
                } else {
                    Rect {
                        top: start,
                        bottom: end,
                        left: cross.left,
                        right: cross.right,
                    }
                }
            })
        };
        let zones: Vec<Zone> = raw
            .iter()
            .zip(&along)
            .map(|((spot, ordinal), &span)| {
                let (start, end, middle) = Rect::of(spot.bounds).along(horizontal);
                Zone {
                    node: spot.node.clone(),
                    instance: spot.instance.clone(),
                    ordinal: *ordinal,
                    rect: across(span).unwrap_or_else(|| Rect::of(spot.bounds)),
                    anchor: match ordinal {
                        0 => start,
                        2 => end,
                        _ => middle,
                    },
                }
            })
            .collect();
        let occupied = held
            .iter()
            .flatten()
            .filter_map(|&span| across(span))
            .collect();
        let modules = spots
            .iter()
            .filter(|spot| !spot.target_only && spot.node != "dock.items")
            .filter_map(|spot| {
                let (ordinal, index) = slot_of(spot.instance.as_deref()?)?;
                Some(Placed {
                    ordinal,
                    index,
                    rect: Rect::of(spot.bounds),
                })
            })
            .collect();
        let dock = spots
            .iter()
            .any(|spot| !spot.target_only && spot.node == "dock");
        Self {
            object,
            capsule,
            dock,
            horizontal,
            zones,
            modules,
            occupied,
        }
    }

    /// Where a module let go at `at` would land: the zone nearest to it and the place it takes
    /// there. `None` beyond the object by more than [`SLACK`], and when it has no zone.
    pub fn landing(&self, at: (f32, f32)) -> Option<Over> {
        self.landing_within(at, SLACK)
    }

    /// The same, for a point at most `margin` from the object, in logical pixels: a module carried to
    /// a zone ([`REACH`]) lands from further than one that is dragged.
    pub fn landing_within(&self, at: (f32, f32), margin: f32) -> Option<Over> {
        let object = self.object?;
        if object.distance(at) > margin {
            return None;
        }
        let zone = self.nearest(at)?;
        let (index, caret) = self.insertion(zone, at);
        Some(Over {
            zone: zone.clone(),
            index,
            caret,
        })
    }

    /// How far the point is from the object, in logical pixels; `None` when the surface has none.
    pub fn gap(&self, at: (f32, f32)) -> Option<f32> {
        self.object.map(|object| object.distance(at))
    }

    /// The same object with only the zones `keep` accepts: a module may land in those alone.
    pub fn restricted(mut self, keep: impl Fn(&Zone) -> bool) -> Self {
        self.zones.retain(|zone| keep(zone));
        self
    }

    /// The middle of the widest stretch of `band` along the axis that holds no module, if it is at least
    /// `length` long; the middle of the band otherwise. A zone with nothing in it takes the stretch as
    /// its own, so the tiles may stand in it: the pointer is over a tile, or over the zone.
    fn widest_gap(&self, band: Rect, length: f32) -> f32 {
        let (band_start, band_end, middle) = band.along(self.horizontal);
        let mut busy: Vec<(f32, f32)> = self
            .occupied
            .iter()
            .copied()
            .chain(self.modules.iter().map(|module| module.rect))
            .map(|rect| {
                let (start, end, _) = rect.along(self.horizontal);
                (start, end)
            })
            .collect();
        busy.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut cursor, mut widest) = (band_start, (0., middle));
        // The last stretch runs to the end of the band.
        for (start, end) in busy.into_iter().chain([(band_end, band_end)]) {
            if start - cursor > widest.0 {
                widest = (start - cursor, (cursor + start) / 2.);
            }
            cursor = cursor.max(end);
        }
        if widest.0 >= length { widest.1 } else { middle }
    }

    /// Where a module let go at `at` in `zone` stands among the modules the zone shows: how
    /// many come before it, and how many the zone shows. What the tag over the caret counts
    /// (`2 of 3`), whatever the configuration holds in standby.
    pub fn rank(&self, zone: &Zone, at: (f32, f32)) -> (usize, usize) {
        let pointer = if self.horizontal { at.0 } else { at.1 };
        let here: Vec<&Placed> = self
            .modules
            .iter()
            .filter(|module| module.ordinal == zone.ordinal)
            .collect();
        let before = here
            .iter()
            .filter(|module| module.rect.along(self.horizontal).2 <= pointer)
            .count();
        (before, here.len())
    }

    /// The zone nearest to the point (the first one on a tie).
    fn nearest(&self, at: (f32, f32)) -> Option<&Zone> {
        self.zones.iter().min_by(|a, b| {
            a.rect
                .distance(at)
                .total_cmp(&b.rect.distance(at))
                .then(a.ordinal.cmp(&b.ordinal))
        })
    }

    /// Where a module dropped at `at` in `zone` would land: the number of modules before the caret
    /// (counted in the configuration's indices, which is how the editor reads it) and the caret.
    fn insertion(&self, zone: &Zone, at: (f32, f32)) -> (usize, Rect) {
        let axis = |rect: Rect| rect.along(self.horizontal);
        let pointer = if self.horizontal { at.0 } else { at.1 };
        let mut here: Vec<&Placed> = self
            .modules
            .iter()
            .filter(|module| module.ordinal == zone.ordinal)
            .collect();
        here.sort_by(|a, b| axis(a.rect).0.total_cmp(&axis(b.rect).0));
        let (index, edge) = match here.iter().find(|module| axis(module.rect).2 > pointer) {
            Some(next) => (next.index, axis(next.rect).0 - CARET_GAP),
            None => match here.last() {
                Some(last) => (last.index + 1, axis(last.rect).1 + CARET_GAP),
                None => (0, zone.anchor),
            },
        };
        let z = zone.rect;
        let caret = if self.horizontal {
            Rect {
                left: edge - CARET / 2.,
                right: edge + CARET / 2.,
                top: z.top,
                bottom: z.bottom,
            }
        } else {
            Rect {
                top: edge - CARET / 2.,
                bottom: edge + CARET / 2.,
                left: z.left,
                right: z.right,
            }
        };
        (index, caret)
    }
}

/// `start`, `center` or `end` at the end of a zone node (`bar.start`, `dock.end`) as 0, 1 or 2.
fn zone_ordinal(node: &str) -> Option<usize> {
    let (object, zone) = node.split_once('.')?;
    if !matches!(object, "bar" | "dock") {
        return None;
    }
    ["start", "center", "end"]
        .iter()
        .position(|key| *key == zone)
}

/// The zone under the dragged module and the place it would take in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Over {
    pub zone: Zone,
    /// Insertion index among the modules of the zone, `0` first.
    pub index: usize,
    pub caret: Rect,
}

/// What a tile of the shelf does with the module let go on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tile {
    /// Keeps the module declared, at its place, off the desktop.
    Standby,
    /// Takes the module out of the configuration.
    Remove,
}

impl Tile {
    /// What the tile says on itself.
    fn word(self) -> &'static str {
        match self {
            Self::Standby => "Turn off",
            Self::Remove => "Remove",
        }
    }

    /// Its glyph, on the 18 px grid of the kit's icons: a crescent for the module that waits, a bin
    /// for the one that goes.
    fn glyph(self) -> &'static str {
        match self {
            Self::Standby => {
                r#"<path d="M15.75 9.59A6.75 6.75 0 1 1 8.41 2.25 5.25 5.25 0 0 0 15.75 9.59z"/>"#
            }
            Self::Remove => concat!(
                r#"<path d="M2.25 4.5h13.5"/>"#,
                r#"<path d="M14.25 4.5l-.75 10.5a1.5 1.5 0 0 1-1.5 1.5H6a1.5 1.5 0 0 1-1.5-1.5L3.75 4.5"/>"#,
                r#"<path d="M6 4.5V3a1.5 1.5 0 0 1 1.5-1.5h3A1.5 1.5 0 0 1 12 3v1.5"/>"#,
                r#"<path d="M7.5 8.25v4.5M10.5 8.25v4.5"/>"#,
            ),
        }
    }
}

/// The tiles a drag offers beside the zones of its object, in the order they are laid.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shelf {
    pub tiles: Vec<(Tile, Rect)>,
}

impl Shelf {
    /// The shelf of an object laid out as `layout` in a window of `window` (its own coordinates).
    ///
    /// A Dock holds it in its margin, against the capsule, on the side of the inside of the screen,
    /// centred on the capsule. A Bar has no margin: the tiles stand in the widest empty stretch of the
    /// band, or, when no stretch holds them all, centred on the band, over whatever is there (they come
    /// first when the pointer is tested). Every module can wait, the applications of a Dock too.
    pub fn of(layout: &Layout, window: Rect) -> Self {
        let Some(capsule) = layout.capsule.or(layout.object) else {
            return Self::default();
        };
        let tiles = [Tile::Standby, Tile::Remove];
        let horizontal = layout.horizontal;
        // A tile keeps its words horizontal: along the axis it takes its width on a Bar, its height
        // on a Dock on a side edge.
        let (length, depth) = if horizontal { TILE } else { (TILE.1, TILE.0) };
        let count = tiles.len() as f32;
        let total = length * count + TILE_GAP * (count - 1.);
        let (cross_start, cross_end, cross_middle) = capsule.along(!horizontal);
        let (window_start, window_end, _) = window.along(!horizontal);
        let (before, after) = (cross_start - window_start, window_end - cross_end);
        let toward_inside = after >= before;
        let room = before.max(after);
        let (across, centre) = if layout.dock && room >= depth + TILE_GAP {
            let across = if toward_inside {
                (cross_end + TILE_GAP, cross_end + TILE_GAP + depth)
            } else {
                (cross_start - TILE_GAP - depth, cross_start - TILE_GAP)
            };
            (across, capsule.along(horizontal).2)
        } else {
            let depth = depth.min(cross_end - cross_start - 2. * TILE_INSET).max(0.);
            let across = (cross_middle - depth / 2., cross_middle + depth / 2.);
            (across, layout.widest_gap(capsule, total))
        };
        let (along_start, along_end, _) = window.along(horizontal);
        let start = (centre - total / 2.)
            .min(along_end - total)
            .max(along_start);
        let tiles = tiles
            .iter()
            .enumerate()
            .map(|(at, tile)| {
                let from = start + at as f32 * (length + TILE_GAP);
                let rect = Rect::spanning(horizontal, (from, from + length), across);
                (*tile, rect)
            })
            .collect();
        Self { tiles }
    }

    /// The tile under the point.
    fn at(&self, point: (f32, f32)) -> Option<Tile> {
        self.tiles
            .iter()
            .find(|(_, rect)| rect.contains(point))
            .map(|(tile, _)| *tile)
    }
}

/// A drag in progress.
#[derive(Clone, Debug, PartialEq)]
pub struct Dragging {
    /// The chain of the module that was picked up.
    pub from: Chain,
    /// Its box when it was picked up, and where in it the pointer took it.
    pub module: Rect,
    pub grab: (f32, f32),
    pub pointer: (f32, f32),
    /// The zone it would land in; `None` outside the object, or over a tile.
    pub over: Option<Over>,
    /// The tiles beside its zones, and the one under the pointer.
    pub shelf: Shelf,
    pub tile: Option<Tile>,
}

impl Dragging {
    /// The ghost: the box of the module, carried by the pointer.
    pub fn ghost(&self) -> Rect {
        self.module.moved((
            self.pointer.0 - self.grab.0 - self.module.left,
            self.pointer.1 - self.grab.1 - self.module.top,
        ))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
enum State {
    #[default]
    Idle,
    /// The button is down on a module and has not moved enough to drag it.
    Pressed {
        from: Chain,
        module: Rect,
        press: (f32, f32),
    },
    Dragging(Box<Dragging>),
}

/// What a pointer move did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// No module is held.
    Idle,
    /// Held, but not far enough to drag: nothing changes on screen.
    Pending,
    /// The drag started or went on: repaint.
    Moved,
}

/// Where a dragged module was let go.
#[derive(Clone, Debug, PartialEq)]
pub enum Landing {
    /// On a zone, at a place in it.
    Zone(DropTarget),
    /// On the Standby tile.
    Standby,
    /// On the Remove tile.
    Remove,
}

/// What a release asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum Release {
    /// No module was held.
    Nothing,
    /// The press did not move: it is a select of this chain.
    Click(Chain),
    /// The drag ended on a zone or a tile: tell Settings.
    Drop { from: Chain, landing: Landing },
    /// The drag ended anywhere else: nothing to tell.
    Cancelled,
}

/// The drag of a module in one surface.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PickDrag {
    state: State,
}

impl PickDrag {
    /// The left button went down on `chain` at `at`. Returns whether a module is held: its select
    /// then waits for the release (a click) or never comes (a drag). With Pick off, or on anything
    /// but a module, nothing is held and the press is an ordinary select.
    pub fn press(&mut self, active: bool, chain: &Chain, at: (f32, f32), spots: &[Spot]) -> bool {
        self.state = State::Idle;
        if !active {
            return false;
        }
        let Some(link) = chain.iter().find(|link| {
            link.instance
                .as_deref()
                .is_some_and(|instance| slot_of(instance).is_some())
                && link.node != "dock.items"
        }) else {
            return false;
        };
        let held = spots.iter().find(|spot| {
            !spot.target_only && spot.node == link.node && spot.instance == link.instance
        });
        let Some(held) = held else {
            return false;
        };
        self.state = State::Pressed {
            from: chain.clone(),
            module: Rect::of(held.bounds),
            press: at,
        };
        true
    }

    /// The pointer moved to `at`, in a window of `window`.
    pub fn moved(&mut self, at: (f32, f32), spots: &[Spot], window: Rect) -> Step {
        match &mut self.state {
            State::Idle => Step::Idle,
            State::Pressed {
                from,
                module,
                press,
            } => {
                if (at.0 - press.0).hypot(at.1 - press.1) < THRESHOLD {
                    return Step::Pending;
                }
                let grab = (press.0 - module.left, press.1 - module.top);
                let mut dragging = Dragging {
                    from: std::mem::take(from),
                    module: *module,
                    grab,
                    pointer: at,
                    over: None,
                    shelf: Shelf::default(),
                    tile: None,
                };
                place(&mut dragging, &Layout::of(spots), window);
                self.state = State::Dragging(Box::new(dragging));
                Step::Moved
            }
            State::Dragging(dragging) => {
                dragging.pointer = at;
                place(dragging, &Layout::of(spots), window);
                Step::Moved
            }
        }
    }

    /// The left button went up at `at`, in a window of `window`.
    pub fn release(&mut self, at: (f32, f32), spots: &[Spot], window: Rect) -> Release {
        match std::mem::take(&mut self.state) {
            State::Idle => Release::Nothing,
            State::Pressed { from, .. } => Release::Click(from),
            State::Dragging(mut dragging) => {
                dragging.pointer = at;
                place(&mut dragging, &Layout::of(spots), window);
                let landing = match (dragging.tile, dragging.over) {
                    (Some(Tile::Standby), _) => Landing::Standby,
                    (Some(Tile::Remove), _) => Landing::Remove,
                    (None, Some(over)) => Landing::Zone(DropTarget {
                        node: over.zone.node,
                        instance: over.zone.instance,
                        index: over.index,
                    }),
                    (None, None) => return Release::Cancelled,
                };
                Release::Drop {
                    from: dragging.from,
                    landing,
                }
            }
        }
    }

    /// `Esc`, or Pick ending: whatever was held is let go and nothing is told. True if there was.
    pub fn cancel(&mut self) -> bool {
        !matches!(std::mem::take(&mut self.state), State::Idle)
    }

    /// A module is held or dragged: the pointer is the drag's, not the hover's.
    pub fn busy(&self) -> bool {
        !matches!(self.state, State::Idle)
    }

    pub fn dragging(&self) -> Option<&Dragging> {
        match &self.state {
            State::Dragging(dragging) => Some(dragging),
            _ => None,
        }
    }
}

/// A module carried to a zone with no button held (Place): where the pointer is in this
/// window, as the shell reads it from the system, and the press of a click until its release. Nothing
/// is dragged, nothing is picked up: the module is not in this window, only its name is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Carrying {
    /// The pointer in this window; `None` while it is elsewhere.
    pointer: Option<(f32, f32)>,
    /// A press taken on a zone: its release places.
    held: bool,
}

impl Carrying {
    pub fn moved(&mut self, at: (f32, f32)) {
        self.pointer = Some(at);
    }

    /// The pointer left the window.
    pub fn left(&mut self) {
        self.pointer = None;
    }

    /// The left button went down at `at`. Only a press within [`REACH`] of a zone is a click that
    /// places; any other is ignored, and so is its release.
    pub fn press(&mut self, at: (f32, f32), layout: &Layout) {
        self.pointer = Some(at);
        self.held = layout.landing_within(at, REACH).is_some();
    }

    /// The left button went up at `at`: where the click places the module, if it began on a zone and
    /// ends on one. The index is the one of the caret, in the numbers of the configuration.
    pub fn release(&mut self, at: (f32, f32), layout: &Layout) -> Option<DropTarget> {
        let held = std::mem::take(&mut self.held);
        let over = layout.landing_within(at, REACH).filter(|_| held)?;
        Some(DropTarget {
            node: over.zone.node,
            instance: over.zone.instance,
            index: over.index,
        })
    }

    /// `Esc`: a press that is held is let go, and its release tells nothing. True if there was one.
    pub fn cancel(&mut self) -> bool {
        std::mem::take(&mut self.held)
    }

    /// What a frame draws: the zone under the pointer when it is in this window, else the one the
    /// keyboard stands on (`keyboard`, the ordinal of a zone).
    pub fn aim(&self, layout: Layout, keyboard: Option<usize>) -> Aim {
        let over = self.pointer.and_then(|at| layout.landing_within(at, REACH));
        let hot = match self.pointer {
            Some(_) => over.as_ref().map(|over| over.zone.ordinal),
            None => keyboard,
        };
        Aim { layout, over, hot }
    }
}

/// What a frame of the overlay draws for a carried module.
pub struct Aim {
    pub layout: Layout,
    /// The place under the pointer, with its caret.
    pub over: Option<Over>,
    /// The ordinal of the zone drawn filled.
    pub hot: Option<usize>,
}

/// Where the pointer of a drag is: over a tile of the shelf, over a zone of the object, or over
/// nothing a module can be let go on.
fn place(dragging: &mut Dragging, layout: &Layout, window: Rect) {
    let at = dragging.pointer;
    dragging.shelf = Shelf::of(layout, window);
    dragging.tile = dragging.shelf.at(at);
    dragging.over = if dragging.tile.is_none() {
        layout.landing(at)
    } else {
        None
    };
}

// ---------------------------------------------------------------------------------------------
// Painting
// ---------------------------------------------------------------------------------------------

/// What a frame of the overlay draws for a drag: the drag and the layout it is read against.
pub struct View {
    pub dragging: Dragging,
    pub layout: Layout,
    /// The window it is painted in, when it is smaller than where the drag can go: the pointer may be
    /// far outside it (over another object), where the ghost has nothing to say and the layer
    /// of the desktop carries the name.
    pub window: Option<Rect>,
}

/// Fill of the ghost, as a fraction of the accent.
const GHOST_FILL: f32 = 0.28;

/// Paints the drag in the window it started in: the zones of the object dashed, the hot one filled,
/// the caret, the shelf, the place the module left, and the ghost at the pointer. Over a tile there is
/// no ghost: the filled tile (in the danger colour for Remove) says what the release does.
pub fn paint(view: &View, accent: Hsla, name: &str, window: &mut Window, cx: &mut App) {
    let View {
        dragging, layout, ..
    } = view;
    let clear = Hsla::transparent_black();
    let danger: Hsla = crate::dock_theme::color(crate::popup_theme::current().danger).into();
    paint_zones(
        layout,
        dragging.over.as_ref().map(|over| over.zone.ordinal),
        accent,
        window,
    );
    // The module's own place, emptied while it is in the hand.
    crate::pick::stroke(
        window,
        accent,
        dragging.module.bounds(),
        4.,
        1.,
        BorderStyle::Dashed,
        clear,
    );
    for (tile, rect) in &dragging.shelf.tiles {
        let color = if *tile == Tile::Remove {
            danger
        } else {
            accent
        };
        paint_tile(window, cx, color, rect.bounds(), *tile, dragging.tile);
    }
    if let Some(over) = &dragging.over {
        paint_caret(over.caret, accent, window);
    }
    // Over a tile the filled tile says what the release does: the ghost, whose outline would cross its
    // word, is not painted, and it has no name to add. Nor is it where its window is not.
    let within = view.window.is_none_or(|window| {
        let ghost = dragging.ghost();
        ghost.right > window.left
            && ghost.left < window.right
            && ghost.bottom > window.top
            && ghost.top < window.bottom
    });
    if dragging.tile.is_none() && within {
        let ghost = dragging.ghost().bounds();
        crate::pick::stroke(
            window,
            accent,
            ghost,
            4.,
            2.,
            BorderStyle::Solid,
            accent.opacity(GHOST_FILL),
        );
        crate::pick::paint_label(window, cx, accent, ghost, name);
    }
}

/// The zones of the object dashed, the hot one (an ordinal) filled and solid.
fn paint_zones(layout: &Layout, hot: Option<usize>, accent: Hsla, window: &mut Window) {
    let clear = Hsla::transparent_black();
    for zone in &layout.zones {
        let (width, style, fill) = if Some(zone.ordinal) == hot {
            (2., BorderStyle::Solid, accent.opacity(HOT_FILL))
        } else {
            (1., BorderStyle::Dashed, clear)
        };
        crate::pick::stroke(window, accent, zone.rect.bounds(), 4., width, style, fill);
    }
}

/// The caret, over a dark halo so that it reads on any desktop.
fn paint_caret(caret: Rect, accent: Hsla, window: &mut Window) {
    let caret = caret.bounds();
    window.paint_quad(gpui::fill(
        caret.dilate(px(1.)),
        gpui::black().opacity(0.55),
    ));
    window.paint_quad(gpui::fill(caret, accent));
}

/// Paints a carried module in the window of its object: the zones it may land in dashed, the hot one
/// filled, and, where the pointer is within reach of a zone, the caret at the exact place. The name of
/// the module is the ghost's, which the layer of the desktop paints at the pointer. Nothing is hot
/// beyond [`REACH`] of the object.
pub fn paint_aim(aim: &Aim, colour: Hsla, window: &mut Window) {
    paint_zones(&aim.layout, aim.hot, colour, window);
    if let Some(over) = &aim.over {
        paint_caret(over.caret, colour, window);
    }
}

/// One tile of the shelf: dashed in its colour, filled and solid while it is the one under the
/// pointer, its word over a dark base so that it reads on any desktop.
fn paint_tile(
    window: &mut Window,
    cx: &mut App,
    color: Hsla,
    bounds: Bounds<gpui::Pixels>,
    tile: Tile,
    hot: Option<Tile>,
) {
    window.paint_quad(PaintQuad {
        bounds,
        corner_radii: px(TILE_RADIUS).into(),
        background: gpui::black().opacity(TILE_BASE).into(),
        border_widths: px(0.).into(),
        border_color: Hsla::transparent_black(),
        border_style: BorderStyle::Solid,
    });
    let (width, style, fill) = if hot == Some(tile) {
        (2., BorderStyle::Solid, color.opacity(HOT_FILL))
    } else {
        (1., BorderStyle::Dashed, Hsla::transparent_black())
    };
    crate::pick::stroke(window, color, bounds, TILE_RADIUS, width, style, fill);
    let glyph = crate::glyphs::shelf(tile.glyph(), crate::pick::GLYPH, window.scale_factor());
    crate::pick::paint_centered(
        window,
        cx,
        bounds,
        glyph.as_ref(),
        tile.word(),
        gpui::white(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use loof_ipc::pick::Link;

    fn spot(node: &str, instance: &str, x: f32, y: f32, w: f32, h: f32) -> Spot {
        Spot {
            bounds: Bounds::new(point(px(x), px(y)), size(px(w), px(h))),
            ..Spot::new(node, Some(instance.to_owned()))
        }
    }

    fn zone(node: &str, x: f32, w: f32) -> Spot {
        spot(node, "main-bar", x, 4., w, 24.).target()
    }

    fn zone_of(node: &str, instance: &str, x: f32, w: f32) -> Spot {
        spot(node, instance, x, 170., w, 110.).target()
    }

    /// A Bar of 1200 x 32 at the origin: Start holds two modules, Center none, End one.
    fn bar() -> Vec<Spot> {
        vec![
            spot("bar", "main-bar", 0., 0., 1200., 32.),
            zone("bar.start", 8., 200.),
            zone("bar.center", 600., 0.),
            zone("bar.end", 1000., 192.),
            spot("modules.brand.chip", "0:0", 8., 4., 60., 24.),
            spot("modules.cpu.chip", "0:1", 76., 4., 60., 24.),
            spot("modules.cpu.chip", "0:2", 144., 4., 60., 24.),
            spot("modules.bat.chip", "2:0", 1100., 4., 80., 24.),
        ]
    }

    fn chain(node: &str, instance: &str) -> Chain {
        vec![
            Link {
                node: node.into(),
                instance: Some(instance.into()),
                bounds: Some([0., 0., 0., 0.]),
            },
            Link {
                node: "bar".into(),
                instance: Some("main-bar".into()),
                bounds: None,
            },
        ]
    }

    /// The window of that Bar: the band alone.
    const WINDOW: Rect = Rect {
        left: 0.,
        top: 0.,
        right: 1200.,
        bottom: 32.,
    };

    /// Picks up the module `0:1` at its centre.
    fn grabbed() -> (PickDrag, Vec<Spot>) {
        let spots = bar();
        let mut drag = PickDrag::default();
        assert!(drag.press(true, &chain("modules.cpu.chip", "0:1"), (106., 16.), &spots));
        (drag, spots)
    }

    /// Where a release landed: a zone and its place, or a tile.
    fn dropped(release: Release) -> Result<(String, usize), Tile> {
        match release {
            Release::Drop {
                landing: Landing::Zone(to),
                ..
            } => Ok((to.node, to.index)),
            Release::Drop {
                landing: Landing::Standby,
                ..
            } => Err(Tile::Standby),
            Release::Drop {
                landing: Landing::Remove,
                ..
            } => Err(Tile::Remove),
            other => panic!("expected a drop, got {other:?}"),
        }
    }

    #[test]
    fn a_press_on_a_module_is_held_and_one_on_anything_else_is_a_select() {
        let spots = bar();
        let mut drag = PickDrag::default();
        assert!(drag.press(true, &chain("modules.cpu.chip", "0:1"), (106., 16.), &spots));
        assert!(drag.busy());
        // A zone, an object, a Dock item: no module, the select goes at once.
        let bare = vec![Link {
            node: "bar".into(),
            instance: Some("main-bar".into()),
            bounds: None,
        }];
        assert!(!drag.press(true, &bare, (400., 16.), &spots));
        assert!(!drag.busy());
        let item = chain("dock.items", "1:1");
        assert!(!drag.press(true, &item, (400., 16.), &spots));
        // A module whose box was not tagged in the last frame cannot be dragged.
        assert!(!drag.press(true, &chain("modules.cpu.chip", "0:9"), (1., 1.), &spots));
    }

    #[test]
    fn with_pick_off_nothing_is_held_and_nothing_happens() {
        let spots = bar();
        let mut drag = PickDrag::default();
        assert!(!drag.press(
            false,
            &chain("modules.cpu.chip", "0:1"),
            (106., 16.),
            &spots
        ));
        assert!(!drag.busy());
        assert_eq!(drag.moved((300., 16.), &spots, WINDOW), Step::Idle);
        assert_eq!(drag.release((300., 16.), &spots, WINDOW), Release::Nothing);
        assert!(!drag.cancel());
    }

    #[test]
    fn a_press_that_stays_under_the_threshold_is_a_click() {
        let (mut drag, spots) = grabbed();
        assert_eq!(drag.moved((109., 18.), &spots, WINDOW), Step::Pending);
        assert!(drag.dragging().is_none());
        // Five pixels away along x: still a click.
        assert_eq!(drag.moved((111., 16.), &spots, WINDOW), Step::Pending);
        let release = drag.release((111., 16.), &spots, WINDOW);
        assert_eq!(release, Release::Click(chain("modules.cpu.chip", "0:1")));
        assert!(!drag.busy());
    }

    #[test]
    fn six_pixels_start_the_drag_and_the_ghost_keeps_where_the_module_was_grabbed() {
        let (mut drag, spots) = grabbed();
        assert_eq!(drag.moved((112., 16.), &spots, WINDOW), Step::Moved);
        let dragging = drag.dragging().expect("dragging");
        // Grabbed at (30, 12) inside the module at (76, 4): the ghost follows from there.
        assert_eq!(dragging.grab, (30., 12.));
        assert_eq!(dragging.ghost().left, 112. - 30.);
        assert_eq!(dragging.ghost().top, 4.);
        assert_eq!(dragging.ghost().width(), 60.);
        // A drag cannot go back to a click: back under the threshold it is still a drag.
        assert_eq!(drag.moved((107., 16.), &spots, WINDOW), Step::Moved);
        assert!(drag.dragging().is_some());
    }

    #[test]
    fn the_zone_is_the_nearest_one_and_an_empty_one_takes_all_the_room_between_its_neighbours() {
        let (mut drag, spots) = grabbed();
        let zone = |drag: &mut PickDrag, x: f32| {
            drag.moved((x, 16.), &spots, WINDOW);
            drag.dragging()
                .and_then(|d| d.over.clone())
                .expect("a zone")
        };
        // Over what End holds.
        let over = zone(&mut drag, 1150.);
        assert_eq!((over.zone.node.as_str(), over.zone.ordinal), ("bar.end", 2));
        // The empty Center takes everything between what Start holds (8..204) and what End holds
        // (1100..1180), right up to them: not a few pixels around its own middle.
        // (The tiles of the shelf stand in that stretch, from 552 to 752: the pointer is off them.)
        for x in [210., 520., 800., 1000., 1095.] {
            assert_eq!(zone(&mut drag, x).zone.node, "bar.center", "{x}");
        }
        let over = zone(&mut drag, 520.);
        assert_eq!(over.index, 0);
        assert_eq!((over.zone.rect.left, over.zone.rect.right), (204., 1100.));
        assert_eq!((over.zone.rect.top, over.zone.rect.bottom), (0., 32.));
        // Its caret stands where the first module would appear (the middle of the Bar), not in the
        // middle of the room it takes.
        assert_eq!(over.caret.width(), CARET);
        assert_eq!(over.caret.left + CARET / 2., 600.);
        // Over what a zone holds, the zone is the one under the pointer.
        assert_eq!(zone(&mut drag, 130.).zone.node, "bar.start");
    }

    #[test]
    fn empty_zones_share_the_room_between_the_zones_that_hold_something() {
        // Only End holds a module: Start and Center share what is left of the band, Start first.
        let mut spots = bar();
        spots.retain(|spot| !matches!(spot.instance.as_deref(), Some("0:0" | "0:1" | "0:2")));
        let layout = Layout::of(&spots);
        let rect = |ordinal: usize| {
            let zone = layout.zones.iter().find(|zone| zone.ordinal == ordinal);
            let rect = zone.expect("a zone").rect;
            (rect.left, rect.right)
        };
        assert_eq!(rect(0), (0., 550.));
        assert_eq!(rect(1), (550., 1100.));
        assert_eq!(rect(2), (1100., 1180.));
        // Nothing in the object: the three share the band.
        let nothing = Layout::of(&[
            spot("bar", "main-bar", 0., 0., 1200., 32.),
            zone("bar.start", 8., 0.),
            zone("bar.center", 600., 0.),
            zone("bar.end", 1192., 0.),
        ]);
        let thirds: Vec<(f32, f32)> = nothing
            .zones
            .iter()
            .map(|zone| (zone.rect.left, zone.rect.right))
            .collect();
        assert_eq!(thirds, [(0., 400.), (400., 800.), (800., 1200.)]);
        // Each caret stands against the end of the band it belongs to, or its middle.
        let anchors: Vec<f32> = nothing.zones.iter().map(|zone| zone.anchor).collect();
        assert_eq!(anchors, [8., 600., 1192.]);
        // Neighbours that touch leave an empty zone no room, and nothing to land on beyond its point.
        let packed = Layout::of(&[
            spot("bar", "main-bar", 0., 0., 600., 32.),
            zone("bar.start", 0., 300.),
            zone("bar.center", 300., 0.),
            zone("bar.end", 300., 300.),
            spot("modules.a.chip", "0:0", 0., 4., 300., 24.),
            spot("modules.b.chip", "2:0", 300., 4., 300., 24.),
        ]);
        let center = packed.zones.iter().find(|zone| zone.ordinal == 1).unwrap();
        assert_eq!(center.rect.width(), 0.);
    }

    #[test]
    fn a_dock_with_nothing_in_it_has_its_footprint_for_its_one_zone_the_center() {
        let spots = vec![
            spot("dock.bare", "side-dock", 0., 170., 1600., 110.).target(),
            zone_of("dock.start", "side-dock", 0., 800.),
            zone_of("dock.center", "side-dock", 800., 0.),
            zone_of("dock.end", "side-dock", 800., 800.),
        ];
        let layout = Layout::of(&spots);
        assert_eq!(layout.zones.len(), 1);
        let center = &layout.zones[0];
        assert_eq!((center.node.as_str(), center.ordinal), ("dock.center", 1));
        assert_eq!(center.instance.as_deref(), Some("side-dock"));
        // Wherever it is clicked, within reach of the footprint, the module goes in the middle.
        for x in [10., 400., 800., 1590.] {
            let over = layout
                .landing_within((x, 200.), REACH)
                .unwrap_or_else(|| panic!("a place at {x}"));
            assert_eq!((over.zone.ordinal, over.index), (1, 0), "{x}");
            assert_eq!(over.caret.left + CARET / 2., 800.);
        }
        // Within reach and no further, above it as well as inside it.
        assert!(layout.landing_within((800., 170. - REACH), REACH).is_some());
        assert!(
            layout
                .landing_within((800., 170. - REACH - 1.), REACH)
                .is_none()
        );
        // It has the footprint for its object, and is not offered a shelf nor a module to take.
        assert_eq!(layout.object, Some(center.rect));
    }

    #[test]
    fn the_index_counts_the_modules_before_the_caret() {
        let (mut drag, spots) = grabbed();
        let index = |drag: &mut PickDrag, x: f32| {
            drag.moved((x, 16.), &spots, WINDOW);
            let over = drag
                .dragging()
                .and_then(|d| d.over.clone())
                .expect("a zone");
            (over.zone.ordinal, over.index)
        };
        // Start holds three modules at 8..68, 76..136 and 144..204 (centres 38, 106, 174).
        assert_eq!(index(&mut drag, 20.), (0, 0));
        assert_eq!(index(&mut drag, 72.), (0, 1));
        assert_eq!(index(&mut drag, 110.), (0, 2));
        assert_eq!(index(&mut drag, 150.), (0, 2));
        assert_eq!(index(&mut drag, 190.), (0, 3));
        // End holds one, centre 1140; the room before it, back to what Start holds, is the Center's.
        assert_eq!(index(&mut drag, 1010.), (1, 0));
        assert_eq!(index(&mut drag, 1110.), (2, 0));
        assert_eq!(index(&mut drag, 1160.), (2, 1));
        // The caret sits just before the module it goes in front of, and after the last one.
        drag.moved((72., 16.), &spots, WINDOW);
        let caret = drag.dragging().and_then(|d| d.over.as_ref()).unwrap().caret;
        assert_eq!(caret.left + CARET / 2., 76. - CARET_GAP);
        drag.moved((190., 16.), &spots, WINDOW);
        let caret = drag.dragging().and_then(|d| d.over.as_ref()).unwrap().caret;
        assert_eq!(caret.left + CARET / 2., 204. + CARET_GAP);
    }

    #[test]
    fn a_module_missing_from_the_frame_leaves_the_index_in_the_configuration_numbers() {
        // `0:1` is not drawn (a module with nothing to show): the next one is still `0:2`.
        let mut spots = bar();
        spots.retain(|spot| spot.instance.as_deref() != Some("0:1"));
        let mut drag = PickDrag::default();
        assert!(drag.press(
            true,
            &chain("modules.brand.chip", "0:0"),
            (20., 16.),
            &spots
        ));
        drag.moved((60., 16.), &spots, WINDOW);
        drag.moved((190., 16.), &spots, WINDOW);
        let over = drag.dragging().and_then(|d| d.over.clone()).unwrap();
        assert_eq!(over.index, 3);
        drag.moved((100., 16.), &spots, WINDOW);
        let over = drag.dragging().and_then(|d| d.over.clone()).unwrap();
        assert_eq!(over.index, 2);
    }

    #[test]
    fn a_release_over_a_zone_drops_there_with_its_place() {
        let (mut drag, spots) = grabbed();
        drag.moved((120., 16.), &spots, WINDOW);
        drag.moved((1160., 16.), &spots, WINDOW);
        let release = drag.release((1160., 16.), &spots, WINDOW);
        assert_eq!(dropped(release), Ok(("bar.end".to_owned(), 1)));
        assert!(!drag.busy());
        // The chain that goes with it is the module's.
        let (mut drag, spots) = grabbed();
        drag.moved((200., 16.), &spots, WINDOW);
        let Release::Drop { from, landing } = drag.release((200., 16.), &spots, WINDOW) else {
            panic!("a drop");
        };
        assert_eq!(from[0].instance.as_deref(), Some("0:1"));
        let Landing::Zone(to) = landing else {
            panic!("a zone");
        };
        assert_eq!(to.instance, Some("main-bar".to_owned()));
    }

    #[test]
    fn a_release_beyond_the_object_cancels_and_says_nothing() {
        let (mut drag, spots) = grabbed();
        // Well below the Bar, over nothing: no zone, no tile.
        drag.moved((300., 200.), &spots, WINDOW);
        let dragging = drag.dragging().expect("dragging");
        assert!(dragging.over.is_none() && dragging.tile.is_none());
        assert_eq!(
            drag.release((300., 200.), &spots, WINDOW),
            Release::Cancelled
        );
        assert!(!drag.busy());
        // A few pixels past the edge is still the Bar: a drop that just misses lands.
        let (mut drag, spots) = grabbed();
        drag.moved((300., 32. + SLACK - 1.), &spots, WINDOW);
        assert!(drag.dragging().is_some_and(|d| d.over.is_some()));
        drag.moved((300., 32. + SLACK + 1.), &spots, WINDOW);
        assert!(drag.dragging().is_some_and(|d| d.over.is_none()));
        assert_eq!(
            drag.release((300., 32. + SLACK + 1.), &spots, WINDOW),
            Release::Cancelled
        );
    }

    fn tile_of(layout: &Layout, window: Rect, tile: Tile) -> Rect {
        Shelf::of(layout, window)
            .tiles
            .into_iter()
            .find(|(candidate, _)| *candidate == tile)
            .map(|(_, rect)| rect)
            .expect("the tile")
    }

    #[test]
    fn the_shelf_of_a_bar_stands_in_its_widest_empty_stretch() {
        let layout = Layout::of(&bar());
        let shelf = Shelf::of(&layout, WINDOW);
        let tiles: Vec<Tile> = shelf.tiles.iter().map(|(tile, _)| *tile).collect();
        assert_eq!(tiles, [Tile::Standby, Tile::Remove]);
        // Start holds 8..204 and End 1100..1180 (the empty Center takes the stretch between them,
        // which the tiles stand in all the same): the widest stretch is 204..1100, centre 652; two
        // tiles of 104 and a gap of 8 take 544..760, within the band less a margin of 4.
        let rect = |left: f32, right: f32| Rect {
            left,
            right,
            top: 4.,
            bottom: 28.,
        };
        assert_eq!(shelf.tiles[0].1, rect(544., 648.));
        assert_eq!(shelf.tiles[1].1, rect(656., 760.));
        // Over a tile, the tile is the one under the pointer and no zone is.
        let (mut drag, spots) = grabbed();
        drag.moved((600., 16.), &spots, WINDOW);
        let dragging = drag.dragging().expect("dragging");
        assert_eq!(dragging.tile, Some(Tile::Standby));
        assert!(dragging.over.is_none());
        drag.moved((700., 16.), &spots, WINDOW);
        assert_eq!(drag.dragging().and_then(|d| d.tile), Some(Tile::Remove));
        // Off the tiles the zone is back.
        drag.moved((1100., 16.), &spots, WINDOW);
        let dragging = drag.dragging().expect("dragging");
        assert!(dragging.tile.is_none() && dragging.over.is_some());
    }

    #[test]
    fn a_band_with_no_stretch_wide_enough_centres_the_tiles_before_the_zones() {
        // Three zones side by side, full of modules, leave no stretch of 200 px.
        let spots = vec![
            spot("bar", "main-bar", 0., 0., 1200., 32.),
            zone("bar.start", 0., 410.),
            zone("bar.center", 410., 380.),
            zone("bar.end", 790., 410.),
            spot("modules.brand.chip", "0:0", 8., 4., 392., 24.),
            spot("modules.cpu.chip", "1:0", 420., 4., 360., 24.),
            spot("modules.bat.chip", "2:0", 800., 4., 392., 24.),
        ];
        let layout = Layout::of(&spots);
        // Centred on the band, over the Center zone.
        assert_eq!(tile_of(&layout, WINDOW, Tile::Standby).left, 492.);
        assert_eq!(tile_of(&layout, WINDOW, Tile::Remove).right, 708.);
        let mut drag = PickDrag::default();
        assert!(drag.press(
            true,
            &chain("modules.brand.chip", "0:0"),
            (20., 16.),
            &spots
        ));
        drag.moved((560., 16.), &spots, WINDOW);
        let dragging = drag.dragging().expect("dragging");
        assert_eq!(dragging.tile, Some(Tile::Standby));
        assert!(dragging.over.is_none(), "the tile hides the zone under it");
        assert_eq!(
            dropped(drag.release((640., 16.), &spots, WINDOW)),
            Err(Tile::Remove)
        );
        // Beside the tiles, the zone is the one under the pointer again.
        assert!(drag.press(
            true,
            &chain("modules.brand.chip", "0:0"),
            (20., 16.),
            &spots
        ));
        drag.moved((720., 16.), &spots, WINDOW);
        let dragging = drag.dragging().expect("dragging");
        assert!(dragging.tile.is_none());
        assert_eq!(dragging.over.as_ref().map(|o| o.zone.ordinal), Some(1));
    }

    /// A Dock of 400 x 64 in the middle of a window 1600 wide, with 220 of margin on the side of
    /// the screen's inside: against the bottom edge, or against the top one.
    fn dock(bottom: bool) -> (Vec<Spot>, Rect) {
        let top = if bottom { 220. } else { 0. };
        let named = |node: &str, x: f32, w: f32| spot(node, "main-dock", x, top, w, 64.).target();
        let spots = vec![
            spot("dock", "main-dock", 600., top, 400., 64.),
            named("dock.start", 0., 600.),
            named("dock.center", 600., 400.),
            named("dock.end", 1000., 600.),
            spot("modules.tray", "1:0", 620., top + 12., 40., 40.),
            spot("modules.applications", "1:1", 680., top + 12., 40., 40.),
        ];
        let window = Rect {
            left: 0.,
            top: 0.,
            right: 1600.,
            bottom: 284.,
        };
        (spots, window)
    }

    #[test]
    fn the_shelf_of_a_dock_leans_on_the_capsule_on_the_inside_of_the_screen() {
        // A Dock on the bottom edge: the margin is above it, 8 px off the capsule.
        let (spots, window) = dock(true);
        let layout = Layout::of(&spots);
        let (standby, remove) = (
            tile_of(&layout, window, Tile::Standby),
            tile_of(&layout, window, Tile::Remove),
        );
        // Centred on the capsule (800), 32 high, from 180 to 212.
        assert_eq!((standby.left, standby.right), (692., 796.));
        assert_eq!((remove.left, remove.right), (804., 908.));
        assert_eq!((standby.top, standby.bottom), (180., 212.));
        let mut drag = PickDrag::default();
        assert!(drag.press(true, &chain("modules.tray", "1:0"), (640., 252.), &spots));
        drag.moved((760., 200.), &spots, window);
        assert_eq!(drag.dragging().and_then(|d| d.tile), Some(Tile::Standby));
        drag.moved((840., 200.), &spots, window);
        assert_eq!(drag.dragging().and_then(|d| d.tile), Some(Tile::Remove));
        assert_eq!(
            dropped(drag.release((840., 200.), &spots, window)),
            Err(Tile::Remove)
        );
        // On a Dock on the top edge the margin is below it.
        let (spots, window) = dock(false);
        let layout = Layout::of(&spots);
        let standby = tile_of(&layout, window, Tile::Standby);
        assert_eq!((standby.top, standby.bottom), (72., 104.));
        assert_eq!((standby.left, standby.right), (692., 796.));
    }

    #[test]
    fn the_applications_of_a_dock_wait_like_any_other_module() {
        let (spots, window) = dock(true);
        let mut drag = PickDrag::default();
        assert!(drag.press(
            true,
            &chain("modules.applications", "1:1"),
            (700., 252.),
            &spots
        ));
        drag.moved((800., 200.), &spots, window);
        let dragging = drag.dragging().expect("dragging");
        let tiles: Vec<Tile> = dragging.shelf.tiles.iter().map(|(tile, _)| *tile).collect();
        assert_eq!(tiles, [Tile::Standby, Tile::Remove]);
        // Both stand on the capsule, as for every module.
        assert_eq!(dragging.tile, None);
        drag.moved((750., 200.), &spots, window);
        assert_eq!(drag.dragging().and_then(|d| d.tile), Some(Tile::Standby));
        // The same name on a Bar is an ordinary module.
        let mut spots = bar();
        spots.push(spot("modules.applications.chip", "0:3", 212., 4., 60., 24.));
        let mut drag = PickDrag::default();
        assert!(drag.press(
            true,
            &chain("modules.applications.chip", "0:3"),
            (230., 16.),
            &spots
        ));
        drag.moved((300., 16.), &spots, WINDOW);
        assert_eq!(drag.dragging().expect("dragging").shelf.tiles.len(), 2);
    }

    #[test]
    fn a_release_on_a_tile_asks_for_standby_or_removal_with_the_chain_of_the_module() {
        let (mut drag, spots) = grabbed();
        drag.moved((600., 16.), &spots, WINDOW);
        let release = drag.release((600., 16.), &spots, WINDOW);
        let Release::Drop { from, landing } = release else {
            panic!("a drop");
        };
        assert_eq!(landing, Landing::Standby);
        assert_eq!(from[0].instance.as_deref(), Some("0:1"));
        assert!(!drag.busy());
        let (mut drag, spots) = grabbed();
        drag.moved((600., 16.), &spots, WINDOW);
        assert_eq!(
            dropped(drag.release((700., 16.), &spots, WINDOW)),
            Err(Tile::Remove)
        );
        // Away from the tiles and from the object, nothing: the drop cancels.
        let (mut drag, spots) = grabbed();
        drag.moved((600., 16.), &spots, WINDOW);
        assert_eq!(
            drag.release((652., 100.), &spots, WINDOW),
            Release::Cancelled
        );
    }
    #[test]
    fn escape_and_the_end_of_pick_cancel_without_telling() {
        let (mut drag, spots) = grabbed();
        assert!(drag.cancel());
        assert_eq!(drag.release((300., 16.), &spots, WINDOW), Release::Nothing);
        assert_eq!(drag.moved((300., 16.), &spots, WINDOW), Step::Idle);
        let (mut drag, spots) = grabbed();
        drag.moved((300., 16.), &spots, WINDOW);
        assert!(drag.cancel());
        assert!(drag.dragging().is_none());
        assert_eq!(drag.release((300., 200.), &spots, WINDOW), Release::Nothing);
        assert!(!drag.cancel());
        // Over a tile, `Esc` still lets go of everything: the release that follows tells nothing.
        let (mut drag, spots) = grabbed();
        drag.moved((700., 16.), &spots, WINDOW);
        assert_eq!(drag.dragging().and_then(|d| d.tile), Some(Tile::Remove));
        assert!(drag.cancel());
        assert_eq!(drag.release((700., 16.), &spots, WINDOW), Release::Nothing);
    }

    #[test]
    fn a_dock_on_a_side_edge_lays_its_zones_along_y() {
        // A Dock 64 wide standing on the left edge: zones stacked, the capsule in the middle one,
        // 220 of margin on its right.
        let side = Rect {
            left: 0.,
            top: 0.,
            right: 284.,
            bottom: 1080.,
        };
        let named = |node: &str, y: f32, h: f32| spot(node, "main-dock", 0., y, 64., h).target();
        let spots = vec![
            spot("dock", "main-dock", 0., 400., 64., 300.),
            named("dock.start", 0., 400.),
            named("dock.center", 400., 300.),
            named("dock.end", 700., 380.),
            spot("modules.tray", "1:0", 8., 420., 48., 48.),
            spot("modules.datetime", "1:1", 8., 480., 48., 48.),
        ];
        let layout = Layout::of(&spots);
        assert!(!layout.horizontal);
        // The object spans its capsule across and the zones along.
        let object = layout.object.expect("an object");
        assert_eq!((object.left, object.right), (0., 64.));
        assert_eq!((object.top, object.bottom), (0., 1080.));
        let mut drag = PickDrag::default();
        assert!(drag.press(true, &chain("modules.datetime", "1:1"), (30., 500.), &spots));
        drag.moved((30., 440.), &spots, side);
        let over = drag
            .dragging()
            .and_then(|d| d.over.clone())
            .expect("a zone");
        assert_eq!((over.zone.ordinal, over.index), (1, 0));
        drag.moved((30., 900.), &spots, side);
        let over = drag
            .dragging()
            .and_then(|d| d.over.clone())
            .expect("a zone");
        assert_eq!(over.zone.ordinal, 2);
        // The tiles are stacked in the margin on the right of the capsule, centred on it (550):
        // 104 wide, 32 high, 8 apart, 8 from the capsule.
        let standby = tile_of(&layout, side, Tile::Standby);
        let remove = tile_of(&layout, side, Tile::Remove);
        assert_eq!((standby.left, standby.right), (72., 176.));
        assert_eq!((standby.top, standby.bottom), (514., 546.));
        assert_eq!((remove.top, remove.bottom), (554., 586.));
        drag.moved((100., 560.), &spots, side);
        assert_eq!(drag.dragging().and_then(|d| d.tile), Some(Tile::Remove));
        drag.moved((100., 530.), &spots, side);
        assert_eq!(drag.dragging().and_then(|d| d.tile), Some(Tile::Standby));
        // Beside the Dock, across it, away from the tiles, is the desktop.
        drag.moved((400., 500.), &spots, side);
        let dragging = drag.dragging().expect("dragging");
        assert!(dragging.over.is_none() && dragging.tile.is_none());
        assert_eq!(drag.release((400., 500.), &spots, side), Release::Cancelled);
    }

    #[test]
    fn a_surface_with_no_object_has_no_shelf_and_drops_nothing() {
        // Nothing tagged: no zone to land in, no capsule to lean a shelf on.
        let mut drag = PickDrag::default();
        let spots = vec![spot("modules.cpu.chip", "0:0", 8., 4., 60., 24.)];
        assert!(drag.press(true, &chain("modules.cpu.chip", "0:0"), (20., 16.), &spots));
        drag.moved((200., 16.), &spots, WINDOW);
        let dragging = drag.dragging().expect("dragging");
        assert!(dragging.over.is_none() && dragging.tile.is_none());
        assert!(dragging.shelf.tiles.is_empty());
        assert_eq!(
            drag.release((200., 16.), &spots, WINDOW),
            Release::Cancelled
        );
    }

    // -----------------------------------------------------------------------------------------
    // A module carried to a zone (Place)
    // -----------------------------------------------------------------------------------------

    fn landed(layout: &Layout, x: f32) -> Option<(usize, usize)> {
        layout
            .landing((x, 16.))
            .map(|over| (over.zone.ordinal, over.index))
    }

    #[test]
    fn landing_is_the_nearest_zone_and_the_place_in_it_within_the_slack_of_the_object() {
        let layout = Layout::of(&bar());
        // The numbers the drag reads: Start holds three modules, End one.
        assert_eq!(landed(&layout, 20.), Some((0, 0)));
        assert_eq!(landed(&layout, 190.), Some((0, 3)));
        assert_eq!(landed(&layout, 1160.), Some((2, 1)));
        assert_eq!(landed(&layout, 600.), Some((1, 0)));
        // A few pixels past the edge still lands; beyond, nothing.
        assert!(layout.landing((300., 32. + SLACK - 1.)).is_some());
        assert!(layout.landing((300., 32. + SLACK + 1.)).is_none());
        assert!(layout.landing((-SLACK - 1., 16.)).is_none());
        // The caret is the one the drag draws.
        let over = layout.landing((72., 16.)).expect("a place");
        assert_eq!(over.caret.left + CARET / 2., 76. - CARET_GAP);
        // What the drag reads at a point is what `landing` says there.
        let (mut drag, spots) = grabbed();
        drag.moved((150., 16.), &spots, WINDOW);
        let dragging = drag.dragging().expect("dragging");
        assert_eq!(dragging.over, Layout::of(&spots).landing((150., 16.)));
        // Without a zone or an object there is nowhere to land.
        let bare = Layout::of(&[spot("modules.cpu.chip", "0:0", 8., 4., 60., 24.)]);
        assert!(bare.landing((20., 16.)).is_none());
    }

    #[test]
    fn a_carried_module_lands_from_44_pixels_where_a_dragged_one_lands_from_8() {
        let layout = Layout::of(&bar());
        // Above the Bar: the zone below the pointer, the place the caret stands at.
        let over = layout
            .landing_within((72., -REACH), REACH)
            .expect("within reach");
        assert_eq!((over.zone.ordinal, over.index), (0, 1));
        assert!(layout.landing_within((72., -REACH - 1.), REACH).is_none());
        // The reach is a distance, not a box: the corner of the margin is further.
        assert!(layout.landing_within((-REACH, -REACH), REACH).is_none());
        assert!(layout.landing_within((-REACH + 1., 16.), REACH).is_some());
        // A drag keeps its slack.
        assert!(layout.landing((72., -SLACK - 1.)).is_none());
        assert!(layout.landing((72., -SLACK)).is_some());
        assert_eq!(layout.gap((72., -10.)), Some(10.));
        assert_eq!(layout.gap((72., 16.)), Some(0.));
    }

    #[test]
    fn a_layout_restricted_to_some_zones_lands_in_those_alone() {
        let layout = Layout::of(&bar()).restricted(|zone| zone.ordinal != 0);
        assert_eq!(layout.zones.len(), 2);
        // Over Start, the nearest zone left is Center.
        assert_eq!(landed(&layout, 20.), Some((1, 0)));
        let none = Layout::of(&bar()).restricted(|_| false);
        assert!(none.landing((20., 16.)).is_none());
    }

    /// A carried module over a Bar: its zones are the ones of `bar()`.
    fn carried() -> (Carrying, Layout) {
        (Carrying::default(), Layout::of(&bar()))
    }

    #[test]
    fn a_click_in_a_zone_places_there_with_its_place_and_never_selects() {
        let (mut carrying, layout) = carried();
        carrying.moved((1160., 16.));
        carrying.press((1160., 16.), &layout);
        let to = carrying.release((1160., 16.), &layout).expect("a place");
        assert_eq!((to.node.as_str(), to.index), ("bar.end", 1));
        assert_eq!(to.instance.as_deref(), Some("main-bar"));
        // The press is spent: a second release says nothing.
        assert_eq!(carrying.release((1160., 16.), &layout), None);
        // Between two modules of Start: the caret and the index agree.
        carrying.press((72., 16.), &layout);
        let to = carrying.release((72., 16.), &layout).expect("a place");
        assert_eq!((to.node.as_str(), to.index), ("bar.start", 1));
    }

    #[test]
    fn a_click_beyond_the_object_is_ignored_and_nothing_is_hot() {
        let (mut carrying, layout) = carried();
        let beyond = (300., 200.);
        carrying.moved(beyond);
        let aim = carrying.aim(layout.clone(), Some(2));
        assert!(aim.over.is_none() && aim.hot.is_none(), "the pointer rules");
        carrying.press(beyond, &layout);
        assert_eq!(carrying.release(beyond, &layout), None);
        // A press on a zone let go beyond, or a press beyond let go on a zone, places nothing.
        carrying.press((20., 16.), &layout);
        assert_eq!(carrying.release(beyond, &layout), None);
        carrying.press(beyond, &layout);
        assert_eq!(carrying.release((20., 16.), &layout), None);
    }

    #[test]
    fn escape_lets_go_of_a_press_and_its_release_tells_nothing() {
        let (mut carrying, layout) = carried();
        assert!(!carrying.cancel(), "nothing held");
        carrying.press((20., 16.), &layout);
        assert!(carrying.cancel());
        assert_eq!(carrying.release((20., 16.), &layout), None);
        assert!(!carrying.cancel());
    }

    #[test]
    fn the_pointer_fills_a_zone_and_the_keyboard_does_where_the_pointer_is_not() {
        let (mut carrying, layout) = carried();
        // No pointer in the window: the zone of the keyboard, without a caret.
        let aim = carrying.aim(layout.clone(), Some(2));
        assert_eq!((aim.hot, aim.over.is_none()), (Some(2), true));
        assert_eq!(carrying.aim(layout.clone(), None).hot, None);
        // The pointer takes over, whatever the keyboard says.
        carrying.moved((20., 16.));
        let aim = carrying.aim(layout.clone(), Some(2));
        assert_eq!(aim.hot, Some(0));
        assert_eq!(aim.over.map(|over| over.index), Some(0));
        // It leaves: the keyboard's zone is back.
        carrying.left();
        assert_eq!(carrying.aim(layout, Some(2)).hot, Some(2));
    }

    #[test]
    fn the_rank_a_click_places_at_counts_the_modules_in_standby() {
        // `0:0` and `0:2` are in standby: the host draws only `0:1`, but they keep their numbers.
        let mut spots = bar();
        spots.retain(|spot| !matches!(spot.instance.as_deref(), Some("0:0" | "0:2")));
        let layout = Layout::of(&spots);
        let place = |x: f32| {
            let mut carrying = Carrying::default();
            carrying.press((x, 16.), &layout);
            carrying
                .release((x, 16.), &layout)
                .map(|to| (to.node, to.index))
        };
        // Before `0:1` (centre 106): after the module in standby at 0, so rank 1, not 0.
        assert_eq!(place(80.), Some(("bar.start".to_owned(), 1)));
        // After `0:1`: its rank plus one, in front of the module in standby at 2.
        assert_eq!(place(130.), Some(("bar.start".to_owned(), 2)));
        // Another zone is not shifted by them.
        assert_eq!(place(1160.), Some(("bar.end".to_owned(), 1)));
        // In a zone whose modules are all in standby, the first place is the first rank.
        let mut spots = bar();
        spots.retain(|spot| spot.instance.as_deref() != Some("2:0"));
        assert_eq!(
            Layout::of(&spots)
                .landing((1100., 16.))
                .map(|over| (over.zone.ordinal, over.index)),
            Some((2, 0))
        );
    }
}
