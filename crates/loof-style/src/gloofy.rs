//! Gloofy poses, described once in `assets/shared/gloofy-expressions.json` and shared by the GPUI
//! host's Bar and the Settings previews: rest pose, expressions (keyframes setting the eyes, the
//! brow and the mark, one curve per segment) and posed monogram as SVG. An expression is named as
//! in the Brand module's `expressions` option.

use crate::easing::CubicBezier;
use serde_json::Value;
use std::time::Duration;

/// Expression data, shared with the Settings previews.
const DATA: &str = include_str!("../../../assets/shared/gloofy-expressions.json");

/// The whole mark: translation in Bar px, vertical scale around its bottom, opacity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub y: f32,
    pub scale_y: f32,
    pub opacity: f32,
}

/// An eye: ellipse (center, radii) rotated around its center, and its pupil offset from the center
/// (zero radius: no pupil).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Eye {
    pub cx: f32,
    pub cy: f32,
    pub rx: f32,
    pub ry: f32,
    pub rotate: f32,
    pub pupil_x: f32,
    pub pupil_y: f32,
    pub pupil_r: f32,
}

/// The brow: curve of width `2 × width` centered on the monogram, edges at `y`, apex `bend`
/// higher.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Brow {
    pub y: f32,
    pub bend: f32,
    pub width: f32,
    pub opacity: f32,
}

/// Monogram pose, in `gloof-monogram.svg` units except `mark.y`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub mark: Mark,
    pub left: Eye,
    pub right: Eye,
    /// Stroke of the right eye's ring.
    pub stroke: f32,
    pub brow: Brow,
}

/// Number of quantities in a pose, interpolated one by one.
const FIELDS: usize = 24;

impl Pose {
    fn values(&self) -> [f32; FIELDS] {
        let eye = |eye: &Eye| {
            [
                eye.cx,
                eye.cy,
                eye.rx,
                eye.ry,
                eye.rotate,
                eye.pupil_x,
                eye.pupil_y,
                eye.pupil_r,
            ]
        };
        let [l0, l1, l2, l3, l4, l5, l6, l7] = eye(&self.left);
        let [r0, r1, r2, r3, r4, r5, r6, r7] = eye(&self.right);
        [
            self.mark.y,
            self.mark.scale_y,
            self.mark.opacity,
            l0,
            l1,
            l2,
            l3,
            l4,
            l5,
            l6,
            l7,
            r0,
            r1,
            r2,
            r3,
            r4,
            r5,
            r6,
            r7,
            self.stroke,
            self.brow.y,
            self.brow.bend,
            self.brow.width,
            self.brow.opacity,
        ]
    }

    fn from_values(v: [f32; FIELDS]) -> Self {
        let eye = |o: usize| Eye {
            cx: v[o],
            cy: v[o + 1],
            rx: v[o + 2],
            ry: v[o + 3],
            rotate: v[o + 4],
            pupil_x: v[o + 5],
            pupil_y: v[o + 6],
            pupil_r: v[o + 7],
        };
        Self {
            mark: Mark {
                y: v[0],
                scale_y: v[1],
                opacity: v[2],
            },
            left: eye(3),
            right: eye(11),
            stroke: v[19],
            brow: Brow {
                y: v[20],
                bend: v[21],
                width: v[22],
                opacity: v[23],
            },
        }
    }

    fn lerp(&self, to: &Self, t: f32) -> Self {
        let (from, to) = (self.values(), to.values());
        Self::from_values(std::array::from_fn(|i| from[i] + (to[i] - from[i]) * t))
    }

    /// Applies the named quantities of a keyframe: `mark`, `eyes` (both eyes), `left`, `right`,
    /// `brow` and `stroke`. An unknown quantity is ignored.
    fn apply(&mut self, frame: &Value) {
        let number = |value: &Value| value.as_f64().map(|value| value as f32);
        let eye_field = |eye: &mut Eye, key: &str, value: f32| match key {
            "cx" => eye.cx = value,
            "cy" => eye.cy = value,
            "rx" => eye.rx = value,
            "ry" => eye.ry = value,
            "rotate" => eye.rotate = value,
            "pupil_x" => eye.pupil_x = value,
            "pupil_y" => eye.pupil_y = value,
            "pupil_r" => eye.pupil_r = value,
            _ => {}
        };
        let fields = |group: &str| {
            frame
                .get(group)
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .filter_map(|(key, value)| number(value).map(|value| (key.clone(), value)))
                .collect::<Vec<_>>()
        };
        for (key, value) in fields("mark") {
            match key.as_str() {
                "y" => self.mark.y = value,
                "scale_y" => self.mark.scale_y = value,
                "opacity" => self.mark.opacity = value,
                _ => {}
            }
        }
        for (key, value) in fields("eyes") {
            eye_field(&mut self.left, &key, value);
            eye_field(&mut self.right, &key, value);
        }
        for (key, value) in fields("left") {
            eye_field(&mut self.left, &key, value);
        }
        for (key, value) in fields("right") {
            eye_field(&mut self.right, &key, value);
        }
        for (key, value) in fields("brow") {
            match key.as_str() {
                "y" => self.brow.y = value,
                "bend" => self.brow.bend = value,
                "width" => self.brow.width = value,
                "opacity" => self.brow.opacity = value,
                _ => {}
            }
        }
        if let Some(stroke) = frame.get("stroke").and_then(number) {
            self.stroke = stroke;
        }
    }
}

/// Curve of a segment: known name or `[x1, y1, x2, y2]`; `ease_in_out` by default.
fn easing(value: Option<&Value>) -> CubicBezier {
    if let Some(points) = value.and_then(Value::as_array)
        && let [x1, y1, x2, y2] = points.as_slice()
    {
        let n = |value: &Value| value.as_f64().unwrap_or(0.) as f32;
        return CubicBezier(n(x1), n(y1), n(x2), n(y2));
    }
    match value.and_then(Value::as_str) {
        Some("linear") => CubicBezier(0., 0., 1., 1.),
        Some("ease") => CubicBezier::EASE,
        Some("ease_in") => CubicBezier(0.42, 0., 1., 1.),
        Some("ease_out") => CubicBezier::EASE_OUT,
        Some("pop") => CubicBezier::POP,
        _ => CubicBezier(0.42, 0., 0.58, 1.),
    }
}

/// An expression: duration and keyframes (offset, pose, curve towards the next one).
#[derive(Clone, Debug)]
pub struct Timeline {
    pub duration: Duration,
    pub frames: Vec<(f32, Pose, CubicBezier)>,
}

impl Timeline {
    pub fn sample(&self, progress: f32) -> Pose {
        let progress = progress.clamp(0., 1.);
        // Exact bounds: a curve evaluated at 0 or 1 may deviate by an epsilon.
        if let Some((at, pose, _)) = self.frames.first()
            && progress <= *at
        {
            return *pose;
        }
        if let Some((at, pose, _)) = self.frames.last()
            && progress >= *at
        {
            return *pose;
        }
        for pair in self.frames.windows(2) {
            let ((from_at, from, curve), (to_at, to, _)) = (&pair[0], &pair[1]);
            if progress <= *to_at {
                let span = (to_at - from_at).max(f32::EPSILON);
                return from.lerp(to, curve.ease((progress - from_at) / span));
            }
        }
        self.frames.last().map_or_else(rest, |(_, pose, _)| *pose)
    }
}

/// Rest pose and expressions read once from the shared data.
struct Library {
    rest: Pose,
    timelines: Vec<(String, Timeline)>,
}

fn library() -> &'static Library {
    static LIBRARY: std::sync::OnceLock<Library> = std::sync::OnceLock::new();
    LIBRARY.get_or_init(|| parse_library(DATA))
}

fn parse_library(data: &str) -> Library {
    let data: Value = serde_json::from_str(data).unwrap_or(Value::Null);
    let mut rest = Pose {
        mark: Mark {
            y: 0.,
            scale_y: 1.,
            opacity: 1.,
        },
        left: Eye {
            cx: 13.,
            cy: 14.,
            rx: 10.,
            ry: 12.,
            rotate: 0.,
            pupil_x: 0.,
            pupil_y: 0.,
            pupil_r: 0.,
        },
        right: Eye {
            cx: 48.,
            cy: 14.,
            rx: 10.,
            ry: 12.,
            rotate: 0.,
            pupil_x: 0.,
            pupil_y: 0.,
            pupil_r: 0.,
        },
        stroke: 4.,
        brow: Brow {
            y: 2.,
            bend: 6.,
            width: 28.,
            opacity: 0.,
        },
    };
    if let Some(declared) = data.get("rest") {
        rest.apply(declared);
    }
    let timelines = data
        .get("expressions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|expression| {
            let name = expression.get("name")?.as_str()?.to_owned();
            let duration = Duration::from_millis(expression.get("duration")?.as_u64()?);
            let mut pose = rest;
            let frames = expression
                .get("keyframes")?
                .as_array()?
                .iter()
                .map(|frame| {
                    if frame.get("rest").and_then(Value::as_bool) == Some(true) {
                        pose = rest;
                    }
                    pose.apply(frame);
                    let at = frame.get("at").and_then(Value::as_f64).unwrap_or(0.) as f32;
                    (at, pose, easing(frame.get("ease")))
                })
                .collect();
            Some((name, Timeline { duration, frames }))
        })
        .collect();
    Library { rest, timelines }
}

/// The expression `name`, as described in the shared data.
pub fn timeline(name: &str) -> Option<&'static Timeline> {
    library()
        .timelines
        .iter()
        .find(|(known, _)| known == name)
        .map(|(_, timeline)| timeline)
}

/// The names of the described expressions, in the data's order.
pub fn names() -> impl Iterator<Item = &'static str> {
    library().timelines.iter().map(|(name, _)| name.as_str())
}

/// Rest pose (`rest` of the shared data).
pub fn rest() -> Pose {
    library().rest
}

/// Duration of an expression in the shared data; zero if it is unknown.
pub fn duration(name: &str) -> Duration {
    timeline(name).map_or(Duration::ZERO, |timeline| timeline.duration)
}

/// Pose of the expression `name` after `elapsed`; the rest pose if it is unknown.
pub fn expression_pose(name: &str, elapsed: Duration) -> Pose {
    timeline(name).map_or_else(rest, |timeline| {
        timeline.sample(elapsed.as_secs_f32() / timeline.duration.as_secs_f32().max(0.001))
    })
}

/// The mark at rest.
pub const REST_MARK: Mark = Mark {
    y: 0.,
    scale_y: 1.,
    opacity: 1.,
};

/// Size of the mark in the Bar (`.gloofy-mark`) and vertical margin of its image, where the mark
/// can rise or squash and the brow can lift without being clipped.
pub const WIDTH: f32 = 26.;
pub const HEIGHT: f32 = 14.;
pub const BLEED: f32 = 5.;

/// Share of `strong` in the brow's tint: on the dark Gloof, `#b853ca` towards `#eceef2` gives
/// roughly the `#c887d3` of `gloof-monogram.svg`.
const BROW_TINT: f32 = 0.3;

/// `#rrggbb` as components; `None` for any other text.
fn rgb(hex: &str) -> Option<[f32; 3]> {
    let digits = hex.strip_prefix('#')?;
    if digits.len() != 6 {
        return None;
    }
    let channel = |at: usize| u8::from_str_radix(digits.get(at..at + 2)?, 16).ok();
    Some([channel(0)?, channel(2)?, channel(4)?].map(f32::from))
}

/// Brow color: a shade of the current Theme's `primary`, pulled towards `strong` (the strong text):
/// lighter on a dark Theme, darker on a light Theme. An unreadable color leaves `primary`.
pub fn brow_color(primary: &str, strong: &str) -> String {
    match (rgb(primary), rgb(strong)) {
        (Some(from), Some(to)) => {
            let [r, g, b] = std::array::from_fn::<_, 3, _>(|i| {
                (from[i] + (to[i] - from[i]) * BROW_TINT)
                    .round()
                    .clamp(0., 255.) as u8
            });
            format!("#{r:02x}{g:02x}{b:02x}")
        }
        _ => primary.to_owned(),
    }
}

/// Rounding of the SVG values: the frames of an animation are found again from one time to the next
/// in the glyph cache.
fn round(value: f32) -> f32 {
    (value * 100.).round() / 100.
}

/// Body and `viewBox` of the posed monogram (`gloof-monogram.svg`), over `WIDTH` ×
/// `HEIGHT + 2 BLEED` px. The monogram (62 × 28) is centered in the mark's box as in CSS; the whole
/// mark scales around the bottom of this box. The solid eye's pupil is a hole (mask), the ring's
/// one a solid dot. Same construction as `gloofyDocument` in Settings.
pub fn document(pose: &Pose, primary: &str, strong: &str) -> (String, String) {
    // Monogram units per px: 62 units over 26 px.
    let unit = 62. / WIDTH;
    let box_height = HEIGHT * unit;
    let box_top = 14. - box_height / 2.;
    let bottom = round(box_top + box_height);
    let bleed = BLEED * unit;
    let r = round;
    let brow = if pose.brow.opacity > 0.01 {
        let b = &pose.brow;
        let color = brow_color(primary, strong);
        format!(
            r#"<path d="M {} {} Q 31 {} {} {}" fill="none" stroke="{color}" stroke-width="4" stroke-linecap="round" opacity="{}"/>"#,
            r(31. - b.width),
            r(b.y),
            r(b.y - 2. * b.bend),
            r(31. + b.width),
            r(b.y),
            r(b.opacity.min(1.)),
        )
    } else {
        String::new()
    };
    let turn = |eye: &Eye| format!("rotate({} {} {})", r(eye.rotate), r(eye.cx), r(eye.cy));
    let (left, right) = (&pose.left, &pose.right);
    let hole = left.pupil_r > 0.05;
    let mask = if hole {
        format!(
            r#"<mask id="gloofy-pupil" maskUnits="userSpaceOnUse" x="-20" y="-30" width="102" height="90"><rect x="-20" y="-30" width="102" height="90" fill="white"/><circle cx="{}" cy="{}" r="{}" fill="black"/></mask>"#,
            r(left.cx + left.pupil_x),
            r(left.cy + left.pupil_y),
            r(left.pupil_r),
        )
    } else {
        String::new()
    };
    let dot = if right.pupil_r > 0.05 {
        format!(
            r#"<circle cx="{}" cy="{}" r="{}" fill="{strong}"/>"#,
            r(right.cx + right.pupil_x),
            r(right.cy + right.pupil_y),
            r(right.pupil_r),
        )
    } else {
        String::new()
    };
    let body = format!(
        r#"{mask}<g transform="translate(0 {}) translate(31 {bottom}) scale(1 {}) translate(-31 {})">{brow}<g transform="{}"><ellipse cx="{}" cy="{}" rx="{}" ry="{}" fill="{primary}"{}/></g><g transform="{}"><ellipse cx="{}" cy="{}" rx="{}" ry="{}" fill="none" stroke="{strong}" stroke-width="{}"/>{dot}</g></g>"#,
        r(pose.mark.y * unit),
        r(pose.mark.scale_y),
        -bottom,
        turn(left),
        r(left.cx),
        r(left.cy),
        r(left.rx.max(0.)),
        r(left.ry.max(0.)),
        if hole {
            r#" mask="url(#gloofy-pupil)""#
        } else {
            ""
        },
        turn(right),
        r(right.cx),
        r(right.cy),
        r(right.rx.max(0.)),
        r(right.ry.max(0.)),
        r(pose.stroke),
    );
    let view_box = format!("0 {} 62 {}", r(box_top - bleed), r(box_height + 2. * bleed));
    (body, view_box)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_expression_is_described_and_starts_and_ends_at_rest() {
        let rest = rest();
        assert_eq!((rest.left.cx, rest.right.cx, rest.stroke), (13., 48., 4.));
        assert!(parse_library(DATA).timelines.len() >= 8);
        for name in names() {
            let timeline = timeline(name).unwrap();
            assert!(timeline.duration > Duration::ZERO);
            let offsets: Vec<f32> = timeline.frames.iter().map(|(at, _, _)| *at).collect();
            assert_eq!(offsets.first(), Some(&0.), "{name}");
            assert_eq!(offsets.last(), Some(&1.), "{name}");
            assert!(offsets.windows(2).all(|pair| pair[0] < pair[1]));
            assert_eq!(expression_pose(name, Duration::ZERO), rest);
            assert_eq!(expression_pose(name, timeline.duration), rest);
        }
        assert_eq!(expression_pose("bogus", Duration::from_millis(100)), rest);
    }

    #[test]
    fn the_brow_is_a_shade_of_the_theme_primary() {
        // Dark Gloof: close to the original light purple.
        assert_eq!(brow_color("#b853ca", "#eceef2"), "#c882d6");
        // A light Theme: the shade darkens towards its text, it does not lighten.
        assert_eq!(brow_color("#5e81ac", "#2e3440"), "#506a8c");
        assert_eq!(brow_color("var(--x)", "#ffffff"), "var(--x)");
        let surprised = expression_pose("surprised", Duration::from_millis(500));
        let (body, _) = document(&surprised, "#5e81ac", "#eceff4");
        assert!(body.contains(&format!(r#"stroke="{}""#, brow_color("#5e81ac", "#eceff4"))));
        assert!(
            !body.contains("#c887d3"),
            "no Gloof colour in another Theme"
        );
    }
}
