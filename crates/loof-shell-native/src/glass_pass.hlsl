cbuffer Constants : register(b0) {
    float2 origin;        // window client origin in the capture, pixels
    float2 backdrop_size; // capture size, pixels
    float4 shape;         // left, top, right, bottom of the region, client pixels
    float4 radii;         // top left, top right, bottom right, bottom left, pixels
    float lod;            // blur as a mip level; below 0, the sharp capture
    float refraction;     // how far the rim moves what it shows, pixels
    float depth_width;    // width of the curved rim, pixels
    float outer_ring;     // bend of a thin ring at the very edge, the other way, pixels
    float dispersion;     // share of the bend added for red and removed for blue
    float magnify;        // how much the middle of the glass enlarges, as a drop does; 1: flat
    float saturation;
    float light_floor;    // darkest tone the background may show
    float rim;            // strength of the light caught by the edge
    float rim_width;      // its thickness, pixels
    float dark_edge;
    float light_spill;
    float inner_glow;
    float inner_shade;
    float neon_softness;      // reach of the contours, pixels
    float neon_separation;    // how far the two contours stand apart, pixels
    float curve;              // 0: the bend hugs the edge; 1: it spreads evenly over the depth
    float thickness;          // how much wider an area the glass shows, drawn into its bounds; 0: in place
    float2 mips;              // x: the highest mip level of the capture; y: unused
    float4 neon_primary;      // color, and strength in w; 0: no contours
    float4 neon_secondary;
    float4 neon_move_primary; // x, y: slide of the contour, pixels; z: its zoom; w: sensitivity
    float4 neon_move_secondary;
    float4 motion_primary;    // color of the wash, and its mix in w; 0: no wash
    float4 motion_secondary;  // color, and what is kept of the picture under the wash in w
    float4 motion_move_primary;   // x, y: slide of the wash, pixels; z: its zoom; w: its blur level
    float4 motion_move_secondary;
    // Layering and liquid edge: all zero is the glass as it always was.
    float4 tint_color;        // background colour of the layer under the content, opacity in w
    float4 layer_mode;        // x: 1 draws the glass over the content; y: 1 puts saturation and light floor on the whole composite, 0 on the backdrop only; z: how much of the bend the content takes (0 none, 1 all); w: 1 writes the coverage of the outline as alpha
    float4 liquid_mode;       // x: scale of the height profile; y: which edge it lifts (0 none, 1 top, 2 bottom, 3 left, 4 right); z, w: start and end of the profile along that edge, client pixels
    float4 content_mode;      // x: share of saturation and light floor put on the content (0 none, 1 as on the glass), when the whole composite does not take them; y: 1 lays the content over the finished glass, moved only by the lens of the liquid body (layer_mode.z of it)
    // The strip warp of a popup (`loof_style::popup_warp`); all zero draws the region in place.
    float4 warp_frame;        // x: 1 warps; y: the side the origin is on (1 top, 2 bottom, 3 left, 4 right): the frame the rest is given in, where that side is the top; z, w: where the client area starts in the target, pixels (a stage wider than the window it plays)
    float4 warp_rect;         // the surface in place, in that frame: left, top, right, bottom, pixels
    float4 warp_state;        // x, y: where its near and far ends are drawn, y in that frame; z, w: left and right ends of the funnel at the origin, x in that frame
    float4 warp_origin;       // x: y of the origin in that frame
    float4 warp_profile[4];   // the widths of the funnel, 16 of them from the origin (0) to the far end of the surface (1)
    float4 warp_inverse[3];   // the pose, the rotation and the tilt, from the screen back to the surface: the rows of a projection about the pivot
    float4 warp_pivot;        // x, y: the pivot of that projection; z, w: where the pose slides it to
    float4 warp_wave;         // x: how far the waves push a strip, pixels; y: how many stand along the surface; z: where they are in their run, turns; w: opacity of the surface
    float4 warp_fold;         // x: folds (0 none); y: how far one comes forward, share of the width; z, w: cosine and sine of the angle they are folded by
    // Windy, the screen's one wind sampled over this window (`loof_style::wind`): all zero, no wind.
    float4 wind;              // x: drive (0 none); y: weight of the first layer of the flow (the second has the rest); z: 1 frosts (Custom Blur), 0 ripples (Custom Glass); w: length of a ripple, pixels
    float4 wind_flow;         // xy: how far the wind has carried the first layer of the pattern, pixels; zw: the second
    float4 wind_frame;        // xy: where the client area starts on the screen, pixels; zw: the size the grid spans, pixels
    float4 wind_grid[7];      // the gust level (0..1) at 5 x 5 points evenly spread over the client area, row by row from its top left
    // The Rain and the Lightning of the Effect Weather (`loof_style::weather`): all zero, none.
    float4 weather;           // x: rain (0 none, 1 a downpour); y: lightning, the light of a strike (0 none); z: the wall clock, seconds, within its period; w: how often it strikes (0..1)
    float4 weather_frame;     // xy: where the client area starts on the screen, pixels; z: drop size (0..1); w: drop speed (0..1)
    float4 weather_light;     // xyz: the colour of the light of a strike; w: how bright the bolt is (0..1)
    float4 weather_desk;      // the whole desktop: left, top, width, height, pixels (the bolt is drawn across it)
    float4 weather_drop;      // x: how hard the drops hit the glass (0..1): the ripple and the spray where each lands
    float4 weather_wind[8];   // the wind over this window, where it blows toward times how hard (0 calm, about 1 a gale), now and every half second back over 7.5 s: xy then zw, newest first
#if BODY
    // The liquid body, only in the variant of the shader compiled with BODY. Its ring, its
    // thickness and their places are given in the frame of the edge `liquid_mode.y` names.
    float4 body_ring;         // x: nodes of the ring; y: perimeter of the resting outline, pixels
    float4 body_field;        // x, y: position of the corner of the first cell of the thickness, in that frame; z: cell size, pixels
    float4 body_optics;       // x: shift per unit of thickness slope, pixels; y: bend added per pixel of thickness; z: light caught by the slopes; w: the most it shifts, pixels (0: no bound)
#endif
};
Texture2D backdrop : register(t0);
Texture2D content_tex : register(t1);        // premultiplied content, the size of the target
Texture1D<float> height_tex : register(t2);  // height of the top edge along x, pixels, up
SamplerState smp : register(s0);
SamplerState content_smp : register(s1);     // transparent outside the content
#if BODY
Texture1D<float> ring_tex : register(t3);      // outward displacement of the outline at evenly spaced arc lengths, pixels
Texture2D<float> thickness_tex : register(t4); // thickness of the liquid on a coarse grid, pixels
#endif

float4 vs(uint id : SV_VertexID) : SV_Position {
    float2 p = float2((id << 1) & 2, id & 2);
    return float4(p * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
}

// Cubic B-spline over one mip level, in four bilinear reads.
float3 bicubic(float2 uv, float level) {
    uint width, height, levels;
    backdrop.GetDimensions((uint)level, width, height, levels);
    float2 dim = float2(width, height);
    float2 x = uv * dim - 0.5;
    float2 f = frac(x);
    float2 i = floor(x);
    float2 w0 = (1.0 - f) * (1.0 - f) * (1.0 - f) / 6.0;
    float2 w1 = (4.0 - 6.0 * f * f + 3.0 * f * f * f) / 6.0;
    float2 w3 = f * f * f / 6.0;
    float2 w2 = 1.0 - w0 - w1 - w3;
    float2 g0 = w0 + w1;
    float2 g1 = w2 + w3;
    float2 h0 = (i - 0.5 + w1 / g0) / dim;
    float2 h1 = (i + 1.5 + w3 / g1) / dim;
    float3 a = backdrop.SampleLevel(smp, float2(h0.x, h0.y), level).rgb;
    float3 b = backdrop.SampleLevel(smp, float2(h1.x, h0.y), level).rgb;
    float3 c = backdrop.SampleLevel(smp, float2(h0.x, h1.y), level).rgb;
    float3 d = backdrop.SampleLevel(smp, float2(h1.x, h1.y), level).rgb;
    return lerp(lerp(d, c, g0.x), lerp(b, a, g0.x), g0.y);
}

// The strip warp: the shader works at the place of the pixel in the surface at rest, and the
// backdrop is read where the pixel really is, this far from it.
static float2 warp_delta = float2(0.0, 0.0);

float2 warp_to_frame(float2 p) {
    if (warp_frame.y < 1.5) { return p; }
    if (warp_frame.y < 2.5) { return float2(p.x, -p.y); }
    if (warp_frame.y < 3.5) { return p.yx; }
    return float2(p.y, -p.x);
}

float2 warp_from_frame(float2 q) {
    if (warp_frame.y < 1.5) { return q; }
    if (warp_frame.y < 2.5) { return float2(q.x, -q.y); }
    if (warp_frame.y < 3.5) { return q.yx; }
    return float2(-q.y, q.x);
}

float warp_curve(float t) {
    float at = saturate(t) * 15.0;
    int index = min((int)at, 14);
    float from = warp_profile[index / 4][index % 4];
    float to = warp_profile[(index + 1) / 4][(index + 1) % 4];
    return lerp(from, to, at - (float)index);
}

// How much light a pixel of a folded surface keeps: every other face of a fold turns away.
static float warp_shade = 1.0;

// The place in the surface at rest of what is drawn at `at`, and in `cover` how much of the pixel
// the warped surface covers (0 outside of it). `loof_style::popup_warp::Strip::source`.
float2 unwarped(float2 at, out float cover) {
    cover = 0.0;
    // Back through the pose, the rotation and the tilt.
    float3 from = float3(at - warp_pivot.zw, 1.0);
    float3 h = float3(
        dot(warp_inverse[0].xyz, from),
        dot(warp_inverse[1].xyz, from),
        dot(warp_inverse[2].xyz, from));
    if (h.z <= 0.0001) {
        return at;
    }
    float2 q = warp_to_frame(warp_pivot.xy + h.xy / h.z);
    // Back through the funnel.
    float near = warp_state.x;
    float far = warp_state.y;
    float t = warp_curve((q.y - warp_origin.x) / max(warp_rect.w - warp_origin.x, 1.0));
    float left = lerp(warp_state.z, warp_rect.x, t);
    float right = lerp(warp_state.w, warp_rect.z, t);
    if (far - near < 0.01 || right - left < 0.01) {
        return at;
    }
    cover = saturate(min(q.x - left, right - q.x) + 0.5) * saturate(min(q.y - near, far - q.y) + 0.5);
    float v = saturate((q.y - near) / (far - near));
    float x = lerp(warp_rect.x, warp_rect.z, saturate((q.x - left) / (right - left)));
    // Back through the waves.
    x -= warp_wave.x * sin(6.2831853 * (warp_wave.y * v + warp_wave.z));
    // Back through the folds.
    if (warp_fold.x >= 1.0) {
        if (warp_fold.z < 0.02 || v > warp_fold.z) {
            cover = 0.0;
            return at;
        }
        v /= warp_fold.z;
        float face = frac(v * warp_fold.x);
        float zig = abs(2.0 * face - 1.0) * 2.0 - 1.0;
        float middle = (warp_rect.x + warp_rect.z) * 0.5;
        x = middle + (x - middle) / (1.0 + warp_fold.y * warp_fold.w * zig * 0.5);
        if (face >= 0.5) {
            warp_shade = 1.0 - 0.35 * warp_fold.y * warp_fold.w;
        }
    }
    cover *= saturate(min(x - warp_rect.x, warp_rect.z - x) + 0.5) * warp_wave.w;
    return warp_from_frame(float2(x, lerp(warp_rect.y, warp_rect.w, v)));
}

// The capture at a client position, blurred to a mip level.
float3 read(float2 client, float level) {
    float2 uv = (client + origin + warp_delta) / backdrop_size;
    if (level < 0.0) {
        return backdrop.SampleLevel(smp, uv, 0.0).rgb;
    }
    float low = floor(level);
    float3 color = bicubic(uv, low);
    float t = level - low;
    if (t > 0.02) {
        color = lerp(color, bicubic(uv, low + 1.0), t);
    }
    return color;
}

// Where a position of the target is in the content. The content is the client area of the window
// the glass draws for; the target is the same area, or a stage wider than it. A warp is given in
// that client area already; without one, a stage kept around a surface in place starts before it.
float2 on_owner(float2 p) {
    return warp_frame.x > 0.5 ? p : p - warp_frame.zw;
}

// Signed distance to the rounded outline, negative inside; `p` from the center, y down.
float outline(float2 p, float2 half_size) {
    float radius = p.x > 0.0 ? (p.y > 0.0 ? radii.z : radii.y) : (p.y > 0.0 ? radii.w : radii.x);
    radius = min(radius, min(half_size.x, half_size.y));
    float2 q = abs(p) - half_size + radius;
    return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - radius;
}

// The frame of the rising edge: `liquid_mode.y` says which edge of the region the profile
// lifts, and the rest of the liquid maths is written for the top one. These turn what is in client
// pixels into a frame, flipped or transposed, where the rising edge is the top, and the profile runs
// along x. The frame keeps distances, so a distance there is the distance on the screen.
float2 hill_local(float2 client) {
    float side = liquid_mode.y;
    if (side > 3.5) {
        return float2(client.y, -client.x);
    }
    if (side > 2.5) {
        return float2(client.y, client.x);
    }
    if (side > 1.5) {
        return float2(client.x, -client.y);
    }
    return client;
}

// The region in that frame: left, top, right, bottom.
float4 hill_shape() {
    float side = liquid_mode.y;
    if (side > 3.5) {
        return float4(shape.y, -shape.z, shape.w, -shape.x);
    }
    if (side > 2.5) {
        return float4(shape.y, shape.x, shape.w, shape.z);
    }
    if (side > 1.5) {
        return float4(shape.x, -shape.w, shape.z, -shape.y);
    }
    return shape;
}

// Its corners in that frame: top left, top right, bottom right, bottom left.
float4 hill_radii() {
    float side = liquid_mode.y;
    if (side > 3.5) {
        return radii.yzwx;
    }
    if (side > 2.5) {
        return radii.xwzy;
    }
    if (side > 1.5) {
        return radii.wzyx;
    }
    return radii;
}

// The region with its rising edge lifted by `height`, client pixels: left, top, right, bottom.
float4 lifted_shape(float height) {
    float side = liquid_mode.y;
    float4 box = shape;
    if (side > 3.5) {
        box.z += height;
    } else if (side > 2.5) {
        box.x -= height;
    } else if (side > 1.5) {
        box.w += height;
    } else {
        box.y -= height;
    }
    return box;
}

// Height of the liquid top edge at a position along it, in the frame above, pixels, positive up.
float edge_height(float x) {
    uint count;
    height_tex.GetDimensions(count);
    float last = float(count) - 1.0;
    float at = saturate((x - liquid_mode.z) / max(liquid_mode.w - liquid_mode.z, 1.0));
    return height_tex.SampleLevel(smp, (0.5 + at * last) / float(count), 0.0) * liquid_mode.x;
}

// Slope of the liquid top edge, taken over three texels on either side of x.
float edge_slope(float x) {
    uint count;
    height_tex.GetDimensions(count);
    float reach = 1.5 * (liquid_mode.w - liquid_mode.z) / max(float(count) - 1.0, 1.0);
    reach = max(reach, 1.0);
    return (edge_height(x + reach) - edge_height(x - reach)) / (2.0 * reach);
}

// How far a corner of `radius` brings the top edge down `reach` pixels from its end.
float corner_drop(float reach, float radius) {
    if (radius <= 0.0 || reach >= radius) {
        return 0.0;
    }
    float across = radius - reach;
    return radius - sqrt(max(radius * radius - across * across, 0.0));
}

// The top of the outline at x, in the frame above: the resting top lifted by the profile, brought
// down by the resting top corners near the ends, as `material_geometry::Hill::outline` draws it.
float outline_top(float x, float4 frame, float2 corners) {
    float at = clamp(x, frame.x, frame.z);
    return frame.y - edge_height(at) + corner_drop(at - frame.x, corners.x)
        + corner_drop(frame.z - at, corners.y);
}

// Signed distance to the outline whose top edge follows the liquid profile: one outline,
// the top lifted by the height at the pixel's x and rounded down by the top corners at the ends,
// the sides going straight up to it, the bottom corners rounded. The distance to the top is divided
// by sqrt(1 + slope^2), so the bevel keeps its width on a slope and round the top corners; the
// sides and the bottom are those of the resting box.
float liquid_outline(float2 client_position) {
    float2 client = hill_local(client_position);
    float4 frame = hill_shape();
    float2 size = float2(frame.z - frame.x, frame.w - frame.y);
    float4 corners = clamp(hill_radii(), 0.0, 0.5 * min(size.x, size.y));
    uint count;
    height_tex.GetDimensions(count);
    float reach = max(1.5 * (liquid_mode.w - liquid_mode.z) / max(float(count) - 1.0, 1.0), 1.0);
    float top = outline_top(client.x, frame, corners.xy);
    float slope = (outline_top(client.x + reach, frame, corners.xy)
        - outline_top(client.x - reach, frame, corners.xy)) / (2.0 * reach);
    float to_top = (top - client.y) * rsqrt(1.0 + slope * slope);
    // The resting box open upwards: its sides and its bottom with the bottom corners.
    const float OPEN = 4096.0;
    float2 center = float2((frame.x + frame.z) * 0.5, (frame.y - OPEN + frame.w) * 0.5);
    float2 half_size = float2(size.x * 0.5, (frame.w - frame.y + OPEN) * 0.5);
    float2 p = client - center;
    float radius = p.y > 0.0 ? (p.x > 0.0 ? corners.z : corners.w) : 0.0;
    float2 q = abs(p) - half_size + radius;
    float to_box = min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - radius;
    return max(to_top, to_box);
}

#if BODY
static const float QUARTER = 1.5707963;
// The most light a slope of the liquid catches, as a share of white.
static const float CATCHLIGHT_MOST = 0.6;

// The body lives in the frame of the edge that rises (`hill_local`): there the edge away from the
// screen is the top. Its resting outline is the region's box in that frame with its four corners
// (`hill_radii`), each between 0.5 px and half the short side, as `loof_style::body::Capsule`
// holds them. Its arc length starts at the left end of the top side and runs clockwise in that
// frame.
float4 body_corners(float2 size) {
    return clamp(hill_radii(), 0.5, max(0.5 * min(size.x, size.y), 0.5));
}

// The lengths of the four sides (top, right, bottom, left) and where each starts along the outline.
void ring_parts(float2 size, float4 r, out float4 sides, out float4 starts) {
    sides = max(float4(size.x - r.x - r.y, size.y - r.y - r.z, size.x - r.z - r.w, size.y - r.w - r.x), 0.0);
    float4 arcs = QUARTER * r.yzwx;
    starts.x = 0.0;
    starts.y = sides.x + arcs.x;
    starts.z = starts.y + sides.y + arcs.y;
    starts.w = starts.z + sides.z + arcs.z;
}

// The radius of the corner of the quarter `p` (from the middle of the box) is in.
float corner_of(float2 p, float4 r) {
    return p.x > 0.0 ? (p.y > 0.0 ? r.z : r.y) : (p.y > 0.0 ? r.w : r.x);
}

// A box given in the frame of the rising edge, as client pixels: the inverse of `hill_shape`.
float4 client_box(float4 box) {
    float side = liquid_mode.y;
    if (side > 3.5) {
        return float4(-box.w, box.x, -box.y, box.z);
    }
    if (side > 2.5) {
        return float4(box.y, box.x, box.w, box.z);
    }
    if (side > 1.5) {
        return float4(box.x, -box.w, box.z, -box.y);
    }
    return box;
}

// A direction given in the frame of the rising edge, as a direction of the screen.
float2 client_vector(float2 v) {
    float side = liquid_mode.y;
    if (side > 3.5) {
        return float2(-v.y, v.x);
    }
    if (side > 2.5) {
        return float2(v.y, v.x);
    }
    if (side > 1.5) {
        return float2(v.x, -v.y);
    }
    return v;
}

// Outward displacement of the outline at arc length `s`, pixels: the ring is closed, linear between
// its nodes.
float ring_displacement(float s) {
    float count = body_ring.x;
    float u = frac(s / body_ring.y) * count;
    float first = min(floor(u), count - 1.0);
    float next = first + 1.0 >= count ? 0.0 : first + 1.0;
    return lerp(ring_tex.Load(int2(first, 0)), ring_tex.Load(int2(next, 0)), u - first);
}

// Its slope along the arc length, over a node on either side.
float ring_slope(float s) {
    float spacing = body_ring.y / body_ring.x;
    return (ring_displacement(s + spacing) - ring_displacement(s - spacing)) / (2.0 * spacing);
}

// Signed distance to the outline of the body at a point of the frame of the edge: the resting box
// with the two sides a quarter faces moved as far as the ring moved them where the point faces
// them, its corner keeping its resting radius. The distance is divided by sqrt(1 + slope^2) of
// the side it is taken from, so the bevel keeps its width on a slope, as the one-edge liquid does.
// Distances measured along the normals of a corner, each moved by its own node, would twist the
// field inside the corner wherever the hill raises it: a break in the light and the refraction at
// the ends of a raised capsule.
float body_outline(float2 local) {
    float4 frame = hill_shape();
    float2 size = frame.zw - frame.xy;
    float4 r = body_corners(size);
    float2 at = local - frame.xy;
    float2 p = at - 0.5 * size;
    float radius = corner_of(p, r);
    float2 q = abs(p) - 0.5 * size + radius;
    float4 sides;
    float4 starts;
    ring_parts(size, r, sides, starts);
    float across = p.x > 0.0 ? starts.y + clamp(at.y - r.y, 0.0, sides.y)
                             : starts.w + clamp(size.y - r.w - at.y, 0.0, sides.w);
    float along = p.y > 0.0 ? starts.z + clamp(size.x - r.z - at.x, 0.0, sides.z)
                            : clamp(at.x - r.x, 0.0, sides.x);
    float2 moved = float2(q.x - ring_displacement(across), q.y - ring_displacement(along));
    float distance = length(max(moved, 0.0)) + min(max(moved.x, moved.y), 0.0) - radius;
    // The slope shortens the distance to the side the point is nearer to, the two sharing it near
    // the corner and the diagonal: scaling the sides themselves would push the corner out.
    float2 slopes = float2(ring_slope(across), ring_slope(along));
    float2 share = exp((moved - max(moved.x, moved.y)) / 2.0);
    float2 shorten = rsqrt(1.0 + slopes * slopes);
    return distance * dot(share, shorten) / (share.x + share.y);
}

// The same at a client position: a distance is the same in both frames.
float body_distance(float2 client) {
    return body_outline(hill_local(client));
}

// How far each side of the outline has moved where this point of the frame of the edge faces it
// (left, top, right, bottom there), and the slope of each along the arc length.
void body_sides(float2 local, out float4 moved, out float4 slopes) {
    float4 frame = hill_shape();
    float2 size = frame.zw - frame.xy;
    float4 r = body_corners(size);
    float4 sides;
    float4 starts;
    ring_parts(size, r, sides, starts);
    float2 at = local - frame.xy;
    float4 s = float4(
        starts.w + clamp(size.y - r.w - at.y, 0.0, sides.w),
        clamp(at.x - r.x, 0.0, sides.x),
        starts.y + clamp(at.y - r.y, 0.0, sides.y),
        starts.z + clamp(size.x - r.z - at.x, 0.0, sides.z));
    moved = float4(ring_displacement(s.x), ring_displacement(s.y), ring_displacement(s.z), ring_displacement(s.w));
    slopes = float4(ring_slope(s.x), ring_slope(s.y), ring_slope(s.z), ring_slope(s.w));
}

// Thickness of the liquid at a point of the frame of the edge, pixels, read between the cells.
float thickness_at(float2 local) {
    float2 grid;
    thickness_tex.GetDimensions(grid.x, grid.y);
    return thickness_tex.SampleLevel(smp, (local - body_field.xy) / (body_field.z * grid), 0.0);
}

// Its slope there, over a cell on either side.
float2 thickness_slope(float2 local) {
    float c = body_field.z;
    return float2(
        thickness_at(local + float2(c, 0.0)) - thickness_at(local - float2(c, 0.0)),
        thickness_at(local + float2(0.0, c)) - thickness_at(local - float2(0.0, c))) / (2.0 * c);
}
#endif

// Quarter-circle bevel: 1 at the rim, 0 where the glass turns flat.
float bevel(float along) {
    float u = 1.0 - saturate(along);
    return 1.0 - sqrt(max(1.0 - u * u, 0.0));
}

float3 vivid(float3 color, float amount) {
    float luma = dot(color, float3(0.2126, 0.7152, 0.0722));
    return max(lerp(float3(luma, luma, luma), color, amount), 0.0);
}

float luma_of(float3 color) {
    return dot(color, float3(0.2126, 0.7152, 0.0722));
}

// Signed distance to the outline of the region drawn, negative inside, at a client position: the
// rounded box, the box under a liquid top edge, or the liquid body.
float region_distance(float2 client) {
#if BODY
    return body_distance(client);
#else
    if (liquid_mode.y > 0.5) {
        return liquid_outline(client);
    }
    return outline(client - (shape.xy + shape.zw) * 0.5, (shape.zw - shape.xy) * 0.5);
#endif
}

// The content at a client position, as far as it lies within the outline. A bend that
// reaches past the edge (the outer ring, the wind, a thick glass) reads the content beyond it:
// there is only the shadow of the capsule, which the glass would show inside it, darker while that
// shadow is drawn and lighter while a hill or a liquid fades it.
float4 content_within(float2 at, float2 size) {
    float4 above = content_tex.SampleLevel(content_smp, on_owner(at) / size, 0.0);
    if (above.a > 0.0) {
        above *= saturate(0.5 - region_distance(at));
    }
    return above;
}

// How much of the backdrop can be seen at a client position through the background colour and the
// content: neon contours and washes are drawn from the backdrop alone, so they fade with both.
float seen(float2 at, float2 plain) {
    float2 size;
    content_tex.GetDimensions(size.x, size.y);
    float2 on_content = lerp(plain, at, layer_mode.z);
    return (1.0 - tint_color.a) * (1.0 - content_within(on_content, size).a);
}

// What is seen at a client position with the glass over the content: the backdrop, under the
// background colour, under the content, all read at the same place.
float3 layered(float2 at, float2 plain) {
    float3 under = read(at, lod);
    if (layer_mode.y < 0.5) {
        under = vivid(under, saturation);
        under = light_floor + under * (1.0 - light_floor);
    }
    under = lerp(under, tint_color.rgb, tint_color.a);
    float2 size;
    content_tex.GetDimensions(size.x, size.y);
    // The content takes `layer_mode.z` of the bend: 0 reads it where it stands, 1 where the
    // backdrop is read.
    float2 on_content = lerp(plain, at, layer_mode.z);
    float4 above = content_within(on_content, size);
    if (content_mode.x > 0.0 && layer_mode.y < 0.5) {
        // Saturation and light floor, premultiplied as the content is, in the share asked.
        float3 toned = vivid(above.rgb, saturation);
        toned = light_floor * above.a + toned * (1.0 - light_floor);
        above.rgb = lerp(above.rgb, toned, content_mode.x);
    }
    return above.rgb + under * (1.0 - above.a);
}

// Where a layer slid by `move.xy` and zoomed by `move.z` around the center reads the background.
float2 moved(float2 client, float2 center, float4 move) {
    return center + (client - center - move.xy) / max(move.z, 0.25);
}

// Strength of the contours of the background at a client position: a Sobel over its brightness,
// taken `reach` pixels apart on a mip level that smooths as much.
float contours(float2 at, float reach) {
    float level = clamp(floor(log2(max(reach, 1.0))), 0.0, 4.0);
    float2 scale = 1.0 / backdrop_size;
    float2 uv = (at + origin) * scale;
    float2 dx = float2(reach, 0.0) * scale;
    float2 dy = float2(0.0, reach) * scale;
    float tl = luma_of(backdrop.SampleLevel(smp, uv - dx - dy, level).rgb);
    float t = luma_of(backdrop.SampleLevel(smp, uv - dy, level).rgb);
    float tr = luma_of(backdrop.SampleLevel(smp, uv + dx - dy, level).rgb);
    float l = luma_of(backdrop.SampleLevel(smp, uv - dx, level).rgb);
    float r = luma_of(backdrop.SampleLevel(smp, uv + dx, level).rgb);
    float bl = luma_of(backdrop.SampleLevel(smp, uv - dx + dy, level).rgb);
    float b = luma_of(backdrop.SampleLevel(smp, uv + dy, level).rgb);
    float br = luma_of(backdrop.SampleLevel(smp, uv + dx + dy, level).rgb);
    float across = (tr + 2.0 * r + br) - (tl + 2.0 * l + bl);
    float down = (bl + 2.0 * b + br) - (tl + 2.0 * t + tr);
    return length(float2(across, down));
}

// Windy: value noise on a lattice that repeats every 256 cells, so that a drift taken modulo
// that period never jumps, and its sum over three octaves, about -1..1.
float wind_hash(float2 cell) {
    cell = cell - 256.0 * floor(cell / 256.0);
    float2 p = frac(cell * float2(0.1031, 0.1137) + float2(0.13, 0.71));
    p += dot(p, p.yx + 33.33);
    return frac((p.x + p.y) * p.x);
}

float wind_noise(float2 p) {
    float2 i = floor(p);
    float2 f = frac(p);
    float2 u = f * f * (3.0 - 2.0 * f);
    float a = wind_hash(i);
    float b = wind_hash(i + float2(1.0, 0.0));
    float c = wind_hash(i + float2(0.0, 1.0));
    float d = wind_hash(i + float2(1.0, 1.0));
    return lerp(lerp(a, b, u.x), lerp(c, d, u.x), u.y) * 2.0 - 1.0;
}

float wind_fbm(float2 p) {
    return 0.55 * wind_noise(p) + 0.30 * wind_noise(p * 2.03 + 17.1) + 0.15 * wind_noise(p * 4.07 + 31.7);
}

// The gust level of the grid at its point `i` (row by row, 5 a row).
float wind_grid_at(int i) {
    float4 four = wind_grid[i / 4];
    int lane = i - (i / 4) * 4;
    return lane == 0 ? four.x : lane == 1 ? four.y : lane == 2 ? four.z : four.w;
}

// The gust level at `at`, client pixels: the screen's one wind, read between the points of the
// grid, so that a front crosses the window as it crosses the screen.
float wind_level(float2 at) {
    float2 g = saturate(at / max(wind_frame.zw, float2(1.0, 1.0))) * 4.0;
    int2 i = min(int2(floor(g)), int2(3, 3));
    float2 f = g - float2(i);
    int k = i.y * 5 + i.x;
    return lerp(lerp(wind_grid_at(k), wind_grid_at(k + 1), f.x),
                lerp(wind_grid_at(k + 5), wind_grid_at(k + 6), f.x), f.y);
}

// The two layers of the flow, `a` weighing `wind.y` and `b` the rest, mixed so that the contrast
// of the pattern holds while they hand over.
float wind_mix(float a, float b) {
    float wa = wind.y;
    float wb = 1.0 - wind.y;
    return (wa * a + wb * b) / max(sqrt(wa * wa + wb * wb), 0.5);
}

// The gust at `at` (client pixels; `screen`, the same point on the screen): the level of the
// screen's wind there, broken into wandering patches by slow noise once it is strong, carried with
// the wind; a breeze stays even.
float wind_gust(float2 at, float2 screen) {
    float level = wind_level(at);
    float2 broad = screen / 260.0;
    float a = wind_fbm(broad - wind_flow.xy * 2.5 / 260.0);
    float b = wind_fbm(broad - wind_flow.zw * 2.5 / 260.0 + 41.3);
    float patches = 0.5 + 0.5 * wind_mix(a, b);
    return saturate(level * lerp(1.0, 0.3 + 0.9 * patches, level));
}

// One layer of the ripples at `screen` pixels, its pattern carried `carry` pixels by the wind, in
// cells of `cell` pixels: xy, the slope of the surface; z, its height, about -1..1. No bands: a
// noise whose own coordinates are bent by a slower noise (a domain warp), which flows with the
// wind while the warp drifts behind it, as smoke or water does.
float3 wind_ripples(float2 screen, float2 carry, float cell, float salt) {
    float2 local = screen / cell + salt;
    float2 drift = carry / cell;
    float2 slow = local * 0.45 - drift * 0.55;
    float2 warp = float2(wind_fbm(slow + 3.1), wind_fbm(slow + float2(7.7, 1.3)));
    float2 r = local + 1.7 * warp - drift;
    float n = wind_fbm(r);
    float e = 0.35;
    float2 slope = float2(wind_fbm(r + float2(e, 0.0)) - n, wind_fbm(r + float2(0.0, e)) - n) / e;
    return float3(slope, n);
}

// Windy on Custom Glass: where the wind is at `at`, client pixels. xy: how far it moves what is
// behind; z: the gust there; w: the crest of a ripple, which catches the light. What is behind
// slides along the slopes of the ripples, so the surface ripples as water does, and the ripples
// run the way the wind blows over this window.
float4 wind_field(float2 at) {
    float2 screen = wind_frame.xy + at;
    float gust = wind_gust(at, screen);
    float cell = max(wind.w, 4.0) * 2.2;
    float3 a = wind_ripples(screen, wind_flow.xy, cell, 0.0);
    float3 b = wind_ripples(screen, wind_flow.zw, cell, 57.3);
    float2 slope = float2(wind_mix(a.x, b.x), wind_mix(a.y, b.y));
    float n = wind_mix(a.z, b.z);
    float amp = wind.x * gust * wind.w * 0.30;
    return float4(slope * amp, gust, smoothstep(0.25, 0.75, n));
}

// One layer of the frost at `screen` pixels, its pattern carried `carry` pixels: about -1..1.
float wind_frost_layer(float2 screen, float2 carry, float salt) {
    float2 local = screen / 38.0 + salt;
    float2 drift = carry / 38.0;
    float2 slow = local * 0.5 - drift * 0.6;
    float2 warp = float2(wind_fbm(slow + 5.3), wind_fbm(slow + float2(2.9, 8.1)));
    return wind_fbm(local + 1.9 * warp - drift);
}

// Windy on Custom Blur: the frost the wind carries at `at`, 0 clear to 1 white with frost. Patches
// of frost form where a gust passes, from a warped noise that the wind carries the way it blows,
// and clear when it drops: the stronger the gust, the lower the threshold, the wider they spread.
float wind_frost(float2 at) {
    float2 screen = wind_frame.xy + at;
    float gust = wind_gust(at, screen);
    float a = wind_frost_layer(screen, wind_flow.xy * 1.6, 0.0);
    float b = wind_frost_layer(screen, wind_flow.zw * 1.6, 23.7);
    float n = 0.5 + 0.5 * wind_mix(a, b);
    float threshold = 1.0 - 0.9 * gust;
    return saturate(wind.x * (0.35 + 0.65 * gust) * smoothstep(threshold, threshold + 0.18, n));
}

// The wind over this window `ago` seconds back (`weather_wind`, a sample every half second,
// newest first, the oldest held past 7.5 s).
float2 wind_back(float ago) {
    float at = clamp(ago / 0.5, 0.0, 15.0);
    int i = min(int(at), 14);
    float4 a = weather_wind[i / 2];
    float4 b = weather_wind[(i + 1) / 2];
    float2 first = (i % 2 == 0) ? a.xy : a.zw;
    float2 second = ((i + 1) % 2 == 0) ? b.xy : b.zw;
    return lerp(first, second, at - float(i));
}

// How far a drop has gone from where it landed once its slide reached `u` (0..1, the slide is
// `u * u`), for a drop now at `life` of its cycle of `period` seconds that runs `travel` pixels:
// the wind it met on each stretch pushes that stretch, so the way bends where the wind turned.
float2 drop_path(float u, float life, float period, float travel) {
    const int steps = 6;
    float2 way = float2(0.0, 0.0);
    for (int j = 0; j < steps; j++) {
        float u0 = u * j / steps;
        float u1 = u * (j + 1) / steps;
        float ago = max(life - (0.5 + 0.42 * 0.5 * (u0 + u1)), 0.0) * period;
        float2 wind = wind_back(ago);
        float stretch = (u1 * u1 - u0 * u0) * travel;
        way += float2(wind.x * 1.3, 1.0 + 0.35 * wind.y) * stretch;
    }
    return way;
}

// Rainy: drops on the glass, one per cell of the screen at most, each living its
// own cycle: it forms and grows where it lands, then slides down, leaving a clearer trail in the
// blur, and fades. At `screen` pixels: `offset`, how far the drop moves what is seen (a drop is a
// small lens that enlarges its middle); `clear`, how much clearer the blur is there (the drop and
// its trail); `glint`, the light it catches at its top; `shade`, the dark of its lower edge.
// The strongest push of the wind on a drop, either way (`weather_wind` holds it to 1.5).
static const float WEATHER_WIND_MAX = 1.5;

void rain_at(float2 screen, out float2 offset, out float clear, out float glint, out float shade) {
    offset = float2(0.0, 0.0);
    clear = 0.0;
    glint = 0.0;
    shade = 0.0;
    const float cell = 46.0;
    float2 home = floor(screen / cell);
    // The cells above (their drops slide down here) and the one below (the splash of a drop that
    // landed there reaches up): a splash stays within 0.8 of a cell (`reach_out`), so no other cell can touch.
    for (int dy = -2; dy <= 1; dy++) {
        for (int dx = -1; dx <= 1; dx++) {
            float2 c = home + float2(dx, dy);
            if (wind_hash(c + 11.3) > 0.12 + 0.75 * weather.x) {
                continue;
            }
            // Speed: 0 a slow trickle, 0.5 as before, 1 four times faster than the old top.
            float period = (5.0 + 6.0 * wind_hash(c + 23.9)) * exp2(0.766 - 2.766 * weather_frame.w * weather_frame.w);
            float run = weather.z / period + wind_hash(c + 37.1);
            float life = frac(run);
            float2 cycle = c + 97.0 * floor(run);
            float2 start = (c + float2(0.15 + 0.7 * wind_hash(cycle + 4.7), 0.1 + 0.5 * wind_hash(cycle + 5.3))) * cell;
            float size = (2.5 + 5.0 * wind_hash(cycle + 6.1)) * lerp(0.5, 1.6, weather_frame.z) * (0.75 + 0.25 * weather.x);
            float radius = size * sqrt(saturate(life / 0.45));
            float slide = saturate((life - 0.5) / 0.42);
            slide *= slide;
            float travel = cell * (1.0 + 1.4 * wind_hash(cycle + 7.9));
            float sway = sin(slide * 5.0 + 6.28 * wind_hash(cycle + 8.3)) * 2.5 * slide;
            // How far down the trail can reach, and how far sideways: past it, no work.
            float reach = travel * 2.2 + size;
            float fade = 1.0 - smoothstep(0.86, 1.0, life);
            // The landing (Impact): the drop comes down, pushed by the wind it met as it landed,
            // and splashes on: a ring that runs out ahead of it, stretched and stronger the way it
            // came, and a few droplets thrown mostly that way, that sit a moment and dry. None at 0.
            float impact = weather_drop.x;
            if (impact > 0.0 && life < 0.3) {
                float hit = life / 0.3;
                float2 gust = wind_back(life * period);
                float2 way = normalize(float2(gust.x * 1.3, 1.0 + 0.35 * gust.y));
                float2 side = float2(-way.y, way.x);
                float2 from = screen - start;
                float ahead = dot(from, way);
                float aside = dot(from, side);
                // Held within the cells this pixel looks at: past them a splash would be cut off.
                float reach_out = min(size * (1.5 + 4.5 * impact), cell * 0.42);
                float ring = hit * reach_out;
                // The ring's middle runs ahead, and it is longer the way the drop came.
                float2 q = float2((ahead - 0.35 * ring) / 1.4, aside);
                float far = length(q);
                float band = max(size * 0.35, 1.0);
                float lead = 0.45 + 0.55 * saturate(0.5 + ahead / max(ring, 1.0));
                float wave = exp(-pow((far - ring) / band, 2.0)) * (1.0 - hit) * impact * lead;
                offset += (far > 0.01 ? (way * q.x + side * q.y) / far : float2(0.0, 0.0)) * wave * 2.5;
                clear = max(clear, 0.6 * wave);
                glint = max(glint, 0.5 * wave * saturate(-from.y / max(length(from), 0.01) + 0.3));
                // The spray: up to eight droplets, more and farther the harder it hits, thrown
                // within a fan around the way the drop came, the farthest straight ahead.
                for (int k = 0; k < 8; k++) {
                    float2 g = cycle + float2(k * 3.7, 71.0);
                    if (wind_hash(g) > impact) {
                        continue;
                    }
                    float turn = (wind_hash(g + 1.3) - 0.5) * 2.8;
                    float2 toward = way * cos(turn) + side * sin(turn);
                    float out_to = reach_out * (0.7 + 0.6 * wind_hash(g + 2.1)) * (0.6 + 0.4 * cos(turn));
                    float2 spot = start + toward * out_to * 1.3 * saturate(hit * 4.0);
                    float tiny = size * (0.18 + 0.22 * wind_hash(g + 3.3));
                    float kk = length(screen - spot) / tiny;
                    if (kk < 1.0) {
                        float left = 1.0 - smoothstep(0.5, 1.0, hit);
                        offset += -(screen - spot) * 0.5 * left;
                        clear = max(clear, left);
                        glint = max(glint, left * smoothstep(0.6, 0.0, kk));
                    }
                }
            }
            // The drop and its trail stay within what the wind can do to them: each stretch of the
            // way is pushed by at most `WEATHER_WIND_MAX` (`weather_wind`), sideways by 1.3 times
            // that, down by 1 plus 0.35 times that, up by 0.35 times that less 1. A pixel outside
            // that box, or a drop that has not left yet, takes no walk along the wind's past.
            float path_length = slide * travel;
            float2 bound = float2(2.5 + 1.3 * WEATHER_WIND_MAX * path_length,
                                  (1.0 + 0.35 * WEATHER_WIND_MAX) * path_length) + size * 1.45 + 1.0;
            float rise = max(0.35 * WEATHER_WIND_MAX - 1.0, 0.0) * path_length + size * 1.45 + 1.0;
            float2 from_start = screen - start;
            if (abs(from_start.x) > bound.x || from_start.y > bound.y || from_start.y < -rise) {
                continue;
            }
            // The wind pushes the drop sideways as it slides, and a gale slows it or speeds it down:
            // the wind it met on its way, so its trail bends where the wind turned.
            float2 at = start;
            if (slide > 0.0) {
                at += float2(sway, 0.0) + drop_path(sqrt(slide), life, period, travel);
            }
            float2 d = screen - at;
            d.y /= 1.0 + 0.45 * slide;
            float k = length(d) / max(radius, 0.01);
            if (radius > 0.4 && k < 1.0) {
                float dome = sqrt(1.0 - k * k);
                offset += -d * 0.7 * fade;
                clear = max(clear, fade);
                float2 spot = d / radius - float2(-0.3, -0.38);
                glint = max(glint, fade * smoothstep(0.45, 0.0, length(spot)));
                shade = max(shade, fade * smoothstep(0.55, 1.0, k) * (0.5 + 0.5 * saturate(d.y / radius)) * (1.0 - dome * 0.5));
            }
            // The trail: the way the drop came, from where it landed down to where it is, narrower
            // than the drop, clearing back into the blur behind it. The share of the way down at
            // this row gives the moment the drop passed it, and where it stood then.
            if (slide > 0.0 && screen.y > start.y && screen.y < at.y && abs(screen.x - start.x) < reach) {
                float down = saturate((screen.y - start.y) / max(at.y - start.y, 1.0));
                float then_slide = down * slide;
                float then_u = sqrt(then_slide);
                float then_sway = sin(then_slide * 5.0 + 6.28 * wind_hash(cycle + 8.3)) * 2.5 * then_slide;
                float2 then_at = start + float2(then_sway, 0.0) + drop_path(then_u, life, period, travel);
                float across = abs(screen.x - then_at.x);
                float behind = 1.0 - down;
                float trail = smoothstep(size * 0.55, size * 0.15, across) * (1.0 - behind) * fade;
                clear = max(clear, 0.8 * trail);
            }
        }
    }
}

// Lightning: now and then the whole screen's sky flashes (every surface at the
// same instant, from the wall clock), twice, then an afterglow dies away. The envelope, 0..1+.
float lightning_flash() {
    const float slot = 7.0;
    float n = floor(weather.z / slot);
    if (wind_hash(float2(n, 3.7)) > 0.1 + 0.8 * weather.w) {
        return 0.0;
    }
    float local = weather.z - n * slot - 4.0 * wind_hash(float2(n, 9.1));
    if (local < 0.0) {
        return 0.0;
    }
    float a = local / 0.05;
    float b = (local - 0.2) / 0.06;
    float first = exp(-a * a);
    float second = 0.8 * exp(-b * b);
    float after = 0.35 * exp(-local / 0.6);
    return first + second + after;
}

// The distance from `p` to the segment `a`-`b`, and how far along it the nearest point is (0..1).
float2 to_segment(float2 p, float2 a, float2 b) {
    float2 ab = b - a;
    float along = saturate(dot(p - a, ab) / max(dot(ab, ab), 1e-3));
    return float2(length(p - (a + ab * along)), along);
}

// The bolt of the strike `n`, on the whole desktop: a trunk of straight strokes broken at
// sharp angles, from a place at random along the top down to the bottom, that drifts to one side,
// then the other, by fits; and forks that leave it at random joints, shorter and fainter, that
// wander off downward and die. Every surface draws the same bolt, crossed by it or lit from afar.
static const int BOLT_JOINTS = 28;
static const int FORKS = 4;
static const int FORK_JOINTS = 9;

// From `p` (desktop pixels): x, the distance to the trunk; y, to the nearest fork, weighted by how
// faint it is there (a fork far from where it left draws as if further), left far when `forks` is
// false (the afterglow only needs the trunk); z, the share of the height down to the nearest
// point of the trunk.
float3 bolt_distance(float2 p, float n, bool forks) {
    float width = max(weather_desk.z, 1.0);
    float height = max(weather_desk.w, 1.0);
    float step = height / BOLT_JOINTS;
    float2 a = float2(weather_desk.x + width * (0.15 + 0.7 * wind_hash(float2(n, 13.7))), weather_desk.y);
    float drift = (wind_hash(float2(n, 2.3)) - 0.5) * 1.2;
    float trunk = 1e6;
    float down = 0.0;
    float fork = 1e6;
    for (int i = 0; i < BOLT_JOINTS; i++) {
        float2 h = float2(n * 1.7 + i, 31.0 + n);
        // Now and then the bolt changes its mind: a new lean, kept for a few strokes.
        if (wind_hash(h + 0.5) < 0.22) {
            drift = (wind_hash(h + 1.5) - 0.5) * 1.6;
        }
        float rise = step * (0.45 + 1.1 * wind_hash(h + 2.5));
        float kink = (wind_hash(h + 3.5) - 0.5) * 2.0;
        float2 b = a + float2((drift + 1.1 * kink * abs(kink)) * rise, rise);
        float2 d = to_segment(p, a, b);
        if (d.x < trunk) {
            trunk = d.x;
            down = (a.y + (b.y - a.y) * d.y - weather_desk.y) / height;
        }
        // A fork leaves at a few joints.
        int k = i % (BOLT_JOINTS / FORKS);
        if (forks && k == 2 + int(wind_hash(h + 4.5) * 3.0) && i < BOLT_JOINTS - 4) {
            float side = wind_hash(h + 5.5) < 0.5 ? -1.0 : 1.0;
            float2 f = b;
            float fork_step = step * (0.5 + 0.4 * wind_hash(h + 6.5));
            for (int j = 0; j < FORK_JOINTS; j++) {
                float2 g = float2(n * 2.9 + i * 13.0 + j, 57.0 + n);
                float lean = side * (0.6 + 0.9 * wind_hash(g + 0.5));
                float2 e = f + float2(lean + (wind_hash(g + 1.5) - 0.5) * 1.8, 0.7 + 0.6 * wind_hash(g + 2.5)) * fork_step;
                float2 fd = to_segment(p, f, e);
                // Fainter the further it went: seen as farther away.
                fork = min(fork, fd.x * (1.6 + (j + fd.y) * 0.45));
                f = e;
            }
        }
        a = b;
        if (a.y > weather_desk.y + height) {
            break;
        }
    }
    return float3(trunk, fork, down);
}

// The bolt of the strike at `screen` (desktop pixels): `core`, the filament itself, drawn from the
// top down in the first tens of milliseconds, then dying; `near`, 0..1, how close it fell, which
// weighs the light it throws here. 0 both outside a strike.
void lightning_bolt(float2 screen, out float core, out float near) {
    core = 0.0;
    near = 0.0;
    const float slot = 7.0;
    float n = floor(weather.z / slot);
    float local = weather.z - n * slot - 4.0 * wind_hash(float2(n, 9.1));
    if (local < 0.0 || local > 4.0) {
        return;
    }
    // Past 1.2 s the filament is gone: only the light it threw, from the trunk, is left.
    bool filament = local <= 1.2;
    float3 bolt = bolt_distance(screen, n, filament);
    near = exp(-bolt.x / max(weather_desk.z * 0.3, 1.0));
    float drawn = saturate(local / 0.04);
    if (bolt.z > drawn || !filament) {
        return;
    }
    float life = exp(-max(local - 0.05, 0.0) / 0.35);
    // The trunk thins as it goes down; the forks are a thread with a faint glow.
    float trunk = exp(-bolt.x / (1.6 - 0.6 * bolt.z)) + 0.35 * exp(-bolt.x / 8.0);
    float forks = 0.7 * exp(-bolt.y / 1.0) + 0.15 * exp(-bolt.y / 6.0);
    core = saturate((trunk + forks) * life);
}

float4 ps(float4 position : SV_Position) : SV_Target {
    float2 client = position.xy;
    float warp_cover = 1.0;
    if (warp_frame.x > 0.5) {
        // The target may be a stage wider than the client area: everything is given in the latter.
        float2 staged = position.xy - warp_frame.zw;
        client = unwarped(staged, warp_cover);
        if (warp_cover <= 0.0) {
            return float4(0.0, 0.0, 0.0, 0.0);
        }
        warp_delta = staged - client;
    }
    float2 center = (shape.xy + shape.zw) * 0.5;
    float2 half_size = (shape.zw - shape.xy) * 0.5;
    float2 p = client - center;
#if BODY
    // The liquid body: every side of the outline follows the ring. The box of this pixel is
    // the region with each side moved as far as the ring moved it where the pixel faces it. The
    // ring and the thickness live in the frame of the rising edge.
    float2 local = hill_local(client);
    float4 moved_by;
    float4 side_slopes;
    body_sides(local, moved_by, side_slopes);
    float4 lifted_local = hill_shape() + float4(-moved_by.x, -moved_by.y, moved_by.z, moved_by.w);
    float4 lifted = client_box(lifted_local);
    center = (lifted.xy + lifted.zw) * 0.5;
    half_size = (lifted.zw - lifted.xy) * 0.5;
    p = client - center;
    float distance = body_distance(client);
    float depth = max(-distance, 0.0);
    float stretch = clamp(depth * 0.6, 0.75, max(depth_width, 0.75));
    float2 slope = float2(
        body_distance(client + float2(stretch, 0.0)) - body_distance(client - float2(stretch, 0.0)),
        body_distance(client + float2(0.0, stretch)) - body_distance(client - float2(0.0, stretch)));
#else
    // The liquid top edge moves the top of the box at this x: the box, its center and the
    // distance follow it. `slope_x` is the slope of that edge, which tilts the light below.
    bool liquid_on = liquid_mode.y > 0.5;
    float slope_x = 0.0;
    float distance;
    if (liquid_on) {
        float along = hill_local(client).x;
        float4 lifted = lifted_shape(edge_height(along));
        slope_x = edge_slope(along);
        center = (lifted.xy + lifted.zw) * 0.5;
        half_size = (lifted.zw - lifted.xy) * 0.5;
        p = client - center;
        distance = liquid_outline(client);
    } else {
        distance = outline(p, half_size);
    }
    float depth = max(-distance, 0.0);
    // Outward normal, from the slope of the distance. Right at the edge it is the side of that
    // edge; deeper, the slope is taken over a wider stretch, so the two sides of a corner hand over
    // to each other gradually instead of along a diagonal. The outline itself does not move.
    float stretch = clamp(depth * 0.6, 0.75, max(depth_width, 0.75));
    float2 slope;
    if (liquid_on) {
        // The edge is no box: the slope of its own distance, by finite differences.
        slope = float2(
            liquid_outline(client + float2(stretch, 0.0)) - liquid_outline(client - float2(stretch, 0.0)),
            liquid_outline(client + float2(0.0, stretch)) - liquid_outline(client - float2(0.0, stretch)));
    } else {
        slope = float2(
            outline(p + float2(stretch, 0.0), half_size) - outline(p - float2(stretch, 0.0), half_size),
            outline(p + float2(0.0, stretch), half_size) - outline(p - float2(0.0, stretch), half_size));
    }
#endif
    float2 normal = slope / max(length(slope), 1e-4);

    // What the rim shows comes from further inside, along the normal; a thin ring at the very
    // edge bends the other way. The bend follows a quarter-circle bevel, or spreads evenly over
    // the depth as the curve says.
    float width = max(depth_width, 0.5);
    float ring_width = max(width * 0.25, 2.0);
    float inside = 1.0 - saturate(depth / width);
    float profile = lerp(1.0 - sqrt(max(1.0 - inside * inside, 0.0)), inside, curve);
    float bend = outer_ring * bevel(depth / ring_width) - refraction * profile;
    // Windy. On Custom Glass a gust raises the surface: the rim bends more where it
    // passes, and the ripples move what is behind. On Custom Blur the gust carries frost: the blur
    // thickens there and its crystals jitter what is seen.
    float4 windy = float4(0.0, 0.0, 0.0, 0.0);
    float frost = 0.0;
    float lod_at = lod;
    if (wind.x > 0.0) {
        if (wind.z > 0.5) {
            frost = wind_frost(client);
            if (frost > 0.004) {
                lod_at = clamp(max(lod, 0.0) + 3.2 * frost, 0.0, max(mips.x, 0.0));
                windy.xy = frost * 1.6 * float2(wind_noise(client / 3.1), wind_noise(client / 3.1 + 9.7));
            }
        } else {
            windy = wind_field(client);
            bend *= 1.0 + 1.2 * wind.x * windy.z;
        }
    }
    // Rainy: the drops move what is seen through them and clear the blur, with
    // their trails.
    float2 rain_offset = float2(0.0, 0.0);
    float rain_clear = 0.0;
    float rain_glint = 0.0;
    float rain_shade = 0.0;
    if (weather.x > 0.0) {
        rain_at(weather_frame.xy + client, rain_offset, rain_clear, rain_glint, rain_shade);
        lod_at = lerp(lod_at, max(lod_at - 3.0, -1.0), rain_clear);
    }
    // What the liquid alone moves: a content laid on top (`content_mode.y`) takes only this.
    float2 liquid_shift = float2(0.0, 0.0);
#if BODY
    // The liquid is a slab of varying thickness: where it slopes, what is behind is seen shifted up
    // the slope (a crest enlarges, a trough shrinks), and where it is thicker the rim bends more.
    float body_h = thickness_at(local);
    float2 body_g = client_vector(thickness_slope(local));
    bend *= 1.0 + body_optics.y * body_h;
    float2 lens_shift = body_optics.x * body_g;
    // Bounded, so that a big wave never pulls what is behind further than an icon can bear.
    float lens_length = length(lens_shift);
    if (body_optics.w > 0.0 && lens_length > body_optics.w) {
        lens_shift *= body_optics.w / lens_length;
    }
    liquid_shift = lens_shift;
    float2 shift = normal * bend + lens_shift;
#else
    float2 shift = normal * bend;
#endif

    // The middle swells like a drop: what is behind grows towards the middle and stays in place
    // on the whole outline, so straight lines curve and nothing jumps at the edge. One dome over
    // the surface, with no line where it would start or stop. Across its short side a shape
    // swells fully; along its long side it swells as much as the curve says, so that a Bar bulges
    // in its height without sliding its background sideways.
    float2 unit = p / max(half_size, 1.0);
    float2 fade = saturate(1.0 - unit * unit);
    float narrow = min(half_size.x, half_size.y) / max(max(half_size.x, half_size.y), 1.0);
    float lengthwise = lerp(narrow, 1.0, curve);
    float2 share = half_size.x >= half_size.y ? float2(lengthwise, 1.0) : float2(1.0, lengthwise);
    // A thick glass shows more than its own area: what is behind is drawn smaller, about
    // the middle, as a thick lens does; with the drop above, the edges small and the middle large.
    float2 base = client + p * thickness
        - p * share * ((1.0 - 1.0 / max(magnify, 1.0)) * fade.x * fade.y);
    base += windy.xy + rain_offset;
    float spread = abs(bend) * dispersion;

    // The content laid on top of the glass leaves the glass as it is under a window; the
    // content in the glass is read with it.
    bool on_top = layer_mode.x > 0.5 && content_mode.y > 0.5;
    bool in_glass = layer_mode.x > 0.5 && !on_top;
    float3 color;
    if (in_glass) {
        // The glass over the content: every read, each of the three of the dispersion too, is the
        // composite of backdrop, background colour and content at the bent position.
        if (spread > 1.5) {
            float3 sum = float3(0.0, 0.0, 0.0);
            float3 weights = float3(0.0, 0.0, 0.0);
            for (int step = 0; step < 8; step++) {
                float along = (step + 0.5) / 8.0;
                float3 weight = max(1.0 - abs(along - float3(0.0, 0.5, 1.0)) * 1.9, 0.0);
                sum += layered(base + shift * (1.0 + dispersion * (1.0 - 2.0 * along)), client) * weight;
                weights += weight;
            }
            color = sum / weights;
        } else if (spread > 0.35) {
            color.r = layered(base + shift * (1.0 + dispersion), client).r;
            color.g = layered(base + shift, client).g;
            color.b = layered(base + shift * (1.0 - dispersion), client).b;
        } else {
            color = layered(base + shift, client);
        }
    } else if (spread > 1.5) {
        // A wide fringe is a spectrum: read three times, it would show three pictures.
        float3 sum = float3(0.0, 0.0, 0.0);
        float3 weights = float3(0.0, 0.0, 0.0);
        for (int step = 0; step < 8; step++) {
            float along = (step + 0.5) / 8.0;
            float3 weight = max(1.0 - abs(along - float3(0.0, 0.5, 1.0)) * 1.9, 0.0);
            sum += read(base + shift * (1.0 + dispersion * (1.0 - 2.0 * along)), lod_at) * weight;
            weights += weight;
        }
        color = sum / weights;
    } else if (spread > 0.35) {
        color.r = read(base + shift * (1.0 + dispersion), lod_at).r;
        color.g = read(base + shift, lod_at).g;
        color.b = read(base + shift * (1.0 - dispersion), lod_at).b;
    } else {
        color = read(base + shift, lod_at);
    }

    // With the glass over the content, what comes from the backdrop alone (the light of its
    // surroundings, the contours, the washes) shows as much as the backdrop does.
    float see = 1.0;
    if (in_glass) {
        see = seen(base + shift, client);
    }

    // Light from around the glass spills onto its edge.
    if (light_spill > 0.0) {
        float spill = light_spill * exp(-depth / max(width * 0.8, 1.0)) * see;
        if (spill > 0.008) {
            float3 around = read(client + normal * (width * 0.8 + 6.0), 4.5);
            color = lerp(color, vivid(around, 1.5), spill);
        }
    }

    // The face of the glass. With the glass over the content, saturation and light floor have
    // already been put on the backdrop alone unless the mode asks for the whole composite.
    if (!in_glass || layer_mode.y > 0.5) {
        color = vivid(color, saturation);
        color = light_floor + color * (1.0 - light_floor);
    }

    // Chromatic motion: two washes of color taken from the brightness of what is seen through
    // the glass, each sliding on its own.
    if (motion_primary.w > 0.0) {
        color *= motion_secondary.w;
        float first = luma_of(read(moved(base + shift, center, motion_move_primary), motion_move_primary.w));
        first *= see;
        color = color * (1.0 - first * motion_primary.w) + motion_primary.rgb * first * motion_primary.w;
        float second = luma_of(read(moved(base + shift, center, motion_move_secondary), motion_move_secondary.w));
        second *= see;
        color = color * (1.0 - second * motion_primary.w) + motion_secondary.rgb * second * motion_primary.w;
    }

    // Neon contours: the contours of what is seen through the glass, drawn twice, in two colors
    // standing apart.
    if (neon_primary.w > 0.0) {
        float reach = max(neon_softness, 1.0);
        float2 apart = float2(neon_separation, -0.45 * neon_separation);
        float first = saturate(contours(moved(base + shift + apart, center, neon_move_primary), reach) * neon_move_primary.w);
        float second = saturate(contours(moved(base + shift - apart, center, neon_move_secondary), reach) * neon_move_primary.w);
        float glow = saturate(0.72 * neon_primary.w * first * see);
        color = color * (1.0 - glow) + neon_primary.rgb * glow;
        glow = saturate(0.58 * neon_primary.w * second * see);
        color = color * (1.0 - glow) + neon_secondary.rgb * glow;
    }

    // Windy: the crests of the ripples catch a little light where a gust passes; frost
    // whitens what it covers, takes some of its clarity, brightens its edges and glints here and
    // there.
    if (wind.x > 0.0) {
        if (wind.z > 0.5) {
            if (frost > 0.004) {
                float3 rime = float3(0.90, 0.94, 1.0) * (0.72 + 0.28 * luma_of(color));
                color = lerp(color, rime, 0.55 * frost);
                color = lerp(float3(luma_of(color), luma_of(color), luma_of(color)), color, 1.0 - 0.35 * frost);
                float edge = saturate(frost * (1.0 - frost) * 4.0);
                float glint = smoothstep(0.86, 1.0, wind_hash(floor(client / 1.5)));
                color = lerp(color, float3(1.0, 1.0, 1.0), saturate(0.08 * edge + 0.35 * glint * frost));
            }
        } else {
            color = lerp(color, float3(1.0, 1.0, 1.0), 0.14 * wind.x * windy.z * windy.w);
        }
    }

    // Rainy and Lightning: the drops catch light at their top and shade their lower edge; a
    // flash lights the face, more at the edge, as bright as Intensity says, and draws its filament.
    if (weather.x > 0.0) {
        color = lerp(color, color * 0.55, 0.6 * rain_shade);
        color = lerp(color, float3(1.0, 1.0, 1.0), 0.75 * rain_glint);
    }
    if (weather.y > 0.0 || weather_light.w > 0.0) {
        float flash = lightning_flash();
        if (flash > 0.002) {
            float core;
            float near;
            lightning_bolt(weather_frame.xy + client, core, near);
            float3 light = weather_light.xyz;
            float3 sky = lerp(float3(0.78, 0.84, 1.0), light, saturate(1.0 - min(light.r, min(light.g, light.b))));
            float edge = exp(-depth / max(depth_width, 4.0));
            // The light of the strike, the more the closer the bolt fell; then the bolt itself.
            float power = 2.0 * weather.y * (0.25 + 0.75 * near);
            color = lerp(color, sky, saturate(power * flash * (0.18 + 0.55 * edge)));
            color = lerp(color, lerp(float3(1.0, 1.0, 1.0), light, 0.5), saturate(2.0 * weather_light.w * core));
        }
    }

    // The light comes from the top left: it enters by the edge that faces it and leaves by the
    // opposite one. The curved part is shaded on the side of the light and brightened where the
    // light leaves the glass.
    //
    // Which side a point faces is asked of the four sides at once, each weighing less the further
    // it is: along a side it is that side, and near a corner the two that meet share it, from the
    // very tip of the corner inwards. A side read from the outline alone flips on the diagonal of
    // a corner, right where the rim is drawn. The depth of the shaded band is read the same way,
    // so the band turns the corner in an arc instead of a mitre.
    float gentle = max(depth_width, 4.0);
    float4 away = max(float4(p.x + half_size.x, half_size.x - p.x, p.y + half_size.y, half_size.y - p.y), 0.0);
    float4 weight = exp(-away / gentle);
    float2 sided = float2(weight.y - weight.x, weight.w - weight.z);
    // The rising edge leans with the liquid: on the top one its outward normal is (-slope, -1), and
    // the same turned on the others.
#if BODY
    // Every side leans with the ring: in the frame of the rising edge, the outward normal of the top
    // is (-slope, -1), of the bottom (slope, 1) (its arc length runs right to left), of the right
    // (1, -slope), of the left (-1, slope). Each weighs as near as the pixel is to it there.
    float2 local_p = local - (lifted_local.xy + lifted_local.zw) * 0.5;
    float2 local_half = (lifted_local.zw - lifted_local.xy) * 0.5;
    float4 local_away = max(float4(local_p.x + local_half.x, local_half.x - local_p.x, local_p.y + local_half.y, local_half.y - local_p.y), 0.0);
    float4 local_weight = exp(-local_away / gentle);
    float2 lean = float2(
        -side_slopes.y * local_weight.z + side_slopes.w * local_weight.w,
        -side_slopes.z * local_weight.y + side_slopes.x * local_weight.x);
    sided += client_vector(lean);
#else
    if (liquid_mode.y > 3.5) {
        sided.y -= slope_x * weight.y;
    } else if (liquid_mode.y > 2.5) {
        sided.y -= slope_x * weight.x;
    } else if (liquid_mode.y > 1.5) {
        sided.x -= slope_x * weight.w;
    } else {
        sided.x -= slope_x * weight.z;
    }
#endif
    float2 faced = length(sided) > 1e-4 ? sided / length(sided) : normal;
    float deep = max(-gentle * log(max(weight.x + weight.y + weight.z + weight.w, 1e-6)), 0.0);
    float2 around = p / max(half_size, 1.0);
    float2 turned = lerp(faced, around / max(length(around), 1e-4), 0.35);
    float facing = dot(turned / max(length(turned), 1e-4), float2(-0.7071, -0.7071));
    float near = max(facing, 0.0);
    float far = max(-facing, 0.0);
    float body = 1.0 - smoothstep(0.0, max(width, 1.0), deep);
    color *= 1.0 - inner_shade * body * body * near;
    color = lerp(color, float3(1.0, 1.0, 1.0), inner_glow * body * body * far);

    // The edge turns away from the eye: a dark line right inside the outline, except where the
    // light leaves.
    float dark = exp(-depth * depth / 1.2) * (1.0 - 0.92 * smoothstep(0.1, 0.8, far));
    color *= 1.0 - 0.6 * dark_edge * dark;

    // The light gathers on the two corners it crosses rather than along whole sides.
    float thick = max(rim_width, 0.5);
    float line_at = (depth - thick * 0.9) / (thick * 0.85);
    float thin = exp(-line_at * line_at);
    float caught = 0.06 + (1.0 - 0.9 * dark_edge) * pow(near, 2.2) + pow(far, 1.8);
    color = lerp(color, float3(1.0, 1.0, 1.0), saturate(rim * thin * min(caught, 1.0)));
#if BODY
    // The slopes of the liquid that face the light from the top left catch it; the others darken.
    // The light of a slope is held below white: a steep one glints, it does not burn out.
    float catchlight = (body_g.x + body_g.y) * 0.7071 * body_optics.z;
    color = lerp(color, float3(1.0, 1.0, 1.0), clamp(catchlight, 0.0, CATCHLIGHT_MOST));
    color *= 1.0 - 0.6 * saturate(-catchlight);
#endif
    if (on_top) {
        // The background colour, then the content, over the finished glass, as a window over it
        // would be; the content read where the liquid's lens moves it, in the share asked.
        color = lerp(color, tint_color.rgb, tint_color.a);
        float2 size;
        content_tex.GetDimensions(size.x, size.y);
        float4 above = content_tex.SampleLevel(content_smp, on_owner(client + liquid_shift * layer_mode.z) / size, 0.0);
        if (content_mode.x > 0.0) {
            float3 toned = vivid(above.rgb, saturation);
            toned = light_floor * above.a + toned * (1.0 - light_floor);
            above.rgb = lerp(above.rgb, toned, content_mode.x);
        }
        color = above.rgb + saturate(color) * (1.0 - above.a);
    }
    if (layer_mode.w > 0.5) {
        // The outline is cut here, not by Direct2D: premultiplied, a pixel wide at the edge.
        float cover = saturate(0.5 - distance) * warp_cover;
        return float4(saturate(color) * warp_shade * cover, cover);
    }
    return float4(saturate(color), 1.0);
}
