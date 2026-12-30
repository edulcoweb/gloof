//! The Home data (now Home): the screen map with the placed
//! objects, the summary of the Theme composition, the active Effects and the pending changes, and
//! the health of the desktop. Without a view: the map gives rectangles as fractions of the virtual
//! desktop box, which the view scales to its area.
//!
//! What the map shows comes from the configuration **draft**: adding a Dock makes it appear
//! immediately, dashed as long as it is not saved (mockup 1, `.draft`).

use serde_json::Value;

use crate::cost::{Entry, PendingChange};
use crate::nav::ObjectKind;
use crate::objects::instance_fields;
use crate::state::SettingsModel;

// ---------------------------------------------------------------------------------------------
// Screens
// ---------------------------------------------------------------------------------------------

/// A core screen (`monitors` of the snapshot).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonitorInfo {
    /// The target that an instance designates: `primary`, the EDID identity or the GDI name.
    pub target: String,
    pub label: String,
    pub primary: bool,
    /// The rectangle in physical pixels of the virtual desktop; absent from the synthetic
    /// "Primary display" entry.
    pub bounds: Option<Bounds>,
    /// The GDI name (`\\.\DISPLAY1`), the other way to designate the screen.
    pub device: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub x: i64,
    pub y: i64,
    pub width: i64,
    pub height: i64,
}

impl MonitorInfo {
    /// Reads the `monitors` list of the snapshot. The synthetic `primary` entry (without a
    /// rectangle) is only kept alone: when the core gives the real screens, it would be a
    /// duplicate.
    pub fn from_snapshot(monitors: &Value) -> Vec<Self> {
        let all: Vec<Self> = monitors
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|monitor| {
                let target = monitor.get("target")?.as_str()?.to_owned();
                let bounds = monitor.get("bounds").and_then(|bounds| {
                    Some(Bounds {
                        x: bounds.get("x")?.as_i64()?,
                        y: bounds.get("y")?.as_i64()?,
                        width: bounds.get("width")?.as_i64().filter(|width| *width > 0)?,
                        height: bounds
                            .get("height")?
                            .as_i64()
                            .filter(|height| *height > 0)?,
                    })
                });
                Some(Self {
                    target,
                    label: monitor
                        .get("label")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    primary: monitor
                        .get("primary")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    bounds,
                    device: monitor
                        .get("device")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                })
            })
            .collect();
        if all.iter().any(|monitor| monitor.bounds.is_some()) {
            all.into_iter()
                .filter(|monitor| monitor.bounds.is_some())
                .collect()
        } else {
            all
        }
    }
}

/// A rectangle as fractions of the virtual desktop box (0 to 1).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Where an object sits on its screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}

impl Edge {
    /// The edge an object of type `kind` rests against for the value `text`: one its type does
    /// not take reads as the type default, like the core does.
    pub(crate) fn parse(text: &str, kind: ObjectKind) -> Self {
        let edge = match text {
            "top" => Some(Self::Top),
            "bottom" => Some(Self::Bottom),
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            _ => None,
        };
        edge.filter(|edge| placeable_edges(kind).contains(edge))
            .unwrap_or(match kind {
                ObjectKind::StatusBar => Self::Top,
                ObjectKind::Dock => Self::Bottom,
            })
    }

    pub fn is_vertical(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    /// The value of `edge` in the configuration.
    pub fn key(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Bottom => "bottom",
            Self::Left => "left",
            Self::Right => "right",
        }
    }
}

/// A screen on the map.
#[derive(Clone, Debug, PartialEq)]
pub struct MapMonitor {
    /// 1 for the primary screen, then in core order.
    pub number: usize,
    pub label: String,
    pub primary: bool,
    /// The `monitor` value that designates this screen: `primary` for the primary screen, otherwise
    /// the core's EDID target.
    pub target: String,
    pub rect: Rect,
}

/// A place to put a new object on the map: an edge of a screen (Overview, "+").
#[derive(Clone, Debug, PartialEq)]
pub struct DropZone {
    /// Index in [`ScreenMap::monitors`].
    pub monitor: usize,
    /// The `monitor` value to write.
    pub target: String,
    pub edge: Edge,
    /// The footprint of the object placed there, as fractions of the desktop box, like
    /// [`MapObject::rect`].
    pub rect: Rect,
}

/// The edges an object of type `kind` can rest against: a Dock takes the four of them, a Status
/// bar the top and the bottom.
pub fn placeable_edges(kind: ObjectKind) -> &'static [Edge] {
    match kind {
        ObjectKind::StatusBar => &[Edge::Top, Edge::Bottom],
        ObjectKind::Dock => &[Edge::Top, Edge::Bottom, Edge::Left, Edge::Right],
    }
}

impl ScreenMap {
    /// The edge aimed at from the point `(x, y)` of the map, in fractions of the desktop box like the
    /// rectangles: over a screen, its edge nearest to the point among those an object of type
    /// `kind` rests against (a Status bar's are the top and the bottom). Aiming at a screen is thus
    /// always aiming at one of its edges; off every screen, at nothing. The screen, as an index in
    /// [`Self::monitors`], and the edge.
    pub fn aim_at(&self, (x, y): (f32, f32), kind: ObjectKind) -> Option<(usize, Edge)> {
        let aspect = self.aspect.max(f32::EPSILON);
        let (index, rect) = self
            .monitors
            .iter()
            .map(|monitor| monitor.rect)
            .enumerate()
            .find(|(_, rect)| {
                x >= rect.x && x <= rect.x + rect.width && y >= rect.y && y <= rect.y + rect.height
            })?;
        // A width is a fraction of the box width, `aspect` times longer than the same fraction down
        // the box: the distances are compared in the same unit.
        let distance = |edge: Edge| match edge {
            Edge::Top => y - rect.y,
            Edge::Bottom => rect.y + rect.height - y,
            Edge::Left => (x - rect.x) * aspect,
            Edge::Right => (rect.x + rect.width - x) * aspect,
        };
        placeable_edges(kind)
            .iter()
            .copied()
            .min_by(|a, b| distance(*a).total_cmp(&distance(*b)))
            .map(|edge| (index, edge))
    }

    /// The span of display `index` left free, top to bottom, by the objects that reserve their
    /// band at its top and bottom: a lateral Dock stops at them. Start and length, in
    /// fractions of the desktop box.
    fn free_span(&self, index: usize) -> (f32, f32) {
        let rect = self.monitors[index].rect;
        let reserving = |edge: Edge| {
            self.objects
                .iter()
                .filter(move |object| object.monitor == index && object.edge == edge)
                .filter(|object| object.reserves)
        };
        let top = reserving(Edge::Top)
            .map(|object| object.rect.y + object.rect.height)
            .fold(rect.y, f32::max);
        let bottom = reserving(Edge::Bottom)
            .map(|object| object.rect.y)
            .fold(rect.y + rect.height, f32::min);
        (top, (bottom - top).max(0.))
    }

    /// The slots offered to a new object of type `kind`: each edge of each screen that its type
    /// accepts, at the thickness the object would have there (a bar across the full width, a
    /// centered Dock; on a side, between the reserved bands at the top and bottom). Added at the
    /// end of the list, the object stacks after those on the same edge (see `screen_map`): the slot
    /// is therefore placed inside the stack, where the object will appear.
    pub fn drop_zones(&self, kind: ObjectKind) -> Vec<DropZone> {
        // In fractions, the box is `aspect` wide for 1 high.
        let aspect = self.aspect.max(f32::EPSILON);
        let floor = MIN_THICKNESS * aspect.min(1.);
        let ratio = match kind {
            ObjectKind::StatusBar => BAR_THICKNESS,
            ObjectKind::Dock => DOCK_THICKNESS,
        };
        let mut zones = Vec::new();
        for (index, monitor) in self.monitors.iter().enumerate() {
            let rect = monitor.rect;
            let short = (rect.width * aspect).min(rect.height);
            let thickness = (short * ratio).max(floor).min(rect.height / 2.);
            let (x, width) = match kind {
                ObjectKind::StatusBar => (rect.x, rect.width),
                ObjectKind::Dock => (
                    rect.x + rect.width * (1. - DOCK_LENGTH) / 2.,
                    rect.width * DOCK_LENGTH,
                ),
            };
            let margin = match kind {
                ObjectKind::StatusBar => 0.,
                ObjectKind::Dock => short * DOCK_MARGIN,
            };
            let (free_start, free_length) = self.free_span(index);
            for &edge in placeable_edges(kind) {
                let stacked = || {
                    self.objects
                        .iter()
                        .filter(move |object| object.monitor == index && object.edge == edge)
                };
                if edge.is_vertical() {
                    // A width is a fraction of the box width: `aspect` times narrower than the
                    // same length counted down the box.
                    let thickness = (thickness / aspect).min(rect.width / 2.);
                    let margin = margin / aspect;
                    let x = if edge == Edge::Right {
                        stacked()
                            .map(|object| object.rect.x)
                            .fold(rect.x + rect.width, f32::min)
                            - margin
                            - thickness
                    } else {
                        stacked()
                            .map(|object| object.rect.x + object.rect.width)
                            .fold(rect.x, f32::max)
                            + margin
                    };
                    zones.push(DropZone {
                        monitor: index,
                        target: monitor.target.clone(),
                        edge,
                        rect: Rect {
                            x: x.clamp(rect.x, rect.x + rect.width - thickness),
                            y: free_start + free_length * (1. - DOCK_LENGTH) / 2.,
                            width: thickness,
                            height: free_length * DOCK_LENGTH,
                        },
                    });
                    continue;
                }
                let y = match edge {
                    Edge::Bottom => {
                        stacked()
                            .map(|object| object.rect.y)
                            .fold(rect.y + rect.height, f32::min)
                            - margin
                            - thickness
                    }
                    _ => {
                        stacked()
                            .map(|object| object.rect.y + object.rect.height)
                            .fold(rect.y, f32::max)
                            + margin
                    }
                };
                // A stack that already fills the edge: the slot stays within the screen.
                let y = y.clamp(rect.y, rect.y + rect.height - thickness);
                zones.push(DropZone {
                    monitor: index,
                    target: monitor.target.clone(),
                    edge,
                    rect: Rect {
                        x,
                        y,
                        width,
                        height: thickness,
                    },
                });
            }
        }
        zones
    }
}

/// An object placed on a screen.
#[derive(Clone, Debug, PartialEq)]
pub struct MapObject {
    pub name: String,
    pub kind: ObjectKind,
    /// Index in [`ScreenMap::monitors`].
    pub monitor: usize,
    pub edge: Edge,
    pub rect: Rect,
    /// The object keeps its band free of windows: a lateral Dock stops at it.
    pub reserves: bool,
    /// The instance has pending changes (new or modified): drawn dashed.
    pub draft: bool,
}

/// The screen map.
#[derive(Clone, Debug, PartialEq)]
pub struct ScreenMap {
    /// Width over height of the virtual desktop box.
    pub aspect: f32,
    pub monitors: Vec<MapMonitor>,
    /// The objects placed on a screen of the map.
    pub objects: Vec<MapObject>,
    /// The objects whose screen is not there (unplugged, or turned off in Windows): they take no
    /// place on the map. Their `monitor` is 0 and their `rect` empty, only the name and the type
    /// count.
    pub offscreen: Vec<MapObject>,
    /// The objects in standby: declared, but put off the desktop by choice. Set apart like
    /// [`Self::offscreen`], in a group of their own; one whose screen is missing too is here, the
    /// choice wins.
    pub standby: Vec<MapObject>,
}

/// The thickness of a bar and a Dock, as a fraction of the screen's short side (mockup 1: 34 px
/// and 46 px on a 300 px high screen).
const BAR_THICKNESS: f32 = 0.115;
const DOCK_THICKNESS: f32 = 0.15;
/// The length of a Dock, as a fraction of the side it sits on.
const DOCK_LENGTH: f32 = 0.64;
const DOCK_MARGIN: f32 = 0.02;
/// The minimum thickness of an object, as a fraction of the virtual desktop's smallest side: below
/// it the name of an object can no longer be read.
const MIN_THICKNESS: f32 = 0.085;
/// The share of the screen, perpendicular to an edge, that the objects stacked on that edge may
/// take.
const MAX_STACK: f32 = 0.5;

/// A fallback screen when the core says nothing: a primary 16:9.
fn fallback_monitors() -> Vec<MonitorInfo> {
    vec![MonitorInfo {
        target: "primary".to_owned(),
        label: "Primary display".to_owned(),
        primary: true,
        bounds: Some(Bounds {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        }),
        device: None,
    }]
}

/// The screens of the map: those the core gave a rectangle (a fallback 16:9 without any), the
/// primary first and the others in core order.
pub(crate) fn map_screens(monitors: &[MonitorInfo]) -> Vec<MonitorInfo> {
    let mut screens: Vec<MonitorInfo> = monitors
        .iter()
        .filter(|monitor| monitor.bounds.is_some())
        .cloned()
        .collect();
    if screens.is_empty() {
        screens = fallback_monitors();
    }
    screens.sort_by_key(|monitor| !monitor.primary);
    screens
}

impl SettingsModel {
    /// The map of screens and objects of the configuration draft.
    pub fn screen_map(&self, monitors: &[MonitorInfo]) -> ScreenMap {
        let screens = map_screens(monitors);
        let boxes: Vec<Bounds> = screens
            .iter()
            .filter_map(|monitor| monitor.bounds)
            .collect();
        let left = boxes.iter().map(|b| b.x).min().unwrap_or(0);
        let top = boxes.iter().map(|b| b.y).min().unwrap_or(0);
        let right = boxes.iter().map(|b| b.x + b.width).max().unwrap_or(1);
        let bottom = boxes.iter().map(|b| b.y + b.height).max().unwrap_or(1);
        let (box_width, box_height) = (
            ((right - left) as f32).max(1.),
            ((bottom - top) as f32).max(1.),
        );
        let rect_of = |bounds: Bounds| Rect {
            x: (bounds.x - left) as f32 / box_width,
            y: (bounds.y - top) as f32 / box_height,
            width: bounds.width as f32 / box_width,
            height: bounds.height as f32 / box_height,
        };
        let map_monitors: Vec<MapMonitor> = screens
            .iter()
            .enumerate()
            .map(|(index, monitor)| MapMonitor {
                number: index + 1,
                label: if monitor.primary {
                    "Primary display".to_owned()
                } else if monitor.label.is_empty() {
                    format!("Display {}", index + 1)
                } else {
                    monitor.label.clone()
                },
                primary: monitor.primary,
                target: if monitor.primary {
                    "primary".to_owned()
                } else {
                    monitor.target.clone()
                },
                rect: rect_of(monitor.bounds.unwrap_or(Bounds {
                    x: 0,
                    y: 0,
                    width: 1,
                    height: 1,
                })),
            })
            .collect();

        let config = self.config().draft();
        // Thicknesses are computed in desktop pixels (a wide screen and a tall screen do not have
        // the same scale in x and in y once reduced to fractions), with a floor so that
        // the name of an object stays readable on a small screen.
        let floor = MIN_THICKNESS * box_height.min(box_width);
        struct Placing {
            name: String,
            kind: ObjectKind,
            monitor: usize,
            edge: Edge,
            reserves: bool,
            thickness: f32,
            margin: f32,
        }
        let mut placings = Vec::new();
        let mut offscreen = Vec::new();
        let mut standby = Vec::new();
        for kind in [ObjectKind::StatusBar, ObjectKind::Dock] {
            for name in crate::nav::object_instances(config, kind) {
                let fields = instance_fields(self.registry(), config, kind, &name);
                let effective = |key: &str| {
                    fields
                        .iter()
                        .find(|field| field.key == key)
                        .map(|field| field.effective_text())
                        .unwrap_or_default()
                };
                let (monitor, disconnected) = resolve_monitor(&screens, &effective("monitor"));
                let edge = Edge::parse(&effective("edge"), kind);
                let in_standby = crate::objects::instance_in_standby(config, kind, &name);
                if in_standby || disconnected {
                    let set_apart = if in_standby {
                        &mut standby
                    } else {
                        &mut offscreen
                    };
                    set_apart.push(MapObject {
                        draft: self.instance_changed(&name),
                        name,
                        kind,
                        monitor: 0,
                        edge,
                        rect: Rect::default(),
                        reserves: false,
                    });
                    continue;
                }
                // A Status bar reserves its band unless it is null; a Dock when it is set to.
                let reserves = match kind {
                    ObjectKind::StatusBar => effective("reserved")
                        .parse::<f64>()
                        .is_ok_and(|band| band > 0.),
                    // `Reserve screen space`, absent under `Auto-hide`.
                    ObjectKind::Dock => effective(crate::objects::RESERVES_SPACE) == "true",
                };
                let bounds = screens[monitor].bounds.unwrap_or(Bounds {
                    x: left,
                    y: top,
                    width: 1,
                    height: 1,
                });
                let short = (bounds.width as f32).min(bounds.height as f32);
                let ratio = match kind {
                    ObjectKind::StatusBar => BAR_THICKNESS,
                    ObjectKind::Dock => DOCK_THICKNESS,
                };
                placings.push(Placing {
                    name,
                    kind,
                    monitor,
                    edge,
                    reserves,
                    thickness: (short * ratio).max(floor),
                    margin: match kind {
                        ObjectKind::StatusBar => 0.,
                        ObjectKind::Dock => short * DOCK_MARGIN,
                    },
                });
            }
        }
        // Objects on the same edge of the same screen stack toward the inside of the screen: a Dock
        // sits above the bar of the same edge instead of covering it. A stack that would exceed
        // the share of the screen it is allowed to take is compressed by the same factor: the
        // objects stay separate and within their screen, whatever their number.
        let mut scale: std::collections::HashMap<(usize, u8), f32> =
            std::collections::HashMap::new();
        let mut wanted: std::collections::HashMap<(usize, u8), f32> =
            std::collections::HashMap::new();
        for placing in &placings {
            *wanted
                .entry((placing.monitor, placing.edge as u8))
                .or_insert(0.) += placing.thickness + placing.margin;
        }
        for (&(monitor, edge), &total) in &wanted {
            let bounds = screens[monitor].bounds.unwrap_or(Bounds {
                x: left,
                y: top,
                width: 1,
                height: 1,
            });
            let across = if edge == Edge::Left as u8 || edge == Edge::Right as u8 {
                bounds.width
            } else {
                bounds.height
            } as f32;
            scale.insert((monitor, edge), (MAX_STACK * across / total).min(1.));
        }
        let mut used: std::collections::HashMap<(usize, u8), f32> =
            std::collections::HashMap::new();
        // Bands reserved at the top and bottom of each display, in desktop pixels: the lateral
        // objects, placed after them, stop there.
        let mut bands: std::collections::HashMap<usize, (f32, f32)> =
            std::collections::HashMap::new();
        let mut rects = vec![(0., 0., 0., 0.); placings.len()];
        let passes = [false, true]
            .into_iter()
            .flat_map(|lateral| {
                placings
                    .iter()
                    .enumerate()
                    .map(move |entry| (lateral, entry))
            })
            .filter(|(lateral, (_, placing))| placing.edge.is_vertical() == *lateral);
        for (_, (index, placing)) in passes {
            let (kind, monitor, edge) = (placing.kind, placing.monitor, placing.edge);
            let key = (monitor, edge as u8);
            let factor = scale.get(&key).copied().unwrap_or(1.);
            let (thickness, margin) = (placing.thickness * factor, placing.margin * factor);
            let bounds = screens[monitor].bounds.unwrap_or(Bounds {
                x: left,
                y: top,
                width: 1,
                height: 1,
            });
            let (x, y) = ((bounds.x - left) as f32, (bounds.y - top) as f32);
            let (width, height) = (bounds.width as f32, bounds.height as f32);
            let slot = used.entry(key).or_insert(0.);
            let inset = *slot;
            *slot += thickness + margin;
            // The position along the edge: a bar covers it entirely, a Dock is centered.
            let along = |length: f32| match kind {
                ObjectKind::StatusBar => (0., length),
                ObjectKind::Dock => (length * (1. - DOCK_LENGTH) / 2., length * DOCK_LENGTH),
            };
            rects[index] = match edge {
                Edge::Top | Edge::Bottom => {
                    let (offset, length) = along(width);
                    let at = if edge == Edge::Top {
                        y + inset + margin
                    } else {
                        y + height - inset - margin - thickness
                    };
                    if placing.reserves {
                        let band = bands.entry(monitor).or_default();
                        let depth = inset + margin + thickness;
                        if edge == Edge::Top {
                            band.0 = band.0.max(depth);
                        } else {
                            band.1 = band.1.max(depth);
                        }
                    }
                    (x + offset, at, length, thickness)
                }
                Edge::Left | Edge::Right => {
                    let (above, below) = bands.get(&monitor).copied().unwrap_or_default();
                    let (offset, length) = along((height - above - below).max(0.));
                    let at = if edge == Edge::Left {
                        x + inset + margin
                    } else {
                        x + width - inset - margin - thickness
                    };
                    (at, y + above + offset, thickness, length)
                }
            };
        }
        let objects = placings
            .into_iter()
            .zip(rects)
            .map(|(placing, (rx, ry, rw, rh))| MapObject {
                draft: self.instance_changed(&placing.name),
                name: placing.name,
                kind: placing.kind,
                monitor: placing.monitor,
                edge: placing.edge,
                rect: Rect {
                    x: rx / box_width,
                    y: ry / box_height,
                    width: rw / box_width,
                    height: rh / box_height,
                },
                reserves: placing.reserves,
            })
            .collect();
        ScreenMap {
            aspect: box_width / box_height,
            monitors: map_monitors,
            objects,
            offscreen,
            standby,
        }
    }
}

/// The screen that an instance designates: `primary` (or nothing) is the primary screen; otherwise
/// the EDID target or the GDI name. A target not found falls back to the primary screen, flagged.
pub(crate) fn resolve_monitor(screens: &[MonitorInfo], target: &str) -> (usize, bool) {
    if target.is_empty() || target == "primary" {
        return (0, false);
    }
    match screens
        .iter()
        .position(|monitor| monitor.target == target || monitor.device.as_deref() == Some(target))
    {
        Some(index) => (index, false),
        None => (0, true),
    }
}

// ---------------------------------------------------------------------------------------------
// Summaries
// ---------------------------------------------------------------------------------------------

/// The active base Theme and its layers, in order (Overview Theme card).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThemeSummary {
    pub base: Option<ThemeLine>,
    /// The active layers of the draft, in application order.
    pub layers: Vec<String>,
    /// Four tints of the composed Theme: orchid, accent, surface, text (`#rrggbb`).
    pub swatch: [String; 4],
    /// The number of pending Theme changes, if any.
    pub unsaved: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeLine {
    pub name: String,
    /// "Base Theme · by you · v1.0.0": what is known about the package.
    pub detail: String,
}

/// An installed Effect and its state in the draft.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectLine {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    /// Its toggle changed in the draft.
    pub changed: bool,
}

/// The installed Effects: the active ones first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EffectsSummary {
    pub lines: Vec<EffectLine>,
    pub unsaved: usize,
}

impl EffectsSummary {
    pub fn enabled(&self) -> usize {
        self.lines.iter().filter(|line| line.enabled).count()
    }
}

/// What Overview summarizes of the drafts.
#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub theme: ThemeSummary,
    pub effects: EffectsSummary,
    /// How many Module types the Status bars and the Docks of the draft place (a type placed twice
    /// counts once: the Library's Modules tab lists types).
    pub modules_used: usize,
    pub pending: Vec<PendingChange>,
}

impl Summary {
    /// The total of pending changes.
    pub fn total(&self) -> usize {
        self.pending.iter().map(|change| change.count).sum()
    }
}

// ---------------------------------------------------------------------------------------------
// Health
// ---------------------------------------------------------------------------------------------

/// The link to the core, as Home says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CoreState {
    Connected { version: Option<String> },
    Connecting,
    Disconnected,
}

/// What the desktop is doing: the process that draws the Status bars and the Docks, read from the
/// system by the view (the core does not say, and Settings still answers when it is down).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DesktopState {
    pub running: bool,
    /// When the running desktop started, if the system said (Unix ms).
    pub started_unix_ms: Option<u64>,
}

/// How a health row reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Ok,
    Warn,
    /// Something to look at that is not wrong (pending changes).
    Info,
    Muted,
}

/// A row of the Health card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HealthRow {
    pub label: &'static str,
    pub value: String,
    pub tone: Tone,
}

/// What the Health card is built from.
#[derive(Clone, Debug)]
pub struct HealthInput {
    pub core: CoreState,
    /// `None` while the system has not been asked.
    pub desktop: Option<DesktopState>,
    pub pending: usize,
    pub now_unix_ms: u64,
    pub utc_offset_secs: i64,
}

/// The title of the banner Home shows while the desktop is down.
pub const DESKTOP_DOWN: &str = "Desktop not running";

/// What the banner says to do. A broken configuration is the usual reason, and System has the way
/// out of it that needs no desktop: its button opens `Troubleshooting` on `Restart gloof`.
pub fn desktop_down_text(core: &CoreState) -> &'static str {
    match core {
        CoreState::Connected { .. } => {
            "The Bars and Docks are not on screen. Restart gloof, or reset the layout."
        }
        _ => {
            "The Bars and Docks are not on screen, and the core does not answer. System has the logs and the configuration file."
        }
    }
}

/// A line of the health at the foot of the sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusLine {
    pub text: &'static str,
    pub tone: Tone,
}

/// The two lines of the health: the link to the core, then the desktop.
pub fn status_lines(core: &CoreState, desktop: Option<DesktopState>) -> [StatusLine; 2] {
    let line = |text, tone| StatusLine { text, tone };
    [
        match core {
            CoreState::Connected { .. } => line("Core connected", Tone::Ok),
            CoreState::Connecting => line("Core connecting…", Tone::Muted),
            CoreState::Disconnected => line("Core not connected", Tone::Warn),
        },
        match desktop {
            Some(DesktopState { running: true, .. }) => line("Desktop running", Tone::Ok),
            Some(DesktopState { running: false, .. }) => line("Desktop not running", Tone::Warn),
            None => line("Desktop state unknown", Tone::Muted),
        },
    ]
}

/// The rows of the Health card: the core link, the desktop, its last restart, the pending changes.
pub fn health_rows(input: &HealthInput) -> Vec<HealthRow> {
    let row = |label, value: String, tone| HealthRow { label, value, tone };
    let core = match &input.core {
        CoreState::Connected {
            version: Some(version),
        } => row("Core", format!("Connected · gloof {version}"), Tone::Ok),
        CoreState::Connected { version: None } => row("Core", "Connected".to_owned(), Tone::Ok),
        CoreState::Connecting => row("Core", "Connecting…".to_owned(), Tone::Muted),
        CoreState::Disconnected => row("Core", "Not connected".to_owned(), Tone::Warn),
    };
    let desktop = match input.desktop {
        Some(DesktopState { running: true, .. }) => row("Desktop", "Running".to_owned(), Tone::Ok),
        Some(DesktopState { running: false, .. }) => {
            row("Desktop", "Not running".to_owned(), Tone::Warn)
        }
        None => row("Desktop", "Unknown".to_owned(), Tone::Muted),
    };
    let restart = match input.desktop {
        Some(DesktopState {
            running: true,
            started_unix_ms: Some(started),
        }) => row(
            "Last restart",
            crate::update::when_text(started, input.now_unix_ms, input.utc_offset_secs),
            Tone::Muted,
        ),
        _ => row("Last restart", "—".to_owned(), Tone::Muted),
    };
    let pending = match input.pending {
        0 => row("Pending changes", "Nothing to save".to_owned(), Tone::Muted),
        1 => row("Pending changes", "1 change".to_owned(), Tone::Info),
        count => row("Pending changes", format!("{count} changes"), Tone::Info),
    };
    vec![core, desktop, restart, pending]
}

impl SettingsModel {
    pub fn overview_summary(&self) -> Summary {
        let pending = self.pending_changes();
        let count_of = |entry: Entry| {
            pending
                .iter()
                .find(|change| change.entry == entry)
                .map_or(0, |change| change.count)
        };
        Summary {
            theme: self.theme_summary(count_of(Entry::Theme)),
            effects: self.effects_summary(count_of(Entry::Effects)),
            modules_used: crate::catalog::placed_types(self.config().draft()).len(),
            pending,
        }
    }

    fn theme_summary(&self, unsaved: usize) -> ThemeSummary {
        let composition = self.composition_summary();
        let library = self.library();
        let base = self
            .composition()
            .draft()
            .base
            .as_deref()
            .and_then(|id| library.and_then(|library| library.theme(id)))
            .map(|entry| {
                let mut parts = vec!["Theme".to_owned()];
                if let Some(author) = &entry.author {
                    parts.push(format!("by {author}"));
                } else if entry.is_shipped() {
                    parts.push("by gloof".to_owned());
                }
                if let Some(version) = entry.shown_version() {
                    parts.push(format!("v{version}"));
                }
                ThemeLine {
                    name: entry.name.clone(),
                    detail: parts.join(" · "),
                }
            });
        let values = library
            .and_then(|library| library.composed_values.clone())
            .unwrap_or_default();
        let tint = |id: &str| {
            crate::engine::resolve(self.registry(), &values, id)
                .map(|resolved| resolved.value)
                .unwrap_or_default()
        };
        ThemeSummary {
            base,
            layers: composition.layers,
            swatch: [
                tint("palette.primary.500"),
                tint("palette.primary.300"),
                tint("palette.plane.surface"),
                tint("palette.text.default"),
            ],
            unsaved,
        }
    }

    fn effects_summary(&self, unsaved: usize) -> EffectsSummary {
        let draft = self.effects().draft();
        let baseline = self.effects().baseline();
        let enabled_in = |content: &crate::drafts::EffectsContent, id: &str| {
            content
                .assignments
                .iter()
                .find(|assignment| assignment["effect"] == id)
                .and_then(|assignment| assignment["enabled"].as_bool())
                .unwrap_or(false)
        };
        let mut lines: Vec<EffectLine> = draft
            .effects
            .iter()
            .filter_map(|effect| {
                let id = effect["id"].as_str()?.to_owned();
                Some(EffectLine {
                    name: effect["name"].as_str().unwrap_or(&id).to_owned(),
                    enabled: enabled_in(draft, &id),
                    changed: enabled_in(draft, &id) != enabled_in(baseline, &id),
                    id,
                })
            })
            .collect();
        lines.sort_by_key(|line| !line.enabled);
        EffectsSummary { lines, unsaved }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_health_says_the_core_then_the_desktop_and_warns_only_of_what_is_down() {
        let up = Some(DesktopState {
            running: true,
            started_unix_ms: None,
        });
        let lines = status_lines(&CoreState::Connected { version: None }, up);
        assert_eq!(
            lines.map(|line| line.text),
            ["Core connected", "Desktop running"]
        );
        assert_eq!(lines.map(|line| line.tone), [Tone::Ok, Tone::Ok]);

        let down = Some(DesktopState {
            running: false,
            started_unix_ms: None,
        });
        let lines = status_lines(&CoreState::Disconnected, down);
        assert_eq!(
            lines.map(|line| line.text),
            ["Core not connected", "Desktop not running"]
        );
        assert_eq!(lines.map(|line| line.tone), [Tone::Warn, Tone::Warn]);

        let lines = status_lines(&CoreState::Connecting, None);
        assert_eq!(lines.map(|line| line.tone), [Tone::Muted, Tone::Muted]);
    }

    #[test]
    fn real_monitors_replace_the_synthetic_primary_entry() {
        let monitors = MonitorInfo::from_snapshot(&json!([
            { "target": "primary", "label": "Primary display", "primary": true },
            { "target": "edid-1", "label": "LG · \\\\.\\DISPLAY1 · primary", "primary": true, "device": "\\\\.\\DISPLAY1",
              "bounds": { "x": 0, "y": 0, "width": 2560, "height": 1440 } },
            { "target": "edid-2", "label": "DELL", "primary": false,
              "bounds": { "x": 2560, "y": 200, "width": 1920, "height": 1080 } },
            { "target": "broken", "bounds": { "x": 0, "y": 0, "width": 0, "height": 5 } }
        ]));
        assert_eq!(
            monitors
                .iter()
                .map(|monitor| monitor.target.as_str())
                .collect::<Vec<_>>(),
            ["edid-1", "edid-2"],
        );
        // Without any rectangle, the synthetic entry stays.
        let only_synthetic = MonitorInfo::from_snapshot(&json!([
            { "target": "primary", "label": "Primary display", "primary": true }
        ]));
        assert_eq!(only_synthetic.len(), 1);
        assert!(only_synthetic[0].bounds.is_none());
    }

    #[test]
    fn a_target_is_resolved_by_edid_or_device_and_falls_back_to_the_primary() {
        let screens = fallback_monitors()
            .into_iter()
            .chain([MonitorInfo {
                target: "edid-2".into(),
                label: String::new(),
                primary: false,
                bounds: Some(Bounds {
                    x: 1920,
                    y: 0,
                    width: 100,
                    height: 100,
                }),
                device: Some("\\\\.\\DISPLAY2".into()),
            }])
            .collect::<Vec<_>>();
        assert_eq!(resolve_monitor(&screens, ""), (0, false));
        assert_eq!(resolve_monitor(&screens, "primary"), (0, false));
        assert_eq!(resolve_monitor(&screens, "edid-2"), (1, false));
        assert_eq!(resolve_monitor(&screens, "\\\\.\\DISPLAY2"), (1, false));
        assert_eq!(resolve_monitor(&screens, "gone"), (0, true));
    }

    #[test]
    fn each_display_offers_its_top_and_bottom_edges_to_a_new_object() {
        let monitors = MonitorInfo::from_snapshot(&json!([
            { "target": "edid-1", "label": "LG", "primary": true,
              "bounds": { "x": 0, "y": 0, "width": 2560, "height": 1440 } },
            { "target": "edid-2", "label": "DELL", "primary": false,
              "bounds": { "x": 2560, "y": 0, "width": 1920, "height": 1080 } }
        ]));
        let map = SettingsModel::new().screen_map(&monitors);
        // The primary screen is designated by `primary`, the others by their target.
        let targets: Vec<&str> = map.monitors.iter().map(|m| m.target.as_str()).collect();
        assert_eq!(targets, ["primary", "edid-2"]);
        let bars = map.drop_zones(ObjectKind::StatusBar);
        let places: Vec<(&str, Edge)> = bars
            .iter()
            .map(|zone| (zone.target.as_str(), zone.edge))
            .collect();
        assert_eq!(
            places,
            [
                ("primary", Edge::Top),
                ("primary", Edge::Bottom),
                ("edid-2", Edge::Top),
                ("edid-2", Edge::Bottom)
            ]
        );
        for zone in &bars {
            let screen = map.monitors[zone.monitor].rect;
            // Within its screen, flush against its edge, across the full width.
            assert!(zone.rect.height > 0. && zone.rect.height < screen.height / 2.);
            assert!((zone.rect.width - screen.width).abs() < 1e-6);
            let edge_y = if zone.edge == Edge::Top {
                zone.rect.y
            } else {
                zone.rect.y + zone.rect.height
            };
            let expected = if zone.edge == Edge::Top {
                screen.y
            } else {
                screen.y + screen.height
            };
            assert!((edge_y - expected).abs() < 1e-6, "{zone:?}");
        }
        // A Dock is centered on part of the edge and drawn thicker than a bar.
        let docks = map.drop_zones(ObjectKind::Dock);
        assert!(docks[0].rect.width < bars[0].rect.width);
        assert!(docks[0].rect.x > bars[0].rect.x);
        assert!(docks[0].rect.height >= bars[0].rect.height);
        assert_eq!(Edge::Bottom.key(), "bottom");
    }

    #[test]
    fn a_drop_zone_stacks_after_the_objects_already_on_its_edge() {
        let screen = Rect {
            x: 0.,
            y: 0.,
            width: 1.,
            height: 1.,
        };
        let object = |edge: Edge, y: f32| MapObject {
            name: "bar".into(),
            kind: ObjectKind::StatusBar,
            monitor: 0,
            edge,
            rect: Rect {
                x: 0.,
                y,
                width: 1.,
                height: 0.1,
            },
            reserves: true,
            draft: false,
        };
        let map = ScreenMap {
            aspect: 16. / 9.,
            monitors: vec![MapMonitor {
                number: 1,
                label: "Primary display".into(),
                primary: true,
                target: "primary".into(),
                rect: screen,
            }],
            objects: vec![object(Edge::Top, 0.), object(Edge::Bottom, 0.9)],
            offscreen: Vec::new(),
            standby: Vec::new(),
        };
        let zones = map.drop_zones(ObjectKind::StatusBar);
        let top = &zones[0];
        let bottom = &zones[1];
        assert!((top.rect.y - 0.1).abs() < 1e-6, "{top:?}");
        assert!(
            (bottom.rect.y + bottom.rect.height - 0.9).abs() < 1e-6,
            "{bottom:?}"
        );
        // A Dock is also offered both sides, between the two reserved bands.
        let docks = map.drop_zones(ObjectKind::Dock);
        let edges: Vec<Edge> = docks.iter().map(|zone| zone.edge).collect();
        assert_eq!(edges, [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right]);
        let (left, right) = (&docks[2], &docks[3]);
        for side in [left, right] {
            assert!(side.rect.y > 0.1 && side.rect.y + side.rect.height < 0.9);
            let centre = side.rect.y + side.rect.height / 2.;
            assert!((centre - 0.5).abs() < 1e-6, "{side:?}");
            assert!(side.rect.height > side.rect.width, "{side:?}");
        }
        assert!(left.rect.x < 0.1 && right.rect.x + right.rect.width > 0.9);
    }

    fn health(core: CoreState, desktop: Option<DesktopState>, pending: usize) -> Vec<HealthRow> {
        health_rows(&HealthInput {
            core,
            desktop,
            pending,
            now_unix_ms: 1_000_000_000_000,
            utc_offset_secs: 0,
        })
    }

    fn values(rows: &[HealthRow]) -> Vec<(&'static str, &str, Tone)> {
        rows.iter()
            .map(|row| (row.label, row.value.as_str(), row.tone))
            .collect()
    }

    #[test]
    fn health_says_the_four_things_in_order() {
        let up = DesktopState {
            running: true,
            started_unix_ms: Some(1_000_000_000_000 - 12 * 60_000),
        };
        let rows = health(
            CoreState::Connected {
                version: Some("0.2.0".to_owned()),
            },
            Some(up),
            3,
        );
        assert_eq!(
            values(&rows),
            [
                ("Core", "Connected · gloof 0.2.0", Tone::Ok),
                ("Desktop", "Running", Tone::Ok),
                ("Last restart", "12 min ago", Tone::Muted),
                ("Pending changes", "3 changes", Tone::Info),
            ]
        );
    }

    #[test]
    fn a_stopped_desktop_and_a_lost_core_are_warnings_with_no_restart_time() {
        let down = DesktopState {
            running: false,
            started_unix_ms: None,
        };
        let rows = health(CoreState::Disconnected, Some(down), 0);
        assert_eq!(
            values(&rows),
            [
                ("Core", "Not connected", Tone::Warn),
                ("Desktop", "Not running", Tone::Warn),
                ("Last restart", "—", Tone::Muted),
                ("Pending changes", "Nothing to save", Tone::Muted),
            ]
        );
        // Not asked yet: nothing is claimed.
        let rows = health(CoreState::Connecting, None, 1);
        assert_eq!(rows[1].value, "Unknown");
        assert_eq!(rows[2].value, "—");
        assert_eq!(rows[3].value, "1 change");
    }

    #[test]
    fn the_down_banner_points_at_system() {
        let connected = CoreState::Connected { version: None };
        assert_eq!(
            desktop_down_text(&connected),
            "The Bars and Docks are not on screen. Restart gloof, or reset the layout."
        );
        assert!(desktop_down_text(&CoreState::Disconnected).contains("configuration file"));
        assert_eq!(DESKTOP_DOWN, "Desktop not running");
    }

    #[test]
    fn edges_default_by_kind() {
        assert_eq!(Edge::parse("", ObjectKind::StatusBar), Edge::Top);
        assert_eq!(Edge::parse("", ObjectKind::Dock), Edge::Bottom);
        assert_eq!(Edge::parse("left", ObjectKind::Dock), Edge::Left);
        // A Status bar takes no side: the value reads as its default, like in the core.
        assert_eq!(Edge::parse("left", ObjectKind::StatusBar), Edge::Top);
        assert!(Edge::Right.is_vertical());
        assert!(!Edge::Top.is_vertical());
    }
}
