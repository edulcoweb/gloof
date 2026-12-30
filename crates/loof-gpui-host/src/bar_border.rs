//! The border of the Bar, painted side by side.
//!
//! A GPUI element has one border color, while the Bar declares one per side. When the four sides
//! (the ones that have a width) do not share a color, the frame keeps its widths for the layout but
//! paints no border of its own; a canvas over the border box fills one polygon per side instead,
//! each of its color and its width, along the corner radii (one per corner). Where two
//! sides of different colors meet in a rounded corner, the cut is a miter through the middle of the
//! arc (its 45 degrees), and it is a diagonal from the corner to the inner corner where the radius
//! is 0. A side whose width is 0 paints nothing, and the corner next to it belongs entirely to the
//! side that has a width.
//!
//! The geometry is pure ([`strips`]); the tessellated paths are kept in a [`Cache`] while the box
//! and the Theme do not change, so a frame at rest only replays them.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Bounds, Path, PathBuilder, Pixels, Rgba, Styled, point, px};

/// How far a side goes under its neighbor painted after it (logical px): two antialiased edges that
/// meet on a cut would leave a hairline of what lies behind.
const OVERLAP: f32 = 0.5;

/// Largest number of segments of a corner's arc.
const MAX_STEPS: usize = 32;

/// The polygon of one side of the border: its index (top, right, bottom, left) and its vertices,
/// in the coordinates of the border box (the origin at its top-left corner).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Strip {
    pub side: usize,
    pub points: Vec<(f32, f32)>,
}

/// Segments of the arc of a corner of this radius: an even count, so that the middle of the arc is a
/// vertex.
fn steps(radius: f32) -> usize {
    if radius <= 0. {
        return 2;
    }
    let steps = (radius / 1.5).ceil() as usize;
    (steps + steps % 2).clamp(4, MAX_STEPS)
}

/// The corner `corner` (top-left, top-right, bottom-right, bottom-left) of the rectangle
/// `(x0, y0, x1, y1)` rounded at `radius`, as `steps + 1` points from the end of the side before it
/// to the start of the side after it, clockwise. A corner with no radius is its vertex, framed on
/// both sides by a point `reach` along each edge.
fn arc(
    corner: usize,
    rect: (f32, f32, f32, f32),
    radius: f32,
    steps: usize,
    reach: f32,
) -> Vec<(f32, f32)> {
    let (x0, y0, x1, y1) = rect;
    if radius <= 0. {
        let vertex = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)][corner];
        if steps != 2 {
            return vec![vertex; steps + 1];
        }
        let before = [(0., 1.), (-1., 0.), (0., -1.), (1., 0.)][corner];
        let after = [(1., 0.), (0., 1.), (-1., 0.), (0., -1.)][corner];
        return vec![
            (vertex.0 + before.0 * reach, vertex.1 + before.1 * reach),
            vertex,
            (vertex.0 + after.0 * reach, vertex.1 + after.1 * reach),
        ];
    }
    let center = [
        (x0 + radius, y0 + radius),
        (x1 - radius, y0 + radius),
        (x1 - radius, y1 - radius),
        (x0 + radius, y1 - radius),
    ][corner];
    (0..=steps)
        .map(|step| {
            let angle =
                (180. + 90. * corner as f32 + 90. * step as f32 / steps as f32).to_radians();
            (
                center.0 + radius * angle.cos(),
                center.1 + radius * angle.sin(),
            )
        })
        .collect()
}

/// The polygons of the sides of a border around a box of `size`: `radii` per corner (top-left,
/// top-right, bottom-right, bottom-left) and `widths` per side (top, right, bottom, left). A side
/// without width has no polygon. `opaque` tells which sides cover what is under them: a side goes
/// under the one painted after it (the order is top, right, bottom, left) only when that one is.
///
/// The inner edge follows the radius the glass takes inside the frame
/// ([`crate::glass::inner_radii`]): the corner's radius less the larger of its two widths.
pub(crate) fn strips(
    size: (f32, f32),
    radii: [f32; 4],
    widths: [f32; 4],
    opaque: [bool; 4],
) -> Vec<Strip> {
    let (width, height) = size;
    if width <= 0. || height <= 0. {
        return Vec::new();
    }
    let top = widths[0].clamp(0., height);
    let bottom = widths[2].clamp(0., height - top);
    let left = widths[3].clamp(0., width);
    let right = widths[1].clamp(0., width - left);
    let widths = [top, right, bottom, left];
    let outer_rect = (0., 0., width, height);
    let inner_rect = (left, top, width - right, height - bottom);
    let inner_half = ((inner_rect.2 - inner_rect.0).min(inner_rect.3 - inner_rect.1) / 2.).max(0.);
    let outer_radius: [f32; 4] =
        std::array::from_fn(|c| radii[c].clamp(0., width.min(height) / 2.));
    let inner_radius: [f32; 4] = std::array::from_fn(|c| {
        let beside = widths[(c + 3) % 4].max(widths[c]);
        (outer_radius[c] - beside).clamp(0., inner_half)
    });
    let count: [usize; 4] = std::array::from_fn(|c| steps(outer_radius[c]));
    let outer: Vec<_> = (0..4)
        .map(|c| arc(c, outer_rect, outer_radius[c], count[c], OVERLAP))
        .collect();
    let inner: Vec<_> = (0..4)
        .map(|c| arc(c, inner_rect, inner_radius[c], count[c], OVERLAP))
        .collect();
    // Where the corner changes side: the middle of its arc, or an end of it when one of its sides
    // has no width.
    let cut: Vec<usize> = (0..4)
        .map(|c| match (widths[(c + 3) % 4] > 0., widths[c] > 0.) {
            (false, true) => 0,
            (true, false) => count[c],
            _ => count[c] / 2,
        })
        .collect();
    (0..4)
        .filter(|&side| widths[side] > 0.)
        .map(|side| {
            let (from, to) = (side, (side + 1) % 4);
            let (before, after) = ((side + 3) % 4, to);
            let mut start = cut[from];
            if before > side && opaque[before] && widths[before] > 0. {
                start = start.saturating_sub(1);
            }
            let mut end = cut[to];
            if after > side && opaque[after] && widths[after] > 0. {
                end = (end + 1).min(count[to]);
            }
            let mut points: Vec<(f32, f32)> = outer[from][start..]
                .iter()
                .chain(&outer[to][..=end])
                .copied()
                .collect();
            let inside = inner[from][start..].iter().chain(&inner[to][..=end]);
            points.extend(inside.copied().collect::<Vec<_>>().into_iter().rev());
            Strip { side, points }
        })
        .collect()
}

/// What a frame knows of its last border: the box and the Theme it was tessellated for, and the
/// paths.
#[derive(Default)]
struct Entry {
    key: Option<[u32; 16]>,
    paths: Vec<(usize, Path<Pixels>)>,
}

/// The tessellated borders, one per frame of the Bar (the band, or each of its zones).
#[derive(Default)]
pub(crate) struct Cache {
    entries: [Entry; 4],
    /// How many times the polygons were computed (what the tests count).
    pub tessellations: usize,
}

impl Cache {
    /// The paths of the frame `slot` for this box, tessellated only when the box or the Theme moved.
    fn paths(
        &mut self,
        slot: usize,
        bounds: Bounds<Pixels>,
        radii: [f32; 4],
        widths: [f32; 4],
        opaque: [bool; 4],
    ) -> &[(usize, Path<Pixels>)] {
        let mut key = [0u32; 16];
        let numbers = [
            f32::from(bounds.origin.x),
            f32::from(bounds.origin.y),
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
        ]
        .into_iter()
        .chain(radii)
        .chain(widths)
        .chain(opaque.map(|opaque| if opaque { 1. } else { 0. }));
        for (slot, number) in key.iter_mut().zip(numbers) {
            *slot = number.to_bits();
        }
        let entry = &mut self.entries[slot.min(3)];
        if entry.key != Some(key) {
            let (x, y) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
            let size = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            entry.paths = strips(size, radii, widths, opaque)
                .into_iter()
                .filter_map(|strip| {
                    let mut builder = PathBuilder::fill();
                    let mut points = strip.points.iter();
                    let first = points.next()?;
                    builder.move_to(point(px(x + first.0), px(y + first.1)));
                    for (px_x, px_y) in points {
                        builder.line_to(point(px(x + px_x), px(y + px_y)));
                    }
                    builder.close();
                    Some((strip.side, builder.build().ok()?))
                })
                .collect();
            entry.key = Some(key);
            self.tessellations += 1;
        }
        &entry.paths
    }
}

/// The canvas that paints the border of the frame `slot`, laid over its border box: it sits at the
/// frame's edge, outside the padding box the children are positioned in.
pub(crate) fn frame(
    slot: usize,
    radii: [f32; 4],
    widths: [f32; 4],
    colors: [Rgba; 4],
    cache: Rc<RefCell<Cache>>,
) -> gpui::Canvas<()> {
    let opaque = colors.map(|color| color.a >= 0.999);
    gpui::canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let mut cache = cache.borrow_mut();
            for (side, path) in cache.paths(slot, bounds, radii, widths, opaque) {
                window.paint_path(path.clone(), colors[*side]);
            }
        },
    )
    .absolute()
    .top(px(-widths[0]))
    .right(px(-widths[1]))
    .bottom(px(-widths[2]))
    .left(px(-widths[3]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::px;

    fn area(points: &[(f32, f32)]) -> f32 {
        let mut sum = 0.;
        for (index, a) in points.iter().enumerate() {
            let b = points[(index + 1) % points.len()];
            sum += a.0 * b.1 - b.0 * a.1;
        }
        sum.abs() / 2.
    }

    /// The area of the ring a border makes, without the polygons overlapping: every side but the
    /// first one painted is cut where it meets the next.
    fn ring(size: (f32, f32), radii: [f32; 4], widths: [f32; 4]) -> f32 {
        strips(size, radii, widths, [false; 4])
            .iter()
            .map(|strip| area(&strip.points))
            .sum()
    }

    fn inside(point: (f32, f32), polygon: &[(f32, f32)]) -> bool {
        let mut inside = false;
        let mut previous = *polygon.last().unwrap();
        for &current in polygon {
            if (current.1 > point.1) != (previous.1 > point.1)
                && point.0
                    < (previous.0 - current.0) * (point.1 - current.1) / (previous.1 - current.1)
                        + current.0
            {
                inside = !inside;
            }
            previous = current;
        }
        inside
    }

    #[test]
    fn square_corners_cut_on_the_diagonals() {
        let strips = strips((100., 40.), [0.; 4], [4., 6., 8., 10.], [false; 4]);
        assert_eq!(strips.len(), 4);
        // Without overlap: a ring of 100 x 40 less the inner 84 x 28.
        let total: f32 = strips.iter().map(|s| area(&s.points)).sum();
        assert!((total - (100. * 40. - 84. * 28.)).abs() < 1e-3, "{total}");
        // The top side is a trapezoid from (0,0) to (100,0), and inner (90,4) .. (10,4).
        let top = &strips[0];
        assert_eq!(top.side, 0);
        let ends: Vec<_> = top
            .points
            .iter()
            .filter(|p| p.1 == 0. || p.1 == 4.)
            .collect();
        assert!(ends.contains(&&(0., 0.)) && ends.contains(&&(10., 4.)));
    }

    #[test]
    fn rounded_corners_leave_neither_hole_nor_overlap() {
        for radii in [[12.; 4], [20., 4., 0., 9.], [30., 30., 30., 30.]] {
            let size = (200., 36.);
            let widths = [3., 5., 7., 2.];
            let total = ring(size, radii, widths);
            // The ring between the outer and the inner rounded rectangles, measured by sampling.
            let mut covered = 0.;
            let step = 0.25;
            let all = strips(size, radii, widths, [false; 4]);
            let mut y = step / 2.;
            while y < size.1 {
                let mut x = step / 2.;
                while x < size.0 {
                    let hits = all.iter().filter(|s| inside((x, y), &s.points)).count();
                    assert!(hits <= 1, "overlap at {x},{y} for {radii:?}");
                    covered += hits as f32 * step * step;
                    x += step;
                }
                y += step;
            }
            assert!((covered - total).abs() < 4., "{covered} vs {total}");
            // And the ring is the one of the two rounded rectangles, whatever the cuts.
            let rounded = |w: f32, h: f32, r: [f32; 4]| {
                w * h
                    - r.iter()
                        .map(|r| r * r * (1. - std::f32::consts::FRAC_PI_4))
                        .sum::<f32>()
            };
            let outer: [f32; 4] = radii.map(|r| r.clamp(0., size.1 / 2.));
            let inner: [f32; 4] = std::array::from_fn(|c| {
                (outer[c] - widths[(c + 3) % 4].max(widths[c])).clamp(0., 13.)
            });
            let ideal = rounded(size.0, size.1, outer) - rounded(size.0 - 7., size.1 - 10., inner);
            assert!((total - ideal).abs() < 3., "{total} vs the ring {ideal}");
        }
    }

    #[test]
    fn a_side_without_width_paints_nothing_and_the_corner_goes_to_the_other() {
        let strips = strips((100., 40.), [10.; 4], [0., 4., 4., 4.], [true; 4]);
        assert_eq!(strips.iter().map(|s| s.side).collect::<Vec<_>>(), [1, 2, 3]);
        // The top corners are whole in the sides next to them: the right side starts at the top.
        let right = &strips[0];
        let top = right.points.iter().map(|p| p.1).fold(f32::MAX, f32::min);
        assert!(top.abs() < 1e-3, "{top}");
    }

    #[test]
    fn no_radius_and_oversized_radii_are_kept_in_the_box() {
        for radii in [[0.; 4], [500.; 4], [-3., 0., 50., 5.]] {
            let strips = strips((60., 20.), radii, [2.; 4], [true; 4]);
            assert_eq!(strips.len(), 4);
            for strip in &strips {
                for &(x, y) in &strip.points {
                    assert!((-1e-3..=60. + 1e-3).contains(&x), "{x} for {radii:?}");
                    assert!((-1e-3..=20. + 1e-3).contains(&y), "{y} for {radii:?}");
                }
            }
        }
        assert!(strips((0., 20.), [0.; 4], [2.; 4], [true; 4]).is_empty());
        assert!(strips((60., 20.), [4.; 4], [0.; 4], [true; 4]).is_empty());
    }

    #[test]
    fn widths_larger_than_the_box_stay_inside() {
        let strips = strips((30., 10.), [5.; 4], [8., 40., 8., 40.], [false; 4]);
        for strip in &strips {
            for &(x, y) in &strip.points {
                assert!((-1e-3..=30. + 1e-3).contains(&x) && (-1e-3..=10. + 1e-3).contains(&y));
            }
        }
    }

    #[test]
    fn the_mitre_of_a_rounded_corner_is_the_middle_of_the_arc() {
        // Equal widths and radii: the cut at the top-left corner passes through the arc's 45 degrees.
        let strips = strips((100., 50.), [10.; 4], [3.; 4], [false; 4]);
        let top = &strips[0];
        let middle = (10. - 10. * 0.5_f32.sqrt(), 10. - 10. * 0.5_f32.sqrt());
        assert!(
            top.points
                .iter()
                .any(|p| (p.0 - middle.0).abs() < 1e-3 && (p.1 - middle.1).abs() < 1e-3),
            "{:?}",
            top.points
        );
    }

    #[test]
    fn the_overlap_goes_under_a_later_opaque_side_only() {
        let size = (100., 40.);
        let none = strips(size, [0.; 4], [4.; 4], [false; 4]);
        let some = strips(size, [0.; 4], [4.; 4], [true; 4]);
        assert!(area(&some[0].points) > area(&none[0].points));
        // The last side has no later neighbor: it is the same.
        assert_eq!(some[3], none[3]);
    }

    #[test]
    fn the_cache_tessellates_once_for_an_unchanged_box() {
        let mut cache = Cache::default();
        let bounds = Bounds::new(point(px(2.), px(3.)), gpui::size(px(100.), px(30.)));
        let widths = [3., 4., 5., 6.];
        for _ in 0..5 {
            assert_eq!(cache.paths(0, bounds, [8.; 4], widths, [true; 4]).len(), 4);
        }
        assert_eq!(cache.tessellations, 1);
        let wider = Bounds::new(point(px(2.), px(3.)), gpui::size(px(101.), px(30.)));
        cache.paths(0, wider, [8.; 4], widths, [true; 4]);
        cache.paths(1, wider, [8.; 4], widths, [true; 4]);
        assert_eq!(cache.tessellations, 3);
    }

    /// A plain ground under the Bar of a capture.
    struct Ground {
        child: gpui::AnyView,
    }

    impl gpui::Render for Ground {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            use gpui::{ParentElement, Styled};
            gpui::div()
                .size_full()
                .bg(gpui::rgb(0xf1e4dc))
                .child(self.child.clone())
        }
    }

    /// The Bar with a border of four colors and four widths, drawn off screen and captured
    /// in-process: square corners, rounded ones, mixed radii, a side without width, a
    /// translucent border and one color (the border of the frame itself).
    ///
    /// ```powershell
    /// $env:LOOF_PROFILE = 'bar-border'
    /// $env:LOOF_BAR_BORDER_CAPTURES = 'C:/temp/bar-border'
    /// cargo test bar_border_captures -- --ignored
    /// ```
    #[test]
    #[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
    fn bar_border_captures() {
        use gpui::{
            AppContext, Application, Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind,
            WindowOptions,
        };
        use std::time::Duration;

        const SIZE: (f32, f32) = (640., 84.);
        let out = std::path::PathBuf::from(
            std::env::var("LOOF_BAR_BORDER_CAPTURES").expect("LOOF_BAR_BORDER_CAPTURES"),
        );
        std::fs::create_dir_all(&out).expect("output folder");
        let (_, values) = crate::theme_captures::themes()
            .into_iter()
            .find(|(id, _)| *id == "gloof")
            .expect("the gloof Theme");
        let tokens = loof_style::bar::tokens();
        let four = ["#e53935", "#43a047", "#1e88e5", "#fdd835"];
        let wide = ["4px", "8px", "12px", "16px"];
        type Case<'a> = (&'a str, [&'a str; 4], [&'a str; 4], [&'a str; 4]);
        let cases: Vec<Case> = vec![
            ("square-4-colors", wide, ["0px"; 4], four),
            ("round-4-colors", wide, ["28px"; 4], four),
            (
                "round-mixed-radii",
                ["6px"; 4],
                ["30px", "8px", "0px", "20px"],
                four,
            ),
            (
                "round-no-top",
                ["0px", "8px", "8px", "8px"],
                ["28px"; 4],
                four,
            ),
            (
                "round-translucent",
                ["8px"; 4],
                ["28px"; 4],
                ["#e5393580", "#43a04780", "#1e88e580", "#fdd83580"],
            ),
            ("round-one-color", wide, ["28px"; 4], ["#e53935"; 4]),
            ("square-one-color", wide, ["0px"; 4], ["#e53935"; 4]),
        ];
        let sides = ["top", "right", "bottom", "left"];
        let mut shots = Vec::new();
        for (name, widths, radii, colors) in cases {
            let mut values = values.clone();
            for (side, width) in sides.iter().zip(widths) {
                values.insert(format!("bar.frame.border.width.{side}"), width.to_owned());
                values.insert(format!("bar.frame.margin.{side}"), "10px".to_owned());
            }
            for (side, color) in sides.iter().zip(colors) {
                values.insert(format!("bar.frame.border.color.{side}"), color.to_owned());
            }
            for (corner, radius) in ["top-left", "top-right", "bottom-right", "bottom-left"]
                .iter()
                .zip(radii)
            {
                values.insert(format!("bar.frame.radius.{corner}"), radius.to_owned());
            }
            let style = crate::theme_captures::style(tokens, &values);
            shots.push((out.join(format!("{name}.png")), style));
        }
        let expected = shots.len();
        let icons_dir = crate::theme_captures::icons();
        let written = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let done = written.clone();
        Application::new().run(move |cx| {
            let registration = loof_gpui_kit::presentation::register().expect("presentation");
            std::mem::forget(registration);
            let mut windows = Vec::new();
            for (path, style) in shots {
                let (commands, core) = std::sync::mpsc::channel();
                std::mem::forget(core);
                let icons_dir = icons_dir.clone();
                let handle = cx
                    .open_window(
                        WindowOptions {
                            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                                gpui::point(px(0.), px(0.)),
                                gpui::size(px(1.), px(1.)),
                            ))),
                            titlebar: None,
                            focus: false,
                            show: false,
                            kind: WindowKind::PopUp,
                            is_movable: false,
                            is_resizable: false,
                            window_background: WindowBackgroundAppearance::Opaque,
                            ..Default::default()
                        },
                        |_, cx| {
                            let bar: gpui::AnyView = cx
                                .new(|cx| {
                                    let mut bar = crate::bar::Bar::new(
                                        loof_ipc::SurfaceId::new_public("bar").expect("surface"),
                                        icons_dir,
                                        commands,
                                        false,
                                    );
                                    bar.set_style(&style, true);
                                    bar.without_material();
                                    bar.configure(
                                        &serde_json::json!({
                                            "edge": "top",
                                            "start": [{ "type": "label", "options": { "text": "Field notes" } }],
                                            "center": [{ "type": "datetime", "options": {} }],
                                            "end": [{ "type": "cpu" }, { "type": "vol" }]
                                        }),
                                        true,
                                        cx,
                                    );
                                    bar
                                })
                                .into();
                            cx.new(|_| Ground { child: bar })
                        },
                    )
                    .expect("window");
                windows.push((handle, path));
            }
            cx.spawn(async move |cx| {
                for _ in 0..2 {
                    for (handle, _) in &windows {
                        let _ = handle.update(cx, |_, window, _| {
                            crate::module_flyout::capture::park(window, SIZE)
                        });
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(400))
                        .await;
                }
                for (handle, path) in &windows {
                    match loof_gpui_kit::capture::capture_to(*handle, cx, path).await {
                        Ok(()) => done.borrow_mut().push(path.clone()),
                        Err(error) => eprintln!("[capture] {}: {error}", path.display()),
                    }
                }
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
        for path in written.borrow().iter() {
            eprintln!("[capture] {}", path.display());
        }
        assert_eq!(written.borrow().len(), expected, "a capture failed");
    }
}
