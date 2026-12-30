//! The hill of the Dock's outline: the edge of the applications capsule that faces away
//! from the screen edge rises around the magnified icons and Module buttons, so that they stay
//! inside the capsule instead of standing out of it, and ripples with the liquid (the Effect
//! Liquid) when there is one. It is there while the Effect Dock organic motion has its
//! background follow the icons (`dock.motion.wave.follow`), with its margin and its smoothness.
//!
//! Each frame the Dock lays the profile of the hill ([`loof_style::hill`]) from the items that stand
//! out of the resting capsule: where they are drawn (the rest centres of the row, moved by what the
//! wave adds to the items before them), how much each one stands above the resting edge (what the
//! wave adds, less the room the capsule leaves above an icon at rest), and the lift and tilt the
//! liquid gives it. The profile is nothing when no item stands out and the water is calm, and then
//! nothing at all is done with it.
//!
//! With the Effect Liquid the capsule is a liquid body ([`loof_style::dock_body`]): the hill
//! is the rest shape of its top, laid in `advance` with the body's step, and the outline of every
//! material is the body's ring instead of the hill. The hill state is then there even when the
//! magnification does not follow (`follow` false: the rest shape is flat).
//!
//! The same outline is read by three consumers, so that they cannot disagree: the glass of Blur and
//! Custom Glass (`Surface::set_hill`, in physical pixels), the plain background and border of the
//! capsule (a filled path, [`crate::liquid_skin::skin`]), and the tint GPUI lays over a glass under its content. A child
//! module of the Dock, which writes its own `impl Dock` with its private fields.

use super::*;
use crate::liquid_skin::body_in_pixels;
pub(super) use crate::liquid_skin::{Paint, skin};
use crate::material_geometry::{BodyShape, Hill, HillEdge};
use loof_style::dock_body::{Item, Shape as BodyFrame};
use loof_style::hill::{Bump, Profile, Shape};
use std::cell::RefCell;
use std::rc::Rc;

/// The shadow of the capsule fades out as the hill rises to this height (px): its rounded shape
/// would show inside the raised outline.
const SHADOW_FADE: f32 = 6.;

/// How long the shadow takes to come back once the outline goes down (s): it eases in instead of
/// snapping from what the hill left of it to the whole shadow when the hill or the liquid settles.
const SHADOW_RETURN: f32 = 0.2;

/// The edge of the capsule that rises, for a Dock on `edge` of the screen: the one that faces away
/// from it.
pub(super) fn rising(edge: Edge) -> HillEdge {
    match edge {
        Edge::Bottom => HillEdge::Top,
        Edge::Top => HillEdge::Bottom,
        Edge::Left => HillEdge::Right,
        Edge::Right => HillEdge::Left,
    }
}

/// Where the capsule of the zone `zone` starts along the window, `width` long, `capsule_width`
/// wide: from one end, the middle, or the other, or the edge gap for a full-width frame.
pub(super) fn capsule_left(
    zone: usize,
    filled: bool,
    edge_margin: f32,
    width: f32,
    capsule_width: f32,
) -> f32 {
    match zone {
        _ if filled => edge_margin,
        0 => 0.,
        2 => width - capsule_width,
        _ => (width - capsule_width) / 2.,
    }
}

/// Can this material be cut along the hill? The glass of Blur and Custom Glass and the plain
/// capsule, the wallpaper and the windows of Acrylic, Thin, Mica and Mica Alt. Exhaustive on
/// purpose: a material added later has to decide.
pub(super) fn follows_hill(material: loof_style::Material) -> bool {
    use loof_style::Material;
    match material {
        Material::Off
        | Material::Blur
        | Material::CustomGlass
        | Material::Wallpaper
        | Material::Acrylic
        | Material::Thin
        | Material::Mica
        | Material::MicaAlt => true,
    }
}

/// The hill of one Dock.
pub(super) struct State {
    /// How far the outline stays above the highest icon, px (`dock.motion.wave.margin`).
    margin: f32,
    /// The width of the gaussian that rounds it, in item strides (`dock.motion.wave.smoothness`):
    /// wider, the steps between items magnified by different amounts melt into one slope, and the
    /// hill stands a little higher to still clear them.
    smoothness: f32,
    /// The magnification has the outline follow the icons; without it the hill stays flat (the
    /// state is only there for the liquid body).
    follow: bool,
    pub profile: Profile,
    /// The items that stand out, kept between frames.
    bumps: Vec<Bump>,
    /// For the liquid body, in its frame (along the row from the start of the capsule): every item
    /// as an obstacle, where each application and each Module button is drawn (by slot), and the
    /// capsule as it stands.
    items: Vec<Item>,
    apps_at: Vec<f32>,
    modules_at: Vec<Option<f32>>,
    /// Where the liquid carries what the wave leaves at its size: the other Modules (by slot) and
    /// the line between the pinned applications and the open ones.
    passive_at: Vec<Option<f32>>,
    separator_at: Option<f32>,
    frame: Option<BodyFrame>,
    /// Where the capsule starts along the window, and where its content starts from there.
    start: f32,
    offset: f32,
    /// What the glass gets, in physical pixels, kept between frames.
    glass: Hill,
    /// The buffers of a body outline while none is shown, so that showing one again allocates
    /// nothing.
    spare: Option<BodyShape>,
    spare_glass: Option<BodyShape>,
    /// What the capsule paints, shared with its canvas.
    pub paint: Rc<RefCell<Paint>>,
    /// The outline stands above its resting level somewhere in this frame.
    pub raised: bool,
    /// The liquid body is the outline in this frame.
    pub bodied: bool,
    /// The furthest the outline stands out of the resting capsule, px.
    peak: f32,
    /// The shadow as it is drawn, 0 to 1 of what the Theme gives it, and its return when it comes
    /// back up.
    shadow: Shadow,
}

/// The share of the capsule's shadow as drawn: it follows the hill down at once (the rounded shape
/// would show inside the raised outline) and comes back up eased over [`SHADOW_RETURN`], so that
/// it never jumps when the hill or the liquid settles.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shadow {
    share: f32,
    /// When the shadow started coming back up, and from where.
    rise: Option<(Instant, f32)>,
}

impl Default for Shadow {
    fn default() -> Self {
        Self {
            share: 1.,
            rise: None,
        }
    }
}

impl Shadow {
    /// The share of this frame for the share the hill allows, `target`; true while it still comes
    /// back up (a frame is needed).
    fn advance(&mut self, target: f32, now: Instant) -> bool {
        if target <= self.share {
            self.share = target;
            self.rise = None;
            return false;
        }
        let (start, from) = *self.rise.get_or_insert((now, self.share));
        let progress = now.saturating_duration_since(start).as_secs_f32() / SHADOW_RETURN;
        let eased = from + (1. - from) * crate::carve_sweep::ease_in_out(progress);
        self.share = eased.min(target);
        if self.share >= target {
            self.share = target;
            self.rise = None;
            return false;
        }
        true
    }
}

impl State {
    pub fn new(margin: f32, smoothness: f32, follow: bool) -> Self {
        Self {
            margin,
            smoothness,
            follow,
            profile: Profile::default(),
            bumps: Vec::new(),
            items: Vec::new(),
            apps_at: Vec::new(),
            modules_at: Vec::new(),
            passive_at: Vec::new(),
            separator_at: None,
            frame: None,
            start: 0.,
            offset: 0.,
            glass: Hill::default(),
            spare: None,
            spare_glass: None,
            paint: Rc::default(),
            raised: false,
            bodied: false,
            peak: 0.,
            shadow: Shadow::default(),
        }
    }

    /// Sets the margin, the smoothness and whether the hill follows the icons, from the next frame
    /// on.
    pub fn shape(&mut self, margin: f32, smoothness: f32, follow: bool) {
        self.margin = margin;
        self.smoothness = smoothness;
        self.follow = follow;
    }

    /// The hill follows the icons (the magnification asks for it).
    pub fn follows(&self) -> bool {
        self.follow
    }

    /// The outline is not the resting capsule in this frame: the capsule paints it.
    pub fn shown(&self) -> bool {
        self.raised || self.bodied
    }

    /// The shadow of the capsule as drawn in this frame, 0 to 1 of what the Theme gives it.
    pub fn shadow_share(&self) -> f32 {
        self.shadow.share
    }

    /// The shadow of this frame, from the outline of this frame: it fades out as the hill rises
    /// and eases back in once it goes down. True while it still comes back (a frame is needed).
    pub fn fade_shadow(&mut self, now: Instant) -> bool {
        let target = if self.shown() {
            (1. - self.peak / SHADOW_FADE).clamp(0., 1.)
        } else {
            1.
        };
        self.shadow.advance(target, now)
    }

    /// What the glass follows, in physical pixels, while the outline is not the resting capsule:
    /// the heights of the hill, or the liquid body.
    pub fn for_glass(&mut self, edge: Edge, scale: f32) -> Option<&Hill> {
        if !self.shown() {
            return None;
        }
        self.glass.edge = rising(edge);
        self.glass.heights.clear();
        self.glass
            .heights
            .extend(self.profile.heights().iter().map(|height| height * scale));
        if !self.bodied {
            if let Some(spare) = self.glass.body.take() {
                self.spare_glass = Some(spare);
            }
            return Some(&self.glass);
        }
        let paint = self.paint.borrow();
        let source = paint.hill.body.as_ref()?;
        let room = self.frame.map_or([0.; 4], |frame| frame.room);
        let spare = &mut self.spare_glass;
        let body = self
            .glass
            .body
            .get_or_insert_with(|| spare.take().unwrap_or_default());
        body_in_pixels(source, scale, room, self.glass.edge, body);
        Some(&self.glass)
    }
}

/// An icon `half` wide each way, as tall as wide, turned by the liquid around the middle of its
/// foot: `tilt` degrees, in the frame where the edge away from the screen is up, positive
/// where the liquid lifts its right side.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lean {
    /// How far the middle of what it covers moves along the capsule: away from the side lifted.
    sway: f32,
    /// Half of what it covers along the capsule.
    half: f32,
    /// How much higher than its top at rest its highest corner stands, near enough.
    corner: f32,
}

impl Lean {
    fn of(half: f32, tilt: f32) -> Self {
        let (sin, cos) = tilt.to_radians().sin_cos();
        Self {
            sway: -half * sin,
            half: half * (cos + sin.abs()),
            corner: half * sin.abs(),
        }
    }
}

impl Dock {
    /// Lays the hill of this frame: nothing, unless the hill is on, the capsule has a native
    /// material (or none) that can follow it, and something stands out of it or the water moves.
    pub(super) fn update_hill(&mut self, now: Instant) {
        // With the liquid body the hill was laid in `advance`, together with the step of the body.
        if self.liquid.is_some() {
            return;
        }
        let Some(mut state) = self.hill.take() else {
            return;
        };
        state.raised = false;
        state.bodied = false;
        self.lay_hill(&mut state, now);
        state.peak = state.profile.peak();
        {
            let paint = &mut *state.paint.borrow_mut();
            paint.on = state.raised;
            if state.raised {
                paint.hill.edge = rising(self.options.edge);
                paint.hill.heights.clear();
                paint
                    .hill
                    .heights
                    .extend_from_slice(state.profile.heights());
            }
            if paint.hill.body.is_some() {
                // The Effect Liquid went: its body no longer shapes the capsule.
                let body = paint.hill.body.take();
                state.spare = body;
            }
        }
        self.hill = Some(state);
    }

    /// One frame of the liquid body: the hill of this frame as the rest shape of its top,
    /// the items as obstacles, what disturbs it, then a step; then the outline the materials and
    /// the capsule follow. True while it moves. Without the Effect Liquid, nothing.
    pub(super) fn advance_body(&mut self, now: Instant) -> bool {
        if self.liquid.is_none() {
            return false;
        }
        let Some(mut state) = self.hill.take() else {
            return false;
        };
        state.raised = false;
        // Laid with the lift and tilt of the last frame: the icons read the body after its step.
        let laid = self.lay_hill(&mut state, now);
        let mut liquid = self.liquid.take().expect("checked above");
        let moving = match state.frame.filter(|_| laid) {
            Some(frame) => self.step_body(&mut liquid, &mut state, frame, now),
            None => {
                // Nothing to shape (a full-width frame, a covered or hidden Dock): the icons stand
                // still and nothing asks for a frame.
                liquid.sample(0, |_| None);
                false
            }
        };
        let active = laid && liquid.active();
        state.bodied = laid && (state.raised || active);
        state.peak = state.profile.peak();
        {
            let paint = &mut *state.paint.borrow_mut();
            paint.on = state.bodied;
            if state.bodied {
                paint.hill.edge = rising(self.options.edge);
                paint.hill.heights.clear();
                paint
                    .hill
                    .heights
                    .extend_from_slice(state.profile.heights());
                let spare = &mut state.spare;
                let shape = paint
                    .hill
                    .body
                    .get_or_insert_with(|| spare.take().unwrap_or_default());
                let size = self.theme.size();
                if let Some(body) = liquid.body_mut() {
                    body.outline_into(&mut shape.ring);
                    body.thickness_into(&mut shape.thickness);
                    let (cols, rows, origin, cell) = body.grid();
                    shape.grid = (cols as u32, rows as u32);
                    shape.origin = origin;
                    shape.cell = cell;
                }
                shape.reach = liquid.reach();
                let [lens, swell, glint] = liquid.optics();
                shape.optics = [lens, swell, glint, liquid.tuning().lens_max * size];
                state.peak = shape.reach.into_iter().fold(state.peak, f32::max);
            } else if let Some(body) = paint.hill.body.take() {
                // Kept for the next time the body shows.
                state.spare = Some(body);
            }
        }
        self.liquid = Some(liquid);
        self.hill = Some(state);
        moving
    }

    /// The step of the body on the row of this frame, and what the icons read of it.
    fn step_body(
        &self,
        liquid: &mut loof_style::dock_body::DockBody,
        state: &mut State,
        frame: BodyFrame,
        now: Instant,
    ) -> bool {
        // Places of the content (the row, the pointer, a dragged item) in the frame of the body.
        let offset = state.offset;
        let pointer = self
            .wave_pointer()
            .map(|x| x + self.content_left() - state.start);
        let centers = self.centers();
        let dragged = self.drag.as_ref().map(|drag| {
            centers.get(drag.from).copied().unwrap_or(0.)
                + self.pose.map_or(0., |pose| pose.dx)
                + offset
        });
        // The gusts of Windy stir the liquid where they blow, as the pointer does: the body
        // starts `state.start` px along the window and samples the screen's one wind where it
        // stands, pushed from where it blows (turned into the frame of its rising edge).
        let gust = self.wind_now;
        if gust.blows() {
            let (wind, time, start) = (gust.wind, gust.time, state.start);
            let edge = self.options.edge;
            let place = |along: f32| {
                if edge.lateral() {
                    gust.point(self.wind_middle, along)
                } else {
                    gust.point(along, self.wind_middle)
                }
            };
            let dir = wind.air(time, place(start + 0.5 * frame.capsule.width)).dir;
            let toward = rising(edge).local((dir[0], dir[1]));
            let breath = loof_style::windy::Breath::sample(
                frame.capsule.width,
                time.rem_euclid(loof_shell_native::wind::SHADER_PERIOD) as f32,
                true,
                [toward.0, toward.1],
                |x| wind.stir_at(time, place(start + x)),
            );
            liquid.blow(&breath);
        }
        let moving = liquid.frame(
            loof_style::liquid::Frame {
                count: self.apps.len().min(state.apps_at.len()),
                key: |at| self.apps[at].entry.key.as_str(),
                wave: |at| self.apps[at].wave.value(now),
                centers: &state.apps_at,
                length: frame.capsule.width,
                stride: frame.stride,
                size: frame.size,
                pointer,
                dragged,
            },
            frame,
            |x| state.profile.at(state.start + x),
            &state.items,
        );
        // Modules that came or went splash or hollow where they stand.
        while let Some(mark) = liquid.take_mark() {
            let at = mark.flat.min(state.modules_at.len().saturating_sub(1));
            if let Some(x) = state.modules_at.get(at).copied().flatten() {
                if mark.entered {
                    liquid.land(x, frame.stride);
                } else {
                    liquid.leave(x, frame.stride);
                }
            }
        }
        let moving = moving || liquid.active();
        // The applications, then the Modules the wave enlarges (the buttons, at the size of an
        // item): they stand in the same liquid.
        let (room, size, apps) = (self.room_inside(), frame.size, self.apps.len());
        let modules = state.modules_at.len();
        liquid.sample(apps + modules + 1, |at| {
            // Magnified, an icon already stands out of the capsule by what the wave adds to it.
            let (center, wave) = if at < apps {
                (*state.apps_at.get(at)?, self.apps[at].wave.value(now))
            } else if at < apps + modules {
                let slot = at - apps;
                match state.modules_at[slot] {
                    Some(center) => (center, self.module_wave(slot, now)),
                    // What the wave leaves at its size stands in the same liquid.
                    None => (state.passive_at.get(slot).copied().flatten()?, 1.),
                }
            } else {
                (state.separator_at?, 1.)
            };
            Some((center, size, room - size * (wave - 1.).max(0.)))
        });
        moving
    }

    /// Does the capsule of the applications have a material that can follow the hill? All of them
    /// do: see [`follows_hill`].
    pub(super) fn hill_material(&self) -> bool {
        self.fading.is_none() && follows_hill(crate::materials::available(self.theme.material))
    }

    /// Lays the hill of this frame into `state`, and what the liquid body needs of the row. False
    /// when there is nothing to shape.
    fn lay_hill(&self, state: &mut State, now: Instant) -> bool {
        let theme = &self.theme;
        let filled = theme.extent == loof_style::DockExtent::Fill;
        state.frame = None;
        if filled
            || self.covered
            || self.bare()
            || self.slide.value(now) >= 1.
            || !self.hill_material()
        {
            return false;
        }
        let edge = self.options.edge;
        let size = theme.size();
        let capsule = self.capsule_width(theme, now);
        let start = capsule_left(self.app_zone, false, theme.edge_margin, self.width, capsule);
        let [border_away, _, border_near, border_start] = self.border_sides(theme);
        let origin = start + border_start + theme.pad[3];
        // What an item at rest leaves between its top and the edge of the capsule, away from the
        // screen edge: the border, the padding and its margin, and half of what a thicker Module
        // adds to the capsule.
        let across = self.app_capsule_across(theme);
        let inner = across - border_away - border_near - theme.pad[0] - theme.pad[2];
        let room = border_away
            + theme.pad[0]
            + theme.margin
            + ((inner - size - 2. * theme.margin) / 2.).max(0.);
        let away = self.room_inside();
        let limit = (away - 2.).max(0.);
        let body = self.liquid.is_some();
        state.bumps.clear();
        state.items.clear();
        state.apps_at.clear();
        state.modules_at.clear();
        state.passive_at.clear();
        state.separator_at = None;
        // The row from its start: the Modules before the applications, the applications, the
        // Modules after them. Each item that the wave enlarges takes more room, and pushes what
        // comes after it.
        let modules = self.module_centers();
        let passive = self.passive_centers();
        let leading = self.modules.0.len();
        let rest_items = self.centers();
        // The Modules by slot, as `module_centers` walks them: a text or a wide tile is as long as
        // the wave draws it.
        let declared: Vec<&crate::bar::Module> =
            self.modules.0.iter().chain(self.modules.1.iter()).collect();
        let mut pushed = 0.;
        // Where the item is drawn along the capsule, from its start. `(span, across)` is its rest
        // size, along the edge and away from it, which the wave scales from the screen edge: an
        // item thinner than an icon starts lower in the row.
        // `None` for what the wave leaves at its size: nothing that stands out, only its place.
        let mut place = |state: &mut State,
                         rest: f32,
                         (span, across): (f32, f32),
                         wave: f32,
                         share: f32,
                         floating: Option<(f32, f32)>|
         -> f32 {
            let extra = across * (wave - 1.);
            let room = room + (size - across).max(0.) / 2.;
            let width = span * (wave - 1.) * share;
            let center = rest + pushed + width / 2.;
            pushed += width;
            let Some((lift, tilt)) = floating else {
                return origin + center - start;
            };
            let half = span * wave / 2.;
            let Lean {
                sway,
                half: drawn,
                corner,
            } = Lean::of(half, tilt * tilt_sign(edge));
            let rise = (extra - room).max(0.);
            let above = extra + lift.max(0.) + corner - room;
            let top = above.max(0.);
            if top > 0. {
                state.bumps.push(Bump {
                    center: origin + center + sway,
                    half: drawn,
                    rise,
                    top,
                });
            }
            if body {
                state.items.push(Item {
                    x: origin + center + sway - start,
                    half: drawn,
                    top: above,
                });
            }
            origin + center - start
        };
        state.modules_at.resize(modules.len(), None);
        state.passive_at.resize(modules.len(), None);
        let span = |slot: usize| {
            declared
                .get(slot)
                .and_then(|module| self.wave_span(module))
                .map_or((size, size), |span| (span, size))
        };
        // The cells of the notification area ride the wave one by one: each stands out
        // like an icon, and the area is as long as they are drawn. Their rest centre along
        // the row, their length and their wave.
        let metrics = self.tray_metrics();
        let tray_cells = |slot: usize, rest: f32| -> Vec<(f32, (f32, f32), f32)> {
            let Some(module @ crate::bar::Module::Systray(options)) = declared.get(slot).copied()
            else {
                return Vec::new();
            };
            let start = rest - self.module_body(module) / 2.
                + self.tray_inset(self.tray.width(*options, &metrics, now));
            self.tray
                .wave_places(*options, &metrics, now)
                .into_iter()
                .map(|(key, center, length)| {
                    let across = if key == "tray-chevron" {
                        metrics.chevron_height
                    } else {
                        metrics.size
                    };
                    (start + center, (length, across), self.tray.wave(&key, now))
                })
                .collect()
        };
        for (slot, rest) in modules.iter().enumerate().take(leading) {
            if let Some(rest) = rest {
                let wave = self.module_wave(slot, now);
                state.modules_at[slot] = Some(place(
                    state,
                    *rest,
                    span(slot),
                    wave,
                    self.flat_room(slot),
                    Some(self.floating_module(slot)),
                ));
            } else if let Some(rest) = passive.get(slot).copied().flatten() {
                state.passive_at[slot] = Some(place(state, rest, (size, size), 1., 0., None));
                // The liquid carries the area as a whole, as before: its cells are no obstacles.
                let obstacles = state.items.len();
                for (at, length, wave) in tray_cells(slot, rest) {
                    place(
                        state,
                        at,
                        length,
                        wave,
                        self.flat_room(slot),
                        Some((0., 0.)),
                    );
                }
                state.items.truncate(obstacles);
            }
        }
        for (index, app) in self.apps.iter().enumerate() {
            let Some(rest) = rest_items.get(index) else {
                break;
            };
            let at = place(
                state,
                *rest,
                (size, size),
                app.wave.value(now),
                self.app_room(index),
                Some(self.floating(index)),
            );
            state.apps_at.push(at);
        }
        // The line between the pinned applications and the open ones: between its neighbours.
        if let Some(index) = self.separator_at() {
            let half = theme.stride() / 2.;
            let before = index.checked_sub(1).and_then(|at| state.apps_at.get(at));
            state.separator_at = match (before, state.apps_at.get(index)) {
                (Some(before), Some(after)) => Some((before + after) / 2.),
                (Some(before), None) => Some(before + half),
                (None, Some(after)) => Some(after - half),
                (None, None) => None,
            };
        }
        for (slot, rest) in modules.iter().enumerate().skip(leading) {
            if let Some(rest) = rest {
                let wave = self.module_wave(slot, now);
                state.modules_at[slot] = Some(place(
                    state,
                    *rest,
                    span(slot),
                    wave,
                    self.flat_room(slot),
                    Some(self.floating_module(slot)),
                ));
            } else if let Some(rest) = passive.get(slot).copied().flatten() {
                state.passive_at[slot] = Some(place(state, rest, (size, size), 1., 0., None));
                // The liquid carries the area as a whole, as before: its cells are no obstacles.
                let obstacles = state.items.len();
                for (at, length, wave) in tray_cells(slot, rest) {
                    place(
                        state,
                        at,
                        length,
                        wave,
                        self.flat_room(slot),
                        Some((0., 0.)),
                    );
                }
                state.items.truncate(obstacles);
            }
        }
        if !state.follow {
            // The liquid body alone: its rest shape is the resting capsule.
            state.bumps.clear();
        }
        let shape = Shape::for_stride(theme.stride(), limit)
            .rounded(state.smoothness)
            .clearing(state.margin);
        state.profile.build(start, capsule, &state.bumps, &shape);
        // The corners of the rising edge round with the hill that reaches them: a short
        // capsule becomes a bubble around its icons.
        let corners =
            rising(edge).local_radii(dock_theme::rotated_corners(edge, theme.frame_radius));
        state.profile.round_ends(
            &state.bumps,
            shape.clearance,
            [corners[0], corners[1]],
            across,
        );
        state.raised = !state.profile.is_flat();
        if body {
            // The capsule of the body, in the frame where the edge away from the screen is the
            // top: its corners turned into that frame, the room the window leaves on each side.
            let corners = dock_theme::rotated_corners(edge, theme.frame_radius);
            let radii = rising(edge).local_radii(corners);
            state.start = start;
            state.offset = origin - start;
            state.frame = Some(BodyFrame {
                capsule: loof_style::body::Capsule::rounded(capsule, across, radii),
                room: [
                    start.max(0.),
                    away,
                    (self.width - start - capsule).max(0.),
                    theme.edge_margin.max(0.),
                ],
                row: border_away + theme.pad[0] + inner.max(0.) / 2.,
                size,
                stride: theme.stride(),
            });
        }
        true
    }

    /// The wave of the Module in `slot`, as its button is drawn.
    fn module_wave(&self, slot: usize, now: Instant) -> f32 {
        self.module_waves
            .get(slot)
            .map_or(1., |transition| transition.value(now))
    }

    /// The hill the capsule paints this frame, when it does.
    pub(super) fn hill_paint(&self) -> Option<Rc<RefCell<Paint>>> {
        self.hill
            .as_ref()
            .filter(|state| state.shown())
            .map(|state| Rc::clone(&state.paint))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dock_raises_the_edge_that_faces_away_from_the_screen_edge() {
        assert_eq!(rising(Edge::Bottom), HillEdge::Top);
        assert_eq!(rising(Edge::Top), HillEdge::Bottom);
        assert_eq!(rising(Edge::Left), HillEdge::Right);
        assert_eq!(rising(Edge::Right), HillEdge::Left);
    }

    /// The shadow follows the hill down at once and eases back in once it settles: no jump from
    /// what the hill left of it to the whole shadow (the background changed look at rest).
    #[test]
    fn the_shadow_eases_back_in_when_the_hill_settles() {
        use std::time::Duration;
        let start = Instant::now();
        let mut state = State::new(4., 1., true);
        assert_eq!(state.shadow_share(), 1.);
        // Raised by 6 px or more: no shadow, at once.
        state.raised = true;
        state.peak = 9.;
        assert!(!state.fade_shadow(start));
        assert_eq!(state.shadow_share(), 0.);
        // Settled: the shadow comes back over SHADOW_RETURN, in steps that never jump.
        state.raised = false;
        state.peak = 0.;
        let mut last = state.shadow_share();
        let mut frames = 0;
        let mut at = start;
        while state.fade_shadow(at) {
            let share = state.shadow_share();
            assert!(share >= last, "{share} after {last}");
            assert!(share - last < 0.2, "a jump from {last} to {share}");
            last = share;
            frames += 1;
            at += Duration::from_millis(8);
        }
        assert_eq!(state.shadow_share(), 1.);
        // About 200 ms at 8 ms a frame.
        assert!((20..=27).contains(&frames), "{frames} frames");
    }

    /// A hill that rises again while the shadow comes back takes it down to what it allows, and a
    /// low hill does not throw it up past where its return has reached.
    #[test]
    fn the_shadow_return_never_jumps_up_when_the_hill_rises_again() {
        use std::time::Duration;
        let start = Instant::now();
        let mut state = State::new(4., 1., true);
        state.bodied = true;
        state.peak = 6.;
        state.fade_shadow(start);
        assert_eq!(state.shadow_share(), 0.);
        state.bodied = false;
        state.fade_shadow(start);
        assert!(state.fade_shadow(start + Duration::from_millis(50)));
        let partway = state.shadow_share();
        assert!(partway > 0. && partway < 0.5, "{partway}");
        // A low hill (allowing 0.83 of the shadow): the return goes on from where it was.
        state.bodied = true;
        state.peak = 1.;
        assert!(state.fade_shadow(start + Duration::from_millis(58)));
        let next = state.shadow_share();
        assert!(
            next >= partway && next - partway < 0.2,
            "{partway} then {next}"
        );
        // A high one: down at once.
        state.peak = 5.;
        assert!(!state.fade_shadow(start + Duration::from_millis(66)));
        assert!((state.shadow_share() - 1. / 6.).abs() < 1e-5);
    }

    #[test]
    fn the_capsule_starts_where_its_zone_puts_it() {
        assert_eq!(capsule_left(0, false, 8., 1000., 300.), 0.);
        assert_eq!(capsule_left(1, false, 8., 1000., 300.), 350.);
        assert_eq!(capsule_left(2, false, 8., 1000., 300.), 700.);
        assert_eq!(capsule_left(1, true, 8., 1000., 300.), 8.);
    }

    /// The box a leaning icon is given holds its four corners, so that the hill and the
    /// liquid clear the icon as it is drawn, not as it stands at rest.
    #[test]
    fn a_leaning_icon_keeps_within_its_box() {
        assert_eq!(
            Lean::of(40., 0.),
            Lean {
                sway: 0.,
                half: 40.,
                corner: 0.
            }
        );
        for tilt in [-12f32, -5., 3., 9.] {
            let lean = Lean::of(40., tilt);
            // Turned counterclockwise (y up) around the middle of its foot: the right side rises.
            let (sin, cos) = tilt.to_radians().sin_cos();
            for (u, v) in [(-40f32, 0f32), (40., 0.), (-40., 80.), (40., 80.)] {
                let (x, y) = (u * cos - v * sin, u * sin + v * cos);
                assert!((x - lean.sway).abs() <= lean.half + 1e-3, "{tilt}: {x}");
                assert!(y <= 80. + lean.corner + 1e-3, "{tilt}: {y}");
            }
            assert!(
                lean.sway * tilt < 0.,
                "{tilt}: the top sways away from the side lifted"
            );
        }
    }
}
