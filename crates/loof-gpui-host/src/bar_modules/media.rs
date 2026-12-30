//! The Media Module of the Bar: its chip. Its Flyout is in `flyouts/media.rs`.
//!
//! The chip is the cover of the track (the application's icon when the track has none), then
//! "title · artist"; a paused track shows a pause mark on its cover and a muted title. It is hidden
//! without a session. A click plays or pauses (`click = "play_pause"`), or opens the Flyout
//! (`click = "flyout"`); with `play_pause` a right click opens it. The wheel skips a track, down for
//! the next and up for the previous, at most one every 400 ms. The chip never ticks: nothing in it
//! moves while the track plays. The only animation is the title scrolling once under the pointer
//! (`overflow = "scroll"`), never under reduced motion.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt, AnyElement, Context, FontWeight, HighlightStyle, MouseButton,
    SharedString, StyledText, div, img, prelude::*, px,
};
use loof_ipc::media::{MediaState, Playback, TOPIC, method};
use loof_style::artwork::Transport;
use serde_json::{Value, json};

use crate::bar::{Bar, Reaction};
use crate::bar_theme::ChipKind;

use super::Kind;

/// What a click on the chip does (`click`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Click {
    PlayPause,
    Flyout,
}

/// What stands before the text (`leading`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Leading {
    Cover,
    AppIcon,
    None,
}

/// The text of the chip (`label`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Label {
    TitleArtist,
    Title,
    None,
}

/// The options of the Module, as the config declares them: an absent or unknown value is the
/// product default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Options {
    pub click: Click,
    /// The wheel skips tracks.
    pub wheel: bool,
    pub leading: Leading,
    pub label: Label,
    /// A long text scrolls once under the pointer instead of being truncated.
    pub scroll: bool,
    /// The previous, play or pause and next buttons are in the chip.
    pub controls: bool,
}

impl Options {
    pub(crate) fn parse(options: &Value) -> Self {
        let text = |key: &str| options.get(key).and_then(Value::as_str);
        Self {
            click: match text("click") {
                Some("flyout") => Click::Flyout,
                _ => Click::PlayPause,
            },
            wheel: text("wheel") != Some("none"),
            leading: match text("leading") {
                Some("app_icon") => Leading::AppIcon,
                Some("none") => Leading::None,
                _ => Leading::Cover,
            },
            label: match text("label") {
                Some("title") => Label::Title,
                Some("none") => Label::None,
                _ => Label::TitleArtist,
            },
            scroll: text("overflow") == Some("scroll"),
            controls: text("controls") == Some("always"),
        }
    }

    /// A right click opens the Flyout when a left click does not.
    fn right_click_opens(&self) -> bool {
        self.click != Click::Flyout
    }
}

/// How a click answers: always a control, since both clicks do something.
pub(super) fn reaction(_options: &Value) -> Reaction {
    Reaction::Control
}

/// The state the `media` topic last carried; nothing known is no session.
pub(crate) fn state_of(value: Option<&Value>) -> MediaState {
    value
        .and_then(|value| serde_json::from_value(value.clone()).ok())
        .unwrap_or_default()
}

/// The text of the chip: the title, then the artist, and where the artist starts.
fn text_of(state: &MediaState, label: Label) -> Option<(String, Option<std::ops::Range<usize>>)> {
    let title = state.title.trim();
    let artist = state.artist.trim();
    match label {
        Label::None => None,
        Label::Title => (!title.is_empty()).then(|| (title.to_owned(), None)),
        Label::TitleArtist => match (title.is_empty(), artist.is_empty()) {
            (true, true) => None,
            (false, true) => Some((title.to_owned(), None)),
            (true, false) => Some((artist.to_owned(), None)),
            (false, false) => {
                let text = format!("{title} · {artist}");
                let start = title.len();
                let end = text.len();
                Some((text, Some(start..end)))
            }
        },
    }
}

/// Estimated width of `text` at 12 px semi-bold, in pixels. The chip has no window to measure with;
/// the scroll only needs to know about how far to go.
fn estimated_width(text: &str) -> f32 {
    text.chars().count() as f32 * 6.6
}

/// How far a text of `width` pixels has to scroll to show its end in a box of `box_width`; nothing
/// when it fits.
fn scroll_distance(width: f32, box_width: f32) -> f32 {
    (width - box_width).max(0.)
}

/// The time the single scroll takes: a steady pace, with a floor and a ceiling.
fn scroll_duration(distance: f32) -> Duration {
    Duration::from_millis((distance * 28.).clamp(1_200., 9_000.) as u64)
}

/// The least time between two skips of the wheel.
const SKIP_EVERY: Duration = Duration::from_millis(400);

thread_local! {
    /// The chips under the pointer, whose title scrolls: the Bar has no field for it.
    static HOVERED: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    /// When the wheel last skipped a track.
    static LAST_SKIP: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Whether the wheel may skip a track at `now`, and remembers it when it may.
fn may_skip(last: &Cell<Option<Instant>>, now: Instant) -> bool {
    let due = last
        .get()
        .is_none_or(|at| now.saturating_duration_since(at) >= SKIP_EVERY);
    if due {
        last.set(Some(now));
    }
    due
}

/// Whether the wheel may skip a track now, on any surface.
pub(crate) fn wheel_may_skip() -> bool {
    LAST_SKIP.with(|last| may_skip(last, Instant::now()))
}

/// The cover of a track at `side`: `picture` (the cover, or the icon of the application) or a note
/// in `note`, with a pause mark over a track that does not play. A Dock draws it as its tile.
pub(crate) fn cover(
    picture: Option<std::sync::Arc<gpui::Image>>,
    note: loof_style::Rgba,
    side: f32,
    radius: f32,
    paused: bool,
    pack: loof_style::IconPack,
    scale: f32,
) -> gpui::Div {
    let picture = match picture {
        Some(image) => img(image)
            .size(px(side))
            .rounded(px(radius))
            .into_any_element(),
        None => img(crate::glyphs::note(note, side * 0.7, scale))
            .size(px(side * 0.7))
            .into_any_element(),
    };
    div()
        .relative()
        .flex_none()
        .size(px(side))
        .rounded(px(radius))
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center()
        .child(picture)
        // A pause mark on a cover that does not play.
        .when(paused, |cover| {
            cover.child(
                div()
                    .absolute()
                    .size_full()
                    .rounded(px(radius))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(gpui::Rgba {
                        r: 0.,
                        g: 0.,
                        b: 0.,
                        a: 0.45,
                    })
                    .child(
                        img(crate::glyphs::transport(
                            Transport::Pause,
                            pack,
                            loof_style::Rgba::new(1., 1., 1., 1.),
                            side * 0.6,
                            scale,
                        ))
                        .size(px(side * 0.6)),
                    ),
            )
        })
}

impl Bar {
    /// The chip of the Module at `id`; `None` draws nothing. The last value of the `media` topic
    /// is `self.values["media"]`.
    pub(super) fn media_chip(
        &mut self,
        options: &Value,
        id: String,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let options = Options::parse(options);
        let state = state_of(self.values.get(TOPIC));
        if !state.present {
            return None;
        }
        let paused = state.playback != Playback::Playing;
        let look = self.theme.media;
        let ink = crate::dock_theme::color(self.theme.text);
        let muted = crate::dock_theme::color(self.theme.muted);
        let side = (look.cover_size * scale).round().max(1.) as u32;

        // The leading picture: the cover, or the icon of the application, or a note.
        let leading = match options.leading {
            Leading::None => None,
            wanted => {
                let image = [
                    (wanted == Leading::Cover)
                        .then(|| state.cover.clone())
                        .flatten(),
                    state.app_icon.clone(),
                ]
                .into_iter()
                .flatten()
                .find_map(|url| self.media_image(&url, side));
                Some(self.windy(cover(
                    image,
                    self.theme.muted,
                    look.cover_size,
                    look.cover_radius,
                    paused,
                    self.theme.icons.media,
                    scale,
                )))
            }
        };

        // The text, which scrolls once under the pointer when the option says so.
        let hovered = HOVERED.with_borrow(|hovered| hovered.contains(&id));
        let text =
            text_of(&state, options.label).map(|(text, artist)| {
                let width = look.title_max_width;
                // The text's own width, read at the last paint; a chip under the pointer has been
                // painted, so the estimate only stands in before that.
                let text_key = format!("{id}-text");
                let text_width = self.layout.borrow().items.get(&text_key).map_or_else(
                    || estimated_width(&text),
                    |bounds| f32::from(bounds.size.width),
                );
                let distance = scroll_distance(text_width, width);
                let color = if paused { muted } else { ink };
                let styled = {
                    let styled = StyledText::new(SharedString::from(text.clone()));
                    match artist.clone() {
                        Some(range) => styled.with_highlights([(
                            range,
                            HighlightStyle {
                                color: Some(gpui::Hsla::from(muted)),
                                ..Default::default()
                            },
                        )]),
                        None => styled,
                    }
                };
                let scrolling = options.scroll && hovered && distance > 0. && !self.reduced_motion;
                let frame = div()
                    .min_w_0()
                    .max_w(px(width))
                    .overflow_hidden()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color);
                if options.scroll {
                    // The text keeps its own width inside a clipped box and is moved along it; the
                    // single pass ends where the text does, and the animation then rests there. An
                    // offset moves it without counting in the layout: a margin would narrow the chip
                    // until it left the pointer, which ends the hover and starts all over.
                    let line = div().flex_none().whitespace_nowrap().child(styled).child(
                        crate::bar::probe(&self.layout, move |layout, bounds| {
                            layout.items.insert(text_key.clone(), bounds);
                        }),
                    );
                    let body = if scrolling {
                        line.with_animation(
                            SharedString::from(format!("{id}-scroll")),
                            Animation::new(scroll_duration(distance))
                                .with_easing(gpui::ease_in_out),
                            move |line, progress| line.left(px(-distance * progress)),
                        )
                        .into_any_element()
                    } else {
                        line.into_any_element()
                    };
                    frame.flex().child(body)
                } else {
                    // A text is only cut with an ellipsis inside a box whose width is known, and the
                    // chip's is the text's own. An unseen copy of the text gives the frame its width
                    // (as wide as the text, at most the maximum); the seen copy fills that box.
                    frame
                        .relative()
                        .child(
                            div()
                                .invisible()
                                .whitespace_nowrap()
                                .child(SharedString::from(text)),
                        )
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .size_full()
                                .truncate()
                                .child(styled),
                        )
                }
            });

        let controls = options.controls.then(|| {
            let button = |name: &'static str,
                          transport: Transport,
                          enabled: bool,
                          command: &'static str,
                          cx: &mut Context<Self>| {
                // `Icon color` paints the controls whole; a control that cannot be used
                // is dimmed by its opacity then, as its muted ink cannot tell it apart.
                let color = self.theme.icon_inks.ink(
                    ChipKind::Media,
                    if enabled {
                        self.theme.text
                    } else {
                        self.theme.muted
                    },
                );
                div()
                    .id(SharedString::from(format!("{id}-{name}")))
                    .flex_none()
                    .size(px(22.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(self.theme.control_radius))
                    .when(enabled, |button| {
                        let hover = crate::dock_theme::color(self.theme.common.hover);
                        button
                            .cursor_pointer()
                            .hover(move |style| style.bg(hover))
                            .on_click(cx.listener(move |bar, _, _, cx| {
                                // The button is not the chip: its click is its own.
                                cx.stop_propagation();
                                bar.send(command, json!({}));
                            }))
                    })
                    .child(
                        img(crate::glyphs::transport(
                            transport,
                            self.theme.icons.media,
                            color,
                            14.,
                            scale,
                        ))
                        .size(px(14.))
                        .opacity(if enabled { 1. } else { 0.4 }),
                    )
            };
            let middle = if paused {
                Transport::Play
            } else {
                Transport::Pause
            };
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(2.))
                .child(button(
                    "previous",
                    Transport::Previous,
                    state.can_previous,
                    method::PREVIOUS,
                    cx,
                ))
                .child(button(
                    "play-pause",
                    middle,
                    state.can_play_pause,
                    method::PLAY_PAUSE,
                    cx,
                ))
                .child(button(
                    "next",
                    Transport::Next,
                    state.can_next,
                    method::NEXT,
                    cx,
                ))
        });

        let key = id.clone();
        let probe_key = id.clone();
        let hover_key = id.clone();
        let chip = div()
            .id(SharedString::from(id))
            .relative()
            .flex()
            .items_center()
            .gap(px(8.))
            .map(|chip| self.control(Some(ChipKind::Media)).apply(chip))
            .children(leading)
            .children(text)
            .children(controls)
            .child(crate::bar::probe(&self.layout, move |layout, bounds| {
                layout.items.insert(probe_key.clone(), bounds);
            }))
            .when(options.scroll, |chip| {
                chip.on_hover(cx.listener(move |_, hovered: &bool, _, cx| {
                    HOVERED.with_borrow_mut(|set| {
                        if *hovered {
                            set.insert(hover_key.clone());
                        } else {
                            set.remove(&hover_key);
                        }
                    });
                    cx.notify();
                }))
            });
        let chip = match options.click {
            // The Flyout opens on the press, like the Bar's other popups: a second press closes it.
            Click::Flyout => chip.on_mouse_down(
                MouseButton::Left,
                cx.listener({
                    let key = key.clone();
                    move |bar, event: &gpui::MouseDownEvent, window, cx| {
                        bar.open_module_flyout(Kind::Media, &key, event.position.x, window, cx)
                    }
                }),
            ),
            Click::PlayPause => chip.on_click(cx.listener(|bar, _, _, _| {
                bar.send(method::PLAY_PAUSE, json!({}));
            })),
        };
        let chip = if options.right_click_opens() {
            chip.on_mouse_down(
                MouseButton::Right,
                cx.listener(move |bar, event: &gpui::MouseDownEvent, window, cx| {
                    // Its Flyout is its menu: the Bar behind it offers nothing.
                    cx.stop_propagation();
                    bar.open_module_flyout(Kind::Media, &key, event.position.x, window, cx)
                }),
            )
        } else {
            chip
        };
        Some(if options.wheel {
            chip.on_scroll_wheel(cx.listener(|bar, event: &gpui::ScrollWheelEvent, _, _| {
                let delta = match event.delta {
                    gpui::ScrollDelta::Lines(lines) => lines.y,
                    gpui::ScrollDelta::Pixels(pixels) => f32::from(pixels.y),
                };
                if delta == 0. || !wheel_may_skip() {
                    return;
                }
                // Wheel down (negative delta in GPUI) is the next track, up the previous one.
                bar.send(
                    if delta < 0. {
                        method::NEXT
                    } else {
                        method::PREVIOUS
                    },
                    json!({}),
                );
            }))
            .into_any_element()
        } else {
            chip.into_any_element()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(title: &str, artist: &str) -> MediaState {
        MediaState {
            present: true,
            title: title.into(),
            artist: artist.into(),
            ..MediaState::default()
        }
    }

    #[test]
    fn the_defaults_are_the_registry_ones() {
        let options = Options::parse(&Value::Null);
        assert_eq!(
            options,
            Options {
                click: Click::PlayPause,
                wheel: true,
                leading: Leading::Cover,
                label: Label::TitleArtist,
                scroll: false,
                controls: false,
            }
        );
        assert_eq!(Options::parse(&json!({})), options);
        assert_eq!(
            Options::parse(&json!({ "click": "toaster", "leading": 3, "overflow": "wave" })),
            options
        );
    }

    #[test]
    fn each_option_reads_its_values() {
        let options = Options::parse(&json!({
            "click": "flyout",
            "wheel": "none",
            "leading": "app_icon",
            "label": "title",
            "overflow": "scroll",
            "controls": "always"
        }));
        assert_eq!(options.click, Click::Flyout);
        assert!(!options.wheel);
        assert_eq!(options.leading, Leading::AppIcon);
        assert_eq!(options.label, Label::Title);
        assert!(options.scroll && options.controls);
        assert_eq!(
            Options::parse(&json!({ "leading": "none", "label": "none" })).leading,
            Leading::None
        );
    }

    #[test]
    fn a_right_click_opens_the_flyout_only_when_the_left_one_does_not() {
        assert!(Options::parse(&json!({})).right_click_opens());
        assert!(!Options::parse(&json!({ "click": "flyout" })).right_click_opens());
    }

    #[test]
    fn the_text_is_the_title_then_the_artist() {
        let both = state("Slow Tide", "Harbour Lights");
        let (text, artist) = text_of(&both, Label::TitleArtist).unwrap();
        assert_eq!(text, "Slow Tide · Harbour Lights");
        assert_eq!(&text[artist.unwrap()], " · Harbour Lights");
        assert_eq!(
            text_of(&both, Label::Title),
            Some(("Slow Tide".to_owned(), None))
        );
        assert_eq!(text_of(&both, Label::None), None);
        // Whatever is missing leaves the other alone.
        assert_eq!(
            text_of(&state("Slow Tide", ""), Label::TitleArtist),
            Some(("Slow Tide".to_owned(), None))
        );
        assert_eq!(
            text_of(&state("", "Harbour Lights"), Label::TitleArtist),
            Some(("Harbour Lights".to_owned(), None))
        );
        assert_eq!(text_of(&state(" ", " "), Label::TitleArtist), None);
        assert_eq!(text_of(&state("", "x"), Label::Title), None);
    }

    #[test]
    fn no_topic_value_is_no_session() {
        assert!(!state_of(None).present);
        assert!(!state_of(Some(&json!(7))).present);
        assert!(state_of(Some(&json!({ "present": true, "title": "T" }))).present);
    }

    #[test]
    fn the_scroll_goes_as_far_as_the_text_overflows_and_never_when_it_fits() {
        assert_eq!(scroll_distance(150., 200.), 0.);
        assert_eq!(scroll_distance(260., 200.), 60.);
        assert!(estimated_width("The Long Way Back to the Lighthouse") > 200.);
        assert!(estimated_width("Slow Tide") < 200.);
        assert_eq!(scroll_duration(1.), Duration::from_millis(1_200));
        assert_eq!(scroll_duration(100.), Duration::from_millis(2_800));
        assert_eq!(scroll_duration(10_000.), Duration::from_millis(9_000));
    }

    #[test]
    fn the_wheel_skips_one_track_at_most_every_400_ms() {
        let last = Cell::new(None);
        let start = Instant::now();
        assert!(may_skip(&last, start));
        assert!(!may_skip(&last, start + Duration::from_millis(100)));
        assert!(!may_skip(&last, start + Duration::from_millis(399)));
        assert!(may_skip(&last, start + Duration::from_millis(400)));
        // A burst of ten notches within a second skips at most three tracks.
        let burst = Cell::new(None);
        let skips = (0..10)
            .filter(|n| may_skip(&burst, start + Duration::from_millis(n * 100)))
            .count();
        assert_eq!(skips, 3);
    }

    #[test]
    fn the_buttons_send_the_commands_of_the_namespace() {
        assert_eq!(method::PLAY_PAUSE, "module.media.play_pause");
        assert_eq!(method::NEXT, "module.media.next");
        assert_eq!(method::PREVIOUS, "module.media.previous");
    }
}

/// The chip under a shipped Theme, drawn off screen and captured in-process (see
/// `crate::theme_captures`): a Bar holding just this Module, fed with a payload for each state.
/// One Theme per run.
///
/// ```powershell
/// $env:LOOF_THEME_CAPTURE_ONLY = 'gloof'; cargo test theme_captures_of_the_media_chip -- --ignored
/// ```
#[cfg(test)]
mod captures {
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    use gpui::{AppContext, Application, Bounds, WindowBackgroundAppearance, WindowBounds};
    use gpui::{WindowKind, WindowOptions};

    use super::*;

    /// A surface laid on a plain ground, as the desktop would show behind it.
    struct Ground {
        color: u32,
        child: gpui::AnyView,
    }

    impl gpui::Render for Ground {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut Context<Self>,
        ) -> impl gpui::IntoElement {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::rgb(self.color))
                .child(self.child.clone())
        }
    }

    /// Two covers and an application icon, as the core's icon cache would hold them.
    fn sample_icons() -> PathBuf {
        let dir = std::env::temp_dir().join("loof-media-captures-icons");
        std::fs::create_dir_all(&dir).expect("icons folder");
        let picture = |seed: u32| {
            let side = 300u32;
            let mut pixels = vec![0u8; (side * side * 4) as usize];
            for y in 0..side {
                for x in 0..side {
                    let at = ((y * side + x) * 4) as usize;
                    let (fx, fy) = (x as f32 / side as f32, y as f32 / side as f32);
                    let wave = ((fx * 6. + seed as f32).sin() * 0.5 + 0.5) * 0.6;
                    let color = if seed == 1 {
                        [
                            (60. + 140. * fx) as u8,
                            (90. + 80. * fy) as u8,
                            (150. + 90. * wave) as u8,
                        ]
                    } else {
                        [
                            (200. - 120. * fy) as u8,
                            (110. + 60. * wave) as u8,
                            (70. + 90. * fx) as u8,
                        ]
                    };
                    pixels[at..at + 3].copy_from_slice(&color);
                    pixels[at + 3] = 255;
                }
            }
            pixels
        };
        let tile = {
            let side = 64u32;
            let mut pixels = vec![0u8; (side * side * 4) as usize];
            for y in 6..58u32 {
                for x in 6..58u32 {
                    let at = ((y * side + x) * 4) as usize;
                    pixels[at..at + 4].copy_from_slice(&[0x1d, 0xb9, 0x54, 255]);
                }
            }
            pixels
        };
        for (name, pixels, side) in [
            ("media-cover-1.png", picture(1), 300),
            ("media-cover-2.png", picture(2), 300),
            ("app-music.png", tile, 64),
        ] {
            let png = crate::dock::encode_rgba(&pixels, side, side).expect("a png");
            std::fs::write(dir.join(name), png).expect("an image");
        }
        dir
    }

    fn payload(title: &str, artist: &str, cover: Option<&str>, playback: &str) -> Value {
        json!({
            "present": true, "rev": 1, "session": "spotify", "app": "Spotify",
            "title": title, "artist": artist, "playback": playback,
            "cover": cover, "app_icon": "https://loof.icons/app-music.png",
            "can_play_pause": true, "can_previous": true, "can_next": true, "sessions": 1
        })
    }

    /// The states of the chip: file name, the Module's options and the `media` payload.
    fn states() -> Vec<(&'static str, Value, Value)> {
        let cover = Some("https://loof.icons/media-cover-1.png");
        let slow = || payload("Slow Tide", "Harbour Lights", cover, "playing");
        let long = payload(
            "The Long Way Back to the Lighthouse",
            "Harbour Lights",
            Some("https://loof.icons/media-cover-2.png"),
            "playing",
        );
        vec![
            ("playing", json!({}), slow()),
            (
                "paused",
                json!({}),
                payload("Slow Tide", "Harbour Lights", cover, "paused"),
            ),
            (
                "no-artwork",
                json!({}),
                payload("Field Recording No. 4", "YouTube", None, "playing"),
            ),
            ("long-title", json!({}), long.clone()),
            ("long-title-scroll", json!({ "overflow": "scroll" }), long),
            ("controls", json!({ "controls": "always" }), slow()),
            ("title-only", json!({ "label": "title" }), slow()),
            ("app-icon", json!({ "leading": "app_icon" }), slow()),
            ("cover-only", json!({ "label": "none" }), slow()),
            ("hidden", json!({}), json!({ "present": false })),
        ]
    }

    /// The chip keeps its width while its title scrolls under the pointer: if it narrowed, it would
    /// leave the pointer, which ends the hover and starts the scroll over, again and again.
    #[test]
    #[ignore = "opens a GPUI window outside every screen"]
    fn a_scrolling_title_keeps_the_width_of_its_chip() {
        const SIZE: (f32, f32) = (600., 36.);
        let style = crate::theme_captures::style(loof_style::bar::tokens(), &Default::default());
        // The left edge of the text and the width of the chip, at each sample.
        let samples = std::rc::Rc::new(std::cell::RefCell::new(Vec::<(f32, f32)>::new()));
        let seen = samples.clone();
        Application::new().run(move |cx| {
            let registration = loof_gpui_kit::presentation::register().expect("presentation");
            std::mem::forget(registration);
            let (commands, core) = std::sync::mpsc::channel();
            std::mem::forget(core);
            let mut entity = None;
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
                        let bar = cx.new(|cx| {
                            let mut bar = Bar::new(
                                loof_ipc::SurfaceId::new_public("bar").expect("surface id"),
                                sample_icons(),
                                commands,
                                false,
                            );
                            bar.set_style(&style, true);
                            bar.without_material();
                            bar.configure(
                                &json!({
                                    "edge": "top",
                                    "start": [{
                                        "type": "media",
                                        "options": { "overflow": "scroll" }
                                    }]
                                }),
                                true,
                                cx,
                            );
                            bar.feed_at(
                                TOPIC,
                                payload(
                                    "The Long Way Back to the Lighthouse, and Home Again",
                                    "Harbour Lights",
                                    None,
                                    "playing",
                                ),
                                Instant::now(),
                            );
                            bar
                        });
                        entity = Some(bar.clone());
                        bar
                    },
                )
                .expect("window");
            let bar = entity.expect("a Bar");
            cx.spawn(async move |cx| {
                let mut hovered = false;
                for _ in 0..8 {
                    let _ = handle.update(cx, |_, window, _| {
                        crate::module_flyout::capture::park(window, SIZE)
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(250))
                        .await;
                    let _ = bar.update(cx, |bar, cx| {
                        let bounds = {
                            let layout = bar.layout.borrow();
                            let (text_key, text) = layout
                                .items
                                .iter()
                                .find(|(key, _)| key.ends_with("-text"))
                                .expect("a painted title");
                            let chip = text_key.strip_suffix("-text").expect("the suffix");
                            (text_key.clone(), *text, layout.items[chip])
                        };
                        let (text_key, text, chip) = bounds;
                        if hovered {
                            seen.borrow_mut()
                                .push((f32::from(text.origin.x), f32::from(chip.size.width)));
                        } else {
                            let id = text_key.strip_suffix("-text").expect("the suffix");
                            HOVERED.with_borrow_mut(|set| set.insert(id.to_owned()));
                            hovered = true;
                        }
                        cx.notify();
                    });
                }
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
        let samples = samples.borrow();
        eprintln!("[scroll] (text x, chip width): {samples:?}");
        let (first, last) = (samples[0], samples[samples.len() - 1]);
        assert!(last.0 < first.0, "the title did not scroll: {samples:?}");
        assert!(
            samples.iter().all(|sample| sample.1 == first.1),
            "the chip changed width while its title scrolled: {samples:?}"
        );
    }

    #[test]
    #[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
    fn theme_captures_of_the_media_chip() {
        const SIZE: (f32, f32) = (400., 36.);
        let themes = crate::theme_captures::themes();
        assert_eq!(
            themes.len(),
            1,
            "one Theme per run: LOOF_THEME_CAPTURE_ONLY=<id>"
        );
        let (theme, values) = themes.into_iter().next().expect("a Theme");
        let style = crate::theme_captures::style(
            &[loof_style::bar::tokens(), loof_style::systray::drag()].concat(),
            &values,
        );
        let ground = if theme == "daylight" {
            0xf1e4dc
        } else {
            0x1c1c22
        };
        let out = crate::theme_captures::out_dir(theme);
        let icons = sample_icons();
        let expected = states().len();
        let written = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let done = written.clone();
        Application::new().run(move |cx| {
            let registration = loof_gpui_kit::presentation::register().expect("presentation");
            std::mem::forget(registration);
            let mut windows = Vec::new();
            for (name, options, payload) in states() {
                let (commands, core) = std::sync::mpsc::channel();
                std::mem::forget(core);
                let style = style.clone();
                let icons = icons.clone();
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
                            let child: gpui::AnyView = cx
                                .new(|cx| {
                                    let mut bar = Bar::new(
                                        loof_ipc::SurfaceId::new_public("bar").expect("surface id"),
                                        icons,
                                        commands,
                                        false,
                                    );
                                    bar.set_style(&style, true);
                                    bar.without_material();
                                    bar.configure(
                                        &json!({
                                            "edge": "top",
                                            "end": [{ "type": "media", "options": options }]
                                        }),
                                        true,
                                        cx,
                                    );
                                    bar.feed_at(TOPIC, payload, Instant::now());
                                    bar
                                })
                                .into();
                            cx.new(|_| Ground {
                                color: ground,
                                child,
                            })
                        },
                    )
                    .expect("window");
                windows.push((handle, out.join(format!("media-chip-{name}.png"))));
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
