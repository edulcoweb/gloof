//! The veil of `Select on desktop`: while Pick is on, everything that is not the shell is
//! dimmed, so that the Bars, the Docks and their modules stand out at full strength above it.
//!
//! The veil is painted by the windows of the layer of the desktop ([`crate::pick_layer`]), one per
//! screen, **every** screen, each the size of its monitor (`rcMonitor`, not its work area) with a
//! client area that fills the window ([`crate::native::fill_client_area`]): no border is left. It
//! takes the clicks and does nothing with them (`Esc` and `Done` are the ways out, which are
//! Settings'), and it never takes the focus. Settings asks for it (`Veil { visible, colour }`) and
//! Pick's `End`, an empty link or the placement of a new object on an edge take it away.
//!
//! **Stacking** ([`seat`]). A veil window sits at the top of the *ordinary* band of the windows,
//! never in the topmost one: every Bar and Dock (a Dock that hides included), their popups and the
//! editor's column are topmost windows, and Windows keeps the whole topmost band above the ordinary
//! one whatever their order inside it, so no reordering of the shell can put a surface under the
//! veil. A Dock that windows can cover sits under them by choice (`on_top = false`, decided
//! on 2026-11-20): it is held in the topmost band while the veil shows
//! ([`crate::foreground::raise_all_under`]) and goes back under after. Applications are ordinary
//! windows: they stay under it. An editor that is an ordinary window (the full window of Settings) is
//! kept above it: the veil goes just beneath it. A surface that yields to a full screen
//! leaves the topmost band for the bottom of the order; its screen shows no veil, nor does a screen
//! where a full screen of another application is in front ([`veiled`]). What tells a yield is the
//! foreground tracking ([`crate::foreground::is_covered`]), never the absence of the topmost style.
//!
//! **Look** ([`bands`]). Not a flat scrim: a dark gradient tinted by the Theme's primary (the
//! `accent` of `Start`, `palette.primary.500`), desaturated and deep, lighter at the top of a screen
//! and denser toward its foot, so that the desktop still reads as being behind. Its density follows
//! the opacity of the scrim Settings sends (`colour`, the Theme's `scrim`). GPUI's `linear_gradient`
//! ignores the opacity of its stops, so the gradient is painted as [`SLICES`] solid bands, each on
//! whole physical pixels so that no seam shows between two of them.
//!
//! **Time.** Pick's outlines never wait for the veil: its windows are opened ahead, hidden, while
//! Settings is open (`Editor`, or the `Sweep` of Carve), so that `Select on desktop` only shows them
//! and the fade starts at once on every screen; a window still missing opens after the event that
//! asked for it, one per turn of the UI thread. They are kept hidden for [`LINGER`] after Pick ends
//! or Settings closes, so that the next `Select on desktop` shows them at once. It comes in in
//! [`FADE_IN_MS`] (`ease-out`) and goes away in [`FADE_OUT_MS`] (`ease-in-out`), at once under
//! reduced motion; nothing else of it moves. Going away delays nothing: the windows let every click
//! through as soon as the veil is no longer wanted, and the page Pick selected opens over the fade.
//! While Pick is off and the windows are gone, it costs nothing.

use std::time::{Duration, Instant};

use gpui::Hsla;
use loof_gpui_kit::pose::Bezier;

/// How long the veil takes to come in, in milliseconds, and its curve: CSS `ease-out` (fast first,
/// settling at the end). Long enough to be seen as a fade, short enough that nothing waits for it.
pub(crate) const FADE_IN_MS: f32 = 180.;
const FADE_IN_EASE: Bezier = Bezier([0., 0., 0.58, 1.]);

/// How long the veil takes to go away, in milliseconds, and its curve: CSS `ease-in-out`, a little
/// longer than the way in, so that the desktop comes back softly behind the page that opens.
pub(crate) const FADE_OUT_MS: f32 = 220.;
const FADE_OUT_EASE: Bezier = Bezier([0.42, 0., 0.58, 1.]);

/// How long the windows of the veil stay, hidden, after Pick ends: a `Select on desktop` within that
/// time shows the veil without opening a window.
pub(crate) const LINGER: Duration = Duration::from_secs(30);

/// How many bands paint the gradient.
pub(crate) const SLICES: usize = 32;

/// The opacity of the scrim when Settings sends none: the design system's, 55 %.
const SCRIM_ALPHA: f32 = 0.55;

/// The opacity at the top and at the foot of a screen, relative to the scrim's.
const TOP_DENSITY: f32 = 0.8;
const FOOT_DENSITY: f32 = 1.3;
/// The veil never hides the desktop more than this.
const MAX_ALPHA: f32 = 0.85;

/// The tint at the top and at the foot: the saturation kept of the primary, and the lightness.
const TOP_SATURATION: f32 = 0.40;
const TOP_LIGHTNESS: f32 = 0.10;
const FOOT_SATURATION: f32 = 0.55;
const FOOT_LIGHTNESS: f32 = 0.035;

/// The primary when nothing says it: the anchor of the design system, orchid 500 (`#b853ca`).
fn anchor() -> Hsla {
    gpui::rgb(0xb8_53_ca).into()
}

/// What the layer keeps of the veil.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Veil {
    /// The scrim Settings sent: its opacity sets the density.
    pub scrim: Option<Hsla>,
    /// The Theme's primary, from Pick's `Start`.
    pub primary: Option<Hsla>,
    /// Whether it is wanted now.
    on: bool,
    /// The level it fades from, and when the fade began; `None`: it stands at its end.
    from: f32,
    since: Option<Instant>,
}

impl Veil {
    /// Whether the veil is wanted.
    pub fn on(&self) -> bool {
        self.on
    }

    /// The length of the fade under way and its curve: in, or out.
    fn fade(&self) -> (f32, Bezier) {
        if self.on {
            (FADE_IN_MS, FADE_IN_EASE)
        } else {
            (FADE_OUT_MS, FADE_OUT_EASE)
        }
    }

    /// How much of the veil shows `now`: 0 gone, 1 whole.
    pub fn level(&self, now: Instant) -> f32 {
        let to = f32::from(u8::from(self.on));
        let Some(since) = self.since else {
            return to;
        };
        let (duration, ease) = self.fade();
        let t = now.saturating_duration_since(since).as_secs_f32() * 1000. / duration;
        // At its end exactly: a curve solved numerically could leave a trace of veil that never goes.
        if t >= 1. {
            return to;
        }
        if t <= 0. {
            return self.from;
        }
        self.from + (to - self.from) * ease.at(t)
    }

    /// Whether it is still on its way in or out `now`.
    pub fn fading(&self, now: Instant) -> bool {
        let (duration, _) = self.fade();
        self.since.is_some_and(|since| {
            now.saturating_duration_since(since).as_secs_f32() * 1000. < duration
        })
    }

    /// Whether anything of it shows `now`.
    pub fn shows(&self, now: Instant) -> bool {
        self.level(now) > 0.
    }

    /// The veil is wanted, or no more: it fades from where it stands, at once under reduced motion.
    /// True when that changed anything.
    pub fn set(&mut self, on: bool, now: Instant, reduced: bool) -> bool {
        if self.on == on {
            return false;
        }
        let from = self.level(now);
        self.on = on;
        self.from = from;
        self.since = (!reduced).then_some(now);
        true
    }

    /// The bands that paint it `now` on a screen `height` logical pixels high at `scale`.
    pub fn bands(&self, height: f32, scale: f32, now: Instant) -> Vec<Band> {
        let alpha = self.scrim.map_or(SCRIM_ALPHA, |scrim| scrim.a);
        bands(
            self.primary.unwrap_or_else(anchor),
            alpha,
            self.level(now),
            height,
            scale,
        )
    }
}

/// The tint at the top of a screen and at its foot, from the Theme's `primary` and the opacity of its
/// scrim: the primary's hue, desaturated and deep, lighter and thinner at the top.
pub(crate) fn stops(primary: Hsla, scrim_alpha: f32) -> (Hsla, Hsla) {
    let alpha = scrim_alpha.clamp(0., 1.);
    let tint = |saturation: f32, lightness: f32, density: f32| Hsla {
        h: primary.h,
        s: (primary.s * saturation).clamp(0., 1.),
        l: lightness,
        a: (alpha * density).min(MAX_ALPHA),
    };
    (
        tint(TOP_SATURATION, TOP_LIGHTNESS, TOP_DENSITY),
        tint(FOOT_SATURATION, FOOT_LIGHTNESS, FOOT_DENSITY),
    )
}

/// A band of the gradient: from `top` to `bottom`, in logical pixels, in one colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Band {
    pub top: f32,
    pub bottom: f32,
    pub colour: Hsla,
}

/// The [`SLICES`] bands of the gradient on a screen `height` logical pixels high at `scale`, its
/// opacity scaled by `level`: they meet on whole physical pixels and cover the screen exactly, the
/// colour of each the gradient's at its middle (`smoothstep` from the top to the foot).
pub(crate) fn bands(
    primary: Hsla,
    scrim_alpha: f32,
    level: f32,
    height: f32,
    scale: f32,
) -> Vec<Band> {
    let scale = if scale > 0. { scale } else { 1. };
    let (top, foot) = stops(primary, scrim_alpha);
    let physical = (height * scale).round().max(0.);
    let edge = |index: usize| (physical * index as f32 / SLICES as f32).round() / scale;
    let level = level.clamp(0., 1.);
    (0..SLICES)
        .filter_map(|index| {
            let (from, to) = (edge(index), edge(index + 1));
            if to <= from {
                return None;
            }
            let t = (index as f32 + 0.5) / SLICES as f32;
            let t = t * t * (3. - 2. * t);
            let mix = |a: f32, b: f32| a + (b - a) * t;
            Some(Band {
                top: from,
                bottom: to,
                colour: Hsla {
                    h: primary.h,
                    s: mix(top.s, foot.s),
                    l: mix(top.l, foot.l),
                    a: mix(top.a, foot.a) * level,
                },
            })
        })
        .collect()
}

/// Whether the veil is drawn at all: Pick is on, Settings asked for it, and no new object is being
/// placed on an edge (that placement lies above the surfaces, where a veil would cover them).
pub(crate) fn wanted(pick_on: bool, asked: bool, placing_edges: bool) -> bool {
    pick_on && asked && !placing_edges
}

/// Whether a screen shows the veil: none where a surface yields to a full screen or where a full
/// screen of another application is in front.
pub(crate) fn veiled(surface_yields: bool, fullscreen_in_front: bool) -> bool {
    !surface_yields && !fullscreen_in_front
}

/// Where a window of the veil goes in the order of the windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Seat {
    /// At the top of the ordinary band, under every topmost window: the Bars, the Docks, their
    /// popups and the editor's column.
    TopOfOrdinary,
    /// Just beneath the editor, an ordinary window that must stay above it.
    Beneath(isize),
}

/// Where the veil goes, with `editor` the editor's window (if known) and whether it is topmost.
pub(crate) fn seat(editor: Option<(isize, bool)>) -> Seat {
    match editor {
        Some((window, false)) => Seat::Beneath(window),
        _ => Seat::TopOfOrdinary,
    }
}

/// The rectangle a window of the veil takes, in physical pixels (`x`, `y`, width, height): its
/// monitor whole, from the bounds of the monitor (never its work area: the taskbar's and the Bars'
/// bands are covered too, the shell itself stays above).
pub(crate) fn window_rect(monitor: loof_monitor::MonitorBounds) -> (i32, i32, i32, i32) {
    (monitor.x, monitor.y, monitor.width, monitor.height)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn the_veil_is_drawn_only_while_pick_is_on_asked_and_no_edge_is_placed() {
        assert!(wanted(true, true, false));
        assert!(!wanted(false, true, false), "a desktop at rest has none");
        assert!(!wanted(true, false, false), "Settings did not ask for it");
        assert!(
            !wanted(true, true, true),
            "the places of a new object lie above the surfaces"
        );
    }

    /// The owner, 20 Nov: at 80 ms the fade was not perceived. In: 180 ms, `ease-out`; out: 220 ms,
    /// `ease-in-out`; both exact at their end, and at once under reduced motion.
    #[test]
    fn it_fades_in_in_180_ms_and_out_in_220_ms_and_at_once_under_reduced_motion() {
        assert_eq!((FADE_IN_MS, FADE_OUT_MS), (180., 220.));
        let ms = |at: Instant, ms: u64| at + Duration::from_millis(ms);
        let now = Instant::now();
        let mut veil = Veil::default();
        assert!(!veil.shows(now), "nothing until it is asked for");
        assert!(veil.set(true, now, false));
        assert!(!veil.set(true, now, false), "asked twice changes nothing");
        assert_eq!(veil.level(now), 0.);
        // `ease-out`: more than half at half time, still on its way past 80 ms.
        assert!(veil.level(ms(now, 90)) > 0.5);
        assert!(veil.level(ms(now, 120)) < 1.);
        assert!(veil.fading(ms(now, 120)), "longer than the old 80 ms");
        let end = ms(now, 180);
        assert_eq!(veil.level(end), 1.);
        assert!(!veil.fading(end));
        // Going away fades from where it stands, `ease-in-out`: slow first, half at half time.
        assert!(veil.set(false, end, false));
        assert!(veil.level(ms(end, 30)) > 0.9, "it leaves gently");
        assert!((veil.level(ms(end, 110)) - 0.5).abs() < 0.05);
        assert!(veil.shows(ms(end, 200)) && veil.fading(ms(end, 200)));
        assert!(!veil.shows(ms(end, 220)) && !veil.fading(ms(end, 220)));
        // Wanted again half way out: it comes back from where it stands, never from nothing.
        let mut back = Veil::default();
        back.set(true, now, false);
        back.set(false, end, false);
        let turn = ms(end, 110);
        let left = back.level(turn);
        back.set(true, turn, false);
        assert!((back.level(turn) - left).abs() < 1e-6);
        // Reduced motion: the end state at once, both ways.
        let mut still = Veil::default();
        still.set(true, now, true);
        assert_eq!(still.level(now), 1.);
        assert!(!still.fading(now));
        still.set(false, now, true);
        assert!(!still.shows(now));
    }

    /// The tint keeps the primary's hue, deep and desaturated, thinner at the top than at the foot,
    /// and its density follows the scrim's opacity, never past [`MAX_ALPHA`].
    #[test]
    fn the_stops_are_a_deep_tint_of_the_primary_denser_at_the_foot() {
        let orchid = anchor();
        let (top, foot) = stops(orchid, 0.55);
        for stop in [top, foot] {
            assert!((stop.h - orchid.h).abs() < 1e-6, "the primary's hue");
            assert!(stop.s < orchid.s, "desaturated");
            assert!(stop.l <= 0.12 && stop.l < orchid.l, "deep");
            assert!(stop.a > 0. && stop.a < 1., "the desktop reads behind");
        }
        assert!(top.a < foot.a, "denser toward the foot");
        assert!(top.l > foot.l, "lighter at the top");
        assert!((top.a - 0.44).abs() < 1e-4);
        assert!((foot.a - 0.715).abs() < 1e-4);
        // A heavier scrim, never opaque; another primary, another hue.
        let (_, heavy) = stops(orchid, 0.9);
        assert!((heavy.a - MAX_ALPHA).abs() < 1e-6);
        let teal: Hsla = gpui::rgb(0x2a_a1_98).into();
        let (top, _) = stops(teal, 0.55);
        assert!((top.h - teal.h).abs() < 1e-6);
        // A grey primary stays grey.
        let grey = Hsla {
            h: 0.,
            s: 0.,
            l: 0.5,
            a: 1.,
        };
        assert_eq!(stops(grey, 0.55).0.s, 0.);
    }

    /// The bands cover the screen exactly, meet on whole physical pixels at any scale, go from the
    /// top stop to the foot one, and fade with the level.
    #[test]
    fn the_bands_cover_the_screen_on_whole_pixels_from_the_top_tint_to_the_foot_one() {
        let orchid = anchor();
        let (top, foot) = stops(orchid, 0.55);
        for (height, scale) in [(1080., 1.), (720., 1.5), (1152., 1.25), (900., 1.75)] {
            let bands = bands(orchid, 0.55, 1., height, scale);
            assert_eq!(bands.len(), SLICES, "{height} at {scale}");
            assert_eq!(bands[0].top, 0.);
            assert!((bands[SLICES - 1].bottom * scale - height * scale).abs() < 1e-3);
            for pair in bands.windows(2) {
                assert_eq!(pair[0].bottom, pair[1].top, "no gap, no overlap");
                let physical = pair[0].bottom * scale;
                assert!((physical - physical.round()).abs() < 1e-3, "{physical}");
                assert!(pair[0].colour.a <= pair[1].colour.a, "denser downward");
            }
            assert!(bands[0].colour.a > top.a && bands[0].colour.a < foot.a);
            assert!(bands[SLICES - 1].colour.a < foot.a);
            assert!(bands[SLICES - 1].colour.a > bands[0].colour.a);
        }
        // Half way through its fade, half its opacity; gone, nothing.
        let whole = bands(orchid, 0.55, 1., 1080., 1.);
        let half = bands(orchid, 0.55, 0.5, 1080., 1.);
        assert!((half[10].colour.a * 2. - whole[10].colour.a).abs() < 1e-5);
        assert!(
            bands(orchid, 0.55, 0., 1080., 1.)
                .iter()
                .all(|band| band.colour.a == 0.)
        );
        // A screen too small to slice keeps only the bands that have a height.
        let tiny = bands(orchid, 0.55, 1., 10., 1.);
        assert!(tiny.len() <= 10 && tiny.iter().all(|band| band.bottom > band.top));
    }

    #[test]
    fn the_veil_paints_the_primary_of_start_with_the_density_of_the_scrim() {
        let now = Instant::now();
        let teal: Hsla = gpui::rgb(0x2a_a1_98).into();
        let mut veil = Veil {
            scrim: Some(gpui::black().opacity(0.4)),
            primary: Some(teal),
            ..Veil::default()
        };
        veil.set(true, now, true);
        let painted = veil.bands(1000., 1., now);
        assert!((painted[0].colour.h - teal.h).abs() < 1e-6);
        assert!((painted[0].colour.a - stops(teal, 0.4).0.a).abs() < 0.02);
        veil.set(false, now, true);
        assert!(!veil.on());
        assert!(
            veil.bands(1000., 1., now)
                .iter()
                .all(|band| band.colour.a == 0.)
        );
        assert!(veil.scrim.is_some(), "kept for the next time");
        // Nothing sent: the orchid of the design system and its scrim.
        let mut plain = Veil::default();
        plain.set(true, now, true);
        let painted = plain.bands(1000., 1., now);
        assert!((painted[0].colour.h - anchor().h).abs() < 1e-6);
    }

    /// No veil where a surface yields to a full screen or where a full screen is in front.
    #[test]
    fn a_screen_with_a_full_screen_in_front_has_no_veil() {
        assert!(veiled(false, false));
        assert!(!veiled(true, false));
        assert!(!veiled(false, true));
        assert!(!veiled(true, true));
    }

    /// The veil sits under the whole topmost band (the Bars, the Docks, their popups, the column),
    /// unless the editor is an ordinary window, which it stays beneath.
    #[test]
    fn the_veil_sits_under_every_topmost_window_and_beneath_an_ordinary_editor() {
        assert_eq!(seat(None), Seat::TopOfOrdinary);
        assert_eq!(seat(Some((42, true))), Seat::TopOfOrdinary);
        assert_eq!(seat(Some((42, false))), Seat::Beneath(42));
    }

    /// Each window of the veil takes its monitor whole, wherever it is on the virtual desktop.
    #[test]
    fn each_window_takes_its_monitor_whole() {
        use loof_monitor::MonitorBounds;
        let left = MonitorBounds {
            x: -2560,
            y: -200,
            width: 2560,
            height: 1440,
        };
        assert_eq!(window_rect(left), (-2560, -200, 2560, 1440));
        let main = MonitorBounds {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        assert_eq!(window_rect(main), (0, 0, 1920, 1080));
    }
}
