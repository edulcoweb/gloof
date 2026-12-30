//! The object Carve has selected, brought out on the desktop.
//!
//! Selecting a Dock or a Status bar in Carve (`root › Objects › dock-2`) says nothing about **which**
//! Dock it is when three of them are hidden or empty. Settings tells the shell ([`PickEvent::Focus`],
//! Pick on or not) and the object answers three ways:
//!
//! - it **appears**: a Dock that auto-hides stays out as long as it is selected
//!   ([`holds_open`], read by its tick), and a Dock with no module, which draws nothing, shows its
//!   footprint ([`wants_footprint`], its window: the box the Pick of a Place already measures);
//! - it is **marked**: the quiet outline of the sweep, light, follows its shape a few pixels outside
//!   it, each corner with its own radius, and the stroke of the sweep runs around it once when it is
//!   selected and once more each time one of its values changes ([`answer`]): born as a point, it
//!   grows, goes around in a second whatever the size of the object, and ends as it began. A small
//!   tag with its name stands above the top left corner (below the object when it
//!   would leave the window). Nothing lies on the corners or the border: they are what is being set;
//! - it **lets go**: another selection, none, `Quiet` (`Compare` held, `H`, leaving Carve) or a
//!   Settings that closes (the core says `Focus` with nothing, then `Quiet`), and so does a lost link
//!   ([`lose_link`]).
//!
//! The stroke is a response, never a loop: once it is out the layer asks for no frame. Under reduced
//! motion nothing runs and the outline is whole.
//!
//! The boxes are those the sweep already tracks ([`carve_sweep::boxes_of`], always on); the layer is
//! painted above the surface and takes no click, so the object stays usable. While Pick selects the
//! very same object, the layer paints nothing: its outline says it already.

use std::cell::RefCell;
use std::time::Instant;

use gpui::{
    AnyElement, BorderStyle, Bounds, Corners, Hsla, IntoElement, PaintQuad, Pixels, Point, Size,
    Window, canvas, deferred, point, prelude::*, px,
};
use loof_ipc::pick::{Link, PickEvent, Target};

use crate::carve_sweep::{self, Kind};
use crate::pick;

/// Gap between the tag and the object.
const TAG_GAP: f32 = 4.;

/// The neutral dark of the footprint.
const INK: u32 = 0x16181d;

/// The fill of the footprint of a Dock that holds nothing, as a share of the ink: a bare outline
/// would read as nothing, a faint rectangle says "a Dock is here".
const FOOTPRINT_FILL: f32 = 0.14;

/// The id of the footprint of a Dock that holds nothing, as the Dock tracks it.
pub(crate) const FOOTPRINT: &str = "dock-footprint";

/// The object that is brought out: its kind and the name of its surface.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Focused {
    kind: Kind,
    surface: String,
}

impl Focused {
    /// `bar` or `dock` and the name of the surface; `None` for a node that is neither, and for no name
    /// (a type is not an object).
    fn of(target: &Target) -> Option<Self> {
        let kind = match target.node.as_str() {
            "bar" => Kind::Bar,
            "dock" => Kind::Dock,
            _ => return None,
        };
        Some(Self {
            kind,
            surface: target.instance.clone()?,
        })
    }

    /// The name in the tag: the registry's, with the surface (`Dock · dock-2`).
    fn name(&self) -> String {
        let link = Link {
            node: self.kind.node().to_owned(),
            instance: Some(self.surface.clone()),
            bounds: None,
        };
        pick::name_of(&link).unwrap_or_else(|| self.surface.clone())
    }
}

/// What the host keeps of the object Carve has selected.
struct State {
    target: Option<Focused>,
    /// The other Docks the page changes too (`All docks`): each one that auto-hides stays out,
    /// unmarked.
    also: Vec<String>,
    /// `Hidden as usual`: the object stays marked and nothing is held out.
    released: bool,
    /// The opacity the layer is heading for and how it gets there (`Quiet`, 90 ms).
    from: f32,
    to: f32,
    since: Option<Instant>,
    /// The stroke that runs around the object: when it set off, and the last thing it answered. None
    /// once it is out, and under reduced motion.
    run: Option<(Instant, Instant)>,
    #[cfg(test)]
    reduced_motion: Option<bool>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            target: None,
            also: Vec::new(),
            released: false,
            from: 1.,
            to: 1.,
            since: None,
            run: None,
            #[cfg(test)]
            reduced_motion: None,
        }
    }
}

impl State {
    /// Reduced motion: the system's (tests may force it).
    fn reduced(&self) -> bool {
        #[cfg(test)]
        if let Some(forced) = self.reduced_motion {
            return forced;
        }
        crate::materials::reduced_motion()
    }

    fn level(&self, now: Instant) -> f32 {
        match self.since {
            None => self.to,
            Some(since) => carve_sweep::fade(
                &carve_sweep::SPEC,
                self.from,
                self.to,
                now.saturating_duration_since(since).as_secs_f32() * 1000.,
            ),
        }
    }

    fn settled(&self, now: Instant) -> bool {
        self.since.is_none_or(|since| {
            now.saturating_duration_since(since).as_secs_f32() * 1000. >= carve_sweep::SPEC.fade_ms
        })
    }

    /// The stroke runs around the object once from now: a new one, or the one still running, which
    /// goes on from where it is. Nothing under reduced motion.
    fn answer(&mut self, now: Instant) {
        if self.reduced() {
            self.run = None;
            return;
        }
        self.run = Some(match self.run {
            Some((set_off, _)) => (set_off, now),
            None => (now, now),
        });
    }

    /// Milliseconds since the stroke set off and since the last thing it answered.
    fn running(&self, now: Instant) -> Option<(f32, f32)> {
        let since = |at: Instant| now.saturating_duration_since(at).as_secs_f32() * 1000.;
        self.run
            .map(|(set_off, answered)| (since(set_off), since(answered)))
    }
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|state| f(&mut state.borrow_mut()))
}

/// A `pick` event of the core: `Focus` names the object, `Quiet` shows or hides it. Anything else is
/// somebody else's.
pub fn apply(event: &PickEvent) {
    apply_at(event, Instant::now());
}

fn apply_at(event: &PickEvent, now: Instant) {
    with(|state| match event {
        // The accent is the sweep's: the one its outline already shows.
        PickEvent::Focus {
            target,
            also,
            release,
            ..
        } => {
            let target = target.as_ref().and_then(Focused::of);
            if target.is_some() && target != state.target {
                state.run = None;
                state.answer(now);
            }
            state.target = target;
            // Without an object brought out, nothing else is held either.
            state.also = if state.target.is_some() {
                also.iter()
                    .filter_map(Focused::of)
                    .filter(|other| other.kind == Kind::Dock)
                    .map(|other| other.surface)
                    .collect()
            } else {
                Vec::new()
            };
            state.released = *release;
        }
        // A new sweep of Carve shows what the editor brings out again, as its outline does: Settings
        // counts a `Sweep` as `Quiet { visible: true }` (it sends no other on entry), and the
        // `Quiet { visible: false }` the core sends when an editor closes would otherwise hide the
        // mark, and keep the Docks from coming out, for every later editor.
        PickEvent::Quiet { .. } | PickEvent::Sweep { .. } => {
            let visible = match event {
                PickEvent::Quiet { visible } => *visible,
                _ => true,
            };
            let visible = &visible;
            let to = f32::from(u8::from(*visible));
            if (state.to - to).abs() < f32::EPSILON {
                return;
            }
            if *visible {
                // Back at once, and the stroke says it.
                state.from = 1.;
                state.to = 1.;
                state.since = None;
                state.answer(now);
                return;
            }
            let from = state.level(now);
            let instant = state.reduced();
            state.from = from;
            state.to = to;
            state.since = (!instant).then_some(now);
            state.run = None;
        }
        _ => {}
    });
}

/// A value of the object on `surface` has changed (it has a new style): if it is the object brought
/// out, and shown, the stroke runs around it once more.
pub fn answer(surface: &str) {
    let now = Instant::now();
    with(|state| {
        let named = state
            .target
            .as_ref()
            .is_some_and(|focused| focused.surface == surface);
        if named && state.to > 0. {
            state.answer(now);
        }
    });
}

/// Tests only: reduced motion as the test wants it (`None`: the system's), so that the fade of the
/// layer is at once.
#[cfg(test)]
pub(crate) fn force_reduced_motion_for_test(reduced: Option<bool>) {
    with(|state| state.reduced_motion = reduced);
}

/// The link with the core is lost: nothing is brought out any more, and the next object is a new one.
pub fn lose_link() {
    with(|state| *state = State::default());
}

/// Whether the object brought out is the surface `surface` (tests: the layer asks `engaged`).
#[cfg(test)]
pub fn names(surface: &str) -> bool {
    with(|state| {
        state
            .target
            .as_ref()
            .is_some_and(|focused| focused.surface == surface)
    })
}

/// A Dock that auto-hides stays out while it is the object brought out, or one of the others the page
/// changes too (`also`), and the layer is shown; never once released (`Hidden as usual`).
pub fn holds_open(surface: &str) -> bool {
    with(|state| state.to > 0. && !state.released && state.holds(surface))
}

/// A Dock the editor brings out (the object, or one of the others the page changes too) while the
/// layer is shown: a Dock that sits under the windows is held above them meanwhile, even
/// `Hidden as usual`, which concerns hiding only. `Quiet` (`Hold to compare`), another selection or a
/// lost link put it back under.
pub fn brings_out(surface: &str) -> bool {
    with(|state| state.to > 0. && state.holds(surface))
}

/// A Dock with nothing in it shows its footprint while it is the object brought out and the layer is
/// shown.
pub fn wants_footprint(surface: &str) -> bool {
    with(|state| {
        state.to > 0.
            && state
                .target
                .as_ref()
                .is_some_and(|focused| focused.kind == Kind::Dock && focused.surface == surface)
    })
}

impl State {
    /// Whether the Dock `surface` is one the editor brings out: the object, or one of the others.
    fn holds(&self, surface: &str) -> bool {
        let named = self
            .target
            .as_ref()
            .is_some_and(|focused| focused.kind == Kind::Dock && focused.surface == surface);
        named || self.also.iter().any(|other| other == surface)
    }
}

/// Whether the layer has anything to paint on `surface`.
fn engaged(surface: &str, now: Instant) -> bool {
    with(|state| {
        let named = state
            .target
            .as_ref()
            .is_some_and(|focused| focused.surface == surface);
        named && (state.to > 0. || !state.settled(now))
    })
}

/// The overlay of a surface: the mark and the name of the object brought out, above everything,
/// `None` when there is nothing to paint (no frame, no cost). It takes no click.
pub fn layer(surface: &str) -> Option<AnyElement> {
    if !engaged(surface, Instant::now()) {
        return None;
    }
    let surface = surface.to_owned();
    let overlay = canvas(
        |_, _, _| (),
        move |_, (), window, cx| paint(&surface, window, cx),
    )
    .absolute()
    .left_0()
    .top_0()
    .size_full();
    Some(deferred(overlay).with_priority(902).into_any_element())
}

/// What one frame of `surface` draws, once the state is read.
struct Drawing {
    boxes: Vec<carve_sweep::ObjectBox>,
    name: String,
    level: f32,
    /// Pick selects this object: the layer draws nothing.
    left_to_pick: bool,
    /// The level still moves: another frame is wanted.
    fading: bool,
    /// The stroke that runs: how far it is through its life, and how much of a life the things it
    /// answered since it set off have added ([`carve_sweep::paint_run`]).
    run: Option<(f32, f32)>,
    /// The sweep already shows its quiet outline around this object.
    outlined: bool,
    reduced: bool,
}

fn plan(surface: &str, window: &Window, now: Instant) -> Option<Drawing> {
    let window_box = Bounds::new(point(px(0.), px(0.)), window.bounds().size);
    let boxes: Vec<_> = carve_sweep::boxes_of(surface)
        .into_iter()
        // A Dock slid out of its window (it auto-hides) has nothing to mark yet.
        .filter(|object| object.bounds.intersects(&window_box))
        .collect();
    with(|state| {
        let focused = state
            .target
            .clone()
            .filter(|focused| focused.surface == surface)?;
        Some(Drawing {
            boxes,
            name: focused.name(),
            level: state.level(now),
            left_to_pick: pick::outlines_object(focused.kind.node(), surface),
            fading: !state.settled(now),
            run: state.running(now).map(|(running, answered)| {
                let life = carve_sweep::SPEC.object_ms;
                (running / life, (running - answered) / life)
            }),
            outlined: carve_sweep::outlines(focused.kind, surface),
            reduced: state.reduced(),
        })
    })
}

/// Where the tag of `pill` stands for the object `object` in a window of size `window`: above its top
/// left corner; else, if that leaves the window, below the object; else, a Status bar being as high as
/// its window, tucked inside its top left corner. Kept inside the window across.
fn tag_origin(object: Bounds<Pixels>, pill: Size<Pixels>, window: Size<Pixels>) -> Point<Pixels> {
    let gap = px(TAG_GAP);
    let x = object.origin.x.min(window.width - pill.width).max(px(0.));
    let above = object.origin.y - pill.height - gap;
    let below = object.bottom() + gap;
    if above >= px(0.) {
        point(x, above)
    } else if below + pill.height <= window.height {
        point(x, below)
    } else {
        point(
            x,
            object.origin.y.min(window.height - pill.height).max(px(0.)),
        )
    }
}

fn paint(surface: &str, window: &mut Window, cx: &mut gpui::App) {
    let now = Instant::now();
    let Some(drawing) = plan(surface, window, now) else {
        return;
    };
    if drawing.boxes.is_empty() || drawing.level <= 0.001 {
        // Nothing yet (the Dock is on its way in): a frame later it may be there.
        if drawing.fading || drawing.level > 0.001 {
            window.request_animation_frame();
        }
        return;
    }
    // Pick selects this very object: its outline says it, and so does its own name.
    if drawing.left_to_pick {
        if drawing.fading {
            window.request_animation_frame();
        }
        return;
    }
    let level = drawing.level;
    let ink: Hsla = gpui::rgb(INK).into();
    let window_size = window.bounds().size;
    let room = carve_sweep::Rect::new(
        0.,
        0.,
        f32::from(window_size.width),
        f32::from(window_size.height),
    );
    let mut union: Option<Bounds<Pixels>> = None;
    let mut running = false;
    for object in &drawing.boxes {
        union = Some(union.map_or(object.bounds, |union| union.union(&object.bounds)));
        // The footprint of an empty Dock is its whole window: the outline comes inside it.
        let (shape, corners) = carve_sweep::quiet_shape(
            &carve_sweep::SPEC,
            carve_sweep::rect_of(object.bounds),
            object.corners,
            room,
        );
        let footprint = object.id == FOOTPRINT;
        if footprint {
            let [tl, tr, br, bl] = corners.map(px);
            window.paint_quad(PaintQuad {
                bounds: carve_sweep::bounds_of(shape),
                corner_radii: Corners {
                    top_left: tl,
                    top_right: tr,
                    bottom_right: br,
                    bottom_left: bl,
                },
                background: ink.opacity(FOOTPRINT_FILL * level).into(),
                border_widths: px(0.).into(),
                border_color: Hsla::transparent_black(),
                border_style: BorderStyle::Solid,
            });
        }
        // The outline the stroke runs on: the sweep's own when it shows it.
        if footprint || !drawing.outlined {
            let quiet = carve_sweep::quiet_alpha(drawing.reduced) * level;
            carve_sweep::paint_quiet_shape(window, object.accent, shape, corners, quiet);
        }
        if let Some(travel) = drawing.run {
            running |= carve_sweep::paint_run(window, object.accent, shape, corners, travel, level);
        }
    }
    // Out all around: the layer is still until the next answer.
    if drawing.run.is_some() && !running {
        with(|state| state.run = None);
    }
    if let Some(union) = union
        && level > 0.5
    {
        pick::paint_pill(
            window,
            cx,
            Hsla::transparent_black(),
            &[(&drawing.name, gpui::white())],
            |pill| tag_origin(union, pill, window_size),
        );
    }
    if drawing.fading || running {
        window.request_animation_frame();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;

    fn target(node: &str, instance: Option<&str>) -> Option<Target> {
        Some(Target {
            node: node.to_owned(),
            instance: instance.map(str::to_owned),
        })
    }

    fn focus(node: &str, instance: Option<&str>) -> PickEvent {
        PickEvent::Focus {
            target: target(node, instance),
            accent: Some("#a78bfa".to_owned()),
            also: Vec::new(),
            release: false,
            strip: false,
        }
    }

    fn fresh() {
        lose_link();
        with(|state| state.reduced_motion = Some(true));
    }

    #[test]
    fn a_dock_or_a_bar_with_a_name_is_an_object_and_nothing_else_is() {
        assert_eq!(
            Focused::of(&target("dock", Some("dock-2")).unwrap()),
            Some(Focused {
                kind: Kind::Dock,
                surface: "dock-2".to_owned()
            })
        );
        assert_eq!(
            Focused::of(&target("bar", Some("main")).unwrap()).map(|focused| focused.kind),
            Some(Kind::Bar)
        );
        // A type, a part, a module: none is an object to bring out.
        assert_eq!(Focused::of(&target("dock", None).unwrap()), None);
        assert_eq!(Focused::of(&target("dock.items", Some("a")).unwrap()), None);
    }

    #[test]
    fn the_name_in_the_tag_is_the_registry_name_with_the_surface() {
        let dock = Focused {
            kind: Kind::Dock,
            surface: "dock-2".to_owned(),
        };
        assert!(dock.name().ends_with("dock-2"), "{}", dock.name());
        assert!(dock.name().starts_with("Dock"), "{}", dock.name());
    }

    #[test]
    fn the_selected_dock_is_held_out_and_shows_its_footprint_until_it_is_let_go() {
        fresh();
        let t0 = Instant::now();
        assert!(!holds_open("dock-2") && !names("dock-2"));
        apply_at(&focus("dock", Some("dock-2")), t0);
        assert!(names("dock-2") && holds_open("dock-2") && wants_footprint("dock-2"));
        assert!(!names("dock-3") && !holds_open("dock-3"), "only that one");
        // The one selected after it replaces it.
        apply_at(&focus("dock", Some("dock-3")), t0);
        assert!(!holds_open("dock-2") && holds_open("dock-3"));
        // A Status bar is outlined but never held out: it does not auto-hide.
        apply_at(&focus("bar", Some("main")), t0);
        assert!(names("main") && !holds_open("main"));
        // No selection: nothing is brought out.
        apply_at(
            &PickEvent::Focus {
                target: None,
                accent: None,
                also: Vec::new(),
                release: false,
                strip: false,
            },
            t0,
        );
        assert!(!names("main") && !holds_open("dock-3"));
    }

    /// `Compare` held and `H` hide the layer and let the Dock retract; released, they bring it back.
    #[test]
    fn quiet_lets_the_dock_go_and_brings_it_back() {
        fresh();
        let t0 = Instant::now();
        apply_at(&focus("dock", Some("dock-2")), t0);
        apply_at(&PickEvent::Quiet { visible: false }, t0);
        assert!(names("dock-2") && !holds_open("dock-2"));
        assert!(!engaged("dock-2", t0 + std::time::Duration::from_secs(1)));
        apply_at(&PickEvent::Quiet { visible: true }, t0);
        assert!(holds_open("dock-2") && engaged("dock-2", t0));
    }

    /// The `Quiet { visible: false }` the core sends when an editor closes does not outlive it.
    /// The next editor enters Carve with a `Sweep` and no `Quiet { visible: true }`: the object it
    /// selects is brought out again, every copy of the sweep (one per surface) counting once.
    #[test]
    fn a_new_sweep_ends_a_quiet_left_by_the_editor_before() {
        fresh();
        let t0 = Instant::now();
        apply_at(&focus("dock", Some("dock-2")), t0);
        // The editor closes: nothing selected, then quiet.
        apply_at(
            &PickEvent::Focus {
                target: None,
                accent: None,
                also: Vec::new(),
                release: false,
                strip: false,
            },
            t0,
        );
        apply_at(&PickEvent::Quiet { visible: false }, t0);
        // The next one sweeps, then selects the Dock.
        let sweep = PickEvent::Sweep {
            accent: None,
            calling: None,
            outline: Vec::new(),
        };
        apply_at(&sweep, t0);
        apply_at(&sweep, t0);
        apply_at(&focus("dock", Some("dock-2")), t0);
        assert!(holds_open("dock-2") && brings_out("dock-2") && engaged("dock-2", t0));
    }

    /// `All docks`: the other Docks the page changes stay out too, unmarked; `Hidden as
    /// usual` lets every one go while the object stays marked; a new `Focus` without `also` takes
    /// the others back.
    #[test]
    fn every_dock_the_page_changes_is_held_out_until_released() {
        fresh();
        let t0 = Instant::now();
        let all = PickEvent::Focus {
            target: target("dock", Some("dock-2")),
            accent: None,
            also: vec![
                target("dock", Some("dock-3")).unwrap(),
                target("bar", Some("main")).unwrap(),
            ],
            release: false,
            strip: false,
        };
        apply_at(&all, t0);
        assert!(holds_open("dock-2") && holds_open("dock-3"));
        assert!(!names("dock-3") && !wants_footprint("dock-3"), "unmarked");
        assert!(!holds_open("main"), "a Bar is never held out");
        let PickEvent::Focus {
            target,
            also,
            accent,
            ..
        } = all
        else {
            unreachable!()
        };
        let released = PickEvent::Focus {
            target,
            accent,
            also,
            release: true,
            strip: false,
        };
        apply_at(&released, t0);
        assert!(names("dock-2"), "still marked");
        assert!(!holds_open("dock-2") && !holds_open("dock-3"));
        apply_at(&focus("dock", Some("dock-2")), t0);
        assert!(holds_open("dock-2") && !holds_open("dock-3"));
        // `Compare` held lets them go as well.
        apply_at(&PickEvent::Quiet { visible: false }, t0);
        assert!(!holds_open("dock-2"));
    }

    #[test]
    fn a_lost_link_lets_everything_go() {
        fresh();
        apply_at(&focus("dock", Some("dock-2")), Instant::now());
        lose_link();
        assert!(!names("dock-2") && !holds_open("dock-2"));
        assert!(!engaged("dock-2", Instant::now()));
    }

    #[test]
    fn the_layer_fades_with_the_quiet_outline_and_not_before_it_ends() {
        fresh();
        // The fade is that of the quiet outline: not under reduced motion, which is at once.
        with(|state| state.reduced_motion = Some(false));
        let t0 = Instant::now();
        apply_at(&focus("dock", Some("dock-2")), t0);
        apply_at(&PickEvent::Quiet { visible: false }, t0);
        let half = t0 + std::time::Duration::from_millis(45);
        assert!(with(|state| state.level(half)) > 0.2 && with(|state| state.level(half)) < 0.8);
        assert!(engaged("dock-2", half), "still fading");
        assert!(!engaged(
            "dock-2",
            t0 + std::time::Duration::from_millis(200)
        ));
    }

    #[test]
    fn the_stroke_sets_off_at_the_selection_and_at_each_change_of_that_object() {
        fresh();
        with(|state| state.reduced_motion = Some(false));
        let t0 = Instant::now();
        let later = |ms: u64| t0 + std::time::Duration::from_millis(ms);
        apply_at(&focus("dock", Some("dock-2")), t0);
        assert_eq!(with(|state| state.running(later(100))), Some((100., 100.)));
        // The same object again is no new selection.
        apply_at(&focus("dock", Some("dock-2")), later(100));
        assert_eq!(with(|state| state.running(later(100))), Some((100., 100.)));
        // A value of it changes: one more turn, from where the stroke is.
        with(|state| state.answer(later(300)));
        assert_eq!(with(|state| state.running(later(400))), Some((400., 100.)));
        // Once out, the next answer sets a new one off.
        with(|state| state.run = None);
        with(|state| state.answer(later(900)));
        assert_eq!(with(|state| state.running(later(900))), Some((0., 0.)));
        // Another object: a new stroke.
        apply_at(&focus("dock", Some("dock-3")), later(1000));
        assert_eq!(with(|state| state.running(later(1000))), Some((0., 0.)));
        // A style that reaches another surface answers nothing; hidden, nothing runs either.
        with(|state| state.run = None);
        answer("dock-2");
        assert_eq!(with(|state| state.run), None);
        answer("dock-3");
        assert!(with(|state| state.run).is_some());
        apply_at(&PickEvent::Quiet { visible: false }, later(1100));
        assert_eq!(with(|state| state.run), None);
        answer("dock-3");
        assert_eq!(with(|state| state.run), None);
        // Shown again, the stroke says it.
        apply_at(&PickEvent::Quiet { visible: true }, later(1200));
        assert_eq!(with(|state| state.level(later(1200))), 1.);
        assert!(with(|state| state.run).is_some());
    }

    #[test]
    fn under_reduced_motion_nothing_runs() {
        fresh();
        let t0 = Instant::now();
        apply_at(&focus("dock", Some("dock-2")), t0);
        answer("dock-2");
        assert_eq!(with(|state| state.run), None);
        apply_at(&PickEvent::Quiet { visible: false }, t0);
        assert!(!engaged("dock-2", t0));
    }

    fn bounds(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), gpui::size(px(w), px(h)))
    }

    #[test]
    fn the_tag_stands_above_the_top_left_corner_else_below_the_object_else_inside() {
        let window = size(px(400.), px(200.));
        let pill = size(px(80.), px(18.));
        // Room above: over the top left corner, its edge on the object's.
        assert_eq!(
            tag_origin(bounds(40., 100., 200., 60.), pill, window),
            point(px(40.), px(78.))
        );
        // No room above: under the object.
        assert_eq!(
            tag_origin(bounds(40., 10., 200., 60.), pill, window),
            point(px(40.), px(74.))
        );
        // No room above and none below (a Status bar as high as its window): inside its corner.
        assert_eq!(
            tag_origin(
                bounds(40., 0., 360., 36.),
                size(px(80.), px(30.)),
                size(px(400.), px(36.))
            ),
            point(px(40.), px(0.))
        );
        // A tag wider than the room to the right is pulled back into the window.
        assert_eq!(
            tag_origin(bounds(350., 100., 40., 60.), pill, window),
            point(px(320.), px(78.))
        );
    }
}
