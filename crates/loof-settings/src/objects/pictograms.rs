//! Pictograms of the Modules' visual enumerations (registry `widget = "visual"`): one drawing
//! per value, shown by the kit's illustrated choice grid ([`loof_gpui_kit::icon_grid`]).
//!
//! - **Artwork** (`design` of Start and of the system menu): the very glyphs of the Bar and the
//!   Dock ([`loof_style::artwork`]), in the colors of the Settings Theme;
//! - **surface, alignment, limits** of a popup: a schematic screen, its bar and its
//!   trigger, and the popup as it is placed;
//! - **anchor edge** of a Dock or a Status bar: the screen and the bar placed on that edge (the
//!   vertical edges, not yet available, are shown grayed out: [`unavailable_choices`]);
//! - **window scope, preview layout, grouping of pinned apps** of the Applications
//!   module;
//! - **counter, header and value display** of the resource modules, **overflow and
//!   chevron** of the notification area, **motion and frequency** of Gloofy: a thumbnail of what
//!   the value shows.
//!
//! The drawings are decorative: the tile's label carries the meaning, the tooltip makes it precise.

use gpui::Hsla;
use loof_gpui_kit::icon_grid::Picture;
use loof_gpui_kit::tokens::Tokens;
use loof_style::artwork::{self, ArtworkColors, Design};

/// `viewBox` of the schematic thumbnails.
const SKETCH_VIEW_BOX: &str = "0 0 48 32";
/// Display size of a thumbnail, in px.
const SKETCH: (f32, f32) = (48., 32.);
/// Display side of an Artwork glyph, in px.
const GLYPH: f32 = 30.;

/// The colors of the drawings, as `#rrggbb` (usvg reads neither `currentColor` nor `var()`).
#[derive(Clone, Debug, PartialEq)]
pub struct Ink {
    /// What the thumbnail shows that is fixed (trigger, icons, tile).
    pub ink: String,
    /// The backdrop (screen frame, bar, track of a gauge).
    pub faint: String,
    /// What the value changes (the popup, the gauge, the counter).
    pub accent: String,
    /// Brand colors of the Artwork and Gloofy glyphs.
    pub artwork: ArtworkColors,
}

/// `#rrggbb` of a token color, and its opacity.
fn hex(color: Hsla) -> (String, f32) {
    let rgb = color.to_rgb();
    let channel = |value: f32| (value.clamp(0., 1.) * 255.).round() as u8;
    (
        format!(
            "#{:02x}{:02x}{:02x}",
            channel(rgb.r),
            channel(rgb.g),
            channel(rgb.b)
        ),
        rgb.a.clamp(0., 1.),
    )
}

impl Ink {
    /// The colors of the Settings Theme: the mark follows its primary color, as the Bar and the
    /// Dock follow theirs.
    pub fn from_tokens(t: &Tokens) -> Self {
        let c = &t.colors;
        let (primary, primary_opacity) = hex(c.primary_500);
        Self {
            ink: hex(c.text_muted).0,
            faint: hex(c.text_faint).0,
            accent: hex(c.primary_400).0,
            artwork: ArtworkColors {
                primary,
                primary_opacity,
                strong: hex(c.text_strong).0,
                raised: hex(c.raised).0,
                border: hex(c.border_subtle).0,
            },
        }
    }
}

fn sketch(body: String) -> Picture {
    Picture::new(body, SKETCH_VIEW_BOX, SKETCH.0, SKETCH.1)
}

/// Screen, bar at the bottom and trigger whose left edge is at `trigger`.
fn screen(ink: &Ink, trigger: f32) -> String {
    let Ink {
        ink: i, faint: f, ..
    } = ink;
    format!(
        r#"<rect x="1.5" y="1.5" width="45" height="29" rx="3.5" fill="none" stroke="{f}" stroke-width="1.5"/><rect x="4.5" y="25" width="39" height="3" rx="1.5" fill="{f}"/><rect x="{trigger}" y="24" width="6" height="5" rx="1.5" fill="{i}"/>"#
    )
}

/// Surface of a popup: Flyout at the content's size, stable Panel, Overlay over the screen.
fn surface(value: &str, ink: &Ink) -> Option<String> {
    let a = &ink.accent;
    let popup = match value {
        "flyout" => r#"<rect x="6" y="13" width="15" height="8.5" rx="2"/>"#,
        "panel" => r#"<rect x="6" y="5" width="17" height="16.5" rx="2"/>"#,
        "overlay" => r#"<rect x="4.5" y="4.5" width="39" height="17" rx="2"/>"#,
        _ => return None,
    };
    Some(format!(r#"{}<g fill="{a}">{popup}</g>"#, screen(ink, 8.)))
}

/// Alignment of the popup on its trigger: start edge, center or end edge, marked with a
/// dotted guide.
fn alignment(value: &str, ink: &Ink) -> Option<String> {
    let (popup_x, guide) = match value {
        "start" => (21., 21.),
        "center" => (15., 24.),
        "end" => (9., 27.),
        _ => return None,
    };
    let (i, a) = (&ink.ink, &ink.accent);
    Some(format!(
        r#"{}<path d="M{guide} 5v19" fill="none" stroke="{i}" stroke-width="1" stroke-dasharray="2 2"/><rect x="{popup_x}" y="8" width="18" height="11" rx="2" fill="{a}"/>"#,
        screen(ink, 21.)
    ))
}

/// Limits of an Overlay: the whole screen, or the work area above the bar.
fn bounds(value: &str, ink: &Ink) -> Option<String> {
    let a = &ink.accent;
    let overlay = match value {
        "monitor" => {
            format!(
                r#"<rect x="4.5" y="4.5" width="39" height="23.5" rx="2" fill="{a}" opacity="0.9"/>"#
            )
        }
        "work_area" => {
            format!(r#"<rect x="4.5" y="4.5" width="39" height="18" rx="2" fill="{a}"/>"#)
        }
        _ => return None,
    };
    Some(format!("{}{overlay}", screen(ink, 21.)))
}

/// Window counter of a Dock application: numbered badge or dots.
fn window_counter(value: &str, ink: &Ink) -> Option<String> {
    let (i, a, dark) = (&ink.ink, &ink.accent, &ink.artwork.raised);
    let tile = format!(
        r#"<rect x="15" y="5" width="18" height="18" rx="5" fill="none" stroke="{i}" stroke-width="1.5"/>"#
    );
    let counter = match value {
        "number" => format!(
            r#"<circle cx="33" cy="7" r="5.5" fill="{a}"/><path d="M31.2 5.6a1.9 1.9 0 1 1 3.1 1.7L31.2 9.6h3.8" fill="none" stroke="{dark}" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/>"#
        ),
        "dots" => format!(
            r#"<g fill="{a}"><circle cx="19" cy="28" r="1.8"/><circle cx="24" cy="28" r="1.8"/><circle cx="29" cy="28" r="1.8"/></g>"#
        ),
        _ => return None,
    };
    Some(format!("{tile}{counter}"))
}

/// The subject of a resource module from the setting's id (`modules.cpu.leading` → `cpu`).
fn resource_topic(field_id: &str) -> Option<&str> {
    field_id.strip_prefix("modules.")?.split('.').next()
}

/// Header of a resource chip: its label, or the module's icon.
fn leading(field_id: &str, value: &str, ink: &Ink) -> Option<String> {
    let (f, a) = (&ink.faint, &ink.accent);
    let head = match value {
        "label" => format!(r#"<rect x="8" y="14" width="14" height="4" rx="2" fill="{a}"/>"#),
        "icon" => {
            let glyph = match resource_topic(field_id) {
                Some("vol") => artwork::volume_svg(false, a, 1.),
                Some(topic) => artwork::resource_svg(topic, a, 1.)
                    .unwrap_or_else(|| format!(r#"<circle cx="12" cy="12" r="7" fill="{a}"/>"#)),
                None => format!(r#"<circle cx="12" cy="12" r="7" fill="{a}"/>"#),
            };
            format!(r#"<g transform="translate(8 9) scale(0.5833)">{glyph}</g>"#)
        }
        _ => return None,
    };
    Some(format!(
        r#"<rect x="2" y="8" width="44" height="16" rx="8" fill="none" stroke="{f}" stroke-width="1.5"/>{head}<rect x="27" y="14.5" width="13" height="3" rx="1.5" fill="{f}"/>"#
    ))
}

/// Value display of a resource chip: percentage, circular or vertical gauge, curve.
fn value_display(value: &str, ink: &Ink) -> Option<String> {
    let (f, a) = (&ink.faint, &ink.accent);
    Some(match value {
        "percentage" => format!(
            r#"<g fill="none" stroke="{a}" stroke-width="2" stroke-linecap="round"><circle cx="19" cy="10.5" r="2.6"/><circle cx="29" cy="21.5" r="2.6"/><path d="M30 8.5 18 23.5"/></g>"#
        ),
        "radial_gauge" => {
            let circumference = 2. * std::f32::consts::PI * 9.;
            let dash = circumference * 0.64;
            format!(
                r#"<circle cx="24" cy="16" r="9" fill="none" stroke="{f}" stroke-width="3"/><circle cx="24" cy="16" r="9" fill="none" stroke="{a}" stroke-width="3" stroke-linecap="round" stroke-dasharray="{dash:.2} {circumference:.2}" transform="rotate(-90 24 16)"/>"#
            )
        }
        "vertical_gauge" => format!(
            r#"<rect x="20.5" y="4.5" width="7" height="23" rx="3.5" fill="none" stroke="{f}" stroke-width="1.5"/><rect x="22.5" y="13" width="3" height="12.5" rx="1.5" fill="{a}"/>"#
        ),
        // History curve: a faint area under an accent line.
        "graph" => format!(
            r#"<path d="M6 25V19l6-3 5 4 6-9 5 5 6-7 8 4v12z" fill="{f}" opacity="0.5"/><path d="M6 19l6-3 5 4 6-9 5 5 6-7 8 4" fill="none" stroke="{a}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#
        ),
        // No value (the Brightness Module): a faint dash where the value would be.
        "none" => format!(
            r#"<rect x="18" y="14.5" width="12" height="3" rx="1.5" fill="{f}" opacity="0.5"/>"#
        ),
        // Transfer rate: the busiest direction's arrow, then the figure.
        "rate" => format!(
            r#"<path d="M11 9v14m-4.5-4.5L11 23l4.5-4.5" fill="none" stroke="{f}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/><rect x="20" y="11" width="19" height="4" rx="2" fill="{a}"/><rect x="20" y="18" width="12" height="4" rx="2" fill="{a}"/>"#
        ),
        _ => return None,
    })
}

/// What the chip of the Weather Module shows: the weather glyph, the temperature (a figure
/// and its degree sign) or both.
fn weather_display(value: &str, ink: &Ink) -> Option<String> {
    let (f, a) = (&ink.faint, &ink.accent);
    let glyph = |x: f32| {
        format!(
            r#"<g transform="translate({x} 9) scale(0.5833)">{}</g>"#,
            artwork::weather_svg("partly", a, 1.)
        )
    };
    let figure = |x: f32| {
        format!(
            r#"<rect x="{x}" y="14" width="12" height="4" rx="2" fill="{a}"/><circle cx="{}" cy="13.2" r="1.3" fill="none" stroke="{a}" stroke-width="1.1"/>"#,
            x + 15.
        )
    };
    let content = match value {
        "icon_temperature" => format!("{}{}", glyph(8.), figure(22.)),
        "temperature" => figure(15.),
        "icon" => glyph(19.),
        _ => return None,
    };
    Some(format!(
        r#"<rect x="2" y="8" width="44" height="16" rx="8" fill="none" stroke="{f}" stroke-width="1.5"/>{content}"#
    ))
}

/// What the clock chip adds while a timer counts (`timer_chip`): the ring and the time left
/// after the clock, the ring alone, or nothing.
fn timer_chip(value: &str, ink: &Ink) -> Option<String> {
    let (i, f, a) = (&ink.ink, &ink.faint, &ink.accent);
    let clock = |x: f32, width: f32| {
        format!(r#"<rect x="{x}" y="14" width="{width}" height="4" rx="2" fill="{i}"/>"#)
    };
    // A ring three quarters left, as the chip draws it.
    let ring = |cx: f32| {
        let circumference = 2. * std::f32::consts::PI * 4.;
        let dash = circumference * 0.72;
        format!(
            r#"<circle cx="{cx}" cy="16" r="4" fill="none" stroke="{f}" stroke-width="1.6"/><circle cx="{cx}" cy="16" r="4" fill="none" stroke="{a}" stroke-width="1.6" stroke-linecap="round" stroke-dasharray="{dash:.2} {circumference:.2}" transform="rotate(-90 {cx} 16)"/>"#
        )
    };
    let content = match value {
        "remaining" => format!(
            r#"{}{}<rect x="37" y="14" width="6" height="4" rx="2" fill="{a}"/>"#,
            clock(6., 14.),
            ring(30.)
        ),
        "ring" => format!("{}{}", clock(8., 17.), ring(34.)),
        "none" => clock(17., 14.),
        _ => return None,
    };
    Some(format!(
        r#"<rect x="2" y="8" width="44" height="16" rx="8" fill="none" stroke="{f}" stroke-width="1.5"/>{content}"#
    ))
}

/// Small icons of the notification area, left edge `xs`, at height `y`.
fn tray_icons(xs: &[f32], y: f32, size: f32, color: &str) -> String {
    xs.iter()
        .map(|x| {
            format!(
                r#"<rect x="{x}" y="{y}" width="{size}" height="{size}" rx="1.3" fill="{color}"/>"#
            )
        })
        .collect()
}

/// Extended menu of the notification area: icons added in the bar, or in a Flyout.
fn overflow_mode(value: &str, ink: &Ink) -> Option<String> {
    let (i, a) = (&ink.ink, &ink.accent);
    Some(match value {
        "inline" => format!(
            r#"{}<path d="M25.5 20l2.5 2.5-2.5 2.5" fill="none" stroke="{i}" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>{}"#,
            tray_icons(&[4., 11., 18.], 20., 5., i),
            tray_icons(&[32., 39.], 20., 5., a),
        ),
        "flyout" => format!(
            r#"{}<path d="M29.5 24.5l2.5-2.5 2.5 2.5" fill="none" stroke="{i}" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/><rect x="22.5" y="3.5" width="20" height="12" rx="2" fill="none" stroke="{a}" stroke-width="1.5"/>{}"#,
            tray_icons(&[6., 13., 20.], 20., 5., i),
            tray_icons(&[26., 31., 36.], 7.5, 4., a),
        ),
        _ => return None,
    })
}

/// Small squares `side` px across at the corners `at`, in `color`.
fn squares(at: &[(f32, f32)], side: f32, color: &str) -> String {
    at.iter()
        .map(|(x, y)| {
            format!(
                r#"<rect x="{x}" y="{y}" width="{side}" height="{side}" rx="1" fill="{color}"/>"#
            )
        })
        .collect()
}

/// The frame of a systray Flyout, at `x`, `y`, `width` × `height`.
fn flyout_frame(x: f32, y: f32, width: f32, height: f32, color: &str) -> String {
    format!(
        r#"<rect x="{x}" y="{y}" width="{width}" height="{height}" rx="2" fill="none" stroke="{color}" stroke-width="1.5"/>"#
    )
}

/// Layout of the systray Flyout: a grid, a list with labels, or a single strip, above the
/// surface's tray.
fn flyout_layout(value: &str, ink: &Ink) -> Option<String> {
    let (i, a) = (&ink.ink, &ink.accent);
    let tray = tray_icons(&[20., 27., 34.], 24., 5., i);
    let flyout = match value {
        "grid" => {
            let cells: Vec<(f32, f32)> = [6., 12.]
                .iter()
                .flat_map(|&y| [18., 24., 30., 36.].map(|x| (x, y)))
                .collect();
            flyout_frame(14.5, 2.5, 29., 17., a) + &squares(&cells, 4., a)
        }
        "list" => {
            let rows = [5., 10., 15.];
            let icons: Vec<(f32, f32)> = rows.iter().map(|&y| (18., y)).collect();
            let labels: String = rows
                .iter()
                .map(|y| {
                    format!(
                        r#"<rect x="24" y="{}" width="15" height="2" rx="1" fill="{a}"/>"#,
                        y + 0.75
                    )
                })
                .collect();
            flyout_frame(14.5, 2.5, 29., 17., a) + &squares(&icons, 3.5, a) + &labels
        }
        "strip" => {
            let cells: Vec<(f32, f32)> = [12., 18., 24., 30., 36.]
                .iter()
                .map(|&x| (x, 9.5))
                .collect();
            flyout_frame(8.5, 7., 35., 9., a) + &squares(&cells, 4., a)
        }
        _ => return None,
    };
    Some(flyout + &tray)
}

/// What the systray Flyout list does when it is long: it keeps growing, or continues in a second
/// column.
fn list_overflow(value: &str, ink: &Ink) -> Option<String> {
    let a = &ink.accent;
    let tray = tray_icons(&[20., 27., 34.], 24., 5., &ink.ink);
    // One row of the list: its icon and the line of its label, `label` px long.
    let rows = |x: f32, ys: &[f32], label: f32| -> String {
        ys.iter()
            .map(|y| {
                format!(
                    r#"<rect x="{x}" y="{y}" width="3" height="3" rx="1" fill="{a}"/><rect x="{}" y="{}" width="{label}" height="2" rx="1" fill="{a}"/>"#,
                    x + 5.,
                    y + 0.5
                )
            })
            .collect()
    };
    let flyout = match value {
        "grow" => flyout_frame(14.5, 1.5, 19., 20., a) + &rows(17., &[4., 8.5, 13., 17.5], 8.),
        "columns" => {
            flyout_frame(9.5, 5.5, 29., 14., a)
                + &rows(12., &[8., 12., 16.], 7.)
                + &rows(25., &[8., 12., 16.], 7.)
        }
        _ => return None,
    };
    Some(flyout + &tray)
}

/// Orientation of the systray Flyout strip: a row, or a column.
fn strip_orientation(value: &str, ink: &Ink) -> Option<String> {
    let a = &ink.accent;
    Some(match value {
        "horizontal" => {
            let cells: Vec<(f32, f32)> = [10., 16., 22., 28., 34.]
                .iter()
                .map(|&x| (x, 14.))
                .collect();
            flyout_frame(6.5, 11.5, 35., 9., a) + &squares(&cells, 4., a)
        }
        "vertical" => {
            let cells: Vec<(f32, f32)> = [5., 11., 17., 23.].iter().map(|&y| (22., y)).collect();
            flyout_frame(19.5, 1.5, 9., 29., a) + &squares(&cells, 4., a)
        }
        _ => return None,
    })
}

/// Side of the notification area chevron.
fn chevron_position(value: &str, ink: &Ink) -> Option<String> {
    let (i, a) = (&ink.ink, &ink.accent);
    let (icons, chevron) = match value {
        "start" => (tray_icons(&[17., 25., 33.], 13., 6., i), "M12 13l-3 3 3 3"),
        "end" => (tray_icons(&[9., 17., 25.], 13., 6., i), "M36 13l3 3-3 3"),
        _ => return None,
    };
    Some(format!(
        r#"{icons}<path d="{chevron}" fill="none" stroke="{a}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#
    ))
}

/// The eyes of Gloofy (`gloof-monogram.svg`): solid eye on the left, ring on the right.
fn eyes(ink: &Ink, wink: bool) -> String {
    let ArtworkColors {
        primary, strong, ..
    } = &ink.artwork;
    let right = if wink {
        format!(
            r#"<path d="M25.4 17q3.6-3.4 7.2 0" fill="none" stroke="{strong}" stroke-width="1.9" stroke-linecap="round"/>"#
        )
    } else {
        format!(
            r#"<ellipse cx="29" cy="16" rx="3.6" ry="4.4" fill="none" stroke="{strong}" stroke-width="1.9"/>"#
        )
    };
    format!(r#"<ellipse cx="19" cy="16" rx="3.9" ry="4.8" fill="{primary}"/>{right}"#)
}

/// Gloofy motion: still, reactive (wink), playing (expressions).
fn motion(value: &str, ink: &Ink) -> Option<String> {
    let a = &ink.accent;
    Some(match value {
        "still" => eyes(ink, false),
        "reactive" => format!(
            r#"{}<path d="M36 9.5l2.5-2.5M37.5 13h3" fill="none" stroke="{a}" stroke-width="1.5" stroke-linecap="round"/>"#,
            eyes(ink, true)
        ),
        "playful" => format!(
            r#"{}<path d="M10 10q-3.5 6 0 12M38 10q3.5 6 0 12" fill="none" stroke="{a}" stroke-width="1.5" stroke-linecap="round"/>"#,
            eyes(ink, false)
        ),
        _ => return None,
    })
}

/// Expression frequency: a wave that is tighter the more often Gloofy animates.
fn frequency(value: &str, ink: &Ink) -> Option<String> {
    let periods = match value {
        "calm" => 1.,
        "normal" => 2.,
        "lively" => 4.,
        _ => return None,
    };
    const STEPS: u16 = 48;
    let points: Vec<String> = (0..=STEPS)
        .map(|step| {
            let at = f32::from(step) / f32::from(STEPS);
            let x = 6. + 36. * at;
            let y = 16. - 6. * (std::f32::consts::TAU * periods * at).sin();
            format!("{x:.2} {y:.2}")
        })
        .collect();
    let a = &ink.accent;
    Some(format!(
        r#"<path d="M{}" fill="none" stroke="{a}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
        points.join(" L")
    ))
}

/// Anchor edge of a surface: the bar of a Status bar runs along the whole edge, the capsule of a
/// Dock takes the middle of it.
fn edge(field_id: &str, value: &str, ink: &Ink) -> Option<String> {
    let (f, a) = (&ink.faint, &ink.accent);
    let dock = field_id.starts_with("dock.");
    let (x, y, w, h) = match (value, dock) {
        ("top", false) => (4.5, 4.5, 39., 4.),
        ("bottom", false) => (4.5, 23.5, 39., 4.),
        ("left", false) => (4.5, 4.5, 4., 23.),
        ("right", false) => (39.5, 4.5, 4., 23.),
        ("top", true) => (13., 4.5, 22., 5.),
        ("bottom", true) => (13., 22.5, 22., 5.),
        ("left", true) => (4.5, 8., 5., 16.),
        ("right", true) => (38.5, 8., 5., 16.),
        _ => return None,
    };
    Some(format!(
        r#"<rect x="1.5" y="1.5" width="45" height="29" rx="3.5" fill="none" stroke="{f}" stroke-width="1.5"/><rect x="{x}" y="{y}" width="{w}" height="{h}" rx="2" fill="{a}"/>"#
    ))
}

/// Window scope of the Applications module: those of all screens, or of its own screen only.
fn window_scope(value: &str, ink: &Ink) -> Option<String> {
    let (i, f, a) = (&ink.ink, &ink.faint, &ink.accent);
    let other = match value {
        "all" => a,
        "this_monitor" => f,
        _ => return None,
    };
    Some(format!(
        r#"<g fill="none" stroke="{i}" stroke-width="1.5"><rect x="1.5" y="4.5" width="20" height="15" rx="2"/><rect x="26.5" y="4.5" width="20" height="15" rx="2"/></g><path d="M8 24h7M33 24h7" stroke="{f}" stroke-width="1.5" stroke-linecap="round"/><rect x="5" y="8" width="9" height="7" rx="1" fill="{a}"/><rect x="30" y="8" width="9" height="7" rx="1" fill="{other}"/><rect x="5" y="27" width="5" height="3" rx="1" fill="{a}"/><rect x="11" y="27" width="5" height="3" rx="1" fill="{other}"/>"#
    ))
}

/// Layout of the window previews: in a list, in a row, in a column or in a grid.
fn preview_layout(value: &str, ink: &Ink) -> Option<String> {
    let a = &ink.accent;
    // A list: one row per window, an icon then its title.
    if value == "list" {
        let (i, f) = (&ink.ink, &ink.faint);
        return Some(
            [5., 13.5, 22.]
                .iter()
                .enumerate()
                .map(|(row, y)| {
                    let title = if row == 0 { a } else { f };
                    format!(
                        r#"<rect x="12" y="{y}" width="5" height="5" rx="1" fill="{i}"/><rect x="20" y="{t}" width="16" height="2.5" rx="1.25" fill="{title}"/>"#,
                        t = y + 1.25
                    )
                })
                .collect(),
        );
    }
    let tiles: &[(f32, f32, f32, f32)] = match value {
        "row" => &[
            (5., 11., 11., 8.),
            (18.5, 11., 11., 8.),
            (32., 11., 11., 8.),
        ],
        "column" => &[
            (17., 3., 14., 7.),
            (17., 12.5, 14., 7.),
            (17., 22., 14., 7.),
        ],
        "grid" => &[
            (12., 5., 11., 9.),
            (25., 5., 11., 9.),
            (12., 17., 11., 9.),
            (25., 17., 11., 9.),
        ],
        _ => return None,
    };
    Some(
        tiles
            .iter()
            .map(|(x, y, w, h)| {
                format!(r#"<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="1.5" fill="{a}"/>"#)
            })
            .collect(),
    )
}

/// Applications the list shows: pinned ones (accent) then unpinned ones, a dot under each running
/// one. An application the value leaves out is a faint outline.
fn show(value: &str, ink: &Ink) -> Option<String> {
    let (i, f, a) = (&ink.ink, &ink.faint, &ink.accent);
    // (pinned, running), in the order of a list with its pinned block first.
    const APPS: [(bool, bool); 6] = [
        (true, false),
        (true, true),
        (true, false),
        (false, true),
        (false, true),
        (false, true),
    ];
    let listed: fn(bool, bool) -> bool = match value {
        "all" => |_, _| true,
        "pinned" => |pinned, _| pinned,
        "running" => |_, running| running,
        _ => return None,
    };
    Some(
        APPS.iter()
            .enumerate()
            .map(|(index, (pinned, running))| {
                let x = 2. + index as f32 * 7. + if index >= 3 { 3. } else { 0. };
                if !listed(*pinned, *running) {
                    return format!(
                        r#"<rect x="{}" y="13.5" width="4.5" height="4.5" rx="1.2" fill="none" stroke="{f}"/>"#,
                        x + 0.5
                    );
                }
                let color = if *pinned { a } else { i };
                let dot = if *running {
                    format!(r#"<circle cx="{}" cy="21.5" r="0.9" fill="{i}"/>"#, x + 2.75)
                } else {
                    String::new()
                };
                format!(
                    r#"<rect x="{x}" y="13" width="5.5" height="5.5" rx="1.4" fill="{color}"/>{dot}"#
                )
            })
            .collect(),
    )
}

/// Grouping of the pinned applications (in color) among the open ones: first, last, or
/// in drag-and-drop order.
fn group_pinned(value: &str, ink: &Ink) -> Option<String> {
    let (i, f, a) = (&ink.ink, &ink.faint, &ink.accent);
    let (order, separator): (&[bool], Option<f32>) = match value {
        "start" => (&[true, true, true, false, false, false], Some(23.5)),
        "end" => (&[false, false, false, true, true, true], Some(23.5)),
        "ungrouped" => (&[true, false, true, true, false, false], None),
        _ => return None,
    };
    let icons: String = order
        .iter()
        .enumerate()
        .map(|(index, pinned)| {
            // One more gap at the separator's position.
            let x = 2.
                + index as f32 * 7.
                + if index >= 3 && separator.is_some() {
                    3.
                } else {
                    0.
                };
            let color = if *pinned { a } else { i };
            format!(r#"<rect x="{x}" y="13" width="5.5" height="5.5" rx="1.4" fill="{color}"/>"#)
        })
        .collect();
    let separator = separator.map_or_else(String::new, |x| {
        format!(r#"<path d="M{x} 11v9.5" stroke="{f}" stroke-width="1.2" stroke-linecap="round"/>"#)
    });
    Some(format!("{icons}{separator}"))
}

/// Values that a grid shows without offering them: a grayed-out choice, with its tooltip, which
/// says what is still missing (none is a valid registry value). The vertical edges of a Status bar
/// are not yet supported; a Dock, for its part, sits on all four edges.
pub fn unavailable_choices(
    field_id: &str,
    key: &str,
) -> &'static [(&'static str, &'static str, &'static str)] {
    const BAR: &[(&str, &str, &str)] = &[
        (
            "left",
            "Left",
            "Vertical Bars are not available yet: a Bar sits on the top or bottom edge.",
        ),
        (
            "right",
            "Right",
            "Vertical Bars are not available yet: a Bar sits on the top or bottom edge.",
        ),
    ];
    match key {
        "edge" if field_id.starts_with("bar.") => BAR,
        _ => &[],
    }
}

/// The drawing of a value `value` of the setting `field_id` (storage key `key`), or `None` when
/// no drawing represents it (the tile then keeps its label alone).
pub fn pictogram(field_id: &str, key: &str, value: &str, ink: &Ink) -> Option<Picture> {
    if key == "design" {
        let (body, view_box) = artwork::design_svg(Design::parse(value)?, &ink.artwork);
        return Some(Picture::new(body, view_box, GLYPH, GLYPH));
    }
    let body = match key {
        "edge" => edge(field_id, value, ink),
        "windows" => window_scope(value, ink),
        "preview_layout" => preview_layout(value, ink),
        "show" => show(value, ink),
        "group_pinned" => group_pinned(value, ink),
        "popup_surface" => surface(value, ink),
        "alignment" => alignment(value, ink),
        "bounds" => bounds(value, ink),
        "window_counter" => window_counter(value, ink),
        "leading" => leading(field_id, value, ink),
        "value_display" => value_display(value, ink),
        "display" => weather_display(value, ink),
        "timer_chip" => timer_chip(value, ink),
        "overflow_mode" => overflow_mode(value, ink),
        "flyout_layout" => flyout_layout(value, ink),
        "strip_orientation" => strip_orientation(value, ink),
        "list_overflow" => list_overflow(value, ink),
        "chevron_position" => chevron_position(value, ink),
        "motion" => motion(value, ink),
        "frequency" => frequency(value, ink),
        _ => None,
    }?;
    Some(sketch(body))
}

#[cfg(test)]
mod tests {
    use super::*;
    use loof_registry::Registry;

    fn key_of(param: &loof_registry::Param) -> &str {
        param
            .key
            .filter(|key| !key.is_empty())
            .unwrap_or_else(|| param.id.rsplit('.').next().unwrap_or(param.id))
    }

    #[test]
    fn every_visual_value_of_the_registry_has_a_drawing_that_rasterises() {
        let ink = Ink::from_tokens(&Tokens::fallback());
        let mut drawn = 0;
        for param in Registry.params() {
            if param.widget != Some("visual") {
                continue;
            }
            let values = param.values.expect("a visual enum lists its values");
            for value in values {
                let picture = pictogram(param.id, key_of(param), value, &ink)
                    .unwrap_or_else(|| panic!("no drawing for {} = {value}", param.id));
                let document = loof_gpui_kit::svg_image::document(
                    &picture.body,
                    &picture.view_box,
                    picture.width,
                    picture.height,
                    2.,
                );
                assert!(
                    loof_gpui_kit::svg_image::rasterize(&document).is_some(),
                    "{} = {value}: unreadable SVG {document}",
                    param.id
                );
                drawn += 1;
            }
        }
        assert!(drawn >= 50, "only {drawn} drawings");
    }

    #[test]
    fn vertical_edges_are_shown_disabled_with_their_drawing() {
        let ink = Ink::from_tokens(&Tokens::fallback());
        // A Dock rests against the four edges: real values, each with its drawing.
        for id in ["dock.edge", "dock.defaults.edge"] {
            assert!(unavailable_choices(id, "edge").is_empty());
            let values = Registry.param(id).expect("declared").values;
            for value in ["top", "bottom", "left", "right"] {
                assert!(values.unwrap_or_default().contains(&value), "{id}: {value}");
                assert!(pictogram(id, "edge", value, &ink).is_some());
            }
        }
        for id in ["bar.edge", "bar.defaults.edge"] {
            let extras = unavailable_choices(id, "edge");
            assert_eq!(
                extras.iter().map(|(value, ..)| *value).collect::<Vec<_>>(),
                ["left", "right"]
            );
            let param = Registry.param(id).expect("declared");
            for (value, _, tooltip) in extras {
                assert!(
                    !param.values.unwrap_or_default().contains(value),
                    "{id}: not a real value"
                );
                assert!(tooltip.contains("not available yet"));
                assert!(pictogram(id, "edge", value, &ink).is_some());
            }
        }
        assert_ne!(
            pictogram("dock.edge", "edge", "top", &ink),
            pictogram("bar.edge", "edge", "top", &ink),
            "a Dock capsule, a full-width Bar"
        );
        assert!(unavailable_choices("modules.system-menu.alignment", "alignment").is_empty());
    }

    #[test]
    fn the_artwork_follows_the_settings_primary_colour() {
        let mut ink = Ink::from_tokens(&Tokens::fallback());
        ink.artwork.primary = "#123456".to_owned();
        let themed = pictogram("modules.system-menu.design", "design", "gloof_power", &ink)
            .expect("drawing");
        assert!(themed.body.contains("#123456"));
        assert_eq!(themed.view_box.as_ref(), artwork::SQUARE_VIEW_BOX);
        let windows =
            pictogram("modules.start.design", "design", "windows", &ink).expect("drawing");
        assert!(windows.body.contains(artwork::WINDOWS_BLUE));
        assert!(pictogram("modules.start.design", "design", "bogus", &ink).is_none());
    }

    #[test]
    fn a_resource_icon_follows_its_module() {
        let ink = Ink::from_tokens(&Tokens::fallback());
        let cpu = pictogram("modules.cpu.leading", "leading", "icon", &ink).expect("drawing");
        let net = pictogram("modules.net.leading", "leading", "icon", &ink).expect("drawing");
        assert_ne!(cpu.body, net.body);
        assert_eq!(resource_topic("modules.vol.leading"), Some("vol"));
    }

    /// Manual diagnostic: `LOOF_PICTOGRAM_DUMP=<folder>` writes each rasterized drawing (× 3),
    /// outside any window.
    #[test]
    fn dump_pictograms_when_asked() {
        let Ok(dir) = std::env::var("LOOF_PICTOGRAM_DUMP") else {
            return;
        };
        let t = Tokens::fallback();
        let ink = Ink::from_tokens(&t);
        // Sheet: one row per setting, on the background of a resting tile.
        let (cell_w, cell_h) = (64., 48.);
        let mut cells = String::new();
        let mut row = 0.;
        for param in Registry.params() {
            if param.widget != Some("visual") {
                continue;
            }
            for (column, value) in param.values.unwrap_or_default().iter().enumerate() {
                let Some(picture) = pictogram(param.id, key_of(param), value, &ink) else {
                    continue;
                };
                let x = column as f32 * cell_w + (cell_w - picture.width) / 2.;
                let y = row * cell_h + (cell_h - picture.height) / 2.;
                cells.push_str(&format!(
                    r#"<svg x="{x}" y="{y}" width="{}" height="{}" viewBox="{}">{}</svg>"#,
                    picture.width, picture.height, picture.view_box, picture.body
                ));
            }
            row += 1.;
        }
        let (width, height) = (6. * cell_w, row * cell_h);
        let background = hex(t.colors.control_bg_rest).0;
        let body = format!(
            r#"<rect width="{width}" height="{height}" fill="{}"/><rect width="{width}" height="{height}" fill="{background}"/>{cells}"#,
            hex(t.colors.card_bg).0
        );
        let document = loof_gpui_kit::svg_image::document(
            &body,
            &format!("0 0 {width} {height}"),
            width,
            height,
            3.,
        );
        let png = loof_gpui_kit::svg_image::rasterize(&document).expect("PNG");
        std::fs::write(format!("{dir}/pictograms.png"), png).unwrap();
    }

    #[test]
    fn colours_are_plain_hex() {
        let (text, alpha) = hex(gpui::Rgba {
            r: 1.,
            g: 0.5,
            b: 0.,
            a: 1.,
        }
        .into());
        assert_eq!((text.as_str(), alpha), ("#ff8000", 1.));
    }
}
