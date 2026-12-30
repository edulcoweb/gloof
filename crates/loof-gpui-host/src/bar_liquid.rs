//! The Bar made of liquid: with the Effect Liquid, each capsule of a Bar (the band, each zone
//! that has its own background, each island) is a liquid body ([`loof_style::bar_body`]), as the
//! Dock's capsule and the popups are. The Bar reads the Effect from its own style
//! (`bar.motion.liquid.*`, [`crate::bar_theme::liquid`]), written from the same parameters as the
//! Docks'.
//!
//! What disturbs it, gathered by the Bar between two frames and laid on the capsule under it at the
//! next one: the pointer sweeping along the Bar, a click, a Module that comes or goes, a popup that
//! opens from a Module. A capsule gets a body at its first disturbance and loses it once the liquid
//! is at rest: a calm Bar steps nothing, draws nothing of a body, and asks for no frame.
//!
//! While a body moves, its outline is the outline of everything the capsule shows: the material
//! (`Surface::set_hill` for the first region, `set_more_hills` for the others), and the background
//! and the border painted by GPUI ([`crate::liquid_skin::skin_around`]). Everything here is in
//! the logical pixels of the window but the glass's hills, in physical pixels.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use loof_style::bar_body::BarBody;
use loof_style::popup_body::PopupLiquid;

use crate::liquid_skin::Paint;
use crate::material_geometry::{BodyShape, Hill, HillEdge};

/// Which capsule of the Bar a body belongs to: kept from one frame to the next while the capsule
/// moves or changes width.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Key {
    /// The band that spans the edge.
    Band,
    /// A zone with its own background (start, center, end: 0 to 2).
    Zone(usize),
    /// An island: the chip of a Module, by zone and rank.
    Pill(usize, usize),
}

/// A capsule of this frame, as its glass region has it: logical pixels of the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Capsule {
    pub key: Key,
    /// Left, top, right, bottom.
    pub rect: [f32; 4],
    /// Top left, top right, bottom right, bottom left.
    pub radii: [f32; 4],
    /// What the window leaves around it on each side (left, top, right, bottom): how far its outline
    /// may go out.
    pub room: [f32; 4],
}

impl Capsule {
    fn size(&self) -> (f32, f32) {
        (
            (self.rect[2] - self.rect[0]).max(0.),
            (self.rect[3] - self.rect[1]).max(0.),
        )
    }

    /// Is (`x`, `y`) on this capsule? A pixel around it counts: a border or a rounding.
    fn holds(&self, (x, y): (f32, f32)) -> bool {
        const AROUND: f32 = 1.;
        x >= self.rect[0] - AROUND
            && x <= self.rect[2] + AROUND
            && y >= self.rect[1] - AROUND
            && y <= self.rect[3] + AROUND
    }
}

/// What disturbs the liquid, where it happened in the window.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Disturbance {
    Sweep { from: (f32, f32), to: (f32, f32) },
    Tap((f32, f32)),
    Arrive((f32, f32)),
    Hollow((f32, f32)),
    Splash((f32, f32)),
}

/// A capsule whose liquid moves.
struct Held {
    key: Key,
    body: BarBody,
    /// The outline as GPUI paints it: logical pixels, from the corner of the capsule.
    paint: Rc<RefCell<Paint>>,
    /// The same for the glass: physical pixels.
    glass: Hill,
}

/// The liquid of one Bar.
pub(crate) struct Liquid {
    settings: PopupLiquid,
    held: Vec<Held>,
    pending: Vec<Disturbance>,
    pointer: Option<(f32, f32)>,
    /// The wind of Windy over the Bar's window this frame: its gusts stir the capsules they
    /// cross.
    wind: Option<crate::wind_lean::Gust>,
}

/// More disturbances than this between two frames are not kept: the Bar was not drawn for a while.
const PENDING_MAX: usize = 64;

impl Liquid {
    pub(crate) fn new(settings: PopupLiquid) -> Self {
        Self {
            settings,
            held: Vec::new(),
            pending: Vec::new(),
            pointer: None,
            wind: None,
        }
    }

    /// The wind of this frame, or none.
    pub(crate) fn set_wind(&mut self, wind: Option<crate::wind_lean::Gust>) {
        self.wind = wind.filter(crate::wind_lean::Gust::blows);
    }

    /// Does a gust stir the liquid somewhere along the band this frame? The wind is read at a few
    /// places down it, as far as a wide screen reaches.
    fn gusting(&self) -> bool {
        self.wind.is_some_and(|gust| {
            [0., 600., 1_200., 2_400., 3_600., 5_000.]
                .into_iter()
                .any(|along| {
                    let at = [gust.origin[0] + along, gust.origin[1]];
                    gust.wind.stir_at(gust.time, at) > 0.
                })
        })
    }

    /// New settings: the liquid that moves goes on under them.
    pub(crate) fn retune(&mut self, settings: PopupLiquid) {
        if settings != self.settings {
            self.settings = settings;
            for held in &mut self.held {
                held.body.retune(&settings);
            }
        }
    }

    fn push(&mut self, disturbance: Disturbance) {
        if self.pending.len() < PENDING_MAX {
            self.pending.push(disturbance);
        }
    }

    /// The pointer moved to `at` over the Bar. A move along a capsule pushes its liquid: true when
    /// the move is kept for the next frame.
    pub(crate) fn pointer(&mut self, at: (f32, f32)) -> bool {
        let from = self.pointer.replace(at);
        match from {
            Some(from) if from != at => {
                self.push(Disturbance::Sweep { from, to: at });
                true
            }
            _ => false,
        }
    }

    /// A click at `at`.
    pub(crate) fn tap(&mut self, at: (f32, f32)) {
        self.push(Disturbance::Tap(at));
    }

    /// A Module came in, centred at `at`.
    pub(crate) fn arrive(&mut self, at: (f32, f32)) {
        self.push(Disturbance::Arrive(at));
    }

    /// A Module left from `at`.
    pub(crate) fn hollow(&mut self, at: (f32, f32)) {
        self.push(Disturbance::Hollow(at));
    }

    /// A popup opened from the Module centred at `at`.
    pub(crate) fn splash(&mut self, at: (f32, f32)) {
        self.push(Disturbance::Splash(at));
    }

    /// One frame at `now`: the capsules of this frame (`scale`: physical pixels per logical one)
    /// take what disturbed them since the last frame, then each body steps. A body whose capsule is
    /// gone, or whose liquid is at rest, is dropped. True while one still moves: the Bar asks for
    /// another frame.
    pub(crate) fn frame(&mut self, capsules: &[Capsule], scale: f32, now: Instant) -> bool {
        self.held
            .retain(|held| capsules.iter().any(|capsule| capsule.key == held.key));
        for held in &mut self.held {
            let capsule = capsules
                .iter()
                .find(|capsule| capsule.key == held.key)
                .expect("kept above");
            held.body.fit(capsule.size(), capsule.radii, capsule.room);
        }
        for disturbance in std::mem::take(&mut self.pending) {
            self.lay(disturbance, capsules);
        }
        self.blow(capsules, now);
        let mut moving = false;
        for held in &mut self.held {
            let capsule = capsules
                .iter()
                .find(|capsule| capsule.key == held.key)
                .expect("kept above");
            let active = held.body.step(now);
            moving |= active;
            let mut paint = held.paint.borrow_mut();
            paint.on = active;
            if active {
                paint.hill.edge = HillEdge::Top;
                paint.hill.heights.clear();
                let shape = paint.hill.body.get_or_insert_with(Default::default);
                body_shape(&mut held.body, shape);
                held.glass.edge = HillEdge::Top;
                held.glass.heights.clear();
                let out = held.glass.body.get_or_insert_with(Default::default);
                crate::liquid_skin::body_in_pixels(shape, scale, capsule.room, HillEdge::Top, out);
            }
        }
        // A calm body is not kept: the next disturbance makes another.
        self.held.retain(|held| held.body.active());
        moving
    }

    /// The gusts of Windy stir the capsules they cross, as the pointer does: a capsule that
    /// had no body gets one while a gust blows over it. Each samples the screen's one wind where it
    /// stands, and is pushed from where it blows (its body's frame is the screen's).
    fn blow(&mut self, capsules: &[Capsule], now: Instant) {
        let Some(gust) = self.wind else {
            return;
        };
        let (wind, time) = (gust.wind, gust.time);
        let clock = time.rem_euclid(loof_shell_native::wind::SHADER_PERIOD) as f32;
        for capsule in capsules {
            let (left, width) = (capsule.rect[0], capsule.size().0);
            let middle = 0.5 * (capsule.rect[1] + capsule.rect[3]);
            let toward = wind.air(time, gust.point(left + 0.5 * width, middle)).dir;
            let breath = loof_style::windy::Breath::sample(width, clock, true, toward, |x| {
                wind.stir_at(time, gust.point(left + x, middle))
            });
            if !breath.blows() {
                continue;
            }
            let index = match self.held.iter().position(|held| held.key == capsule.key) {
                Some(index) => index,
                None => {
                    let Some(body) =
                        BarBody::new(&self.settings, capsule.size(), capsule.radii, capsule.room)
                    else {
                        continue;
                    };
                    self.held.push(Held {
                        key: capsule.key,
                        body,
                        paint: Rc::default(),
                        glass: Hill::default(),
                    });
                    self.held.len() - 1
                }
            };
            self.held[index].body.blow(&breath, now);
        }
    }

    /// Lays a disturbance on the capsule under it, which gets a body if it had none.
    fn lay(&mut self, disturbance: Disturbance, capsules: &[Capsule]) {
        let at = match disturbance {
            Disturbance::Sweep { to, .. } => to,
            Disturbance::Tap(at)
            | Disturbance::Arrive(at)
            | Disturbance::Hollow(at)
            | Disturbance::Splash(at) => at,
        };
        let Some(capsule) = capsules.iter().find(|capsule| capsule.holds(at)) else {
            return;
        };
        let left = capsule.rect[0];
        let index = match self.held.iter().position(|held| held.key == capsule.key) {
            Some(index) => index,
            None => {
                // A sweep that came from another capsule, or from outside, is no sweep of this one.
                if let Disturbance::Sweep { from, .. } = disturbance
                    && !capsule.holds(from)
                {
                    return;
                }
                let Some(body) =
                    BarBody::new(&self.settings, capsule.size(), capsule.radii, capsule.room)
                else {
                    return;
                };
                self.held.push(Held {
                    key: capsule.key,
                    body,
                    paint: Rc::default(),
                    glass: Hill::default(),
                });
                self.held.len() - 1
            }
        };
        let body = &mut self.held[index].body;
        match disturbance {
            Disturbance::Sweep { from, to } => {
                if capsule.holds(from) {
                    body.sweep(from.0 - left, to.0 - left);
                }
            }
            Disturbance::Tap(at) => body.tap(at.0 - left),
            Disturbance::Arrive(at) => body.arrive(at.0 - left),
            Disturbance::Hollow(at) => body.hollow(at.0 - left),
            Disturbance::Splash(at) => body.splash(at.0 - left),
        }
    }

    /// Nothing moves and nothing waits for the next frame: the Bar has nothing to step.
    pub(crate) fn idle(&self) -> bool {
        self.held.is_empty() && self.pending.is_empty() && !self.gusting()
    }

    /// The outline GPUI paints for the capsule `key`, while its liquid moves.
    pub(crate) fn paint(&self, key: Key) -> Option<Rc<RefCell<Paint>>> {
        self.held
            .iter()
            .find(|held| held.key == key && held.body.active())
            .map(|held| held.paint.clone())
    }

    /// The hill of the glass for each of `keys` (the regions of the material, in their order), while
    /// its liquid moves.
    pub(crate) fn hills<'a>(&'a self, keys: &'a [Key]) -> impl Iterator<Item = Option<&'a Hill>> {
        keys.iter().map(|key| {
            self.held
                .iter()
                .find(|held| held.key == *key && held.body.active())
                .map(|held| &held.glass)
        })
    }

    /// The body of the capsule `key`, for the tests and the proofs.
    #[cfg(test)]
    pub(crate) fn body(&self, key: Key) -> Option<&BarBody> {
        self.held
            .iter()
            .find(|held| held.key == key)
            .map(|held| &held.body)
    }
}

/// The settings of a Bar's liquid, from its style: none without the Effect, under reduced
/// motion or at an amount of 0.
pub(crate) fn settings(
    own: Option<crate::dock_theme::LiquidSettings>,
    reduced: bool,
) -> Option<PopupLiquid> {
    let own = own.filter(|_| !reduced)?;
    let liquid = PopupLiquid {
        character: own.character,
        amount: own.amount,
        params: loof_style::body::BodyParams::from_controls(
            own.physics.stiffness,
            own.physics.wave_speed(),
            own.physics.damping,
            own.physics.smoothing,
        ),
        highlights: own.highlights,
        // A Bar reads no entrance impact: only a popup's entrance hits its liquid.
        impact: loof_style::popup_body::IMPACT_DEFAULT,
        wake_strength: own.wake_strength,
        wake_width: own.wake_width,
    };
    liquid.moves().then_some(liquid)
}

/// Listens to the pointer over the whole window of a Bar for its liquid: a move pushes the
/// capsule it slides along, a click with the left button taps the one under it. Whatever element
/// the pointer is over, and before it handles the click. Nothing is listened to without a liquid.
pub(crate) fn listener(liquid: Rc<RefCell<Option<Liquid>>>) -> gpui::Canvas<()> {
    use gpui::Styled;
    gpui::canvas(
        |_, _, _| {},
        move |_, (), window, _| {
            if liquid.borrow().is_none() {
                return;
            }
            let moves = liquid.clone();
            window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, window, _| {
                if phase != gpui::DispatchPhase::Capture {
                    return;
                }
                let position = (f32::from(event.position.x), f32::from(event.position.y));
                if moves
                    .borrow_mut()
                    .as_mut()
                    .is_some_and(|liquid| liquid.pointer(position))
                {
                    window.refresh();
                }
            });
            let taps = liquid.clone();
            window.on_mouse_event(move |event: &gpui::MouseDownEvent, phase, window, _| {
                if phase != gpui::DispatchPhase::Capture || event.button != gpui::MouseButton::Left
                {
                    return;
                }
                let position = (f32::from(event.position.x), f32::from(event.position.y));
                if let Some(liquid) = taps.borrow_mut().as_mut() {
                    liquid.tap(position);
                    window.refresh();
                }
            });
        },
    )
    .absolute()
    .size_0()
}
/// The capsules of the glass `regions` (physical pixels, each the capsule `keys` names) in the
/// logical pixels of a window of `size`, with the room the window leaves around each.
pub(crate) fn capsules(
    keys: &[Key],
    regions: &[crate::material_geometry::GlassGeometry],
    scale: f32,
    size: gpui::Size<gpui::Pixels>,
) -> Vec<Capsule> {
    let scale = scale.max(1e-3);
    let (width, height) = (f32::from(size.width), f32::from(size.height));
    keys.iter()
        .zip(regions)
        .map(|(key, region)| {
            let rect = [
                region.left / scale,
                region.top / scale,
                region.right / scale,
                region.bottom / scale,
            ];
            Capsule {
                key: *key,
                rect,
                radii: [
                    region.radius_top_left / scale,
                    region.radius_top_right / scale,
                    region.radius_bottom_right / scale,
                    region.radius_bottom_left / scale,
                ],
                room: [rect[0], rect[1], width - rect[2], height - rect[3]]
                    .map(|side| side.max(0.)),
            }
        })
        .collect()
}

/// The outline and the depth of `body` for the glass and the frame, logical px of the capsule.
fn body_shape(body: &mut BarBody, shape: &mut BodyShape) {
    shape.reach = body.reach();
    shape.optics = body.optics();
    let body = body.body_mut();
    body.outline_into(&mut shape.ring);
    body.thickness_into(&mut shape.thickness);
    let (cols, rows, origin, cell) = body.grid();
    shape.grid = (cols as u32, rows as u32);
    shape.origin = origin;
    shape.cell = cell;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn water() -> PopupLiquid {
        PopupLiquid::preset(loof_style::DockLiquid::Water, 1.)
    }

    fn band() -> Capsule {
        Capsule {
            key: Key::Band,
            rect: [8., 4., 1272., 36.],
            radii: [8.; 4],
            room: [8., 4., 8., 4.],
        }
    }

    fn pill(rank: usize, left: f32) -> Capsule {
        Capsule {
            key: Key::Pill(0, rank),
            rect: [left, 8., left + 80., 32.],
            radii: [12.; 4],
            room: [4.; 4],
        }
    }

    /// Nothing disturbs a Bar: no body, no frame asked, no hill for the glass.
    #[test]
    fn a_calm_bar_has_no_body() {
        let mut liquid = Liquid::new(water());
        let start = Instant::now();
        assert!(!liquid.frame(&[band()], 1., start));
        assert!(liquid.paint(Key::Band).is_none());
        assert_eq!(liquid.hills(&[Key::Band]).collect::<Vec<_>>(), vec![None]);
    }

    /// A click on the band gives it a body that moves, then is dropped once at rest.
    #[test]
    fn a_click_moves_the_capsule_under_it_then_calms_down() {
        let mut liquid = Liquid::new(water());
        let mut now = Instant::now();
        liquid.tap((640., 20.));
        assert!(liquid.frame(&[band()], 1.5, now));
        let paint = liquid.paint(Key::Band).expect("painted while it moves");
        assert!(paint.borrow().on);
        let hill = liquid.hills(&[Key::Band]).next().flatten().expect("a hill");
        let shape = hill.body.as_ref().expect("a body");
        assert!(!shape.ring.is_empty() && !shape.thickness.is_empty());
        let mut frames = 0;
        while liquid.frame(&[band()], 1.5, now) {
            now += Duration::from_millis(16);
            frames += 1;
            assert!(frames < 600, "still moving after 10 s");
        }
        assert!(liquid.paint(Key::Band).is_none());
        assert!(
            !paint.borrow().on,
            "the frame keeps its rounded rectangle at rest"
        );
    }

    /// Each island has its own body: a click on one leaves the others still.
    #[test]
    fn each_island_moves_on_its_own() {
        let mut liquid = Liquid::new(water());
        let pills = [pill(0, 10.), pill(1, 100.), pill(2, 190.)];
        liquid.tap((140., 20.));
        assert!(liquid.frame(&pills, 1., Instant::now()));
        let keys: Vec<Key> = pills.iter().map(|pill| pill.key).collect();
        let hills: Vec<bool> = liquid.hills(&keys).map(|hill| hill.is_some()).collect();
        assert_eq!(hills, vec![false, true, false]);
    }

    /// A click lands on the capsule under it, however much window lies around its neighbours.
    #[test]
    fn a_click_lands_on_the_capsule_under_it_only() {
        let mut liquid = Liquid::new(water());
        let wide = |key, left: f32, right: f32| Capsule {
            key,
            rect: [left, 0., right, 46.],
            radii: [0.; 4],
            room: [left, 0., 2560. - right, 2.],
        };
        let zones = [
            wide(Key::Zone(0), 0., 299.),
            wide(Key::Zone(1), 1203., 1357.),
            wide(Key::Zone(2), 2176., 2560.),
        ];
        liquid.tap((1280., 23.));
        assert!(liquid.frame(&zones, 1., Instant::now()));
        assert!(liquid.body(Key::Zone(1)).is_some());
        assert!(liquid.body(Key::Zone(0)).is_none());
        assert!(liquid.body(Key::Zone(2)).is_none());
        // Between two capsules: nothing.
        let mut liquid = Liquid::new(water());
        liquid.tap((700., 23.));
        assert!(!liquid.frame(&zones, 1., Instant::now()));
    }

    /// The pointer that slides along a capsule pushes its liquid; one that comes in from elsewhere
    /// does not.
    #[test]
    fn a_sweep_along_a_capsule_pushes_it() {
        let mut liquid = Liquid::new(water());
        let pills = [pill(0, 10.), pill(1, 100.)];
        let now = Instant::now();
        // From the first island to the second: no sweep of either.
        assert!(!liquid.pointer((60., 20.)));
        assert!(liquid.pointer((120., 20.)));
        assert!(!liquid.frame(&pills, 1., now));
        assert!(liquid.idle());
        assert!(liquid.pointer((126., 20.)));
        assert!(liquid.frame(&pills, 1., now + Duration::from_millis(16)));
        assert!(liquid.body(Key::Pill(0, 1)).is_some());
        assert!(liquid.body(Key::Pill(0, 0)).is_none());
    }

    /// A capsule that goes takes its body with it.
    #[test]
    fn a_body_goes_with_its_capsule() {
        let mut liquid = Liquid::new(water());
        liquid.tap((50., 20.));
        let now = Instant::now();
        assert!(liquid.frame(&[pill(0, 10.)], 1., now));
        assert!(!liquid.frame(&[], 1., now + Duration::from_millis(16)));
        assert!(liquid.body(Key::Pill(0, 0)).is_none());
    }

    /// A Bar's liquid is its own settings, and none under reduced motion or at an amount of 0.
    #[test]
    fn the_settings_are_the_bars_own_unless_nothing_may_move() {
        let dock = crate::dock_theme::LiquidSettings {
            character: loof_style::DockLiquid::Honey,
            amount: 2.,
            physics: loof_style::fluid::SurfaceParams::HONEY,
            highlights: 0.7,
            wake_strength: 2.5,
            wake_width: 0.5,
        };
        let liquid = settings(Some(dock), false).expect("a liquid");
        assert_eq!(liquid.character, loof_style::DockLiquid::Honey);
        assert_eq!(liquid.amount, 2.);
        assert_eq!(liquid.highlights, 0.7);
        assert_eq!((liquid.wake_strength, liquid.wake_width), (2.5, 0.5));
        assert_eq!(settings(Some(dock), true), None);
        assert_eq!(settings(None, false), None);
        let still = crate::dock_theme::LiquidSettings { amount: 0., ..dock };
        assert_eq!(settings(Some(still), false), None);
    }
}
