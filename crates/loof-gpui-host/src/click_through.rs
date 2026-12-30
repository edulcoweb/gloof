//! Click-through of the surfaces: `WS_EX_TRANSPARENT` toggled
//! according to the cursor. The window disappears where GPUI's current frame has no hit area;
//! no separately published list of areas. Decision taken over as is from the qualified bridge.

/// Anticipation margin in physical pixels, that of the product Dock: the window becomes
/// interactive again a little before the cursor reaches an area, to absorb the timer latency
/// when it is transparent.
pub const MARGIN: f32 = 8.;

/// Timer period, that of the product scheduler, when the cursor is near a surface.
pub const PERIOD_MS: u64 = 10;

/// Shortest period far from the surfaces, just past `NEAR_MARGIN`.
pub const IDLE_PERIOD_MS: u64 = 50;

/// Longest period, cursor far from every surface: the delay a very fast cursor can
/// still meet when it reaches a surface, an auto-hidden Dock's edge included.
pub const MAX_IDLE_PERIOD_MS: u64 = 150;

/// Speed of the cursor the period is sized for, in physical pixels per second: slower,
/// it reaches the margin of a surface before the next tick.
pub const CURSOR_SPEED: u64 = 2_400;

/// Margin around each surface window, in physical pixels, within which the cursor is "near" it.
pub const NEAR_MARGIN: i32 = 120;

/// Period of the cursor tracking for a cursor `distance` physical pixels from the nearest surface:
/// the full cadence in the margin, else the time a cursor at `CURSOR_SPEED` takes to
/// reach the margin, between `IDLE_PERIOD_MS` and `MAX_IDLE_PERIOD_MS`.
pub fn period_ms(distance: i32) -> u64 {
    if distance <= NEAR_MARGIN {
        return PERIOD_MS;
    }
    let travel = (distance - NEAR_MARGIN) as u64 * 1_000 / CURSOR_SPEED;
    travel.clamp(IDLE_PERIOD_MS, MAX_IDLE_PERIOD_MS)
}

/// Distance in physical pixels from the point (`x`, `y`) to the rectangle (left, top, right,
/// bottom), along the farthest axis: 0 inside, and the margin test of `NEAR_MARGIN` reads
/// `distance <= NEAR_MARGIN`.
pub fn distance_to(x: i32, y: i32, (left, top, right, bottom): (i32, i32, i32, i32)) -> i32 {
    let dx = (left - x).max(x - (right - 1)).max(0);
    let dy = (top - y).max(y - (bottom - 1)).max(0);
    dx.max(dy)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// GPUI gesture in progress (native capture): it must receive its release.
    Captured,
    /// Cursor outside the client area (border, title, elsewhere): safe state.
    OutsideClient,
    /// No frame submitted for this window: safe state, like a Dock at boot.
    NoScene,
    /// A hit area of the current frame is under the cursor or within the margin.
    Hit,
    /// No area: the gesture must go to the window below.
    Empty,
}

impl Reason {
    pub fn transparent(self) -> bool {
        self == Reason::Empty
    }
}

/// What GPUI must be told when a decision changes under a pointer it has not seen move.
/// GPUI learns where the pointer is only from the moves it receives: a window turned
/// click-through receives none, and one turned interactive under a still pointer none either.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nudge {
    Nothing,
    /// No zone under the pointer while GPUI still holds it inside: its hovers must fall.
    Leave,
    /// The window turned interactive under the pointer: GPUI must see it where it stands.
    Enter,
}

/// The nudge a decision of `reason` calls for, given whether the window was click-through
/// before it, whether GPUI holds the pointer inside (moves seen, no leave since) and whether a
/// button is held: a drag keeps its pointer, nothing is replayed then.
pub fn nudge(reason: Reason, was_transparent: bool, pointer_in: bool, button_down: bool) -> Nudge {
    if button_down {
        return Nudge::Nothing;
    }
    match reason {
        Reason::Empty | Reason::OutsideClient if pointer_in => Nudge::Leave,
        Reason::Hit if was_transparent && !pointer_in => Nudge::Enter,
        _ => Nudge::Nothing,
    }
}

/// What the native window knows at the time of deciding, in physical client pixels.
pub struct Probe {
    pub captured: bool,
    pub cursor: Option<(f32, f32)>,
    pub client: (f32, f32),
    /// Scale factor of the current frame; `None` without a submitted frame.
    pub scale: Option<f32>,
}

/// What a decision saw: the pointer in physical client pixels (`None` when unknown), the size of the
/// client area, and the hit scene of the frame. The same three give the same decision, capture
/// included: a window only takes the capture by a press it receives, so while it is
/// click-through nothing captures, and once interactive the press changes nothing it decides.
pub struct Settled<S> {
    pub cursor: Option<(i32, i32)>,
    pub client: (i32, i32),
    /// Kept alive, so that a later frame never reuses its address.
    pub scene: Option<std::rc::Rc<S>>,
}

impl<S> Settled<S> {
    pub fn same_as(&self, other: &Self) -> bool {
        self.cursor == other.cursor
            && self.client == other.client
            && match (&self.scene, &other.scene) {
                (Some(a), Some(b)) => std::rc::Rc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
    }
}

/// `hit` tests the current frame in GPUI logical pixels.
pub fn decide(probe: &Probe, hit: impl Fn(f32, f32) -> bool) -> Reason {
    if probe.captured {
        return Reason::Captured;
    }
    let Some((x, y)) = probe.cursor else {
        return Reason::OutsideClient;
    };
    let (width, height) = probe.client;
    if !(x >= 0. && y >= 0. && x < width && y < height) {
        return Reason::OutsideClient;
    }
    let Some(scale) = probe.scale.filter(|s| s.is_finite() && *s > 0.) else {
        return Reason::NoScene;
    };
    let offsets = [
        (0., 0.),
        (-MARGIN, 0.),
        (MARGIN, 0.),
        (0., -MARGIN),
        (0., MARGIN),
    ];
    if offsets
        .iter()
        .any(|(dx, dy)| hit((x + dx) / scale, (y + dy) / scale))
    {
        Reason::Hit
    } else {
        Reason::Empty
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_period_keeps_the_fast_cadence_in_the_margin() {
        assert_eq!(period_ms(0), PERIOD_MS);
        assert_eq!(period_ms(NEAR_MARGIN), PERIOD_MS);
    }

    #[test]
    fn the_period_grows_with_the_distance_between_its_bounds() {
        assert_eq!(period_ms(NEAR_MARGIN + 1), IDLE_PERIOD_MS);
        assert_eq!(period_ms(NEAR_MARGIN + 240), 100);
        assert_eq!(period_ms(450), 137);
        assert_eq!(period_ms(5_000), MAX_IDLE_PERIOD_MS);
        let periods: Vec<u64> = (121..2_000).step_by(37).map(period_ms).collect();
        assert!(periods.windows(2).all(|pair| pair[0] <= pair[1]));
    }

    #[test]
    fn the_distance_is_zero_inside_and_counts_the_farthest_axis() {
        let rect = (100, 0, 1_820, 34);
        assert_eq!(distance_to(500, 10, rect), 0);
        assert_eq!(distance_to(500, 540, rect), 540 - 33);
        assert_eq!(distance_to(40, 100, rect), 67);
        assert_eq!(distance_to(1_820, 33, rect), 1);
    }

    fn probe(cursor: (f32, f32)) -> Probe {
        Probe {
            captured: false,
            cursor: Some(cursor),
            client: (400., 300.),
            scale: Some(2.),
        }
    }

    /// Logical area [10, 20) × [10, 20), that is [20, 40) physical at scale 2.
    fn zone(x: f32, y: f32) -> bool {
        (10. ..20.).contains(&x) && (10. ..20.).contains(&y)
    }

    #[test]
    fn empty_area_is_transparent_and_zone_is_interactive() {
        assert_eq!(decide(&probe((200., 200.)), zone), Reason::Empty);
        assert!(decide(&probe((200., 200.)), zone).transparent());
        assert_eq!(decide(&probe((30., 30.)), zone), Reason::Hit);
        assert!(!decide(&probe((30., 30.)), zone).transparent());
    }

    #[test]
    fn scale_converts_physical_cursor_to_logical_hit_test() {
        // (45, 30): the center falls at 22.5 logical, outside the area, but the -8 probe
        // falls at 37 physical = 18.5 logical, inside the area.
        assert_eq!(decide(&probe((45., 30.)), zone), Reason::Hit);
        // (49, 30): -8 → 41 = 20.5 logical, outside the area; no other probe falls in it.
        assert_eq!(decide(&probe((49., 30.)), zone), Reason::Empty);
    }

    #[test]
    fn margin_anticipates_on_both_axes() {
        // Just above the area (y = 20 - 7): the +8 probe enters it.
        assert_eq!(decide(&probe((30., 13.)), zone), Reason::Hit);
        // Beyond the margin: transparent.
        assert_eq!(decide(&probe((30., 11.)), zone), Reason::Empty);
    }

    #[test]
    fn safe_states_stay_interactive() {
        let mut p = probe((200., 200.));
        p.captured = true;
        assert_eq!(decide(&p, zone), Reason::Captured);
        let mut p = probe((200., 200.));
        p.scale = None;
        assert_eq!(decide(&p, zone), Reason::NoScene);
        for bad in [0., -1., f32::NAN, f32::INFINITY] {
            let mut p = probe((200., 200.));
            p.scale = Some(bad);
            assert_eq!(decide(&p, zone), Reason::NoScene);
        }
        for outside in [
            (-1., 10.),
            (10., -1.),
            (400., 10.),
            (10., 300.),
            (f32::NAN, 1.),
        ] {
            assert_eq!(decide(&probe(outside), zone), Reason::OutsideClient);
        }
        let mut p = probe((200., 200.));
        p.cursor = None;
        assert_eq!(decide(&p, zone), Reason::OutsideClient);
    }

    /// A still pointer over the same window and frame keeps the last decision.
    #[test]
    fn a_decision_stands_while_pointer_window_and_frame_stay() {
        use std::rc::Rc;
        let frame = Rc::new(1u8);
        let seen = |cursor, client, scene: Option<Rc<u8>>| Settled {
            cursor,
            client,
            scene,
        };
        let last = seen(Some((10, 10)), (400, 30), Some(frame.clone()));
        assert!(last.same_as(&seen(Some((10, 10)), (400, 30), Some(frame.clone()))));
        // The pointer moved, the window was resized, a new frame came, or the pointer is lost.
        assert!(!last.same_as(&seen(Some((11, 10)), (400, 30), Some(frame.clone()))));
        assert!(!last.same_as(&seen(Some((10, 10)), (401, 30), Some(frame.clone()))));
        assert!(!last.same_as(&seen(Some((10, 10)), (400, 30), Some(Rc::new(1u8)))));
        assert!(!last.same_as(&seen(None, (400, 30), Some(frame.clone()))));
        assert!(!last.same_as(&seen(Some((10, 10)), (400, 30), None)));
        assert!(seen(None, (0, 0), None).same_as(&seen(None, (0, 0), None)));
    }

    #[test]
    fn capture_wins_over_everything() {
        let mut p = probe((-5., -5.));
        p.captured = true;
        p.scale = None;
        assert_eq!(decide(&p, |_, _| false), Reason::Captured);
    }

    /// GPUI hears of a pointer that left the zones, or that a window woke up under.
    #[test]
    fn a_change_gpui_did_not_see_is_replayed_to_it() {
        assert_eq!(nudge(Reason::Empty, false, true, false), Nudge::Leave);
        assert_eq!(
            nudge(Reason::OutsideClient, false, true, false),
            Nudge::Leave
        );
        assert_eq!(nudge(Reason::Hit, true, false, false), Nudge::Enter);
        // Already told: a leave seen, or moves arriving.
        assert_eq!(nudge(Reason::Empty, true, false, false), Nudge::Nothing);
        assert_eq!(nudge(Reason::Hit, true, true, false), Nudge::Nothing);
        assert_eq!(nudge(Reason::Hit, false, false, false), Nudge::Nothing);
        // A held button, a capture or no frame: nothing is replayed.
        assert_eq!(nudge(Reason::Empty, false, true, true), Nudge::Nothing);
        assert_eq!(nudge(Reason::Hit, true, false, true), Nudge::Nothing);
        assert_eq!(nudge(Reason::Captured, false, true, false), Nudge::Nothing);
        assert_eq!(nudge(Reason::NoScene, true, false, false), Nudge::Nothing);
    }
}
