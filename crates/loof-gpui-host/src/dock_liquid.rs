//! The time-based form of the Dock's drag spring ([`drag_map`]): the drag spring was integrated once
//! per frame, so it ran faster on a faster screen. (The liquid the items float on, is
//! `loof_style::liquid`.)

/// The map of the drag spring over `frames` frames of the reference screen (60 Hz), acting on
/// `(offset from the target, velocity per frame)`.
///
/// The Dock's drag spring was `v = (v + (target - x) * spring) * momentum; x += v` once per frame:
/// a linear map `M`. `M^p` is the same spring over `p` frames, in closed form from the eigenvalues
/// of `M`, so one step of any length gives the trajectory the 60 Hz frames give (and two half steps
/// give one whole one). `None` when `M` has no real power (a degenerate spring or momentum): the
/// caller then runs whole frames.
pub fn drag_map(spring: f32, momentum: f32, frames: f32) -> Option<[[f32; 2]; 2]> {
    let (s, m, p) = (f64::from(spring), f64::from(momentum), f64::from(frames));
    let det = m;
    if det <= 0. || !det.is_finite() || !s.is_finite() {
        return None;
    }
    let trace = 1. + m - m * s;
    let a = [[1. - m * s, m], [-m * s, m]];
    let disc = trace * trace - 4. * det;
    let out = if disc < -1e-12 {
        // Complex pair r e^(+-i theta): M^p = r^p (cos(p theta) I + sin(p theta) / sin(theta) (M/r - cos(theta) I)).
        let r = det.sqrt();
        let cos = trace / (2. * r);
        let theta = cos.clamp(-1., 1.).acos();
        let sin = theta.sin();
        if sin.abs() < 1e-9 {
            return None;
        }
        let (c, k) = ((p * theta).cos(), (p * theta).sin() / sin);
        let scale = r.powf(p);
        let mut out = [[0.; 2]; 2];
        for i in 0..2 {
            for j in 0..2 {
                let id = if i == j { 1. } else { 0. };
                out[i][j] = scale * (c * id + k * (a[i][j] / r - cos * id));
            }
        }
        out
    } else if disc > 1e-12 {
        // Two real eigenvalues: M^p = (l1^p (M - l2 I) - l2^p (M - l1 I)) / (l1 - l2).
        let root = disc.sqrt();
        let (l1, l2) = ((trace + root) / 2., (trace - root) / 2.);
        if l1 <= 0. || l2 <= 0. {
            return None;
        }
        let (p1, p2) = (l1.powf(p), l2.powf(p));
        let mut out = [[0.; 2]; 2];
        for i in 0..2 {
            for j in 0..2 {
                let id = if i == j { 1. } else { 0. };
                out[i][j] = (p1 * (a[i][j] - l2 * id) - p2 * (a[i][j] - l1 * id)) / (l1 - l2);
            }
        }
        out
    } else {
        return None;
    };
    Some(out.map(|row| row.map(|v| v as f32)))
}

/// Frames per second of the screen the per-frame constants of the Dock were tuned on.
pub const REFERENCE_FPS: f32 = 60.;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_drag_spring_over_one_frame_is_the_old_frame() {
        let (spring, momentum) = (0.18, 0.8);
        let map = drag_map(spring, momentum, 1.).expect("a spring");
        for (y, v) in [(-90., 0.), (30., 4.), (-5., -12.)] {
            // v' = (v + (target - x) * spring) * momentum; x' = x + v', with y = x - target.
            let nv = (v + -y * spring) * momentum;
            let ny = y + nv;
            let (my, mv) = (map[0][0] * y + map[0][1] * v, map[1][0] * y + map[1][1] * v);
            assert!((my - ny).abs() < 1e-3 && (mv - nv).abs() < 1e-3, "{y} {v}");
        }
    }

    #[test]
    fn the_drag_spring_halves_compose_into_the_whole() {
        for (spring, momentum) in [(0.18, 0.8), (0.3, 0.6), (0.05, 0.95), (0.9, 0.3)] {
            let whole = drag_map(spring, momentum, 1.);
            let half = drag_map(spring, momentum, 0.5);
            let (Some(w), Some(h)) = (whole, half) else {
                continue;
            };
            for i in 0..2 {
                for j in 0..2 {
                    let composed = h[i][0] * h[0][j] + h[i][1] * h[1][j];
                    assert!(
                        (composed - w[i][j]).abs() < 1e-3,
                        "{spring} {momentum} [{i}][{j}] {composed} vs {}",
                        w[i][j]
                    );
                }
            }
        }
    }

    #[test]
    fn a_degenerate_drag_spring_has_no_closed_form() {
        assert!(drag_map(0.18, 0., 1.).is_none());
        assert!(drag_map(f32::NAN, 0.8, 1.).is_none());
    }
}
