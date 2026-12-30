//! The Flyout of the Media Module of the Bar. Its chip is in `../media.rs`.
//!
//! Above the bottom action: the track (large cover, title, artist and album), its progress, the
//! three transport buttons and, from two sessions, the list of sessions, where "Automatic" follows
//! Windows and a pick follows that session until it closes. The progress is read-only and the host
//! interpolates it from the position of the detail: the Flyout asks for the detail when it opens and
//! when the topic's `rev` moves, never at a cadence, and ticks once a second only while a track with
//! a timeline plays.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{Context, FontWeight, SharedString, div, img, prelude::*, px, relative};
use loof_ipc::media::{MediaDetail, MediaState, Playback, method};
use loof_style::artwork::Transport;
use serde_json::{Value, json};

use crate::module_flyout::{
    Feed, Ink, Line, ModuleFlyout, NOW_TEXT, NOW_TOP, Parts, State, Target,
};
use crate::popup::nav::Look;

/// Whether a click on the chip opens this Flyout.
pub(super) fn has_flyout() -> bool {
    true
}

/// The Flyout asks once, on opening, and again when the topic's `rev` moves.
pub(super) fn cadence() -> Option<Duration> {
    None
}

/// Whether this Module's open Flyout may tick at all (it then asks [`ticks`] every second).
pub(super) fn ticks_module() -> bool {
    true
}

/// Whether the open Flyout has a progress that moves: a track with a timeline that plays.
pub(super) fn ticks(detail: Option<&Value>) -> bool {
    read(detail).is_some_and(|detail| {
        detail.state.playback == Playback::Playing
            && detail.duration_ms.is_some()
            && detail.position_ms.is_some()
    })
}

fn read(detail: Option<&Value>) -> Option<MediaDetail> {
    detail.and_then(|detail| serde_json::from_value(detail.clone()).ok())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

/// `1:42`, or `1:02:42` from an hour.
pub(super) fn clock(ms: u64) -> String {
    let seconds = ms / 1_000;
    let (hours, minutes, seconds) = (seconds / 3_600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// The position at `now_ms`: the one the detail carried, running on at the track's rate while it
/// plays, never past the end.
pub(super) fn position_at(detail: &MediaDetail, now_ms: u64) -> Option<(u64, u64)> {
    let (position, duration) = (detail.position_ms?, detail.duration_ms?);
    if duration == 0 {
        return None;
    }
    let mut at = position;
    if detail.state.playback == Playback::Playing && detail.rate.is_finite() && detail.rate > 0. {
        at += (now_ms.saturating_sub(detail.at_ms) as f64 * detail.rate) as u64;
    }
    Some((at.min(duration), duration))
}

/// A label that outlives the Flyout: `Line::Action` holds a `&'static str`, and the name of an
/// application is not one. A few names at most, ever, so each is kept once.
fn interned(label: String) -> &'static str {
    static KEPT: LazyLock<Mutex<HashMap<String, &'static str>>> = LazyLock::new(Mutex::default);
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(label) = kept.get(&label) {
        return label;
    }
    let leaked: &'static str = Box::leak(label.clone().into_boxed_str());
    kept.insert(label, leaked);
    leaked
}

fn playback_word(playback: Playback) -> &'static str {
    match playback {
        Playback::Playing => "Playing",
        Playback::Paused => "Paused",
        Playback::Stopped => "Stopped",
    }
}

/// The lines above the bottom action. `parts.options` are the options of the Module's
/// declaration, `feed.value` the last value of its topic, and `detail` the raw answer of
/// `system.module_detail` for `media`, `None` before the first one.
pub(super) fn lines(
    _parts: &Parts,
    detail: Option<&Value>,
    feed: &Feed,
    _state: &State,
) -> Vec<Line> {
    let detail = read(detail);
    // The topic is the freshest word on the track; the detail answers while it is still silent.
    let topic = feed
        .value
        .as_ref()
        .and_then(|value| serde_json::from_value::<MediaState>(value.clone()).ok())
        .or(detail.as_ref().map(|detail| detail.state.clone()));
    let Some(known) = topic.filter(|known| known.present) else {
        // The session ended while the Flyout was open.
        return vec![
            Line::Header {
                title: "Now playing",
                value: None,
                muted: true,
                warn: false,
            },
            Line::Message("Nothing is playing."),
        ];
    };
    let subtitle = detail
        .as_ref()
        .map(|detail| detail.album.trim())
        .filter(|album| !album.is_empty())
        .map_or_else(
            || known.artist.clone(),
            |album| {
                if known.artist.trim().is_empty() {
                    album.to_owned()
                } else {
                    format!("{} · {album}", known.artist.trim())
                }
            },
        );
    let mut lines = vec![
        Line::Header {
            title: "Now playing",
            value: Some(known.app.clone()),
            muted: true,
            warn: false,
        },
        Line::Now {
            cover: known.cover.clone(),
            icon: known.app_icon.clone(),
            title: known.title.clone(),
            subtitle,
        },
    ];
    // No timeline (a live stream, an application that reports none): no progress line.
    if let Some((position, duration)) = detail
        .as_ref()
        .and_then(|detail| position_at(detail, now_ms()))
    {
        lines.push(Line::Progress {
            fraction: position as f32 / duration as f32,
            position: clock(position),
            duration: clock(duration),
        });
    }
    lines.push(Line::Transport {
        previous: known.can_previous,
        playing: known.playback == Playback::Playing,
        play_pause: known.can_play_pause,
        next: known.can_next,
    });
    // One session: the section disappears, as the outputs of the Volume Flyout.
    if let Some(detail) = detail.filter(|detail| detail.sessions.len() > 1) {
        lines.push(Line::Caption("Sessions"));
        lines.push(Line::Session {
            index: 0,
            name: "Automatic".into(),
            detail: "Follows Windows".into(),
            selected: !detail.pinned,
            icon: None,
        });
        for (at, session) in detail.sessions.iter().enumerate() {
            lines.push(Line::Session {
                index: at + 1,
                name: session.name.clone(),
                detail: playback_word(session.playback).into(),
                selected: detail.pinned && session.id == known.session,
                icon: session.icon.clone(),
            });
        }
    }
    lines
}

/// The bottom action (a `Line::Action`), under a rule: the application of the followed session,
/// when Windows can open it.
pub(super) fn action(_parts: &Parts, detail: Option<&Value>, feed: &Feed) -> Option<Line> {
    let detail = read(detail)?;
    let app = feed
        .value
        .as_ref()
        .and_then(|value| serde_json::from_value::<MediaState>(value.clone()).ok())
        .filter(|state| state.present)
        .map_or(detail.state.app.clone(), |state| state.app);
    (detail.can_open && detail.state.present).then(|| Line::Action {
        label: interned(format!("Open {app}")),
        method: method::OPEN_APP,
        params: json!({}),
    })
}

// ── Drawing ──────────────────────────────────────────────────────────────────────────────────

/// The progress row: the time, a 4 px track, the length.
pub(in crate::module_flyout) fn progress_row(
    ink: &Ink,
    fraction: f32,
    position: String,
    duration: String,
) -> gpui::Div {
    let time = |text: String, align_end: bool| {
        div()
            .flex_none()
            .w(px(40.))
            .flex()
            .when(align_end, |time| time.justify_end())
            .text_size(px(11.))
            .text_color(ink.muted)
            .child(text)
    };
    div()
        .flex_none()
        .h(px(24.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(8.))
        .child(time(position, false))
        .child(
            div().flex_1().h(px(4.)).rounded_full().bg(ink.track).child(
                div()
                    .h_full()
                    .w(relative(fraction.clamp(0., 1.)))
                    .rounded_full()
                    .bg(ink.text),
            ),
        )
        .child(time(duration, true))
}

impl ModuleFlyout {
    /// A picture of the core's icon cache (a cover, an icon), at `side` physical pixels.
    fn media_picture(
        &self,
        url: Option<&str>,
        side: u32,
        cx: &mut Context<Self>,
    ) -> Option<std::sync::Arc<gpui::Image>> {
        self.parts.source.media_image(url?, side, cx)
    }

    /// The track: the large cover, centred, then its title and its artist.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::module_flyout) fn media_now(
        &self,
        ink: &Ink,
        cover: Option<String>,
        icon: Option<String>,
        title: String,
        subtitle: String,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let look = crate::popup_theme::current().media_cover;
        let side = (look.size * scale).round().max(1.) as u32;
        let picture = self.media_picture(cover.as_deref(), side, cx);
        let app = self.media_picture(icon.as_deref(), (64. * scale).round() as u32, cx);
        let content = match (picture, app) {
            (Some(picture), _) => img(picture)
                .size(px(look.size))
                .rounded(px(look.radius))
                .into_any_element(),
            (None, Some(app)) => img(app).size(px(64.)).into_any_element(),
            (None, None) => img(crate::glyphs::note(
                crate::popup_theme::current().muted,
                56.,
                scale,
            ))
            .size(px(56.))
            .into_any_element(),
        };
        div()
            .flex_none()
            .h(px(NOW_TOP + look.size + NOW_TEXT))
            .pt(px(NOW_TOP))
            .flex()
            .flex_col()
            .items_center()
            .child(
                div()
                    .flex_none()
                    .size(px(look.size))
                    .rounded(px(look.radius))
                    .overflow_hidden()
                    .bg(crate::dock_theme::color(look.placeholder))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(content),
            )
            .child(
                div()
                    .w_full()
                    .px(px(10.))
                    .pt(px(10.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(
                        div()
                            .max_w_full()
                            .truncate()
                            .text_size(px(13.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(ink.strong)
                            .child(SharedString::from(title)),
                    )
                    .child(
                        div()
                            .max_w_full()
                            .truncate()
                            .text_color(ink.muted)
                            .child(SharedString::from(subtitle)),
                    ),
            )
            .into_any_element()
    }

    /// Previous, play or pause, next: the play circle is the Flyout's one orchid control.
    pub(in crate::module_flyout) fn media_transport(
        &self,
        ink: &Ink,
        (previous, playing, play_pause, next): (bool, bool, bool, bool),
        look: &dyn Fn(Target) -> Look,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let radius = crate::popup_theme::current().radius;
        let text = crate::popup_theme::current().text;
        let button = |name: &'static str,
                      target: Target,
                      transport: Transport,
                      enabled: bool,
                      side: f32,
                      primary: bool,
                      cx: &mut Context<Self>| {
            let base = div()
                .id(name)
                .flex_none()
                .size(px(side))
                .flex()
                .items_center()
                .justify_center()
                .when(primary, |button| button.rounded_full().bg(ink.accent))
                .when(!primary, |button| button.rounded(px(radius)))
                .child(
                    img(crate::glyphs::transport(
                        transport,
                        self.parts.icons.media,
                        if primary {
                            loof_style::Rgba::new(1., 1., 1., 1.)
                        } else {
                            text
                        },
                        if primary { 20. } else { 16. },
                        scale,
                    ))
                    .size(px(if primary { 20. } else { 16. }))
                    .opacity(if enabled { 1. } else { 0.35 }),
                );
            if enabled {
                crate::popup::highlight(base.cursor_pointer(), look(target), ink.hover, radius)
                    .on_click(cx.listener(move |flyout, _, _, cx| flyout.activate(target, cx)))
                    .into_any_element()
            } else {
                base.into_any_element()
            }
        };
        div()
            .flex_none()
            .h(px(52.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(14.))
            .child(button(
                "media-previous",
                Target::Previous,
                Transport::Previous,
                previous,
                36.,
                false,
                cx,
            ))
            .child(button(
                "media-play-pause",
                Target::PlayPause,
                if playing {
                    Transport::Pause
                } else {
                    Transport::Play
                },
                play_pause,
                40.,
                true,
                cx,
            ))
            .child(button(
                "media-next",
                Target::Next,
                Transport::Next,
                next,
                36.,
                false,
                cx,
            ))
            .into_any_element()
    }

    /// A session of the list: its icon, its name, what it does and, when followed, a check.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::module_flyout) fn media_session(
        &self,
        ink: &Ink,
        index: usize,
        name: String,
        detail: String,
        selected: bool,
        icon: Option<String>,
        look: &dyn Fn(Target) -> Look,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let radius = crate::popup_theme::current().radius;
        let picture = self.media_picture(icon.as_deref(), (16. * scale).round() as u32, cx);
        let row = div()
            .id(("media-session", index))
            .flex_none()
            .h(px(30.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(radius))
            .border_1()
            .border_color(if selected {
                ink.selected_border
            } else {
                crate::dock_theme::color(loof_style::Rgba::TRANSPARENT)
            })
            .when(selected, |row| row.bg(ink.selected))
            .text_color(if selected { ink.strong } else { ink.text })
            .cursor_pointer()
            .children(picture.map(|picture| img(picture).flex_none().size(px(16.))))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(name)),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(ink.muted)
                    .child(SharedString::from(detail)),
            )
            .children(selected.then(|| {
                img(crate::module_flyout::check_glyph(ink.strong, scale))
                    .flex_none()
                    .size(px(12.))
            }));
        crate::popup::highlight(row, look(Target::Session(index)), ink.hover, radius)
            .on_click(
                cx.listener(move |flyout, _, _, cx| flyout.activate(Target::Session(index), cx)),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Bounds, px};
    use loof_ipc::media::MediaSession;
    use loof_ipc::module_detail::DetailModule;

    use super::*;
    use crate::module_flyout::{Content, Detail};

    fn parts() -> Parts {
        let (commands, _) = std::sync::mpsc::channel();
        Parts {
            module: DetailModule::Media,
            owner: "test".into(),
            anchor: crate::popup::Anchor {
                span: (px(0.), px(10.)),
                edge: px(0.),
                side: crate::args::Edge::Top,
                screen: Bounds::default(),
                work: Bounds::default(),
            },
            source: crate::module_flyout::Source::Bar(gpui::WeakEntity::new_invalid()),
            commands,
            resource_monitor: false,
            icons: Default::default(),
            warn: loof_style::Rgba::new(1., 0.7, 0.3, 1.),
            options: Value::Null,
        }
    }

    fn playing(title: &str) -> MediaState {
        MediaState {
            present: true,
            rev: 3,
            session: "spotify".into(),
            app: "Spotify".into(),
            title: title.into(),
            artist: "Harbour Lights".into(),
            playback: Playback::Playing,
            cover: Some("https://loof.icons/media-cover-1.png".into()),
            can_play_pause: true,
            can_previous: true,
            can_next: true,
            sessions: 1,
            ..MediaState::default()
        }
    }

    fn detail_of(state: MediaState) -> MediaDetail {
        MediaDetail {
            state,
            album: "Low Season".into(),
            position_ms: Some(102_000),
            duration_ms: Some(243_000),
            rate: 1.,
            at_ms: now_ms(),
            can_open: true,
            ..MediaDetail::default()
        }
    }

    fn feed(state: &MediaState) -> Feed {
        Feed {
            value: Some(serde_json::to_value(state).unwrap()),
            ..Feed::default()
        }
    }

    fn session(id: &str, name: &str, playback: Playback) -> MediaSession {
        MediaSession {
            id: id.into(),
            name: name.into(),
            playback,
            icon: None,
        }
    }

    #[test]
    fn a_time_reads_as_minutes_and_seconds_then_hours() {
        assert_eq!(clock(0), "0:00");
        assert_eq!(clock(61_999), "1:01");
        assert_eq!(clock(243_000), "4:03");
        assert_eq!(clock(3_762_000), "1:02:42");
    }

    #[test]
    fn the_progress_runs_on_while_it_plays_and_stops_at_the_end() {
        let mut detail = detail_of(playing("Slow Tide"));
        let at = detail.at_ms;
        assert_eq!(position_at(&detail, at), Some((102_000, 243_000)));
        assert_eq!(position_at(&detail, at + 3_000), Some((105_000, 243_000)));
        detail.rate = 2.;
        assert_eq!(position_at(&detail, at + 3_000), Some((108_000, 243_000)));
        assert_eq!(
            position_at(&detail, at + 10_000_000),
            Some((243_000, 243_000))
        );
        // A clock that reads earlier than the detail never goes backwards.
        assert_eq!(
            position_at(&detail, at.saturating_sub(5_000)),
            Some((102_000, 243_000))
        );
        detail.state.playback = Playback::Paused;
        assert_eq!(position_at(&detail, at + 3_000), Some((102_000, 243_000)));
        // No timeline: none.
        detail.duration_ms = None;
        assert_eq!(position_at(&detail, at), None);
        detail.duration_ms = Some(0);
        assert_eq!(position_at(&detail, at), None);
    }

    #[test]
    fn it_ticks_only_while_a_track_with_a_timeline_plays() {
        let mut detail = detail_of(playing("Slow Tide"));
        assert!(ticks(Some(&serde_json::to_value(&detail).unwrap())));
        detail.state.playback = Playback::Paused;
        assert!(!ticks(Some(&serde_json::to_value(&detail).unwrap())));
        detail.state.playback = Playback::Playing;
        detail.duration_ms = None;
        assert!(!ticks(Some(&serde_json::to_value(&detail).unwrap())));
        assert!(!ticks(None));
        assert!(ticks_module());
    }

    #[test]
    fn one_session_shows_the_track_its_progress_and_the_controls() {
        let state = playing("Slow Tide");
        let value = serde_json::to_value(detail_of(state.clone())).unwrap();
        let lines = lines(&parts(), Some(&value), &feed(&state), &State::default());
        assert_eq!(
            lines[0],
            Line::Header {
                title: "Now playing",
                value: Some("Spotify".into()),
                muted: true,
                warn: false,
            }
        );
        assert_eq!(
            lines[1],
            Line::Now {
                cover: Some("https://loof.icons/media-cover-1.png".into()),
                icon: None,
                title: "Slow Tide".into(),
                subtitle: "Harbour Lights · Low Season".into(),
            }
        );
        assert!(
            matches!(&lines[2], Line::Progress { position, duration, .. }
            if position.starts_with("1:4") && duration == "4:03")
        );
        assert_eq!(
            lines[3],
            Line::Transport {
                previous: true,
                playing: true,
                play_pause: true,
                next: true,
            }
        );
        // No list with a single session.
        assert_eq!(lines.len(), 4);
    }

    #[test]
    fn a_live_stream_has_no_progress() {
        let state = playing("Morning Show");
        let mut detail = detail_of(state.clone());
        detail.position_ms = None;
        detail.duration_ms = None;
        let value = serde_json::to_value(detail).unwrap();
        let lines = lines(&parts(), Some(&value), &feed(&state), &State::default());
        assert!(
            !lines
                .iter()
                .any(|line| matches!(line, Line::Progress { .. }))
        );
        assert!(
            lines
                .iter()
                .any(|line| matches!(line, Line::Transport { .. }))
        );
    }

    #[test]
    fn from_two_sessions_the_list_follows_windows_or_the_pick() {
        let state = MediaState {
            sessions: 2,
            ..playing("Slow Tide")
        };
        let sessions = vec![
            session("spotify", "Spotify", Playback::Playing),
            session("edge", "Microsoft Edge", Playback::Paused),
        ];
        let mut detail = detail_of(state.clone());
        detail.sessions = sessions;
        let sessions_of = |detail: &MediaDetail| {
            let value = serde_json::to_value(detail).unwrap();
            lines(&parts(), Some(&value), &feed(&state), &State::default())
                .into_iter()
                .filter_map(|line| match line {
                    Line::Session {
                        index,
                        name,
                        detail,
                        selected,
                        ..
                    } => Some((index, name, detail, selected)),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            sessions_of(&detail),
            vec![
                (
                    0,
                    "Automatic".to_owned(),
                    "Follows Windows".to_owned(),
                    true
                ),
                (1, "Spotify".to_owned(), "Playing".to_owned(), false),
                (2, "Microsoft Edge".to_owned(), "Paused".to_owned(), false),
            ]
        );
        // Pinned to the followed session: Automatic is no longer the choice.
        detail.pinned = true;
        let pinned = sessions_of(&detail);
        assert!(!pinned[0].3);
        assert!(pinned[1].3);
        assert!(!pinned[2].3);
    }

    #[test]
    fn the_buttons_the_app_does_not_allow_are_off() {
        let state = MediaState {
            can_previous: false,
            can_next: false,
            playback: Playback::Paused,
            ..playing("Slow Tide")
        };
        let value = serde_json::to_value(detail_of(state.clone())).unwrap();
        let lines = lines(&parts(), Some(&value), &feed(&state), &State::default());
        assert!(lines.contains(&Line::Transport {
            previous: false,
            playing: false,
            play_pause: true,
            next: false,
        }));
    }

    #[test]
    fn the_flyout_says_when_the_session_ended() {
        let expected = vec![
            Line::Header {
                title: "Now playing",
                value: None,
                muted: true,
                warn: false,
            },
            Line::Message("Nothing is playing."),
        ];
        let gone = serde_json::to_value(MediaDetail::default()).unwrap();
        assert_eq!(
            lines(
                &parts(),
                Some(&gone),
                &feed(&MediaState::default()),
                &State::default()
            ),
            expected
        );
        assert_eq!(
            lines(&parts(), None, &Feed::default(), &State::default()),
            expected
        );
    }

    #[test]
    fn the_bottom_action_opens_the_followed_application_when_windows_can() {
        let state = playing("Slow Tide");
        let mut detail = detail_of(state.clone());
        let value = serde_json::to_value(&detail).unwrap();
        assert_eq!(
            action(&parts(), Some(&value), &feed(&state)),
            Some(Line::Action {
                label: "Open Spotify",
                method: method::OPEN_APP,
                params: json!({}),
            })
        );
        detail.can_open = false;
        let value = serde_json::to_value(&detail).unwrap();
        assert_eq!(action(&parts(), Some(&value), &feed(&state)), None);
        assert_eq!(action(&parts(), None, &feed(&state)), None);
    }

    #[test]
    fn the_transport_the_sessions_and_the_action_are_what_the_keyboard_reaches() {
        let state = MediaState {
            sessions: 2,
            ..playing("Slow Tide")
        };
        let mut detail = detail_of(state.clone());
        detail.sessions = vec![
            session("spotify", "Spotify", Playback::Playing),
            session("edge", "Microsoft Edge", Playback::Paused),
        ];
        let detail = Detail::Extra(DetailModule::Media, serde_json::to_value(detail).unwrap());
        let content = Content::of(&parts(), Some(&detail), &feed(&state), &State::default());
        assert_eq!(
            content.targets(),
            [
                Target::Previous,
                Target::PlayPause,
                Target::Next,
                Target::Session(0),
                Target::Session(1),
                Target::Session(2),
                Target::Action,
            ]
        );
    }

    #[test]
    fn an_application_name_is_interned_once() {
        let a = interned("Open Someone".to_owned());
        let b = interned("Open Someone".to_owned());
        assert!(std::ptr::eq(a, b));
    }
}

/// The Flyout under a shipped Theme, drawn off screen and captured in-process (see
/// `crate::theme_captures`): the real `ModuleFlyout`, fed by a real `Bar` and a detail for each
/// state. One Theme per run.
///
/// ```powershell
/// $env:LOOF_THEME_CAPTURE_ONLY = 'gloof'; cargo test theme_captures_of_the_media_flyout -- --ignored
/// ```
#[cfg(test)]
mod captures {
    use std::time::{Duration, Instant};

    use gpui::{AppContext, Application, Bounds, WindowBackgroundAppearance, WindowBounds};
    use gpui::{WindowKind, WindowOptions, px};
    use loof_ipc::media::MediaSession;
    use loof_ipc::module_detail::DetailModule;

    use super::*;
    use crate::module_flyout::{Content, Detail, ModuleFlyout, WIDTH, capture};

    /// Two covers and an application icon, as the core's icon cache would hold them.
    fn sample_icons() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join("loof-media-captures-icons");
        std::fs::create_dir_all(&dir).expect("icons folder");
        let side = 300u32;
        let mut pixels = vec![0u8; (side * side * 4) as usize];
        for y in 0..side {
            for x in 0..side {
                let at = ((y * side + x) * 4) as usize;
                let (fx, fy) = (x as f32 / side as f32, y as f32 / side as f32);
                let wave = ((fx * 6.).sin() * 0.5 + 0.5) * 0.6;
                pixels[at..at + 4].copy_from_slice(&[
                    (60. + 140. * fx) as u8,
                    (90. + 80. * fy) as u8,
                    (150. + 90. * wave) as u8,
                    255,
                ]);
            }
        }
        let png = crate::dock::encode_rgba(&pixels, side, side).expect("a png");
        std::fs::write(dir.join("media-cover-1.png"), png).expect("a cover");
        let tile_side = 64u32;
        let mut tile = vec![0u8; (tile_side * tile_side * 4) as usize];
        for y in 6..58u32 {
            for x in 6..58u32 {
                let at = ((y * tile_side + x) * 4) as usize;
                tile[at..at + 4].copy_from_slice(&[0x1d, 0xb9, 0x54, 255]);
            }
        }
        let png = crate::dock::encode_rgba(&tile, tile_side, tile_side).expect("a png");
        std::fs::write(dir.join("app-music.png"), png).expect("an icon");
        dir
    }

    fn session(id: &str, name: &str, playback: Playback) -> MediaSession {
        MediaSession {
            id: id.into(),
            name: name.into(),
            playback,
            icon: Some("https://loof.icons/app-music.png".into()),
        }
    }

    /// The states of the Flyout: file name, the topic's payload and the detail.
    fn states() -> Vec<(&'static str, MediaState, MediaDetail)> {
        let playing = MediaState {
            present: true,
            rev: 1,
            session: "spotify".into(),
            app: "Spotify".into(),
            title: "Slow Tide".into(),
            artist: "Harbour Lights".into(),
            playback: Playback::Playing,
            cover: Some("https://loof.icons/media-cover-1.png".into()),
            app_icon: Some("https://loof.icons/app-music.png".into()),
            can_play_pause: true,
            can_previous: true,
            can_next: true,
            sessions: 2,
        };
        let detail = |state: &MediaState| MediaDetail {
            state: state.clone(),
            album: "Low Season".into(),
            position_ms: Some(102_000),
            duration_ms: Some(243_000),
            rate: 1.,
            at_ms: now_ms(),
            can_open: true,
            sessions: vec![
                session("spotify", "Spotify", Playback::Playing),
                session("edge", "Microsoft Edge", Playback::Paused),
            ],
            ..MediaDetail::default()
        };
        let paused = MediaState {
            playback: Playback::Paused,
            sessions: 1,
            title: "Field Recording No. 4".into(),
            artist: "YouTube".into(),
            ..playing.clone()
        };
        let live = MediaState {
            title: "Morning Show".into(),
            artist: "Live".into(),
            cover: None,
            can_previous: false,
            can_next: false,
            sessions: 1,
            ..playing.clone()
        };
        let mut paused_detail = detail(&paused);
        paused_detail.sessions.truncate(1);
        paused_detail.album = String::new();
        let mut live_detail = detail(&live);
        live_detail.sessions.truncate(1);
        live_detail.position_ms = None;
        live_detail.duration_ms = None;
        live_detail.album = String::new();
        let mut pinned = detail(&playing);
        pinned.pinned = true;
        vec![
            ("sessions", playing.clone(), detail(&playing)),
            ("pinned", playing, pinned),
            ("paused", paused.clone(), paused_detail),
            ("live", live.clone(), live_detail),
            ("ended", MediaState::default(), MediaDetail::default()),
        ]
    }

    #[test]
    #[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
    fn theme_captures_of_the_media_flyout() {
        let themes = crate::theme_captures::themes();
        assert_eq!(
            themes.len(),
            1,
            "one Theme per run: LOOF_THEME_CAPTURE_ONLY=<id>"
        );
        let (theme, values) = themes.into_iter().next().expect("a Theme");
        crate::popup_theme::set_style(&crate::theme_captures::style(
            loof_style::popup::tokens(),
            &values,
        ));
        let out = crate::theme_captures::out_dir(theme);
        let icons = sample_icons();
        let (packs, suffix) = crate::theme_captures::capture_icons();
        let expected = states().len();
        let written = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let done = written.clone();
        Application::new().run(move |cx| {
            let registration = loof_gpui_kit::presentation::register().expect("presentation");
            std::mem::forget(registration);
            let mut windows = Vec::new();
            for (index, (name, topic, detail)) in states().into_iter().enumerate() {
                let (commands, core) = std::sync::mpsc::channel();
                std::mem::forget(core);
                let icons = icons.clone();
                let bar = cx.new(|_| {
                    crate::bar::Bar::new(
                        loof_ipc::SurfaceId::new_public("bar").expect("surface id"),
                        icons,
                        commands.clone(),
                        false,
                    )
                });
                bar.update(cx, |bar, _| {
                    bar.feed_at(
                        loof_ipc::media::TOPIC,
                        serde_json::to_value(topic).expect("a payload"),
                        Instant::now(),
                    );
                });
                let parts = Parts {
                    module: DetailModule::Media,
                    owner: "test".into(),
                    anchor: crate::popup::Anchor {
                        span: (px(0.), px(24.)),
                        edge: px(0.),
                        side: crate::args::Edge::Top,
                        screen: Bounds::new(
                            gpui::point(px(0.), px(0.)),
                            gpui::size(px(1920.), px(1080.)),
                        ),
                        work: Bounds::new(
                            gpui::point(px(0.), px(0.)),
                            gpui::size(px(1920.), px(1080.)),
                        ),
                    },
                    source: crate::module_flyout::Source::Bar(bar.downgrade()),
                    commands,
                    resource_monitor: false,
                    icons: packs,
                    warn: loof_style::Rgba::new(0.9, 0.4, 0.4, 1.),
                    options: Value::Null,
                };
                // The Bar belongs to its surface in the shell; here the test keeps it alive.
                std::mem::forget(bar);
                let detail = Detail::Extra(
                    DetailModule::Media,
                    serde_json::to_value(detail).expect("a detail"),
                );
                let feed = Feed::read(&parts, cx);
                let height = Content::of(&parts, Some(&detail), &feed, &State::default()).height();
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
                            window_background: WindowBackgroundAppearance::Transparent,
                            ..Default::default()
                        },
                        |_, cx| {
                            let flyout = cx.new(|cx| {
                                ModuleFlyout::new(1 + index as u64, parts, Some(detail), height, cx)
                            });
                            cx.new(|_| capture::Hosted(flyout.into()))
                        },
                    )
                    .expect("window");
                windows.push((
                    handle,
                    height,
                    out.join(format!("media-flyout-{name}{suffix}.png")),
                ));
            }
            cx.spawn(async move |cx| {
                for _ in 0..2 {
                    for (handle, height, _) in &windows {
                        let _ = handle
                            .update(cx, |_, window, _| capture::park(window, (WIDTH, *height)));
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(400))
                        .await;
                }
                for (handle, _, path) in &windows {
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
