use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{
    ALTERNATE, CombineRgn, CreatePolygonRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, HRGN,
    RGN_AND, RGN_OR,
};

/// Material region, expressed in physical pixels within the owning HWND's client area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassGeometry {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub radius_top_left: f32,
    pub radius_top_right: f32,
    pub radius_bottom_right: f32,
    pub radius_bottom_left: f32,
}

impl GlassGeometry {
    pub fn is_valid(self) -> bool {
        self.left.is_finite()
            && self.top.is_finite()
            && self.right.is_finite()
            && self.bottom.is_finite()
            && self.right > self.left
            && self.bottom > self.top
            && self.left.abs() <= 100_000.0
            && self.top.abs() <= 100_000.0
            && self.right.abs() <= 100_000.0
            && self.bottom.abs() <= 100_000.0
            && self.radii().into_iter().all(f32::is_finite)
            && self
                .radii()
                .into_iter()
                .all(|radius| (0.0..=10_000.0).contains(&radius))
    }

    /// The four corner radii in the order every consumer reads them: top left, top right, bottom
    /// right, bottom left. The glass shader takes them as `radii.x`, `.y`, `.z`, `.w`: its
    /// `outline` measures `p` from the center with y down (client pixels), so `p.x <= 0, p.y <= 0`
    /// reads `x` (top left), `p.x > 0, p.y <= 0` reads `y` (top right), `p.x > 0, p.y > 0` reads
    /// `z` (bottom right) and `p.x <= 0, p.y > 0` reads `w` (bottom left).
    pub fn radii(self) -> [f32; 4] {
        [
            self.radius_top_left,
            self.radius_top_right,
            self.radius_bottom_right,
            self.radius_bottom_left,
        ]
    }

    /// The four radii of [`Self::radii`] on a `width` × `height` rectangle, each bounded by half its
    /// shorter side, as the glass shader bounds them.
    pub fn corner_radii(self, width: f32, height: f32) -> [f32; 4] {
        bounded_radii(self.radii(), width, height)
    }
}

/// The edge of a capsule that rises into a hill: the one that faces away from the screen edge.
/// A bottom Dock raises its top edge, a top Dock its bottom edge, a left Dock its right edge and a
/// right Dock its left edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HillEdge {
    #[default]
    Top,
    Bottom,
    Left,
    Right,
}

impl HillEdge {
    /// What the glass shader reads as the edge that rises: 1 top, 2 bottom, 3 left, 4 right.
    pub fn code(self) -> f32 {
        match self {
            Self::Top => 1.0,
            Self::Bottom => 2.0,
            Self::Left => 3.0,
            Self::Right => 4.0,
        }
    }

    /// Does the profile run along x (the edge is a top or a bottom one)?
    pub fn horizontal(self) -> bool {
        matches!(self, Self::Top | Self::Bottom)
    }

    /// A point in the frame where this edge is the top and the profile runs along x: the frame is
    /// flipped or transposed, so it keeps distances. The shader's `hill_local` is the same turn.
    pub fn local(self, (x, y): (f32, f32)) -> (f32, f32) {
        match self {
            Self::Top => (x, y),
            Self::Bottom => (x, -y),
            Self::Left => (y, x),
            Self::Right => (y, -x),
        }
    }

    /// The point of the screen that [`Self::local`] sends to `(u, v)`.
    pub fn client(self, (u, v): (f32, f32)) -> (f32, f32) {
        match self {
            Self::Top => (u, v),
            Self::Bottom => (u, -v),
            Self::Left => (v, u),
            Self::Right => (-v, u),
        }
    }

    /// A rectangle `[left, top, right, bottom]` in that frame.
    pub fn local_rect(self, [left, top, right, bottom]: [f32; 4]) -> [f32; 4] {
        match self {
            Self::Top => [left, top, right, bottom],
            Self::Bottom => [left, -bottom, right, -top],
            Self::Left => [top, left, bottom, right],
            Self::Right => [top, -right, bottom, -left],
        }
    }

    /// The four radii `[top left, top right, bottom right, bottom left]` as that frame reads them.
    pub fn local_radii(self, [tl, tr, br, bl]: [f32; 4]) -> [f32; 4] {
        match self {
            Self::Top => [tl, tr, br, bl],
            Self::Bottom => [bl, br, tr, tl],
            Self::Left => [tl, bl, br, tr],
            Self::Right => [tr, br, bl, tl],
        }
    }

    /// `rect` grown by `rise` on the side that rises.
    pub fn raised(self, [left, top, right, bottom]: [f32; 4], rise: f32) -> [f32; 4] {
        match self {
            Self::Top => [left, top - rise, right, bottom],
            Self::Bottom => [left, top, right, bottom + rise],
            Self::Left => [left - rise, top, right, bottom],
            Self::Right => [left, top, right + rise, bottom],
        }
    }

    /// Four values given for the sides of a box in the frame of this edge (left, top, right,
    /// bottom there) as the sides of the screen they are (left, top, right, bottom).
    pub fn screen_sides(self, [left, top, right, bottom]: [f32; 4]) -> [f32; 4] {
        match self {
            Self::Top => [left, top, right, bottom],
            Self::Bottom => [left, bottom, right, top],
            Self::Left => [top, left, bottom, right],
            Self::Right => [bottom, left, top, right],
        }
    }
}

/// The liquid body of a capsule: its outline all round, and the thickness of the liquid the
/// glass looks through. Lengths in physical pixels, in the frame of the edge (see
/// [`HillEdge::local`]), measured from the corner of the resting capsule there (its left and its
/// top in that frame).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BodyShape {
    /// How far each node of the ring stands out of the resting capsule along its normal: the one
    /// source of the outline, for the glass shader and for [`Hill::outline`] alike. The nodes are
    /// evenly spaced along the perimeter of the resting capsule, clockwise in the frame of the
    /// edge from the left end of its top side; its corner radii are those of the region in that
    /// frame, each held between 0.5 px and half its short side.
    pub ring: Vec<f32>,
    /// How far the outline may reach beyond the capsule on each side of the screen (left, top,
    /// right, bottom), whole pixels: what the window of a system material and the glass add to
    /// the capsule.
    pub reach: [f32; 4],
    /// The thickness of the liquid, `grid.0` x `grid.1` cells row by row, `cell` px each, the
    /// corner of the first one at `origin`.
    pub thickness: Vec<f32>,
    pub grid: (u32, u32),
    pub origin: [f32; 2],
    pub cell: f32,
    /// What the glass makes of the thickness: the shift of what is seen per unit of its slope
    /// (px), the bend added per px of it, the light its slopes catch, and the most it shifts what
    /// is seen (px).
    pub optics: [f32; 4],
}

/// The hill of one capsule's outline: the height of the edge that rises, along it, in
/// physical pixels away from the capsule. Sampled with the geometry of the same instant. With a
/// liquid body, the whole outline instead.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hill {
    pub edge: HillEdge,
    /// Samples from one end of the capsule to the other (left to right, or top to bottom).
    pub heights: Vec<f32>,
    /// The liquid body: when there is one, it is the outline, and `heights` is not read.
    pub body: Option<BodyShape>,
}

impl Hill {
    /// Becomes a copy of `other`, keeping its own buffers: a frame allocates nothing once they are
    /// large enough.
    pub fn copy_from(&mut self, other: &Hill) {
        self.edge = other.edge;
        self.heights.clone_from(&other.heights);
        match (&mut self.body, &other.body) {
            (Some(kept), Some(next)) => {
                kept.ring.clone_from(&next.ring);
                kept.reach = next.reach;
                kept.thickness.clone_from(&next.thickness);
                kept.grid = next.grid;
                kept.origin = next.origin;
                kept.cell = next.cell;
                kept.optics = next.optics;
            }
            (kept, next) => kept.clone_from(next),
        }
    }

    /// The outline differs from the resting capsule: a hill stands somewhere, or a body is there.
    pub fn raised(&self) -> bool {
        self.body.is_some() || (!self.heights.is_empty() && self.peak() > 0.0)
    }

    /// The highest sample; with a body, the furthest it may reach beyond the capsule.
    pub fn peak(&self) -> f32 {
        if let Some(body) = &self.body {
            return body.reach.into_iter().fold(0.0, f32::max);
        }
        self.heights.iter().copied().fold(0.0, f32::max)
    }

    /// How far beyond the capsule the glass is drawn and cut, in whole pixels. A whole step of
    /// [`Self::STEP`], so that the window region follows the hill in few distinct sizes.
    pub fn rise(&self) -> i32 {
        let peak = self.peak().max(0.0);
        if peak <= 0.0 {
            return 0;
        }
        (((peak + 2.0) / Self::STEP).ceil() * Self::STEP) as i32
    }

    /// The step the rise is rounded up to, px.
    pub const STEP: f32 = 8.0;

    /// The rectangle of a capsule with its hill, or with its body.
    pub fn bounds(&self, rect: [f32; 4]) -> [f32; 4] {
        if let Some(body) = &self.body {
            let [left, top, right, bottom] = body.reach;
            return [
                rect[0] - left,
                rect[1] - top,
                rect[2] + right,
                rect[3] + bottom,
            ];
        }
        self.edge.raised(rect, self.rise() as f32)
    }

    /// The height of the hill at `u` in the frame of the edge, where the capsule spans `from` to
    /// `to`: interpolated between the samples, the nearest one beyond them.
    pub fn at(&self, u: f32, from: f32, to: f32) -> f32 {
        let Some(last) = self.heights.len().checked_sub(1) else {
            return 0.0;
        };
        if last == 0 || to <= from {
            return self.heights.first().copied().unwrap_or(0.0);
        }
        let index = ((u - from) / (to - from) * last as f32).clamp(0.0, last as f32);
        let low = (index.floor() as usize).min(last - 1);
        let t = index - low as f32;
        self.heights[low] * (1.0 - t) + self.heights[low + 1] * t
    }

    /// The outline of the capsule `rect` with these `radii` and the hill, clockwise from the end of
    /// its top left corner in the frame of the edge, as points of the screen. The corners of the edge
    /// that rises are the corners of the resting capsule lifted by the hill where they stand, as the
    /// glass shader cuts them. `out` is cleared first.
    pub fn outline(&self, rect: [f32; 4], radii: [f32; 4], out: &mut Vec<(f32, f32)>) {
        self.outline_inset(rect, radii, 0.0, out);
    }

    /// [`Self::outline`] drawn `inset` pixels inside the capsule, the hill's own edge kept that far
    /// away from it along its normal: the inner edge of a border `inset` wide.
    pub fn outline_inset(
        &self,
        rect: [f32; 4],
        radii: [f32; 4],
        inset: f32,
        out: &mut Vec<(f32, f32)>,
    ) {
        out.clear();
        if let Some(body) = &self.body {
            body_outline(self.edge, body, rect, radii, inset, out);
            return;
        }
        let [left, top, right, bottom] = self.edge.local_rect(rect);
        let width = (right - left).max(0.0);
        let height = (bottom - top).max(0.0);
        let [tl, tr, br, bl] = bounded_radii(self.edge.local_radii(radii), width, height)
            .map(|radius| (radius - inset).max(0.0));
        let (inner_left, inner_right, inner_bottom) = (left + inset, right - inset, bottom - inset);
        let mut push = |u: f32, v: f32| out.push(self.edge.client((u, v)));
        // The top edge, from the left end to the right one, as high as the hill is there; a corner
        // drops it by what the arc of the resting corner does.
        let drop = |u: f32| {
            let corner = |reach: f32, radius: f32| {
                if radius > 0.0 && reach < radius {
                    radius - (radius * radius - (radius - reach).powi(2)).max(0.0).sqrt()
                } else {
                    0.0
                }
            };
            corner(u - inner_left, tl) + corner(inner_right - u, tr)
        };
        // Inside, the edge stands `inset` away along its normal: more than that straight down where
        // the hill slopes.
        let top_at = |u: f32| {
            let slope = (self.at(u + 1.0, left, right) - self.at(u - 1.0, left, right)) * 0.5;
            top + drop(u) - self.at(u, left, right) + inset * slope.hypot(1.0)
        };
        let mut u = inner_left;
        while u < inner_right {
            push(u, top_at(u));
            // Fine in the corners, coarser along the straight part.
            let near = (u - inner_left).min(inner_right - u);
            u += if near < tl.max(tr) { 1.0 } else { 2.0 };
        }
        push(inner_right, top_at(inner_right));
        // The other three corners, flattened.
        let arc = |centre: (f32, f32), radius: f32, from: f32, push: &mut dyn FnMut(f32, f32)| {
            const SEGMENTS: usize = 10;
            for step in 0..=SEGMENTS {
                let angle = from + std::f32::consts::FRAC_PI_2 * step as f32 / SEGMENTS as f32;
                push(
                    centre.0 + radius * angle.cos(),
                    centre.1 + radius * angle.sin(),
                );
            }
        };
        // Angles run clockwise with v down: 0 is to the right, a quarter turn is down.
        if br > 0.0 {
            arc((inner_right - br, inner_bottom - br), br, 0.0, &mut push);
        } else {
            push(inner_right, inner_bottom);
        }
        if bl > 0.0 {
            arc(
                (inner_left + bl, inner_bottom - bl),
                bl,
                std::f32::consts::FRAC_PI_2,
                &mut push,
            );
        } else {
            push(inner_left, inner_bottom);
        }
    }
}

/// The ring of a liquid body as the glass shader reads it (`ring_parts`, `ring_displacement` and
/// `body_outline` in `glass_pass`), in the frame of the edge, from the corner of the resting
/// capsule: the resting box with each side moved as far as the ring moved it, and each corner an
/// arc of its resting radius between the two sides it joins.
struct Ring<'a> {
    values: &'a [f32],
    size: (f32, f32),
    /// Top left, top right, bottom right, bottom left.
    radii: [f32; 4],
    /// The lengths of the straight sides (top, right, bottom, left) and where each starts along
    /// the perimeter.
    sides: [f32; 4],
    starts: [f32; 4],
    perimeter: f32,
}

impl<'a> Ring<'a> {
    fn new(values: &'a [f32], (width, height): (f32, f32), radii: [f32; 4]) -> Self {
        let most = (0.5 * width.min(height)).max(0.5);
        let radii = radii.map(|radius| radius.clamp(0.5, most));
        let [tl, tr, br, bl] = radii;
        let sides = [
            width - tl - tr,
            height - tr - br,
            width - br - bl,
            height - bl - tl,
        ]
        .map(|side| side.max(0.0));
        // The corner that follows each side.
        let arcs = [tr, br, bl, tl].map(|radius| std::f32::consts::FRAC_PI_2 * radius);
        let mut starts = [0.0; 4];
        for side in 1..4 {
            starts[side] = starts[side - 1] + sides[side - 1] + arcs[side - 1];
        }
        Self {
            values,
            size: (width, height),
            radii,
            sides,
            starts,
            perimeter: starts[3] + sides[3] + arcs[3],
        }
    }

    /// Outward displacement of the outline at arc length `s`: linear between the nodes, closed.
    fn displacement(&self, s: f32) -> f32 {
        let count = self.values.len();
        let u = (s / self.perimeter).rem_euclid(1.0) * count as f32;
        let first = (u as usize).min(count - 1);
        let next = (first + 1) % count;
        let t = u - first as f32;
        self.values[first] * (1.0 - t) + self.values[next] * t
    }

    /// How far a side has moved where a point at `x` (top, bottom) or `y` (right, left) faces it:
    /// beyond its ends, as far as the end.
    fn top(&self, x: f32) -> f32 {
        self.displacement((x - self.radii[0]).clamp(0.0, self.sides[0]))
    }

    fn right(&self, y: f32) -> f32 {
        self.displacement(self.starts[1] + (y - self.radii[1]).clamp(0.0, self.sides[1]))
    }

    fn bottom(&self, x: f32) -> f32 {
        let along = self.size.0 - self.radii[2] - x;
        self.displacement(self.starts[2] + along.clamp(0.0, self.sides[2]))
    }

    fn left(&self, y: f32) -> f32 {
        let along = self.size.1 - self.radii[3] - y;
        self.displacement(self.starts[3] + along.clamp(0.0, self.sides[3]))
    }

    /// The point of the arc of `corner` (0 top left, then clockwise) at `angle`: 0 where it meets
    /// its vertical side, a quarter turn where it meets its horizontal one. The arc is centred on
    /// the resting centre moved with the two sides, each read where the point itself faces it,
    /// hence the few rounds.
    fn corner_point(&self, corner: usize, angle: f32) -> (f32, f32) {
        let radius = self.radii[corner];
        let (right, bottom) = (corner == 1 || corner == 2, corner >= 2);
        let centre = (
            if right { self.size.0 - radius } else { radius },
            if bottom { self.size.1 - radius } else { radius },
        );
        let (sin, cos) = angle.sin_cos();
        let (mut x, mut y) = centre;
        for _ in 0..3 {
            let beside = if right { self.right(y) } else { self.left(y) };
            let beyond = if bottom { self.bottom(x) } else { self.top(x) };
            let (out_x, out_y) = (radius * cos + beside, radius * sin + beyond);
            x = if right {
                centre.0 + out_x
            } else {
                centre.0 - out_x
            };
            y = if bottom {
                centre.1 + out_y
            } else {
                centre.1 - out_y
            };
        }
        (x, y)
    }

    /// The point of `side` (0 top, then clockwise) at `along`: x on the top and the bottom, y on
    /// the right and the left.
    fn side_point(&self, side: usize, along: f32) -> (f32, f32) {
        match side {
            0 => (along, -self.top(along)),
            1 => (self.size.0 + self.right(along), along),
            2 => (along, self.size.1 + self.bottom(along)),
            _ => (-self.left(along), along),
        }
    }

    /// Whether a point is in the quarter of the box `corner` rules: the shader reads the corner
    /// and the two sides of a point from the quarter it is in.
    fn within(&self, corner: usize, (x, y): (f32, f32)) -> bool {
        let (right, bottom) = (corner == 1 || corner == 2, corner >= 2);
        let (middle_x, middle_y) = (0.5 * self.size.0, 0.5 * self.size.1);
        (if right { x >= middle_x } else { x <= middle_x })
            && (if bottom { y >= middle_y } else { y <= middle_y })
    }

    /// The points of `side` strictly between `from` and `to` along it, a point every `step` px
    /// or so.
    fn side_into(&self, side: usize, from: f32, to: f32, step: f32, out: &mut Vec<(f32, f32)>) {
        let pieces = ((to - from).abs() / step).ceil().max(1.0) as usize;
        for index in 1..pieces {
            let along = from + (to - from) * index as f32 / pieces as f32;
            out.push(self.side_point(side, along));
        }
    }

    /// The outline, clockwise from the middle of the left side: quarter after quarter, the half
    /// of the side that leads to its corner, the corner, then the half of the side that leaves it
    /// up to its middle. A corner pushed past the middle of a side (a capsule with round ends
    /// whose long sides come in) stops there, as the shader hands over to the next quarter.
    fn outline_into(&self, out: &mut Vec<(f32, f32)>) {
        /// The longest chord of a corner, px.
        const CHORD: f32 = 2.0;
        const QUARTER: f32 = std::f32::consts::FRAC_PI_2;
        let step = (self.perimeter / self.values.len() as f32).max(1.0);
        // The top and the bottom (sides 0 and 2) run along x, the right and the left along y.
        let even = |index: usize| index.is_multiple_of(2);
        let along = |side: usize, point: (f32, f32)| if even(side) { point.0 } else { point.1 };
        let middle = |side: usize| 0.5 * if even(side) { self.size.0 } else { self.size.1 };
        for corner in 0..4 {
            // Clockwise, the top left and bottom right corners run from their vertical side to
            // their horizontal one, the other two the other way.
            let angle = |t: f32| QUARTER * if even(corner) { t } else { 1.0 - t };
            let (before, after) = ((corner + 3) % 4, corner);
            let enter = self.corner_point(corner, angle(0.0));
            if self.within(corner, enter) {
                self.side_into(before, middle(before), along(before, enter), step, out);
            }
            let segments = ((QUARTER * self.radii[corner] / CHORD).ceil() as usize).clamp(2, 24);
            for index in 0..=segments {
                let point = self.corner_point(corner, angle(index as f32 / segments as f32));
                if self.within(corner, point) {
                    out.push(point);
                }
            }
            let leave = self.corner_point(corner, angle(1.0));
            if self.within(corner, leave) {
                self.side_into(after, along(after, leave), middle(after), step, out);
            }
            out.push(self.side_point(after, middle(after)));
        }
    }
}

/// The outline of a body on the capsule `rect` with these `radii`, as points of the screen, `inset`
/// pixels inside it along the normal of the outline at each point (the inner edge of a border).
/// It is the outline the glass shader cuts, drawn from the same ring: a frame painted along
/// the nodes moved along their own normals left the glass showing past it in a corner whose two
/// sides had moved.
fn body_outline(
    edge: HillEdge,
    body: &BodyShape,
    rect: [f32; 4],
    radii: [f32; 4],
    inset: f32,
    out: &mut Vec<(f32, f32)>,
) {
    let [left, top, right, bottom] = edge.local_rect(rect);
    let size = ((right - left).max(0.0), (bottom - top).max(0.0));
    if body.ring.len() < 3 {
        return;
    }
    Ring::new(&body.ring, size, edge.local_radii(radii)).outline_into(out);
    let count = out.len();
    if inset > 0.0 {
        // The outline runs clockwise in the frame of the edge (y down): the outward normal of a
        // step (dx, dy) is (dy, -dx). Each point moves by its neighbours as they stood.
        let first = out[0];
        let mut before = out[count - 1];
        for index in 0..count {
            let here = out[index];
            let after = if index + 1 < count {
                out[index + 1]
            } else {
                first
            };
            let (dx, dy) = (after.0 - before.0, after.1 - before.1);
            let length = dx.hypot(dy).max(1e-4);
            out[index] = (here.0 - inset * dy / length, here.1 + inset * dx / length);
            before = here;
        }
    }
    for point in out.iter_mut() {
        *point = edge.client((left + point.0, top + point.1));
    }
}

/// The capsule `geometry` with its hill: the box that holds both, as the glass is drawn and cut.
pub fn raised_geometry(geometry: GlassGeometry, hill: &Hill) -> GlassGeometry {
    let [left, top, right, bottom] =
        hill.bounds([geometry.left, geometry.top, geometry.right, geometry.bottom]);
    GlassGeometry {
        left,
        top,
        right,
        bottom,
        ..geometry
    }
}

/// The window of a system material under a capsule with a hill, in whole pixels
/// `[left, top, right, bottom]` of the owner's client area: the capsule's box grown by the rise
/// of the hill, a whole step of [`Hill::STEP`], so that the window changes size in few steps.
pub fn hill_window(hill: &Hill, rect: [f32; 4]) -> [i32; 4] {
    hill.bounds(rect).map(|side| side.round() as i32)
}

/// The vertices of the region that cuts a system material along a hill: the outline of the
/// capsule `rect` with `radii` and its hill, in the pixels of the window `window` (as
/// [`hill_window`] gives it). The outline is rounded to whole pixels, the vertices that repeat or
/// lie on the line between their neighbours are dropped, and nothing leaves the window: the same
/// hill gives the same vertices, and a region is only rebuilt when they differ. `scratch` holds
/// the exact outline between calls.
pub fn region_polygon(
    hill: &Hill,
    rect: [f32; 4],
    radii: [f32; 4],
    window: [i32; 4],
    scratch: &mut Vec<(f32, f32)>,
    out: &mut Vec<(i32, i32)>,
) {
    hill.outline(rect, radii, scratch);
    out.clear();
    let (width, height) = (window[2] - window[0], window[3] - window[1]);
    for &(x, y) in scratch.iter() {
        let next = (
            (x.round() as i32 - window[0]).clamp(0, width),
            (y.round() as i32 - window[1]).clamp(0, height),
        );
        if out.last() == Some(&next) {
            continue;
        }
        // A vertex on the line between its neighbours, in the same direction, adds nothing.
        while let [.., a, b] = out[..] {
            let (ab, bn) = ((b.0 - a.0, b.1 - a.1), (next.0 - b.0, next.1 - b.1));
            if ab.0 * bn.1 - ab.1 * bn.0 == 0 && ab.0 * bn.0 + ab.1 * bn.1 > 0 {
                out.pop();
            } else {
                break;
            }
        }
        out.push(next);
    }
    if out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
}

/// A GDI region of a polygon (its last vertex joins its first): hard edges, one pixel for a pixel.
/// Returns an invalid region with fewer than three vertices, or when GDI fails.
pub fn polygon_region(points: &[(i32, i32)]) -> HRGN {
    if points.len() < 3 {
        return HRGN::default();
    }
    let points: Vec<POINT> = points.iter().map(|&(x, y)| POINT { x, y }).collect();
    // SAFETY: GDI reads the points during the call.
    unsafe { CreatePolygonRgn(&points, ALTERNATE) }
}

/// The step the polygons of a composition clip are rounded to, px: a quarter of a pixel is under
/// what an anti-aliased edge shows, and a clip is only rebuilt when a vertex moves by more.
const CLIP_QUANTUM: f32 = 0.25;

/// The polygons a composition clip cuts a visual with, in the pixels of the visual, whose
/// top left corner stands at `origin` of the owner's client area: each of `regions` as a rounded
/// capsule, the first one along `hill` when there is one. Vertices are rounded to
/// [`CLIP_QUANTUM`]; the previous contents of `out` are reused.
pub fn clip_polygons(
    regions: &[GlassGeometry],
    hill: Option<&Hill>,
    origin: (f32, f32),
    out: &mut Vec<Vec<(f32, f32)>>,
) {
    let flat = Hill {
        edge: HillEdge::Top,
        heights: vec![0.0; 2],
        body: None,
    };
    out.resize_with(regions.len(), Vec::new);
    for (index, region) in regions.iter().enumerate() {
        let hill = hill.filter(|_| index == 0).unwrap_or(&flat);
        hill.outline(
            [region.left, region.top, region.right, region.bottom],
            region.radii(),
            &mut out[index],
        );
        for point in out[index].iter_mut() {
            *point = (
                ((point.0 - origin.0) / CLIP_QUANTUM).round() * CLIP_QUANTUM,
                ((point.1 - origin.1) / CLIP_QUANTUM).round() * CLIP_QUANTUM,
            );
        }
        out[index].dedup();
    }
}

/// Bounds each radius by half the shorter side of a `width` × `height` rectangle, and by zero.
pub fn bounded_radii(radii: [f32; 4], width: f32, height: f32) -> [f32; 4] {
    let limit = (width / 2.0).min(height / 2.0).max(0.0);
    radii.map(|radius| radius.clamp(0.0, limit))
}

/// The `CreateRoundRectRgn` calls that cut a rectangle with these corner radii, in the order of
/// [`GlassGeometry::radii`], as `[left, top, right, bottom, ellipse width, ellipse height]`, each
/// with the quarter of the rectangle it keeps (`[left, top, right, bottom]`, right and bottom
/// excluded). Four equal radii take one rounded rectangle over the whole of it. Otherwise each
/// corner takes the same rounded rectangle cut with its own radius, kept in its quarter: GDI draws
/// a corner after the size of the rectangle, so only the same rectangle gives the same corner.
pub fn region_parts(
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    radii: [i32; 4],
) -> Vec<([i32; 6], Option<[i32; 4]>)> {
    let rounded = |radius: i32| [left, top, right + 1, bottom + 1, radius * 2, radius * 2];
    if radii.iter().all(|&radius| radius == radii[0]) {
        return vec![(rounded(radii[0]), None)];
    }
    let middle_x = (left + right + 1).div_euclid(2);
    let middle_y = (top + bottom + 1).div_euclid(2);
    let quarters = [
        [left, top, middle_x, middle_y],
        [middle_x, top, right + 1, middle_y],
        [middle_x, middle_y, right + 1, bottom + 1],
        [left, middle_y, middle_x, bottom + 1],
    ];
    radii
        .into_iter()
        .zip(quarters)
        .map(|(radius, quarter)| (rounded(radius), Some(quarter)))
        .collect()
}

/// A GDI region of the rectangle `left`, `top`, `right`, `bottom` (inclusive, as
/// `CreateRoundRectRgn` takes it with one more pixel) with these corner radii. Returns an invalid
/// region when GDI fails.
pub fn rounded_region(left: i32, top: i32, right: i32, bottom: i32, radii: [i32; 4]) -> HRGN {
    let parts = region_parts(left, top, right, bottom, radii);
    let piece = |(rounded, quarter): &([i32; 6], Option<[i32; 4]>)| unsafe {
        let [l, t, r, b, w, h] = *rounded;
        let piece = CreateRoundRectRgn(l, t, r, b, w, h);
        if let Some([l, t, r, b]) = *quarter
            && !piece.is_invalid()
        {
            let kept = CreateRectRgn(l, t, r, b);
            CombineRgn(Some(piece), Some(piece), Some(kept), RGN_AND);
            let _ = DeleteObject(kept.into());
        }
        piece
    };
    let region = piece(&parts[0]);
    if region.is_invalid() {
        return region;
    }
    for part in &parts[1..] {
        let next = piece(part);
        unsafe {
            CombineRgn(Some(region), Some(region), Some(next), RGN_OR);
            let _ = DeleteObject(next.into());
        }
    }
    region
}

#[cfg(test)]
mod tests {
    use super::{
        GlassGeometry, Hill, HillEdge, bounded_radii, clip_polygons, hill_window, polygon_region,
        raised_geometry, region_parts, region_polygon, rounded_region,
    };
    use windows::Win32::Graphics::Gdi::{
        CreateRoundRectRgn, DeleteObject, EqualRgn, HRGN, PtInRegion,
    };

    fn geometry(radii: [f32; 4]) -> GlassGeometry {
        GlassGeometry {
            left: 0.0,
            top: 0.0,
            right: 100.0,
            bottom: 40.0,
            radius_top_left: radii[0],
            radius_top_right: radii[1],
            radius_bottom_right: radii[2],
            radius_bottom_left: radii[3],
        }
    }

    /// The radius the glass shader's `outline` picks for a point `p` from the center, y down.
    fn shader_radius(radii: [f32; 4], p: (f32, f32), half: (f32, f32)) -> f32 {
        let radius = if p.0 > 0.0 {
            if p.1 > 0.0 { radii[2] } else { radii[1] }
        } else if p.1 > 0.0 {
            radii[3]
        } else {
            radii[0]
        };
        radius.min(half.0.min(half.1))
    }

    #[test]
    fn the_shader_reads_each_corner_where_the_array_puts_it() {
        let radii = geometry([1.0, 2.0, 3.0, 4.0]).corner_radii(100.0, 40.0);
        let half = (50.0, 20.0);
        assert_eq!(shader_radius(radii, (-40.0, -15.0), half), 1.0, "top left");
        assert_eq!(shader_radius(radii, (40.0, -15.0), half), 2.0, "top right");
        assert_eq!(
            shader_radius(radii, (40.0, 15.0), half),
            3.0,
            "bottom right"
        );
        assert_eq!(
            shader_radius(radii, (-40.0, 15.0), half),
            4.0,
            "bottom left"
        );
    }

    #[test]
    fn radii_beyond_half_the_shorter_side_are_bounded_as_the_shader_bounds_them() {
        let radii = geometry([0.0, 19.0, 35.0, 500.0]).corner_radii(100.0, 40.0);
        assert_eq!(radii, [0.0, 19.0, 20.0, 20.0]);
        // The shader bounds again what it receives: bounded radii come out of it unchanged.
        for (corner, p) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .into_iter()
            .enumerate()
        {
            assert_eq!(shader_radius(radii, p, (50.0, 20.0)), radii[corner]);
        }
        // A rectangle with no room bounds every radius to zero, never below.
        assert_eq!(bounded_radii([4.0; 4], 0.0, 10.0), [0.0; 4]);
    }

    #[test]
    fn four_equal_radii_keep_the_single_rounded_rectangle() {
        assert_eq!(
            region_parts(3, 4, 50, 30, [6; 4]),
            vec![([3, 4, 51, 31, 12, 12], None)]
        );
    }

    #[test]
    fn unequal_radii_keep_each_corner_in_its_quarter() {
        assert_eq!(
            region_parts(0, 0, 119, 59, [0, 12, 4, 20]),
            vec![
                ([0, 0, 120, 60, 0, 0], Some([0, 0, 60, 30])),
                ([0, 0, 120, 60, 24, 24], Some([60, 0, 120, 30])),
                ([0, 0, 120, 60, 8, 8], Some([60, 30, 120, 60])),
                ([0, 0, 120, 60, 40, 40], Some([0, 30, 60, 60])),
            ]
        );
    }

    /// Signed distance of a point to a rounded rectangle with a radius of its own at each corner.
    fn rounded_distance(rect: [f32; 4], radii: [f32; 4], (x, y): (f32, f32)) -> f32 {
        let centre = ((rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0);
        let half = ((rect[2] - rect[0]) / 2.0, (rect[3] - rect[1]) / 2.0);
        let (px, py) = (x - centre.0, y - centre.1);
        let radius = match (px > 0.0, py > 0.0) {
            (true, true) => radii[2],
            (true, false) => radii[1],
            (false, true) => radii[3],
            (false, false) => radii[0],
        }
        .min(half.0.min(half.1));
        let q = (px.abs() - half.0 + radius, py.abs() - half.1 + radius);
        q.0.max(q.1).min(0.0) + q.0.max(0.0).hypot(q.1.max(0.0)) - radius
    }

    #[test]
    fn each_edge_turns_into_the_frame_where_it_is_the_top_and_back() {
        let rect = [20.0, 30.0, 220.0, 90.0];
        for edge in [
            HillEdge::Top,
            HillEdge::Bottom,
            HillEdge::Left,
            HillEdge::Right,
        ] {
            let [left, top, right, bottom] = edge.local_rect(rect);
            // Turning keeps distances.
            let (a, b) = (
                edge.local((rect[0], rect[1])),
                edge.local((rect[2], rect[3])),
            );
            let (da, db) = (rect[2] - rect[0], rect[3] - rect[1]);
            assert!(
                ((b.0 - a.0).hypot(b.1 - a.1) - da.hypot(db)).abs() < 1e-3,
                "{edge:?}"
            );
            // The rising edge is the top of the frame, whichever the screen edge.
            let on_screen = edge.client((left + 5.0, top));
            match edge {
                HillEdge::Top => assert_eq!(on_screen.1, rect[1]),
                HillEdge::Bottom => assert_eq!(on_screen.1, rect[3]),
                HillEdge::Left => assert_eq!(on_screen.0, rect[0]),
                HillEdge::Right => assert_eq!(on_screen.0, rect[2]),
            }
            assert!(right > left && bottom > top);
            let there = edge.client(edge.local((33.0, 71.0)));
            assert!((there.0 - 33.0).abs() < 1e-4 && (there.1 - 71.0).abs() < 1e-4);
        }
    }

    #[test]
    fn the_corners_follow_their_edge_into_the_frame() {
        let radii = [1.0, 2.0, 3.0, 4.0];
        assert_eq!(HillEdge::Top.local_radii(radii), radii);
        // Each radius is the one of the corner that the frame puts at that place.
        for edge in [HillEdge::Bottom, HillEdge::Left, HillEdge::Right] {
            let rect = [0.0, 0.0, 100.0, 40.0];
            let local = edge.local_radii(radii);
            let frame = edge.local_rect(rect);
            let corners = [
                (frame[0], frame[1]),
                (frame[2], frame[1]),
                (frame[2], frame[3]),
                (frame[0], frame[3]),
            ];
            for (corner, radius) in corners.into_iter().zip(local) {
                let on_screen = edge.client(corner);
                let screen_corner = match (on_screen.0 > 50.0, on_screen.1 > 20.0) {
                    (false, false) => 0,
                    (true, false) => 1,
                    (true, true) => 2,
                    (false, true) => 3,
                };
                assert_eq!(radius, radii[screen_corner], "{edge:?} {corner:?}");
            }
        }
    }

    #[test]
    fn a_flat_hill_is_the_resting_outline_on_every_edge() {
        let rect = [40.0, 60.0, 240.0, 130.0];
        let radii = [10.0, 20.0, 4.0, 0.0];
        for edge in [
            HillEdge::Top,
            HillEdge::Bottom,
            HillEdge::Left,
            HillEdge::Right,
        ] {
            let hill = Hill {
                edge,
                heights: vec![0.0; 50],
                body: None,
            };
            let mut points = Vec::new();
            hill.outline(rect, radii, &mut points);
            assert!(points.len() > 20);
            for point in &points {
                assert!(
                    rounded_distance(rect, radii, *point).abs() < 0.05,
                    "{edge:?} {point:?} is {} from the capsule",
                    rounded_distance(rect, radii, *point)
                );
            }
        }
    }

    #[test]
    fn a_hill_rises_away_from_the_screen_edge_and_is_the_same_hill_on_every_edge() {
        let heights: Vec<f32> = (0..64)
            .map(|index| 30.0 * (-((index as f32 - 30.0) / 9.0).powi(2)).exp())
            .collect();
        // The same capsule seen from each edge: 200 long along the edge, 60 across.
        let cases = [
            (
                HillEdge::Top,
                [100.0, 300.0, 300.0, 360.0],
                (0.0f32, -1.0f32),
            ),
            (HillEdge::Bottom, [100.0, 40.0, 300.0, 100.0], (0.0, 1.0)),
            (HillEdge::Left, [300.0, 100.0, 360.0, 300.0], (-1.0, 0.0)),
            (HillEdge::Right, [40.0, 100.0, 100.0, 300.0], (1.0, 0.0)),
        ];
        let radii = [20.0; 4];
        let mut tallest = Vec::new();
        for (edge, rect, away) in cases {
            let hill = Hill {
                edge,
                heights: heights.clone(),
                body: None,
            };
            let mut points = Vec::new();
            hill.outline(rect, radii, &mut points);
            // How far the outline gets beyond the resting capsule, on the side that rises.
            let beyond = |point: &(f32, f32)| {
                let (cx, cy) = ((rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0);
                let to_face = (rect[2] - rect[0]) / 2.0 * away.0.abs()
                    + (rect[3] - rect[1]) / 2.0 * away.1.abs();
                (point.0 - cx) * away.0 + (point.1 - cy) * away.1 - to_face
            };
            let best = points.iter().map(beyond).fold(f32::MIN, f32::max);
            assert!(
                (best - 30.0).abs() < 0.2,
                "{edge:?}: the hill is {best} high"
            );
            tallest.push(best);
            // Nothing of the outline goes beyond the capsule on the other sides.
            let box_out = |point: &(f32, f32)| {
                let outside = hill.bounds(rect);
                point.0 >= outside[0] - 0.01
                    && point.0 <= outside[2] + 0.01
                    && point.1 >= outside[1] - 0.01
                    && point.1 <= outside[3] + 0.01
            };
            assert!(points.iter().all(box_out), "{edge:?} leaves its bounds");
            // The bounds hold the hill and grow on the rising side only.
            let bounds = hill.bounds(rect);
            assert!(hill.rise() as f32 >= 30.0 && hill.rise() as f32 <= 40.0);
            let grown = [
                rect[0] - bounds[0],
                rect[1] - bounds[1],
                bounds[2] - rect[2],
                bounds[3] - rect[3],
            ];
            for (side, growth) in grown.into_iter().enumerate() {
                let rises = matches!(
                    (edge, side),
                    (HillEdge::Left, 0)
                        | (HillEdge::Top, 1)
                        | (HillEdge::Right, 2)
                        | (HillEdge::Bottom, 3)
                );
                assert_eq!(growth > 0.0, rises, "{edge:?} side {side}");
            }
        }
    }

    #[test]
    fn the_inner_outline_stands_a_border_inside_the_outer_one_whatever_the_slope() {
        let heights: Vec<f32> = (0..80)
            .map(|index| 24.0 * (-((index as f32 - 40.0) / 12.0).powi(2)).exp())
            .collect();
        for edge in [
            HillEdge::Top,
            HillEdge::Bottom,
            HillEdge::Left,
            HillEdge::Right,
        ] {
            let hill = Hill {
                edge,
                heights: heights.clone(),
                body: None,
            };
            let rect = match edge {
                HillEdge::Top => [100.0, 300.0, 400.0, 360.0],
                HillEdge::Bottom => [100.0, 40.0, 400.0, 100.0],
                HillEdge::Left => [300.0, 100.0, 360.0, 400.0],
                HillEdge::Right => [40.0, 100.0, 100.0, 400.0],
            };
            let (mut outer, mut inner) = (Vec::new(), Vec::new());
            hill.outline(rect, [14.0; 4], &mut outer);
            hill.outline_inset(rect, [14.0; 4], 2.0, &mut inner);
            // Each inner point is about 2 px from the outer outline.
            let near = |p: &(f32, f32)| {
                outer
                    .windows(2)
                    .map(|seg| {
                        let (a, b) = (seg[0], seg[1]);
                        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                        let len2 = (dx * dx + dy * dy).max(1e-6);
                        let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0);
                        (p.0 - (a.0 + t * dx)).hypot(p.1 - (a.1 + t * dy))
                    })
                    .fold(f32::MAX, f32::min)
            };
            let low = inner.iter().map(near).fold(f32::MAX, f32::min);
            let high = inner.iter().map(near).fold(0.0, f32::max);
            assert!(low > 1.2, "{edge:?}: {low}");
            assert!(high < 3.0, "{edge:?}: {high}");
        }
    }

    #[test]
    fn the_rise_is_rounded_up_in_steps_and_zero_when_flat() {
        let flat = Hill {
            edge: HillEdge::Top,
            heights: vec![0.0; 8],
            body: None,
        };
        assert_eq!(flat.rise(), 0);
        let low = Hill {
            edge: HillEdge::Top,
            heights: vec![0.0, 3.0, 0.0],
            body: None,
        };
        assert_eq!(low.rise(), 8);
        let high = Hill {
            edge: HillEdge::Top,
            heights: vec![0.0, 6.5, 0.0],
            body: None,
        };
        assert_eq!(high.rise(), 16);
    }

    fn region(parts: [i32; 6]) -> HRGN {
        unsafe { CreateRoundRectRgn(parts[0], parts[1], parts[2], parts[3], parts[4], parts[5]) }
    }

    #[test]
    fn four_equal_radii_cut_the_same_region_as_before() {
        let after = rounded_region(3, 4, 50, 30, [6; 4]);
        // Before: one `CreateRoundRectRgn` with the radius of every corner.
        let before = region([3, 4, 51, 31, 12, 12]);
        assert!(unsafe { EqualRgn(after, before) }.as_bool());
        unsafe {
            let _ = DeleteObject(after.into());
            let _ = DeleteObject(before.into());
        }
    }

    #[test]
    fn unequal_radii_round_each_corner_of_the_region_by_its_own() {
        // Top left square, top right 12, bottom right 4, bottom left 20.
        let radii = [0, 12, 4, 20];
        let cut = rounded_region(0, 0, 119, 59, radii);
        assert!(!cut.is_invalid());
        // Each quarter of the shape is, pixel for pixel, the single rounded rectangle cut with the
        // radius of its corner; nothing leaks around the rectangle.
        let whole = radii.map(|radius| region([0, 0, 120, 60, radius * 2, radius * 2]));
        for y in -2..62 {
            for x in -2..122 {
                let corner = match (x >= 60, y >= 30) {
                    (false, false) => 0,
                    (true, false) => 1,
                    (true, true) => 2,
                    (false, true) => 3,
                };
                assert_eq!(
                    unsafe { PtInRegion(cut, x, y) }.as_bool(),
                    unsafe { PtInRegion(whole[corner], x, y) }.as_bool(),
                    "{x}, {y}"
                );
            }
        }
        let inside = |x, y| unsafe { PtInRegion(cut, x, y) }.as_bool();
        assert!(inside(0, 0), "a square corner keeps its pixel");
        assert!(!inside(118, 0), "a radius of 12 cuts the top right pixel");
        assert!(
            !inside(118, 58),
            "a radius of 4 cuts the bottom right pixel"
        );
        assert!(!inside(3, 55), "a radius of 20 cuts the bottom left pixel");
        assert!(inside(118, 30) && inside(0, 30) && inside(60, 0) && inside(60, 58));
        unsafe {
            let _ = DeleteObject(cut.into());
            for part in whole {
                let _ = DeleteObject(part.into());
            }
        }
    }

    // The region that cuts a system material along a hill.

    fn edges() -> [HillEdge; 4] {
        [
            HillEdge::Top,
            HillEdge::Bottom,
            HillEdge::Left,
            HillEdge::Right,
        ]
    }

    /// The capsule of 160 x 46 (or turned) at the same place for each edge.
    fn capsule(edge: HillEdge) -> [f32; 4] {
        if edge.horizontal() {
            [100.0, 200.0, 260.0, 246.0]
        } else {
            [200.0, 100.0, 246.0, 260.0]
        }
    }

    /// The distance the glass shader cuts a liquid body at (`body_outline` in `glass_pass`, without
    /// the slope that only scales it), written as the shader has it: `at` in the frame of the
    /// edge from the corner of the resting capsule, negative inside.
    fn glass_distance(
        ring: &[f32],
        (width, height): (f32, f32),
        radii: [f32; 4],
        at: (f32, f32),
    ) -> f32 {
        const QUARTER: f32 = std::f32::consts::FRAC_PI_2;
        let r = radii.map(|radius| radius.clamp(0.5, (0.5 * width.min(height)).max(0.5)));
        let sides = [
            width - r[0] - r[1],
            height - r[1] - r[2],
            width - r[2] - r[3],
            height - r[3] - r[0],
        ]
        .map(|side| side.max(0.0));
        let start_right = sides[0] + QUARTER * r[1];
        let start_bottom = start_right + sides[1] + QUARTER * r[2];
        let start_left = start_bottom + sides[2] + QUARTER * r[3];
        let perimeter = start_left + sides[3] + QUARTER * r[0];
        let displacement = |s: f32| {
            let count = ring.len() as f32;
            let u = (s / perimeter).rem_euclid(1.0) * count;
            let first = u.floor().min(count - 1.0);
            let next = if first + 1.0 >= count {
                0.0
            } else {
                first + 1.0
            };
            ring[first as usize] + (ring[next as usize] - ring[first as usize]) * (u - first)
        };
        let p = (at.0 - 0.5 * width, at.1 - 0.5 * height);
        let radius = match (p.0 > 0.0, p.1 > 0.0) {
            (true, true) => r[2],
            (true, false) => r[1],
            (false, true) => r[3],
            (false, false) => r[0],
        };
        let q = (
            p.0.abs() - 0.5 * width + radius,
            p.1.abs() - 0.5 * height + radius,
        );
        let across = if p.0 > 0.0 {
            start_right + (at.1 - r[1]).clamp(0.0, sides[1])
        } else {
            start_left + (height - r[3] - at.1).clamp(0.0, sides[3])
        };
        let along = if p.1 > 0.0 {
            start_bottom + (width - r[2] - at.0).clamp(0.0, sides[2])
        } else {
            (at.0 - r[0]).clamp(0.0, sides[0])
        };
        let moved = (q.0 - displacement(across), q.1 - displacement(along));
        moved.0.max(0.0).hypot(moved.1.max(0.0)) + moved.0.max(moved.1).min(0.0) - radius
    }

    /// A ring of `count` nodes that waves in and out by up to `swing` px around `mean`.
    fn waving_ring(count: usize, mean: f32, swing: f32) -> Vec<f32> {
        (0..count)
            .map(|node| {
                let turn = std::f32::consts::TAU * node as f32 / count as f32;
                mean + swing * (0.6 * (2.0 * turn + 0.7).sin() + 0.4 * (5.0 * turn).cos())
            })
            .collect()
    }

    /// A liquid body is the whole outline, and it is the outline the glass cuts: on
    /// every edge, whatever the corners and wherever the ring stands in or out, every point of it
    /// lies on the shader's outline, no two of them far apart; the inset goes inwards by as much;
    /// the box grows by its reach; and a copy keeps its buffers.
    #[test]
    fn a_body_is_the_outline_the_glass_cuts_on_every_edge() {
        use super::BodyShape;
        let rect = [100.0, 50.0, 300.0, 90.0];
        let radii = [12.0, 6.0, 20.0, 0.0];
        for edge in edges() {
            let [left, top, right, bottom] = edge.local_rect(rect);
            let size = (right - left, bottom - top);
            let local_radii = edge.local_radii(radii);
            for (mean, swing) in [(0.0, 0.0), (5.0, 0.0), (-3.0, 0.0), (0.0, 4.0), (2.0, 3.0)] {
                let ring = waving_ring(120, mean, swing);
                let hill = Hill {
                    edge,
                    heights: Vec::new(),
                    body: Some(BodyShape {
                        ring: ring.clone(),
                        reach: edge.screen_sides([0.0, 8.0, 0.0, 0.0]),
                        ..BodyShape::default()
                    }),
                };
                assert!(hill.raised());
                let distance = |point: (f32, f32)| {
                    let (x, y) = edge.local(point);
                    glass_distance(&ring, size, local_radii, (x - left, y - top))
                };
                // The shader reads a point from the quarter of the box it is in, and the round
                // end of this capsule, pushed past the middle of its side, makes the outline
                // jump there: on the middle itself, a point is on the outline of either quarter.
                let off_glass = |point: (f32, f32)| {
                    [
                        (0.0, 0.0),
                        (0.01, 0.0),
                        (-0.01, 0.0),
                        (0.0, 0.01),
                        (0.0, -0.01),
                    ]
                    .into_iter()
                    .map(|(dx, dy)| distance((point.0 + dx, point.1 + dy)).abs())
                    .fold(f32::MAX, f32::min)
                };
                let mut out = Vec::new();
                hill.outline(rect, radii, &mut out);
                assert!(out.len() > 16, "{edge:?}: {} points", out.len());
                for (index, &point) in out.iter().enumerate() {
                    let off = off_glass(point);
                    assert!(
                        off < 0.05,
                        "{edge:?} ring {mean} +- {swing}: {point:?} is {off} px off the glass"
                    );
                    let next = out[(index + 1) % out.len()];
                    let gap = (next.0 - point.0).hypot(next.1 - point.1);
                    assert!(gap < 6.0, "{edge:?}: {gap} px between two points");
                }
                // Inset by 2 px, every point stands 2 px inside the glass; next to the corner
                // that is sharper than the inset, a point of one side comes nearer the other.
                let mut inner = Vec::new();
                hill.outline_inset(rect, radii, 2.0, &mut inner);
                assert_eq!(inner.len(), out.len());
                for &point in &inner {
                    let off = distance(point);
                    let sharp = (point.0 - rect[0]).hypot(point.1 - rect[3]) < 12.0;
                    let nearest = if sharp { -0.3 } else { -1.65 };
                    assert!(
                        (-2.35..=nearest).contains(&off),
                        "{edge:?} ring {mean} +- {swing}: {off} at {point:?}"
                    );
                }
                // The box grows by the reach on the rising side only.
                assert_eq!(hill.bounds(rect), edge.raised(rect, 8.0), "{edge:?}");
            }
        }
        // A copy reuses the buffers it has.
        let source = Hill {
            edge: HillEdge::Top,
            heights: vec![1.0; 4],
            body: Some(BodyShape {
                ring: vec![1.0; 64],
                thickness: vec![2.0; 64],
                ..BodyShape::default()
            }),
        };
        let mut kept = source.clone();
        let buffer = kept.body.as_ref().unwrap().thickness.as_ptr();
        kept.copy_from(&source);
        assert_eq!(kept, source);
        assert_eq!(kept.body.as_ref().unwrap().thickness.as_ptr(), buffer);
    }

    /// Where two sides have both moved out, the glass carries their corner out with each of them:
    /// the tip of the corner stands sqrt(2) times as far out as either side, where nodes
    /// moved along their own normals put it only as far, and left the glass showing past the frame.
    #[test]
    fn a_corner_goes_out_with_both_its_sides() {
        use super::BodyShape;
        let (rect, radius, swell) = ([0.0, 0.0, 240.0, 160.0], 14.0, 6.0);
        let hill = Hill {
            edge: HillEdge::Top,
            heights: Vec::new(),
            body: Some(BodyShape {
                ring: vec![swell; 96],
                ..BodyShape::default()
            }),
        };
        let mut out = Vec::new();
        hill.outline(rect, [radius; 4], &mut out);
        // From the resting centre of the top left corner, the furthest point up and to the left.
        let tip = out
            .iter()
            .filter(|point| point.0 < radius && point.1 < radius)
            .map(|point| (radius - point.0).hypot(radius - point.1))
            .fold(0.0, f32::max);
        let glass = radius + swell * std::f32::consts::SQRT_2;
        assert!(
            (tip - glass).abs() < 0.05,
            "tip {tip} px, the glass {glass} px"
        );
        // The sides themselves stand as far out as the ring says.
        let (left, top) = out.iter().fold((f32::MAX, f32::MAX), |(left, top), point| {
            (left.min(point.0), top.min(point.1))
        });
        assert!(
            (left + swell).abs() < 1e-3 && (top + swell).abs() < 1e-3,
            "{left}, {top}"
        );
    }

    fn bump(edge: HillEdge, peak: f32) -> Hill {
        Hill {
            edge,
            heights: (0..64)
                .map(|index| peak * (-((index as f32 - 28.0) / 8.0).powi(2)).exp())
                .collect(),
            body: None,
        }
    }

    /// Even-odd test of a point against a polygon.
    fn inside(points: &[(f32, f32)], (x, y): (f32, f32)) -> bool {
        let mut inside = false;
        for (index, a) in points.iter().enumerate() {
            let b = points[(index + 1) % points.len()];
            if (a.1 > y) != (b.1 > y) && x < a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0) {
                inside = !inside;
            }
        }
        inside
    }

    /// Distance of a point to a closed polyline.
    fn distance(points: &[(f32, f32)], p: (f32, f32)) -> f32 {
        (0..points.len())
            .map(|index| {
                let (a, b) = (points[index], points[(index + 1) % points.len()]);
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let len2 = (dx * dx + dy * dy).max(1e-6);
                let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0);
                (p.0 - (a.0 + t * dx)).hypot(p.1 - (a.1 + t * dy))
            })
            .fold(f32::MAX, f32::min)
    }

    /// The region of `hill` as the system material window gets it, with the window it is cut in.
    fn hill_cut(hill: &Hill, rect: [f32; 4], radii: [f32; 4]) -> (HRGN, [i32; 4], Vec<(i32, i32)>) {
        let window = hill_window(hill, rect);
        let (mut scratch, mut polygon) = (Vec::new(), Vec::new());
        region_polygon(hill, rect, radii, window, &mut scratch, &mut polygon);
        (polygon_region(&polygon), window, polygon)
    }

    #[test]
    fn a_flat_hill_cuts_the_window_of_the_capsule_as_the_rounded_region_does() {
        let radii = [14.0, 20.0, 6.0, 0.0];
        for edge in edges() {
            let rect = capsule(edge);
            let (cut, window, _) = hill_cut(
                &Hill {
                    edge,
                    heights: vec![0.0; 40],
                    body: None,
                },
                rect,
                radii,
            );
            // No rise: the window is the capsule's own box.
            assert_eq!(window, rect.map(|side| side as i32), "{edge:?}");
            let (width, height) = (window[2] - window[0], window[3] - window[1]);
            let rounded = rounded_region(
                0,
                0,
                width,
                height,
                bounded_radii(radii, width as f32, height as f32)
                    .map(|radius| radius.round() as i32),
            );
            let (mut differ, mut far) = (0, 0.0f32);
            for y in -1..=height {
                for x in -1..=width {
                    let (a, b) = (
                        unsafe { PtInRegion(cut, x, y) }.as_bool(),
                        unsafe { PtInRegion(rounded, x, y) }.as_bool(),
                    );
                    if a != b {
                        differ += 1;
                        // Wherever they differ, it is on the edge of the capsule.
                        let p = (x as f32 + 0.5 + rect[0], y as f32 + 0.5 + rect[1]);
                        far = far.max(rounded_distance(rect, radii, p).abs());
                    }
                }
            }
            // The corners of a polygon are flattened arcs: a pixel here and there, never a pixel
            // in from the edge.
            assert!(differ < 40, "{edge:?}: {differ} pixels differ");
            assert!(far < 1.0, "{edge:?}: a pixel {far} from the edge differs");
            unsafe {
                let _ = DeleteObject(cut.into());
                let _ = DeleteObject(rounded.into());
            }
        }
    }

    #[test]
    fn the_region_follows_the_hill_within_a_pixel_on_every_edge() {
        let radii = [12.0; 4];
        for edge in edges() {
            let (hill, rect) = (bump(edge, 22.0), capsule(edge));
            let (cut, window, polygon) = hill_cut(&hill, rect, radii);
            // The window reaches the hill: a whole step above its peak, nothing more.
            let grown = hill.bounds(rect);
            assert_eq!(window, grown.map(|side| side as i32));
            assert_eq!(hill.rise(), 24);
            let mut outline = Vec::new();
            hill.outline(rect, radii, &mut outline);
            let (mut inside_count, mut peak) = (0, 0);
            for y in 0..(window[3] - window[1]) {
                for x in 0..(window[2] - window[0]) {
                    let in_region = unsafe { PtInRegion(cut, x, y) }.as_bool();
                    let centre = (
                        x as f32 + 0.5 + window[0] as f32,
                        y as f32 + 0.5 + window[1] as f32,
                    );
                    // A pixel is where the exact outline puts it, unless the outline runs within a
                    // pixel of it.
                    if distance(&outline, centre) > 1.0 {
                        assert_eq!(in_region, inside(&outline, centre), "{edge:?} {x},{y}");
                    }
                    if in_region {
                        inside_count += 1;
                        // How far the region gets beyond the resting capsule, away from the screen edge.
                        let beyond = match edge {
                            HillEdge::Top => rect[1] - centre.1,
                            HillEdge::Bottom => centre.1 - rect[3],
                            HillEdge::Left => rect[0] - centre.0,
                            HillEdge::Right => centre.0 - rect[2],
                        };
                        peak = peak.max(beyond.ceil() as i32);
                    }
                }
            }
            assert!(inside_count > 1000, "{edge:?}");
            // The peak of the hill (22 px) is in the region, to the pixel.
            assert!(
                (21..=23).contains(&peak),
                "{edge:?}: the region rises {peak} px"
            );
            assert!(polygon.len() > 20);
            unsafe {
                let _ = DeleteObject(cut.into());
            }
        }
    }

    #[test]
    fn the_polygon_of_one_hill_is_always_the_same_and_has_no_idle_vertex() {
        for edge in edges() {
            let (hill, rect) = (bump(edge, 18.0), capsule(edge));
            let window = hill_window(&hill, rect);
            let (mut scratch, mut a, mut b) = (Vec::new(), Vec::new(), Vec::new());
            region_polygon(&hill, rect, [12.0; 4], window, &mut scratch, &mut a);
            region_polygon(&hill, rect, [12.0; 4], window, &mut scratch, &mut b);
            assert_eq!(a, b, "{edge:?}");
            // No vertex twice in a row, all in the window.
            let (width, height) = (window[2] - window[0], window[3] - window[1]);
            for index in 0..a.len() {
                let (p, q) = (a[index], a[(index + 1) % a.len()]);
                assert_ne!(p, q, "{edge:?}");
                assert!((0..=width).contains(&p.0) && (0..=height).contains(&p.1));
            }
            // A straight edge takes two vertices, not one every two pixels.
            assert!(a.len() < 400, "{edge:?}: {} vertices", a.len());
        }
    }

    #[test]
    fn the_window_of_a_hill_changes_size_in_few_steps() {
        let rect = capsule(HillEdge::Top);
        let mut windows = std::collections::BTreeSet::new();
        for step in 1..=200 {
            windows.insert(hill_window(&bump(HillEdge::Top, step as f32 * 0.2), rect));
        }
        // 0.2 to 40 px of hill: 6 sizes of window (8 to 48), not 200.
        assert!(windows.len() <= 6, "{} sizes", windows.len());
        // The capsule itself keeps its bottom, whatever the rise.
        assert!(windows.iter().all(|window| window[3] == rect[3] as i32));
    }

    #[test]
    fn the_clip_follows_the_hill_of_the_first_capsule_and_keeps_the_others_rounded() {
        let geometry = |left: f32| GlassGeometry {
            left,
            top: 300.0,
            right: left + 120.0,
            bottom: 346.0,
            radius_top_left: 14.0,
            radius_top_right: 14.0,
            radius_bottom_right: 14.0,
            radius_bottom_left: 14.0,
        };
        let regions = [geometry(100.0), geometry(400.0)];
        let hill = bump(HillEdge::Top, 20.0);
        let raised = raised_geometry(regions[0], &hill);
        assert_eq!(raised.top, 300.0 - hill.rise() as f32);
        assert_eq!((raised.left, raised.bottom), (100.0, 346.0));
        let mut polygons = Vec::new();
        clip_polygons(
            &regions,
            Some(&hill),
            (raised.left, raised.top),
            &mut polygons,
        );
        assert_eq!(polygons.len(), 2);
        // Every vertex on the quarter-pixel grid of the visual.
        for point in polygons.iter().flatten() {
            for value in [point.0, point.1] {
                assert!(
                    (value * 4.0 - (value * 4.0).round()).abs() < 1e-4,
                    "{value}"
                );
            }
        }
        let span = |polygon: &Vec<(f32, f32)>| {
            polygon.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| {
                (lo.min(p.1), hi.max(p.1))
            })
        };
        // The first reaches the hill (20 px over the 46 of the capsule, the visual's top is 24
        // above); the second is the resting capsule.
        let (low, high) = span(&polygons[0]);
        assert!((high - low - 66.0).abs() < 0.6, "{}", high - low);
        assert!((span(&polygons[1]).1 - span(&polygons[1]).0 - 46.0).abs() < 0.3);
        // Without a hill every capsule is its own rounded rectangle.
        clip_polygons(&regions, None, (100.0, 300.0), &mut polygons);
        assert!((span(&polygons[0]).1 - span(&polygons[0]).0 - 46.0).abs() < 0.3);
    }

    /// With `LOOF_HILL_REGION_OUT=<folder>`: the region of each edge as GDI makes it, at 4x, with
    /// the exact outline over it.
    #[test]
    fn the_region_of_each_edge_is_drawn_when_asked() {
        let Some(folder) = std::env::var_os("LOOF_HILL_REGION_OUT") else {
            return;
        };
        let folder = std::path::PathBuf::from(folder);
        std::fs::create_dir_all(&folder).expect("output folder");
        const ZOOM: i32 = 4;
        for edge in edges() {
            let (hill, rect) = (bump(edge, 22.0), capsule(edge));
            let (cut, window, _) = hill_cut(&hill, rect, [12.0; 4]);
            let (width, height) = (window[2] - window[0], window[3] - window[1]);
            let (image_width, image_height) = ((width * ZOOM) as usize, (height * ZOOM) as usize);
            let mut rgba = vec![255u8; image_width * image_height * 4];
            for y in 0..image_height {
                for x in 0..image_width {
                    let inside_region =
                        unsafe { PtInRegion(cut, x as i32 / ZOOM, y as i32 / ZOOM) }.as_bool();
                    let value = if inside_region { 60 } else { 235 };
                    let at = (y * image_width + x) * 4;
                    rgba[at..at + 3].copy_from_slice(&[value, value, value + 10]);
                }
            }
            let mut outline = Vec::new();
            hill.outline(rect, [12.0; 4], &mut outline);
            for index in 0..outline.len() {
                let (a, b) = (outline[index], outline[(index + 1) % outline.len()]);
                for step in 0..=8 {
                    let t = step as f32 / 8.0;
                    let x = ((a.0 + (b.0 - a.0) * t - window[0] as f32) * ZOOM as f32) as i32;
                    let y = ((a.1 + (b.1 - a.1) * t - window[1] as f32) * ZOOM as f32) as i32;
                    if (0..image_width as i32).contains(&x) && (0..image_height as i32).contains(&y)
                    {
                        let at = (y as usize * image_width + x as usize) * 4;
                        rgba[at..at + 3].copy_from_slice(&[255, 40, 40]);
                    }
                }
            }
            let name = format!("region-{edge:?}.png").to_lowercase();
            let file = std::fs::File::create(folder.join(name)).expect("picture");
            let mut encoder = png::Encoder::new(
                std::io::BufWriter::new(file),
                image_width as u32,
                image_height as u32,
            );
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .expect("png header")
                .write_image_data(&rgba)
                .expect("png data");
            unsafe {
                let _ = DeleteObject(cut.into());
            }
        }
    }

    /// What one cut of a system material window costs, on a window that is never shown (so GDI and the
    /// polygon, not DWM): `cargo test --release -p loof-shell-native cost_of_a_cut -- --ignored
    /// --nocapture`.
    #[test]
    #[ignore = "a timing, not a check; makes a window that stays hidden"]
    fn cost_of_a_cut() {
        use std::time::Instant;
        use windows::Win32::Graphics::Gdi::SetWindowRgn;
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP,
        };
        use windows::core::w;
        // SAFETY: a window of a predefined class, never shown, destroyed below.
        let hidden = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                2_000,
                400,
                None,
                None,
                None,
                None,
            )
        }
        .expect("a hidden window");
        // The Dock of the sweep: 628 x 40 px, a hill of 35 px, or the rounded capsule at rest.
        let rect = [486.0, 119.0, 1114.0, 159.0];
        let hill = Hill {
            edge: HillEdge::Top,
            heights: (0..316)
                .map(|index| 35.0 * (-((index as f32 - 150.0) / 30.0).powi(2)).exp())
                .collect(),
            body: None,
        };
        let window = hill_window(&hill, rect);
        let (mut scratch, mut polygon) = (Vec::new(), Vec::new());
        const RUNS: u32 = 2_000;
        let started = Instant::now();
        for _ in 0..RUNS {
            region_polygon(&hill, rect, [20.0; 4], window, &mut scratch, &mut polygon);
        }
        let polygon_time = started.elapsed() / RUNS;
        let started = Instant::now();
        for _ in 0..RUNS {
            let region = polygon_region(&polygon);
            assert!(unsafe { SetWindowRgn(hidden, Some(region), false) } != 0);
        }
        let region_time = started.elapsed() / RUNS;
        let started = Instant::now();
        for _ in 0..RUNS {
            let region = rounded_region(0, 0, 628, 40, [20; 4]);
            assert!(unsafe { SetWindowRgn(hidden, Some(region), false) } != 0);
        }
        let rounded_time = started.elapsed() / RUNS;
        eprintln!(
            "{} vertices: outline and vertices {polygon_time:?}, region and SetWindowRgn {region_time:?}; \
             the rounded region at rest: {rounded_time:?}",
            polygon.len()
        );
        unsafe {
            let _ = DestroyWindow(hidden);
        }
    }
}

/// The warp of a region at one instant, as the glass pass draws it: the numbers of
/// `loof_style::popup_warp::Strip`, in physical pixels of the window's client area. The strips are
/// given in the frame where the side the origin is on is the top.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Warp {
    /// The side the origin is on: 1 top, 2 bottom, 3 left, 4 right.
    pub side: f32,
    /// The widths of the funnel, from the origin (0) to the far end of the region (1).
    pub profile: [f32; 16],
    /// The region in place, in the frame: left, top, right, bottom.
    pub rect: [f32; 4],
    /// The y of the origin in the frame.
    pub origin: f32,
    /// Where the near and the far ends of the region are drawn, y in the frame.
    pub near: f32,
    pub far: f32,
    /// The left and right ends of the funnel at the origin, x in the frame.
    pub neck: [f32; 2],
    /// The waves: how far they push a strip, how many stand along the region, where they are in
    /// their run (turns).
    pub wave: [f32; 3],
    /// The folds: how many (0 none), how far one comes forward, the cosine and the sine of their
    /// angle.
    pub fold: [f32; 4],
    /// The pose, the rotation and the tilt, from the screen back to the region: a projection about
    /// `pivot`, which the pose slides to `placed`.
    pub inverse: [[f32; 3]; 3],
    pub pivot: [f32; 2],
    pub placed: [f32; 2],
    pub opacity: f32,
    /// Where the client area all of the above is given in starts in the target that is drawn: 0
    /// when the target is that client area, the room left and above it when the target is a stage
    /// wider than it (`MaterialSurfaceProbe::set_stage_owner`), which fills it in.
    pub stage: [f32; 2],
}

impl Warp {
    /// A region all gone: nothing of it is drawn.
    pub const GONE: Self = Self {
        side: 1.0,
        profile: [0.0; 16],
        rect: [0.0; 4],
        origin: 0.0,
        near: 0.0,
        far: 0.0,
        neck: [0.0; 2],
        wave: [0.0; 3],
        fold: [0.0; 4],
        inverse: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        pivot: [0.0; 2],
        placed: [0.0; 2],
        opacity: 0.0,
        stage: [0.0; 2],
    };
}
