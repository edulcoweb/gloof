//! The Effect illustrations: a small scene that shows what the Effect does, in the
//! spirit of the Theme thumbnails of the Library. A desktop, the Bar or the Dock (or the
//! notification panel) drawn in the colors of the active Theme (the Settings tokens follow it),
//! and the effect applied: enlarged icons under the pointer, icon response, an indicator that
//! slides…
//!
//! Each Effect shipped with gloof has its scene ([`scene_of`]); an installed Effect without a
//! scene gets a fallback: the silhouette of what it targets and the Effects spark.
//!
//! The scenes are drawn for 88 px high and about 170 px wide, at the scale the caller chooses
//! (one-line thumbnail, fluid card, page header); they stay centered at any width.

use gpui::{
    AnyElement, Div, Hsla, IntoElement, ParentElement, PathBuilder, Styled, canvas, div, point,
    prelude::*, px, svg,
};
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::tokens::{Tokens, alpha_hsla, mix_hsla};

/// The scene of an Effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scene {
    /// Dock organic motion: the wave of the icons around the pointer.
    Magnification,
    AppResponse,
    SystrayDrag,
    /// Popup motion: a popup opens from its trigger in the Bar, the poses it passed through
    /// fading away behind it.
    SurfaceMotion,
    /// Liquid: a whole desktop made of it: the Bar and an open popup ripple, the icons of
    /// the Dock ride a swell.
    Liquid,
    /// Weather: a gust crosses the desktop: streaks of wind, the icons of the Dock lean down
    /// it, drops on the Bar and the Dock, and a bolt falls across.
    Weather,
    /// Fallback: what the Effect targets, and the Effects spark.
    Generic {
        dock: bool,
        bar: bool,
        panel: bool,
    },
}

/// The scene of an Effect from its identifier; unknown Effects from their targets
/// (`bar`, `dock`, `notification_panel`, `surfaces`).
pub fn scene_of<'a>(id: &str, targets: impl IntoIterator<Item = &'a str>) -> Scene {
    match id {
        "gloof-dock-organic-motion" => Scene::Magnification,
        "gloof-dock-app-response" => Scene::AppResponse,
        "gloof-systray-organic-drag" => Scene::SystrayDrag,
        "gloof-surface-motion" => Scene::SurfaceMotion,
        "gloof-liquid" => Scene::Liquid,
        "gloof-weather" => Scene::Weather,
        _ => {
            let (mut dock, mut bar, mut panel) = (false, false, false);
            for target in targets {
                match target {
                    "dock" => dock = true,
                    "bar" => bar = true,
                    "notification_panel" | "surfaces" => panel = true,
                    _ => {}
                }
            }
            if !(dock || bar || panel) {
                dock = true;
            }
            Scene::Generic { dock, bar, panel }
        }
    }
}

/// The colors of a scene, drawn from the tokens (so from the active Theme).
struct Palette {
    desk: Hsla,
    surface: Hsla,
    edge: Hsla,
    accent: Hsla,
    /// `primary-300`: motion (DS: 300 is what moves).
    motion: Hsla,
    glow: Hsla,
    icons: [Hsla; 3],
    line: Hsla,
}

impl Palette {
    fn of(t: &Tokens) -> Self {
        let c = &t.colors;
        Self {
            desk: mix_hsla(c.bg, 70., c.raised),
            surface: c.surface,
            edge: c.border,
            accent: c.primary_400,
            motion: c.primary_300,
            glow: alpha_hsla(c.primary_400, 0.28),
            icons: [
                alpha_hsla(c.text_muted, 0.55),
                mix_hsla(c.primary_300, 45., c.text_muted),
                alpha_hsla(c.text_muted, 0.32),
            ],
            line: alpha_hsla(c.text_muted, 0.45),
        }
    }

    fn icon(&self, index: usize) -> Hsla {
        self.icons[index % self.icons.len()]
    }
}

/// The illustration of an Effect, `height` px high, the full width of its parent. `scale` enlarges
/// or reduces the scene (1: drawn for 88 px high and about 170 px wide).
pub fn effect_art(t: &Tokens, scene: Scene, height: f32, scale: f32) -> AnyElement {
    let p = Palette::of(t);
    let s = scale;
    let frame = div()
        .relative()
        .overflow_hidden()
        .w_full()
        .h(px(height))
        .bg(p.desk);
    match scene {
        Scene::Magnification => frame.child(magnification(&p, s)),
        Scene::AppResponse => frame.child(app_response(&p, s)),
        Scene::SystrayDrag => frame.child(systray_drag(&p, s)),
        Scene::SurfaceMotion => frame.child(surface_motion(&p, s)),
        Scene::Liquid => frame.child(liquid(&p, s)),
        Scene::Weather => frame.child(weather(&p, s)),
        Scene::Generic {
            dock,
            bar: has_bar,
            panel,
        } => {
            let mut frame = frame;
            if has_bar {
                frame = frame.child(bar(&p, s, bar_modules(&p, s, false)));
            }
            if panel {
                frame = frame.child(notification_panel(&p, s));
            }
            if dock {
                frame = frame.child(dock_of(
                    &p,
                    s,
                    (0..6)
                        .map(|index| app(px(15. * s), p.icon(index), s).into_any_element())
                        .collect(),
                ));
            }
            frame.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(30. * s))
                            .rounded_full()
                            .bg(alpha_hsla(p.surface, 0.9))
                            .border_1()
                            .border_color(alpha_hsla(p.accent, 0.6))
                            .child(icon(Icon::NavEffects, px(18. * s)).text_color(p.accent)),
                    ),
            )
        }
    }
    .into_any_element()
}

// ---------------------------------------------------------------------------------------------
// Parts
// ---------------------------------------------------------------------------------------------

/// An application icon: a rounded square.
fn app(size: gpui::Pixels, color: Hsla, s: f32) -> Div {
    div().flex_none().size(size).rounded(px(4.5 * s)).bg(color)
}

/// The Dock at the bottom of the scene, centered: a capsule and its icons aligned at the bottom.
fn dock_of(p: &Palette, s: f32, items: Vec<AnyElement>) -> Div {
    let capsule = div()
        .flex()
        .items_end()
        .gap(px(5. * s))
        .px(px(7. * s))
        .py(px(5. * s))
        .rounded(px(9. * s))
        .border_1()
        .border_color(p.edge)
        .bg(p.surface)
        .children(items);
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom(px(9. * s))
        .flex()
        .justify_center()
        .child(capsule)
}

/// The Bar at the top of the scene, with its Modules.
fn bar(p: &Palette, s: f32, modules: Div) -> Div {
    div()
        .absolute()
        .top(px(8. * s))
        .left(px(10. * s))
        .right(px(10. * s))
        .h(px(15. * s))
        .px(px(5. * s))
        .flex()
        .items_center()
        .rounded(px(4. * s))
        .bg(p.surface)
        .border_1()
        .border_color(p.edge)
        .child(modules)
}

/// The Modules of a Bar: two blocks on the left, the time in the center, the notification area on
/// the right.
fn bar_modules(p: &Palette, s: f32, tray: bool) -> Div {
    let block = |w: f32, color: Hsla| {
        div()
            .w(px(w * s))
            .h(px(5. * s))
            .rounded(px(2. * s))
            .bg(color)
    };
    div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .flex()
                .gap(px(4. * s))
                .child(block(10., p.icon(1)))
                .child(block(18., p.line)),
        )
        .child(block(22., p.line))
        .child(
            div()
                .flex()
                .gap(px(3. * s))
                .children((!tray).then(|| block(14., p.line))),
        )
}

/// An interface stroke (text lines of a notification).
fn stroke(w: f32, s: f32, color: Hsla) -> Div {
    div()
        .flex_none()
        .w(px(w * s))
        .h(px(3. * s))
        .rounded(px(1.5 * s))
        .bg(color)
}

// ---------------------------------------------------------------------------------------------
// Scenes
// ---------------------------------------------------------------------------------------------

/// The icons grow in a wave around the pointer.
fn magnification(p: &Palette, s: f32) -> Div {
    const SIZES: [f32; 7] = [13., 15., 20., 27., 20., 15., 13.];
    let items = SIZES
        .iter()
        .enumerate()
        .map(|(index, size)| {
            let color = if index == 3 { p.accent } else { p.icon(index) };
            let item = app(px(size * s), color, s);
            if index == 3 {
                // The pointer, placed on the largest icon.
                item.relative()
                    .child(
                        svg()
                            .path(crate::module_art::POINTER)
                            .absolute()
                            .right(px(-7. * s))
                            .bottom(px(-6. * s))
                            .size(px(13. * s))
                            .text_color(gpui::white()),
                    )
                    .into_any_element()
            } else {
                item.into_any_element()
            }
        })
        .collect();
    dock_of(p, s, items)
}

/// A whole desktop made of liquid: the Bar ripples along its lower edge, the popup it opened
/// ripples all around, and the icons of the Dock ride a swell (the ones under the crest are lifted,
/// the others rest on the edge). The popup sits under the Bar on the right, clear of the Dock.
fn liquid(p: &Palette, s: f32) -> Div {
    const LIFTS: [f32; 5] = [1.5, 5., 8., 5., 1.5];
    let items = LIFTS
        .iter()
        .enumerate()
        .map(|(index, lift)| {
            let color = if index == 2 { p.accent } else { p.icon(index) };
            div()
                .flex()
                .items_end()
                .h(px(26. * s))
                .child(div().mb(px(lift * s)).child(app(px(13. * s), color, s)))
                .into_any_element()
        })
        .collect();
    let trigger = div()
        .flex_none()
        .w(px(13. * s))
        .h(px(7. * s))
        .rounded(px(2.5 * s))
        .bg(p.accent);
    let modules = bar_modules(p, s, true).child(trigger);
    // The Bar: its own shape is the rippled one, the Modules sit on it.
    let bar = div()
        .absolute()
        .top(px(8. * s))
        .left(px(10. * s))
        .right(px(10. * s))
        .h(px(15. * s))
        .px(px(5. * s))
        .flex()
        .items_center()
        .child(rippled(
            p.surface,
            p.edge,
            4. * s,
            1.1 * s,
            26. * s,
            [false, false, true, false],
        ))
        .child(modules);
    let popup = div()
        .absolute()
        .top(px(28. * s))
        .right(px(10. * s))
        .w(px(46. * s))
        .h(px(16. * s))
        .flex()
        .flex_col()
        .justify_center()
        .gap(px(3. * s))
        .px(px(6. * s))
        .child(rippled(
            alpha_hsla(p.surface, 0.9),
            alpha_hsla(p.accent, 0.7),
            5. * s,
            1. * s,
            30. * s,
            [true; 4],
        ))
        .child(stroke(26., s, p.line))
        .child(stroke(18., s, alpha_hsla(p.line, 0.5)));
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .child(bar)
        .child(popup)
        .child(dock_of(p, s, items))
}

/// The weather over the desktop: a gust runs over it from the left in streaks and the icons
/// of the Dock lean down the wind, each a little more than the one before, as the gust reaches
/// them; drops lie on the Bar and the Dock, a few sliding with a faint trail; a bolt falls across.
fn weather(p: &Palette, s: f32) -> Div {
    const LEANS: [f32; 5] = [4., 7., 10., 12., 9.];
    let items = LEANS
        .iter()
        .enumerate()
        .map(|(index, lean)| {
            let color = if index == 3 { p.accent } else { p.icon(index) };
            loof_gpui_kit::transformed::Tilted::new(app(px(13. * s), color, s), 1., *lean)
                .into_any_element()
        })
        .collect();
    // The streaks: (left, top, width) in the 170 × 88 frame.
    const STREAKS: [(f32, f32, f32); 4] = [
        (18., 30., 34.),
        (60., 38., 46.),
        (30., 47., 26.),
        (112., 46., 38.),
    ];
    let mut scene =
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .child(bar(p, s, bar_modules(p, s, false)));
    for (left, top, width) in STREAKS {
        scene = scene.child(
            div()
                .absolute()
                .left(px(left * s))
                .top(px(top * s))
                .w(px(width * s))
                .h(px(1.5 * s))
                .rounded(px(1. * s))
                .bg(alpha_hsla(p.line, 0.6)),
        );
    }
    scene = scene.child(bolt(s)).child(dock_of(p, s, items));
    // The drops: (left, top, diameter, trail above) in the 170 × 88 frame.
    const DROPS: [(f32, f32, f32, f32); 5] = [
        (26., 12., 3.5, 0.),
        (128., 11., 3., 0.),
        (52., 64., 4., 9.),
        (112., 62., 3.5, 0.),
        (130., 71., 2.5, 10.),
    ];
    for (left, top, size, trail) in DROPS {
        if trail > 0. {
            scene = scene.child(
                div()
                    .absolute()
                    .left(px((left + size / 2. - 0.75) * s))
                    .top(px((top - trail) * s))
                    .w(px(1.5 * s))
                    .h(px(trail * s))
                    .rounded(px(1. * s))
                    .bg(alpha_hsla(p.line, 0.35)),
            );
        }
        scene = scene.child(
            div()
                .absolute()
                .left(px(left * s))
                .top(px(top * s))
                .size(px(size * s))
                .rounded_full()
                .bg(alpha_hsla(p.line, 0.9))
                .border_1()
                .border_color(alpha_hsla(gpui::white(), 0.5)),
        );
    }
    scene
}

/// A jagged bolt down the desktop, the size of its parent.
fn bolt(s: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            const POINTS: [(f32, f32); 7] = [
                (96., 4.),
                (86., 24.),
                (95., 30.),
                (80., 48.),
                (89., 52.),
                (76., 70.),
                (82., 72.),
            ];
            let at = |(x, y): (f32, f32)| {
                gpui::point(bounds.origin.x + px(x * s), bounds.origin.y + px(y * s))
            };
            let mut path = gpui::PathBuilder::stroke(px(1.6 * s));
            path.move_to(at(POINTS[0]));
            for point in &POINTS[1..] {
                path.line_to(at(*point));
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, gpui::white());
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// A rounded rectangle the size of its parent whose sides (top, right, bottom, left) ripple when
/// asked: a sine of `amplitude` px and `wavelength` px across them, flat at the corners. Filled with
/// `fill`, edged with `edge`.
fn rippled(
    fill: Hsla,
    edge: Hsla,
    radius: f32,
    amplitude: f32,
    wavelength: f32,
    sides: [bool; 4],
) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let (x0, y0) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
            let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let points = ripple_outline((w, h), radius, amplitude, wavelength, sides);
            let Some(&first) = points.first() else {
                return;
            };
            let at = |(x, y): (f32, f32)| point(px(x0 + x), px(y0 + y));
            let mut solid = PathBuilder::fill();
            let mut line = PathBuilder::stroke(px(1.));
            solid.move_to(at(first));
            line.move_to(at(first));
            for &p in &points[1..] {
                solid.line_to(at(p));
                line.line_to(at(p));
            }
            solid.close();
            line.close();
            if let Ok(path) = solid.build() {
                window.paint_path(path, fill);
            }
            if let Ok(path) = line.build() {
                window.paint_path(path, edge);
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

/// The outline of [`rippled`] in a box of `size`, clockwise from the top left corner. A rippled
/// side moves along its outward normal by a sine that is zero where the side meets its corners.
fn ripple_outline(
    (w, h): (f32, f32),
    radius: f32,
    amplitude: f32,
    wavelength: f32,
    sides: [bool; 4],
) -> Vec<(f32, f32)> {
    let r = radius.min(w / 2.).min(h / 2.).max(0.);
    let mut points = Vec::new();
    // Each side: its start, its direction, its outward normal, its length.
    let edges = [
        ((r, 0.), (1., 0.), (0., -1.), w - 2. * r),
        ((w, r), (0., 1.), (1., 0.), h - 2. * r),
        ((w - r, h), (-1., 0.), (0., 1.), w - 2. * r),
        ((0., h - r), (0., -1.), (-1., 0.), h - 2. * r),
    ];
    // The corner after each side: its centre and the angle it starts at.
    let corners = [
        ((w - r, r), -std::f32::consts::FRAC_PI_2),
        ((w - r, h - r), 0.),
        ((r, h - r), std::f32::consts::FRAC_PI_2),
        ((r, r), std::f32::consts::PI),
    ];
    for (side, ((start, dir, normal, length), (centre, angle))) in
        edges.iter().zip(corners).enumerate()
    {
        let length = length.max(0.);
        // A whole number of half waves, so the side ends flat at its corner.
        let halves = (2. * length / wavelength.max(1.)).round().max(1.);
        let steps = ((length / 1.5).ceil() as usize).max(2);
        for step in 0..steps {
            let d = length * step as f32 / steps as f32;
            let off = if sides[side] {
                amplitude * (std::f32::consts::PI * halves * d / length.max(1e-3)).sin()
            } else {
                0.
            };
            points.push((
                start.0 + dir.0 * d + normal.0 * off,
                start.1 + dir.1 * d + normal.1 * off,
            ));
        }
        for step in 0..4 {
            let a = angle + std::f32::consts::FRAC_PI_2 * step as f32 / 4.;
            points.push((centre.0 + r * a.cos(), centre.1 + r * a.sin()));
        }
    }
    points
}

/// What the Dock answers to an application: the icon launched rebounds above its place (preset
/// `bounce`, the default of the six launch presets, which the animated cards of the page will show
/// one by one), its shadow and a few motion strokes marking the hop, until the application's
/// window appears; the icon of an open application that was clicked sinks a little toward the
/// screen edge; the icon of an application whose window closed has shrunk and faded.
fn app_response(p: &Palette, s: f32) -> Div {
    let size = 16. * s;
    let items = (0..7)
        .map(|index| {
            if index == 1 {
                // Pressed: a notch lower, toward the screen edge, the shadow it leaves tucked under.
                return div()
                    .relative()
                    .flex_none()
                    .size(px(size))
                    .child(
                        div()
                            .absolute()
                            .top(px(1.5 * s))
                            .child(app(px(size), p.icon(index), s)),
                    )
                    .into_any_element();
            }
            if index == 5 {
                // Deflated: smaller and paler, about the centre of its place.
                return div()
                    .flex_none()
                    .size(px(size))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(app(px(size * 0.8), p.icon(index), s).opacity(0.5))
                    .into_any_element();
            }
            if index != 3 {
                return app(px(size), p.icon(index), s).into_any_element();
            }
            // The place of the launched icon, empty during the jump.
            let trace = |x: f32, h: f32, alpha: f32| {
                div()
                    .absolute()
                    .left(px(x * s))
                    .top(px(-(h + 1.) * s))
                    .w(px(1.5 * s))
                    .h(px(h * s))
                    .rounded(px(0.75 * s))
                    .bg(alpha_hsla(p.motion, alpha))
            };
            div()
                .relative()
                .flex_none()
                .size(px(size))
                .child(
                    // The cast shadow on the ground, smaller than the icon since it is in the air.
                    div()
                        .absolute()
                        .bottom(px(-2. * s))
                        .left(px(3. * s))
                        .w(px(size - 6. * s))
                        .h(px(3. * s))
                        .rounded_full()
                        .bg(gpui::black().opacity(0.3)),
                )
                .child(trace(2., 6., 0.5))
                .child(trace(size / 2. - 0.75, 9., 0.7))
                .child(trace(size - 3.5, 6., 0.5))
                .child(
                    // The icon in the air, in the motion color (300); the halo is Pulse's alone.
                    div()
                        .absolute()
                        .top(px(-32. * s))
                        .left(px(-2. * s))
                        .child(app(px(size + 4. * s), p.motion, s).relative()),
                )
                .into_any_element()
        })
        .collect();
    dock_of(p, s, items)
}

/// In the notification area of the Bar, an icon leaves its place and bounces on arrival.
fn systray_drag(p: &Palette, s: f32) -> Div {
    let dot = |color: Hsla| div().flex_none().size(px(7. * s)).rounded_full().bg(color);
    let tray = div()
        .flex()
        .items_center()
        .gap(px(5. * s))
        .child(dot(p.icon(0)))
        .child(dot(p.icon(2)))
        .child(
            div()
                .relative()
                .flex_none()
                .size(px(9. * s))
                .rounded_full()
                .border_1()
                .border_dashed()
                .border_color(p.accent)
                .child(
                    // The flying icon, under its arrival place, with the halo of the bounce.
                    div()
                        .absolute()
                        .top(px(18. * s))
                        .left(px(-6. * s))
                        .size(px(21. * s))
                        .rounded_full()
                        .bg(p.glow)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .size(px(10. * s))
                                .rounded_full()
                                .bg(p.accent)
                                .border_1()
                                .border_color(alpha_hsla(gpui::white(), 0.4)),
                        ),
                ),
        )
        .child(dot(p.icon(1)));
    let modules = bar_modules(p, s, true).child(tray);
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .child(bar(p, s, modules))
}

/// A popup opens from its trigger in the Bar (a Flyout, a Panel or an Overlay: the Effect is the same
/// for the three): it is drawn at rest, with the sizes it grew through behind it as dashed outlines,
/// all from the corner nearest the trigger.
fn surface_motion(p: &Palette, s: f32) -> Div {
    let trigger = div()
        .flex_none()
        .w(px(13. * s))
        .h(px(7. * s))
        .rounded(px(2.5 * s))
        .bg(p.accent);
    let modules = bar_modules(p, s, true).child(trigger);
    // The poses on the way, smaller and fainter, anchored where the popup is: top right. On the
    // Library card (small) a dashed 1 px outline breaks into specks, so it is solid there; and both
    // stay readable on the card's background.
    let pose = |scale: f32, alpha: f32| {
        div()
            .absolute()
            .top(px(28. * s))
            .right(px(14. * s))
            .w(px(78. * scale * s))
            .h(px(44. * scale * s))
            .rounded(px(8. * scale * s))
            .border_1()
            .when(s >= 0.9, |outline| outline.border_dashed())
            .border_color(alpha_hsla(p.accent, alpha))
    };
    let row = |accent: bool, long: f32| {
        div()
            .flex()
            .items_center()
            .gap(px(5. * s))
            .child(
                div()
                    .flex_none()
                    .size(px(8. * s))
                    .rounded(px(2.5 * s))
                    .bg(if accent { p.accent } else { p.icon(0) }),
            )
            .child(stroke(long, s, p.line))
    };
    let popup = div()
        .absolute()
        .top(px(28. * s))
        .right(px(14. * s))
        .w(px(78. * s))
        .h(px(44. * s))
        .flex()
        .flex_col()
        .gap(px(5. * s))
        .p(px(6. * s))
        .rounded(px(8. * s))
        .bg(alpha_hsla(p.surface, 0.9))
        .when(s >= 0.9, |ring| ring.border_2())
        .when(s < 0.9, |ring| ring.border_1())
        .border_color(alpha_hsla(p.accent, 0.7))
        .shadow(vec![gpui::BoxShadow {
            color: alpha_hsla(p.accent, 0.25),
            offset: gpui::point(px(0.), px(0.)),
            blur_radius: px(10. * s),
            spread_radius: px(0.),
        }])
        .child(row(true, 38.))
        .child(row(false, 28.))
        .child(row(false, 34.));
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .child(bar(p, s, modules))
        .child(pose(0.58, 0.45))
        .child(pose(0.8, 0.7))
        .child(popup)
}

/// The shared notification panel: its material, its outline and its shape.
fn notification_panel(p: &Palette, s: f32) -> Div {
    let row = |accent: bool| {
        div()
            .flex()
            .items_center()
            .gap(px(5. * s))
            .p(px(4. * s))
            .rounded(px(4. * s))
            .bg(alpha_hsla(p.surface, 0.7))
            .child(
                div()
                    .flex_none()
                    .size(px(9. * s))
                    .rounded(px(3. * s))
                    .bg(if accent { p.accent } else { p.icon(0) }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.5 * s))
                    .child(stroke(34., s, p.line))
                    .child(stroke(22., s, alpha_hsla(p.line, 0.3))),
            )
    };
    div()
        .absolute()
        .top(px(28. * s))
        .right(px(14. * s))
        .w(px(84. * s))
        .flex()
        .flex_col()
        .gap(px(4. * s))
        .p(px(5. * s))
        .rounded(px(8. * s))
        .bg(alpha_hsla(p.surface, 0.55))
        .when(s >= 0.9, |ring| ring.border_2())
        .when(s < 0.9, |ring| ring.border_1())
        .border_color(alpha_hsla(p.accent, 0.7))
        .shadow(vec![gpui::BoxShadow {
            color: alpha_hsla(p.accent, 0.25),
            offset: gpui::point(px(0.), px(0.)),
            blur_radius: px(10. * s),
            spread_radius: px(0.),
        }])
        .child(row(true))
        .child(row(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_bundled_effect_has_its_own_scene() {
        for (id, scene) in [
            ("gloof-dock-organic-motion", Scene::Magnification),
            ("gloof-dock-app-response", Scene::AppResponse),
            ("gloof-systray-organic-drag", Scene::SystrayDrag),
            ("gloof-surface-motion", Scene::SurfaceMotion),
            ("gloof-liquid", Scene::Liquid),
            ("gloof-weather", Scene::Weather),
        ] {
            assert_eq!(scene_of(id, ["dock"]), scene, "{id}");
        }
    }

    #[test]
    fn an_installed_effect_without_a_scene_shows_what_it_targets() {
        assert_eq!(
            scene_of("aura", ["bar", "dock"]),
            Scene::Generic {
                dock: true,
                bar: true,
                panel: false
            }
        );
        assert_eq!(
            scene_of("toast-glass", ["notification_panel"]),
            Scene::Generic {
                dock: false,
                bar: false,
                panel: true
            }
        );
        // With no known target: a Dock, so that the thumbnail is never empty.
        assert_eq!(
            scene_of("mystery", []),
            Scene::Generic {
                dock: true,
                bar: false,
                panel: false
            }
        );
    }

    /// The outline of a rippled surface stays in its box but for the ripple, ripples only
    /// the sides asked, and is flat where a side meets its corner.
    #[test]
    fn a_rippled_side_waves_and_a_plain_one_stays_straight() {
        let (w, h) = (46., 16.);
        let outline = ripple_outline((w, h), 5., 1.2, 18., [false, false, true, false]);
        assert!(outline.len() > 20);
        let top: Vec<f32> = outline
            .iter()
            .filter(|(x, y)| *y < 1. && *x > 5. && *x < w - 5.)
            .map(|(_, y)| *y)
            .collect();
        assert!(
            !top.is_empty() && top.iter().all(|y| y.abs() < 1e-4),
            "flat top"
        );
        let bottom: Vec<f32> = outline
            .iter()
            .filter(|(x, y)| *y > h - 2. && *x > 5. && *x < w - 5.)
            .map(|(_, y)| *y - h)
            .collect();
        let swing = bottom.iter().fold(0f32, |m, d| m.max(d.abs()));
        assert!(
            swing > 1. && swing <= 1.2 + 1e-4,
            "the bottom ripples: {swing}"
        );
        assert!(
            outline
                .iter()
                .all(|(x, y)| *x >= -1e-3 && *x <= w + 1e-3 && *y >= -1e-3 && *y <= h + 1.2 + 1e-3),
            "in its box but for the ripple"
        );
    }

    /// Each Effect shipped in `loof-core` has its scene: a new Effect shipped without an
    /// illustration fails this test.
    #[test]
    fn the_bundled_effects_of_the_core_are_all_illustrated() {
        let root =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../loof-core/assets/effects");
        let mut seen = 0;
        for entry in std::fs::read_dir(root).expect("bundled effects") {
            let id = entry.unwrap().file_name().to_string_lossy().into_owned();
            assert!(
                !matches!(scene_of(&id, []), Scene::Generic { .. }),
                "{id} has no illustration"
            );
            seen += 1;
        }
        assert!(seen >= 4);
    }
}
