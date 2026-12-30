//! The update dot: a 7 px round dot in `primary_500` that tells a release waits. It sits on
//! the group segment of the breadcrumb (not on the Updates page) and at the end of the Updates row
//! of the page menu, for as long as the core signals an update ([`UpdateStatus::signalled`]),
//! whether or not the Bar's element was hidden. The Overview card keeps its own state.
//!
//! Motion: three pulses (a `primary_200` glow around the dot, a raised cosine over 2.2 s) when the
//! dot appears,
//! then it stays fixed. The pulses count from the moment the status first signals a release (the
//! window opening with an offer, or a new version); `loof_settings_model::update` keeps the
//! schedule as pure functions. The window redraws only while a pulse is running. Under reduced
//! motion (Windows "Animation effects" off) there is no pulse: the dot alone.
//!
//! [`UpdateStatus::signalled`]: loof_ipc::update::UpdateStatus::signalled

use std::time::Instant;

use gpui::{BoxShadow, Context, Div, Task, div, point, prelude::*, px};
use loof_gpui_kit::tokens::Tokens;
use loof_settings_model::update::{DotPulse, PULSE_FRAME};

use crate::app::Shell;
use crate::motion::reduced_motion;

/// The dot's diameter.
pub(crate) const DOT_SIZE: f32 = 7.;
/// The most opaque the glow gets.
const GLOW_ALPHA: f32 = 0.55;

/// What Settings remembers of the dot: when it appeared, and the redraw clock of its pulses.
#[derive(Default)]
pub(crate) struct Ui {
    pulse: DotPulse,
    ticker: Option<Task<()>>,
}

/// The dot, mid-pulse (`glow` from 0 to 1) or still (0). The call, as the Bar draws it: the dot
/// rests on primary 500, only its halo is primary 200, and pulses; under reduced
/// motion there is no halo (`glow` stays 0).
pub(crate) fn update_dot(t: &Tokens, glow: f32, _reduced: bool) -> Div {
    let c = t.colors;
    div()
        .flex_none()
        .size(px(DOT_SIZE))
        .rounded_full()
        .bg(c.primary_500)
        .when(glow > 0., |dot| {
            dot.shadow(vec![BoxShadow {
                color: c.primary_200.opacity(GLOW_ALPHA * glow),
                offset: point(px(0.), px(0.)),
                blur_radius: px(6.),
                spread_radius: px(1. + 3. * glow),
            }])
        })
}

impl Shell {
    /// Notes the release the status signals: the pulses start when a dot appears. Called whenever
    /// the status changes.
    pub(crate) fn sync_update_dot(&mut self, cx: &mut Context<Self>) {
        let signalled = self
            .conn
            .update
            .as_ref()
            .and_then(|status| status.signalled())
            .map(|available| available.version.as_str());
        let started = self.update_dot.pulse.observe(signalled, Instant::now());
        if started && !reduced_motion() {
            self.start_update_pulses(cx);
        }
    }

    /// The glow around the dot now, and whether the dot shows its reduced-motion colour.
    pub(crate) fn update_dot_look(&self) -> (f32, bool) {
        let reduced = reduced_motion();
        (self.update_dot.pulse.glow(Instant::now(), reduced), reduced)
    }

    /// Redraws the window at the pulse's pace until the third pulse ends, then stops.
    fn start_update_pulses(&mut self, cx: &mut Context<Self>) {
        // A task replaced is a task dropped: a new version starts the clock afresh.
        self.update_dot.ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PULSE_FRAME).await;
                let going = this
                    .update(cx, |shell, cx| {
                        cx.notify();
                        shell
                            .update_dot
                            .pulse
                            .pulsing(Instant::now(), reduced_motion())
                    })
                    .unwrap_or(false);
                if !going {
                    break;
                }
            }
        }));
    }
}
