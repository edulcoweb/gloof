//! Xiaolin Wu's color quantizer ("Efficient Statistical Computations for Optimal Color
//! Quantization", Graphics Gems II, 1991): a 3D histogram of 5 bits per channel with cumulative
//! moments, cut recursively where the between-class variance is largest.
//!
//! All moments are exact integers; floating point only appears in the variance comparisons, which
//! are evaluated in a fixed order. There is no randomness: the same histogram always gives the same
//! boxes, whatever the order in which pixels were added.

/// Histogram side: 32 bins per channel plus the zero row the cumulative moments need.
const SIDE: usize = 33;
const CELLS: usize = SIDE * SIDE * SIDE;

/// Weighted moments of a set of pixels: total weight, per-channel weighted sums and the weighted
/// sum of squared channels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Moment {
    weight: i64,
    r: i64,
    g: i64,
    b: i64,
    squares: i64,
}

impl std::ops::Add for Moment {
    type Output = Self;
    fn add(self, other: Self) -> Self {
        Self {
            weight: self.weight + other.weight,
            r: self.r + other.r,
            g: self.g + other.g,
            b: self.b + other.b,
            squares: self.squares + other.squares,
        }
    }
}

impl std::ops::Sub for Moment {
    type Output = Self;
    fn sub(self, other: Self) -> Self {
        Self {
            weight: self.weight - other.weight,
            r: self.r - other.r,
            g: self.g - other.g,
            b: self.b - other.b,
            squares: self.squares - other.squares,
        }
    }
}

impl Moment {
    /// `|sum|² / weight`, the part of the variance a split tries to maximize.
    fn spread(self) -> f64 {
        let (r, g, b) = (self.r as f64, self.g as f64, self.b as f64);
        (r * r + g * g + b * b) / self.weight as f64
    }
}

fn index(r: usize, g: usize, b: usize) -> usize {
    (r * SIDE + g) * SIDE + b
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Axis {
    Red,
    Green,
    Blue,
}

/// A box of histogram cells, lower bounds exclusive and upper bounds inclusive (Wu's convention).
#[derive(Clone, Copy, Debug)]
struct Cube {
    low: [usize; 3],
    high: [usize; 3],
}

impl Cube {
    fn volume(&self) -> usize {
        (0..3)
            .map(|axis| self.high[axis] - self.low[axis])
            .product()
    }
}

/// A weighted pixel histogram. Weights and pixel counts must stay small enough for `i64` sums:
/// the caller caps the number of samples (see `extract::MAX_SAMPLES_CAP`).
pub(crate) struct Histogram {
    moments: Vec<Moment>,
}

/// One box of the result: its total weight and weighted channel sums.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Cluster {
    pub weight: i64,
    pub sum: [i64; 3],
}

impl Cluster {
    /// The weighted mean color, rounded half up in integers.
    pub fn mean(&self) -> [u8; 3] {
        self.sum
            .map(|sum| ((2 * sum + self.weight) / (2 * self.weight)).clamp(0, 255) as u8)
    }
}

impl Histogram {
    pub fn new() -> Self {
        Self {
            moments: vec![Moment::default(); CELLS],
        }
    }

    pub fn add(&mut self, [r, g, b]: [u8; 3], weight: i64) {
        let cell = index(
            usize::from(r >> 3) + 1,
            usize::from(g >> 3) + 1,
            usize::from(b >> 3) + 1,
        );
        let (r, g, b) = (i64::from(r), i64::from(g), i64::from(b));
        self.moments[cell] = self.moments[cell]
            + Moment {
                weight,
                r: weight * r,
                g: weight * g,
                b: weight * b,
                squares: weight * (r * r + g * g + b * b),
            };
    }

    /// Turns the per-cell moments into cumulative ones: cell (r, g, b) then holds the sum over
    /// every cell (r', g', b') with r' ≤ r, g' ≤ g and b' ≤ b.
    fn accumulate(&mut self) {
        for r in 1..SIDE {
            let mut area = [Moment::default(); SIDE];
            for g in 1..SIDE {
                let mut line = Moment::default();
                for (b, column) in area.iter_mut().enumerate().skip(1) {
                    let cell = index(r, g, b);
                    line = line + self.moments[cell];
                    *column = *column + line;
                    self.moments[cell] = self.moments[index(r - 1, g, b)] + *column;
                }
            }
        }
    }

    fn at(&self, r: usize, g: usize, b: usize) -> Moment {
        self.moments[index(r, g, b)]
    }

    /// The moments of every cell inside `cube` (inclusion-exclusion over its eight corners).
    fn volume(&self, cube: &Cube) -> Moment {
        let ([r0, g0, b0], [r1, g1, b1]) = (cube.low, cube.high);
        self.at(r1, g1, b1) - self.at(r1, g1, b0) - self.at(r1, g0, b1) + self.at(r1, g0, b0)
            - self.at(r0, g1, b1)
            + self.at(r0, g1, b0)
            + self.at(r0, g0, b1)
            - self.at(r0, g0, b0)
    }

    fn variance(&self, cube: &Cube) -> f64 {
        if cube.volume() <= 1 {
            return 0.;
        }
        let moment = self.volume(cube);
        if moment.weight == 0 {
            return 0.;
        }
        moment.squares as f64 - moment.spread()
    }

    /// The best cut of `cube` along `axis`: the score to maximize and the cut position.
    fn maximize(&self, cube: &Cube, axis: Axis, whole: Moment) -> (f64, Option<usize>) {
        let dimension = axis as usize;
        let mut best = (0., None);
        for position in cube.low[dimension] + 1..cube.high[dimension] {
            let mut lower = *cube;
            lower.high[dimension] = position;
            let half = self.volume(&lower);
            let rest = whole - half;
            if half.weight == 0 || rest.weight == 0 {
                continue;
            }
            let score = half.spread() + rest.spread();
            if score > best.0 {
                best = (score, Some(position));
            }
        }
        best
    }

    /// Splits `cube` in two along its best axis; `None` when no cut leaves weight on both sides.
    fn cut(&self, cube: &mut Cube) -> Option<Cube> {
        let whole = self.volume(cube);
        let (red, red_at) = self.maximize(cube, Axis::Red, whole);
        let (green, green_at) = self.maximize(cube, Axis::Green, whole);
        let (blue, blue_at) = self.maximize(cube, Axis::Blue, whole);
        let (axis, position) = if red >= green && red >= blue {
            (Axis::Red, red_at?)
        } else if green >= red && green >= blue {
            (Axis::Green, green_at?)
        } else {
            (Axis::Blue, blue_at?)
        };
        let dimension = axis as usize;
        let mut upper = *cube;
        upper.low[dimension] = position;
        cube.high[dimension] = position;
        Some(upper)
    }

    /// Quantizes into at most `max_colors` non-empty clusters (at least one when any weight was
    /// added), in the order the algorithm produced them.
    pub fn quantize(mut self, max_colors: usize) -> Vec<Cluster> {
        self.accumulate();
        let mut cubes = vec![Cube {
            low: [0; 3],
            high: [SIDE - 1; 3],
        }];
        let mut variances = vec![0.];
        let mut next = 0;
        while cubes.len() < max_colors.max(1) {
            if let Some(upper) = self.cut(&mut cubes[next]) {
                variances[next] = self.variance(&cubes[next]);
                variances.push(self.variance(&upper));
                cubes.push(upper);
            } else {
                variances[next] = 0.;
            }
            // Strict comparison: the earliest box wins a tie, independently of float noise order.
            next = 0;
            let mut largest = variances[0];
            for (candidate, &variance) in variances.iter().enumerate().skip(1) {
                if variance > largest {
                    largest = variance;
                    next = candidate;
                }
            }
            if largest <= 0. {
                break;
            }
        }
        cubes
            .iter()
            .map(|cube| self.volume(cube))
            .filter(|moment| moment.weight > 0)
            .map(|moment| Cluster {
                weight: moment.weight,
                sum: [moment.r, moment.g, moment.b],
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinct_colors_end_in_distinct_clusters_with_exact_means() {
        let mut histogram = Histogram::new();
        histogram.add([255, 0, 0], 3);
        histogram.add([0, 0, 255], 1);
        histogram.add([0, 200, 0], 2);
        let mut clusters = histogram.quantize(8);
        clusters.sort_by_key(|cluster| std::cmp::Reverse(cluster.weight));
        let means: Vec<_> = clusters.iter().map(Cluster::mean).collect();
        assert_eq!(means, vec![[255, 0, 0], [0, 200, 0], [0, 0, 255]]);
    }

    #[test]
    fn one_color_and_an_empty_histogram() {
        let mut histogram = Histogram::new();
        histogram.add([12, 34, 56], 10);
        let clusters = histogram.quantize(16);
        assert_eq!(clusters.len(), 1);
        assert_eq!(clusters[0].mean(), [12, 34, 56]);
        assert!(Histogram::new().quantize(16).is_empty());
    }

    #[test]
    fn the_cluster_count_is_capped() {
        let mut histogram = Histogram::new();
        for r in (0..=255u8).step_by(8) {
            for g in (0..=255u8).step_by(32) {
                histogram.add([r, g, 128], 1);
            }
        }
        let clusters = histogram.quantize(5);
        assert_eq!(clusters.len(), 5);
        assert_eq!(clusters.iter().map(|c| c.weight).sum::<i64>(), 32 * 8);
    }
}
