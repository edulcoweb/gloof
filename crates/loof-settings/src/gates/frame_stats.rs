//! Frame time measurement, for lack of better: GPUI 0.2.2 exposes neither the duration of a frame
//! nor the GPU. Two probes (zero-size elements) bracket it:
//!
//! - the head probe notes the instant the frame's layout begins (`request_layout`);
//! - the tail probe notes the one at which the painting of the tree ends (`paint`).
//!
//! Their difference is the frame's CPU time (layout, preparation, painting of the element tree,
//! construction of the visible rows included); it excludes GPU rendering and presentation. The
//! interval between two head probes is the real cadence: 16.7 ms at 60 Hz when nothing delays the
//! frame, more if the frame overruns. Since frames are painted only on invalidation, the scrolling
//! bench provokes one per refresh.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement, LayoutId,
    Pixels, Style, Window,
};

/// Cap on the samples kept (close to 70 s at 60 Hz).
const CAPACITY: usize = 4096;

#[derive(Debug, Default)]
pub struct FrameStats {
    recording: bool,
    frame_start: Option<Instant>,
    previous_start: Option<Instant>,
    cpu_ms: Vec<f32>,
    interval_ms: Vec<f32>,
    /// Rows built in the busiest frame.
    rows_peak: usize,
    rows_this_frame: usize,
}

impl FrameStats {
    /// Clears the measurements and starts recording.
    pub fn start(&mut self) {
        *self = Self {
            recording: true,
            ..Self::default()
        };
    }

    pub fn stop(&mut self) {
        self.recording = false;
    }

    fn begin_frame(&mut self, now: Instant) {
        if !self.recording {
            return;
        }
        if let Some(previous) = self.previous_start
            && self.interval_ms.len() < CAPACITY
        {
            self.interval_ms
                .push(now.duration_since(previous).as_secs_f32() * 1000.);
        }
        self.previous_start = Some(now);
        self.frame_start = Some(now);
        self.rows_this_frame = 0;
    }

    fn end_frame(&mut self, now: Instant) {
        if !self.recording {
            return;
        }
        if let Some(start) = self.frame_start.take()
            && self.cpu_ms.len() < CAPACITY
        {
            self.cpu_ms
                .push(now.duration_since(start).as_secs_f32() * 1000.);
        }
        self.rows_peak = self.rows_peak.max(self.rows_this_frame);
    }

    /// A row was built in the current frame.
    pub fn row_built(&mut self) {
        self.rows_this_frame += 1;
    }

    pub fn summary(&self) -> Summary {
        Summary {
            frames: self.cpu_ms.len(),
            cpu: Percentiles::of(&self.cpu_ms),
            interval: Percentiles::of(&self.interval_ms),
            intervals_over_20ms: self.interval_ms.iter().filter(|&&ms| ms > 20.).count(),
            intervals_over_33ms: self.interval_ms.iter().filter(|&&ms| ms > 33.4).count(),
            rows_peak: self.rows_peak,
        }
    }
}

/// Distribution of a series in milliseconds.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Percentiles {
    pub mean: f32,
    pub p50: f32,
    pub p95: f32,
    pub p99: f32,
    pub max: f32,
}

impl Percentiles {
    pub fn of(samples: &[f32]) -> Self {
        if samples.is_empty() {
            return Self::default();
        }
        let mut sorted = samples.to_vec();
        sorted.sort_by(f32::total_cmp);
        // Nearest rank: the smallest sample covering the requested fraction.
        let at = |fraction: f32| {
            let rank = (fraction * sorted.len() as f32).ceil() as usize;
            sorted[rank.clamp(1, sorted.len()) - 1]
        };
        Self {
            mean: sorted.iter().sum::<f32>() / sorted.len() as f32,
            p50: at(0.50),
            p95: at(0.95),
            p99: at(0.99),
            max: sorted[sorted.len() - 1],
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Summary {
    pub frames: usize,
    /// CPU time of the frame (head probe to tail probe).
    pub cpu: Percentiles,
    /// Interval between two consecutive frames.
    pub interval: Percentiles,
    pub intervals_over_20ms: usize,
    pub intervals_over_33ms: usize,
    pub rows_peak: usize,
}

impl Summary {
    pub fn describe(&self) -> String {
        format!(
            "{} frames | interval ms: mean {:.1}, p50 {:.1}, p95 {:.1}, p99 {:.1}, max {:.1} \
             ({} over 20 ms, {} over 33 ms) | CPU ms: mean {:.2}, p95 {:.2}, max {:.2} | \
             rows built per frame, peak: {}",
            self.frames,
            self.interval.mean,
            self.interval.p50,
            self.interval.p95,
            self.interval.p99,
            self.interval.max,
            self.intervals_over_20ms,
            self.intervals_over_33ms,
            self.cpu.mean,
            self.cpu.p95,
            self.cpu.max,
            self.rows_peak,
        )
    }

    pub fn as_json(&self) -> serde_json::Value {
        let p = |p: &Percentiles| serde_json::json!({"mean": p.mean, "p50": p.p50, "p95": p.p95, "p99": p.p99, "max": p.max});
        serde_json::json!({
            "frames": self.frames,
            "interval_ms": p(&self.interval),
            "cpu_ms": p(&self.cpu),
            "intervals_over_20ms": self.intervals_over_20ms,
            "intervals_over_33ms": self.intervals_over_33ms,
            "rows_built_per_frame_peak": self.rows_peak,
        })
    }
}

pub type SharedStats = Rc<RefCell<FrameStats>>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Edge {
    Begin,
    End,
}

/// Zero-size probe; to be placed as the first (`FrameProbe::begin`) and last (`end`) child of the
/// window root.
pub struct FrameProbe {
    stats: SharedStats,
    edge: Edge,
}

impl FrameProbe {
    pub fn begin(stats: &SharedStats) -> Self {
        Self {
            stats: stats.clone(),
            edge: Edge::Begin,
        }
    }

    pub fn end(stats: &SharedStats) -> Self {
        Self {
            stats: stats.clone(),
            edge: Edge::End,
        }
    }
}

impl IntoElement for FrameProbe {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for FrameProbe {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        if self.edge == Edge::Begin {
            self.stats.borrow_mut().begin_frame(Instant::now());
        }
        (window.request_layout(Style::default(), [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        _window: &mut Window,
        _cx: &mut App,
    ) {
        if self.edge == Edge::End {
            self.stats.borrow_mut().end_frame(Instant::now());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn percentiles_use_the_nearest_rank() {
        let samples: Vec<f32> = (1..=100).map(|n| n as f32).collect();
        let p = Percentiles::of(&samples);
        assert_eq!((p.p50, p.p95, p.p99, p.max), (50., 95., 99., 100.));
        assert_eq!(p.mean, 50.5);
        assert_eq!(Percentiles::of(&[]), Percentiles::default());
        let one = Percentiles::of(&[7.]);
        assert_eq!((one.p50, one.p99, one.max), (7., 7., 7.));
    }

    #[test]
    fn frames_are_only_recorded_while_recording() {
        let mut stats = FrameStats::default();
        let t0 = Instant::now();
        stats.begin_frame(t0);
        stats.end_frame(t0 + Duration::from_millis(2));
        assert_eq!(stats.summary().frames, 0);

        stats.start();
        for frame in 0..4u32 {
            let begin = t0 + Duration::from_millis(17 * u64::from(frame));
            stats.begin_frame(begin);
            stats.row_built();
            stats.row_built();
            stats.end_frame(begin + Duration::from_millis(3));
        }
        let summary = stats.summary();
        assert_eq!(summary.frames, 4);
        // Four frames, three intervals of 17 ms.
        assert!((summary.interval.mean - 17.).abs() < 0.01);
        assert_eq!(summary.intervals_over_20ms, 0);
        assert!((summary.cpu.max - 3.).abs() < 0.01);
        assert_eq!(summary.rows_peak, 2);

        stats.stop();
        stats.begin_frame(t0 + Duration::from_secs(1));
        assert_eq!(stats.summary().frames, 4);
    }

    #[test]
    fn long_intervals_are_counted() {
        let mut stats = FrameStats::default();
        stats.start();
        let t0 = Instant::now();
        for at in [0u64, 16, 50, 66, 120] {
            let begin = t0 + Duration::from_millis(at);
            stats.begin_frame(begin);
            stats.end_frame(begin + Duration::from_millis(1));
        }
        let summary = stats.summary();
        // Intervals: 16, 34, 16, 54.
        assert_eq!(summary.intervals_over_20ms, 2);
        assert_eq!(summary.intervals_over_33ms, 2);
    }
}
