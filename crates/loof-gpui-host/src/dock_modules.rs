//! The Modules a Dock shares with the Bar: Gloofy, Volume, Media and Weather. What they read,
//! their gestures and their Flyouts are the Bar's; what they draw is the Dock's own, an item.
//!
//! Each one is a tile like the applications beside it: `dock.items.*` around it, the wave on it, as
//! wide as a slot on every edge, so that the Dock's analytic geometry holds them without a measure.
//! Inside, the face of the Module at the size of an icon: the eyes of Gloofy, the speaker and its
//! gauge, the cover of the track, the glyph of the weather and the temperature. Like its chip, Media
//! is hidden without a session and Weather until the first forecast of its place, slot and gap
//! included. A right click on a tile that has a Flyout opens it: an item keeps Carve to the capsule
//! between the items.
//!
//! The Effects are the Dock's, not the Module's: whatever a Dock draws as an item rides
//! them. A Module made to live in a Dock is laid in the slot of `Dock::layout_module` (`tile`, or
//! `item_slot` for a face that is not a tile), which gives it the wave, the hover and the hand at
//! the size the wave draws it; `Dock::wave_span` takes it in by default. Leaving one out is a
//! decision written there with its issue.
//!
//! A Dock subscribes to the topic of a Module only while it declares it ([`Dock::content_topics`],
//! performance rule "nothing without a consumer"). Its Flyouts read a [`ModuleFeed`], which exists
//! once one has opened and notifies once per event: the Dock itself notifies at every frame of the
//! wave.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use gpui::{
    AnyElement, Context, Entity, FontWeight, MouseButton, ScrollDelta, ScrollWheelEvent, div, img,
    prelude::*, px,
};
use loof_ipc::media::MediaState;
use loof_ipc::module_detail::DetailModule;
use loof_ipc::system::method;
use loof_ipc::weather::WeatherStatus;
use loof_style::Rgba;
use serde_json::{Value, json};

use super::{Dock, TEXT_LEADING, Theme, Transformed, dock_theme, laid_scale, load_icon};
use crate::bar::extra::Kind;
use crate::bar::extra::{media, weather};
use crate::bar::{Gauge, Module, ValueDisplay};

/// The topic of the Volume Module.
const VOLUME_TOPIC: &str = "vol";
/// A glyph above a line of text, in a share of the icon.
const GLYPH_OVER_TEXT: f32 = 0.6;
/// The largest text under a glyph, in a share of the icon.
const TEXT_UNDER_GLYPH: f32 = 0.3;
/// The largest text alone in a tile, in a share of the icon: "-12°" fits.
const TEXT_ALONE: f32 = 0.42;
/// The speaker beside a vertical gauge, and the gauge, in shares of the icon.
const GLYPH_BESIDE_GAUGE: f32 = 0.7;
const GAUGE_WIDTH: f32 = 0.14;
/// The speaker inside a circular gauge, in a share of the icon.
const GLYPH_IN_RING: f32 = 0.5;
/// The corners of a cover, in a share of the icon, like those of the Gloofy tile.
const COVER_RADIUS: f32 = 0.2;
/// The gap between the glyph of the weather and its temperature in a row, in a share of the icon.
const GLYPH_BESIDE_TEXT: f32 = 0.16;
/// The widest temperature each system of units writes: the room of the figure in a row, so that
/// the tile keeps its length from one forecast to the next, like the chip of the Bar.
pub(super) const WIDEST_FIGURES: [&str; 2] = ["-12°", "100°"];
/// What a weather without a forecast keeps of its text.
const DIM: f32 = 0.55;

/// Whether `module` is one of the Modules of this file.
pub(super) fn shared(module: &Module) -> bool {
    matches!(
        module,
        Module::Brand { .. } | Module::Volume(_) | Module::Extra(Kind::Media | Kind::Weather, _)
    )
}

/// The last values of the topics of a Dock's Modules, as its Flyouts read them. An entity of its
/// own: a Flyout redraws on a new value, not on every frame of the Dock.
pub struct ModuleFeed {
    values: HashMap<String, Value>,
    icons: PathBuf,
    /// The pictures of the Flyout of Media, by address and side.
    loaded: HashMap<(String, u32), Arc<gpui::Image>>,
}

impl ModuleFeed {
    pub(crate) fn value(&self, topic: &str) -> Option<Value> {
        self.values.get(topic).cloned()
    }

    /// The picture of an icon-cache URL at `side` physical pixels. The covers of earlier tracks
    /// are forgotten here, and in GPUI too, like on the Bar: a long session would otherwise
    /// keep every one it played.
    pub(crate) fn media_image(&mut self, url: &str, side: u32) -> Option<Arc<gpui::Image>> {
        let key = (url.to_owned(), side);
        let image = match self.loaded.get(&key) {
            Some(image) => Some(image.clone()),
            None => {
                let image = load_icon(&self.icons, url, side, None);
                if let Some(image) = &image {
                    self.loaded.insert(key, image.clone());
                }
                image
            }
        };
        if url.contains("/media-cover-") {
            let mut evicted = Vec::new();
            self.loaded.retain(|(held, _), image| {
                let keep = held == url || !held.contains("/media-cover-");
                if !keep {
                    evicted.push(image.clone());
                }
                keep
            });
            crate::image_release::release(evicted, self.loaded.values());
        }
        image
    }
}

/// What the Dock knows of its shared Modules.
#[derive(Default)]
pub(super) struct Content {
    /// Last value of each topic, for the Volume Module and a Flyout that opens.
    values: HashMap<String, Value>,
    /// The last values read once: the geometry asks if they are shown several times a frame.
    media: MediaState,
    weather: Option<WeatherStatus>,
    feed: Option<Entity<ModuleFeed>>,
    /// Module ids (`bar-{zone}-{index}`) whose click opens the Windows tool directly.
    direct_tools: HashSet<String>,
    /// Gloofy of each Brand module, by slot.
    pub(super) gloofy: HashMap<String, crate::gloofy::State>,
    /// The frame each Brand module shows.
    pub(super) gloofy_frames: crate::glyphs::GloofyFrames,
    /// The link to the core is cut: Gloofy drowses, grayed out.
    disconnected: bool,
    /// Wheel accumulation of the Volume Module below one notch.
    wheel: f32,
    /// The picture of a track.
    cover: Option<TrackPicture>,
}

/// The picture of a track: the addresses it was read from and its side, what they gave, and whether
/// it is a cover (not the icon of the application).
type TrackPicture = (Vec<String>, u32, Option<Arc<gpui::Image>>, bool);

impl Content {
    /// Records a value of `topic`; whether it was the topic of a shared Module.
    fn record(&mut self, topic: &str, payload: &Value) -> bool {
        if topic == loof_ipc::media::TOPIC {
            self.media = media::state_of(Some(payload));
        } else if topic == loof_ipc::weather::TOPIC {
            self.weather = WeatherStatus::from_payload(payload);
        } else if topic != VOLUME_TOPIC {
            return false;
        }
        self.values.insert(topic.to_owned(), payload.clone());
        true
    }
}

/// The key of the Gloofy of the Module in `slot`.
fn gloofy_key(slot: usize) -> String {
    format!("dock-gloofy-{slot}")
}

/// What the face of a Module is drawn in: the text of the Dock, or what reads on a tile where it
/// would not (the white text of Daylight over its cream tiles).
pub(super) fn tile_ink(theme: &Theme) -> Rgba {
    super::tile_ground(theme).ink()
}

/// A line of text in a tile the wave scales by `wave`.
///
/// The tile is scaled as a whole, and a text scaled with it would be its rest glyphs stretched.
/// Under the wave the line is therefore laid at the size the wave gives it
/// ([`laid_scale`]) and scaled back by as much, over a transparent copy at its rest size that
/// keeps its place in the tile: what the screen shows is glyphs of their own size.
fn text_line(line: impl Into<gpui::SharedString>, size: f32, color: Rgba, wave: f32) -> gpui::Div {
    let line: gpui::SharedString = line.into();
    let text = |size: f32| {
        div()
            .flex_none()
            .text_size(px(size))
            .line_height(px(size * TEXT_LEADING))
            .font_weight(FontWeight::SEMIBOLD)
            .whitespace_nowrap()
            .text_color(dock_theme::color(color))
            .child(line.clone())
    };
    let laid = laid_scale(size, wave);
    if laid <= 1. {
        return text(size);
    }
    div()
        .relative()
        .flex_none()
        .child(text(size).opacity(0.))
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(Transformed::new(text(size * laid), 1. / laid, 0.)),
        )
}

impl crate::gloofy::Stage for Dock {
    fn gloofy_states(&mut self) -> &mut HashMap<String, crate::gloofy::State> {
        &mut self.content.gloofy
    }

    fn motion_reduced(&self) -> bool {
        self.reduced_motion
    }

    fn gloofy_awake(&self) -> bool {
        crate::gloofy::active(
            !self.content.disconnected,
            self.covered,
            crate::foreground::saving(),
        )
    }

    fn gloofy_seen(&self) -> bool {
        !self.hide.hidden
    }
}

impl Dock {
    /// The topics of the shared Modules this Dock declares, each once, in their order.
    pub fn content_topics(&self) -> Vec<String> {
        let mut topics: Vec<String> = Vec::new();
        for module in self.all_modules() {
            let topic = match module {
                Module::Volume(_) => VOLUME_TOPIC,
                Module::Extra(kind @ (Kind::Media | Kind::Weather), _) => kind.topic(),
                _ => continue,
            };
            if !topics.iter().any(|known| known == topic) {
                topics.push(topic.to_owned());
            }
        }
        topics
    }

    fn all_modules(&self) -> impl Iterator<Item = &Module> {
        self.modules
            .0
            .iter()
            .chain(&self.modules.1)
            .chain(self.sides.iter().flatten())
    }

    /// The module at layout `slot`: those around the applications, then those of another zone from
    /// [`super::SIDE_SLOTS`].
    fn module_at(&self, slot: usize) -> Option<&Module> {
        let leading = self.modules.0.len();
        if slot >= super::SIDE_SLOTS {
            self.sides
                .get(slot / super::SIDE_SLOTS - 1)?
                .get(slot % super::SIDE_SLOTS)
        } else if slot < leading {
            self.modules.0.get(slot)
        } else {
            self.modules.1.get(slot - leading)
        }
    }

    /// A value of a topic this Dock subscribed to for its Modules.
    pub(crate) fn module_event(&mut self, topic: &str, payload: Value, cx: &mut Context<Self>) {
        if !self.content.record(topic, &payload) {
            return;
        }
        if let Some(feed) = &self.content.feed {
            feed.update(cx, |feed, cx| {
                feed.values.insert(topic.to_owned(), payload);
                cx.notify();
            });
        }
    }

    /// A new declaration: what a shared Module asks of the core, and a Gloofy that stays in place
    /// with the same options does not wake up again.
    pub(super) fn configure_content(&mut self, config: &Value) {
        self.content.direct_tools = crate::module_flyout::direct_tools(config);
        // The Weather Module follows a place the core must know: the first one if there are
        // several, the core keeps one place.
        let place = self.all_modules().find_map(|module| match module {
            Module::Extra(Kind::Weather, options) => Some(weather::Options::parse(options).watch()),
            _ => None,
        });
        if let Some(place) = place {
            self.send(loof_ipc::weather::WATCH, place.params());
        }
        let brands: HashMap<String, crate::gloofy::Options> = (0..super::SIDE_SLOTS * 4)
            .filter_map(|slot| match self.module_at(slot) {
                Some(Module::Brand { gloofy, .. }) => Some((gloofy_key(slot), *gloofy)),
                _ => None,
            })
            .collect();
        self.content
            .gloofy
            .retain(|key, state| brands.get(key) == Some(&state.options));
    }

    /// Core link open or cut: Gloofy drowses, then wakes up when it returns.
    pub fn set_connected(&mut self, connected: bool, cx: &mut Context<Self>) {
        if self.content.disconnected != connected {
            return;
        }
        self.content.disconnected = !connected;
        crate::gloofy::resume(self, true, cx);
    }

    /// Full-screen application in the foreground, or end of it: Gloofy freezes under
    /// `fullscreen_saving` `economy` or `standby`, then resumes.
    pub fn follow_saving(&mut self, cx: &mut Context<Self>) {
        crate::gloofy::resume(self, false, cx);
    }

    /// A Gloofy is playing to someone: the Dock needs the frames of the screen.
    pub(super) fn gloofy_playing(&self, now: Instant) -> bool {
        !self.covered
            && !self.hide.hidden
            && self
                .content
                .gloofy
                .values()
                .any(|state| state.animating(now))
    }

    /// The pointer came on or left the Module in `slot`: Gloofy answers.
    pub(super) fn module_hover(&mut self, slot: usize, hovered: bool) {
        if let Some(Module::Brand { gloofy, .. }) = self.module_at(slot) {
            let options = *gloofy;
            crate::gloofy::hover(self, &gloofy_key(slot), options, hovered);
        }
    }

    /// The size of the temperature of a Weather tile that reads in a row.
    pub(super) fn figure_size(&self) -> f32 {
        self.theme.text_fit.size.min(self.theme.icon * TEXT_ALONE)
    }

    /// The room of the temperature beside the glyph; an estimate before the first measure.
    fn figure_room(&self) -> f32 {
        self.figure_width.unwrap_or(4. * self.figure_size() * 0.6)
    }

    /// Whether the Weather Module of `options` reads in a row, its glyph then its temperature as
    /// in a Bar: along the top and the bottom edge. Down a side there is no room across an item
    /// for a row, and the temperature goes under the glyph.
    fn weather_in_a_row(&self, options: &Value) -> bool {
        !self.options.edge.lateral()
            && weather::Options::parse(options).display == weather::Display::IconTemperature
    }

    /// How much longer than a square the tile of `module` is, along the edge: the room of what
    /// its face writes beside its glyph. None for a face that fits a square.
    pub(super) fn tile_extra(&self, module: &Module) -> f32 {
        match module {
            Module::Extra(Kind::Weather, options) if self.weather_in_a_row(options) => {
                self.row_extra()
            }
            _ => 0.,
        }
    }

    /// How much longer than a square a tile that reads in a row (a glyph then a temperature) is.
    fn row_extra(&self) -> f32 {
        self.theme.icon * GLYPH_BESIDE_TEXT + self.figure_room()
    }

    /// Whether `module` has something to draw now. A Module that is hidden takes no room.
    pub(super) fn module_shown(&self, module: &Module) -> bool {
        match module {
            Module::Extra(Kind::Media, _) => self.content.media.present,
            _ => true,
        }
    }

    /// The face of a shared Module, in the tile `Dock::layout_module` wraps it in; `None` for any
    /// other module and one that is hidden. Its pictures are drawn at `peak`, the maximum
    /// magnification, so that they stay sharp under the wave.
    pub(super) fn module_face(
        &mut self,
        slot: usize,
        module: &Module,
        theme: &Theme,
        peak: f32,
        wave: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        match module {
            _ if !self.module_shown(module) => None,
            Module::Brand { gloofy, .. } => Some(self.gloofy_face(slot, *gloofy, theme, peak, cx)),
            Module::Volume(gauge) => Some(self.volume_face(*gauge, theme, peak, wave)),
            Module::Extra(Kind::Media, options) => Some(self.media_face(options, theme, peak)),
            Module::Extra(Kind::Weather, options) => self.weather_face(options, theme, peak, wave),
            _ => None,
        }
    }

    fn gloofy_face(
        &mut self,
        slot: usize,
        options: crate::gloofy::Options,
        theme: &Theme,
        peak: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use crate::gloofy::{BLEED, HEIGHT, WIDTH};
        let pose = crate::gloofy::pose_of(self, &gloofy_key(slot), options, cx);
        let palette = crate::glyphs::Palette {
            primary: theme.accent,
            strong: tile_ink(theme),
            ..Default::default()
        };
        let (pose, palette) = if self.content.disconnected {
            (
                crate::gloofy::disconnected(),
                crate::bar::grayscale(palette),
            )
        } else {
            (pose, palette)
        };
        // The eyes as wide as an icon, with the bleed of their bounce.
        let zoom = theme.icon / WIDTH;
        let Some(frame) = self.content.gloofy_frames.frame(
            &gloofy_key(slot),
            &pose,
            palette,
            self.scale * zoom * peak,
        ) else {
            return div().into_any_element();
        };
        img(frame)
            .flex_none()
            .w(px(theme.icon))
            .h(px((HEIGHT + 2. * BLEED) * zoom))
            .opacity(pose.mark.opacity)
            .into_any_element()
    }

    /// The head of the Volume Module (`leading`) at `side`.
    fn volume_head(
        &self,
        icon: bool,
        muted: bool,
        side: f32,
        theme: &Theme,
        peak: f32,
        wave: f32,
    ) -> AnyElement {
        if icon {
            // The module's own keys, as in a Bar: a free icon in every state, or its pack.
            let glyph = theme
                .icons
                .free
                .vol
                .and_then(|key| crate::glyphs::free(key, tile_ink(theme), side * peak, self.scale))
                .unwrap_or_else(|| {
                    crate::glyphs::volume(
                        crate::glyphs::Speaker::of(muted, None),
                        theme.icons.vol,
                        tile_ink(theme),
                        side * peak,
                        self.scale,
                    )
                });
            img(glyph).flex_none().size(px(side)).into_any_element()
        } else {
            text_line("VOL", side * 0.5, tile_ink(theme), wave).into_any_element()
        }
    }

    /// The speaker and the value the `value_display` option asks for. Muted: an empty gauge, like
    /// the chip's.
    fn volume_face(&self, gauge: Gauge, theme: &Theme, peak: f32, wave: f32) -> AnyElement {
        let value = self.content.values.get(VOLUME_TOPIC);
        let muted = value
            .and_then(|value| value.get("muted"))
            .and_then(Value::as_bool)
            == Some(true);
        let percent = if muted {
            Some(0)
        } else {
            crate::bar::percent(value)
        };
        let fraction = percent.unwrap_or(0).clamp(0, 100) as f32 / 100.;
        let icon = theme.icon;
        match gauge.display {
            ValueDisplay::Radial => div()
                .relative()
                .flex_none()
                .size(px(icon))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    img(crate::glyphs::radial_gauge(
                        (fraction * 100.).round() as u8,
                        tile_ink(theme),
                        icon * peak,
                        self.scale,
                    ))
                    .absolute()
                    .top_0()
                    .left_0()
                    .size(px(icon)),
                )
                .child(self.volume_head(gauge.icon, muted, icon * GLYPH_IN_RING, theme, peak, wave))
                .into_any_element(),
            ValueDisplay::Percentage | ValueDisplay::Rate => {
                let text = crate::bar::resource_text(VOLUME_TOPIC, value)
                    .unwrap_or_else(|| "—".to_owned());
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(self.volume_head(
                        gauge.icon,
                        muted,
                        icon * GLYPH_OVER_TEXT,
                        theme,
                        peak,
                        wave,
                    ))
                    .child(text_line(
                        text,
                        theme.text_fit.size.min(icon * TEXT_UNDER_GLYPH),
                        tile_ink(theme),
                        wave,
                    ))
                    .into_any_element()
            }
            ValueDisplay::Vertical | ValueDisplay::Graph => {
                let color = dock_theme::color(tile_ink(theme));
                let track = gpui::Rgba {
                    a: color.a * 0.22,
                    ..color
                };
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(icon * GAUGE_WIDTH / 2.))
                    .child(self.volume_head(
                        gauge.icon,
                        muted,
                        icon * GLYPH_BESIDE_GAUGE,
                        theme,
                        peak,
                        wave,
                    ))
                    .child(
                        div()
                            .flex_none()
                            .w(px(icon * GAUGE_WIDTH))
                            .h(px(icon * GLYPH_BESIDE_GAUGE))
                            .rounded_full()
                            .bg(track)
                            .flex()
                            .flex_col()
                            .justify_end()
                            .overflow_hidden()
                            .child(
                                div()
                                    .w_full()
                                    .h(gpui::relative(fraction))
                                    .rounded_full()
                                    .bg(color),
                            ),
                    )
                    .into_any_element()
            }
        }
    }

    /// The cover of the track, the size of an icon.
    fn media_face(&mut self, options: &Value, theme: &Theme, peak: f32) -> AnyElement {
        let options = media::Options::parse(options);
        let state = &self.content.media;
        let paused = state.playback != loof_ipc::media::Playback::Playing;
        let urls: Vec<String> = [
            (options.leading == media::Leading::Cover)
                .then(|| state.cover.clone())
                .flatten(),
            (options.leading != media::Leading::None)
                .then(|| state.app_icon.clone())
                .flatten(),
        ]
        .into_iter()
        .flatten()
        .collect();
        let side = (theme.icon * peak * self.scale).round().max(1.) as u32;
        let picture = self.track_picture(urls, side);
        media::cover(
            picture,
            tile_ink(theme),
            theme.icon,
            theme.icon * COVER_RADIUS,
            paused,
            theme.icons.media,
            self.scale * peak,
        )
        .into_any_element()
    }

    /// The picture of a track, read once for its addresses: the first that gives one. The Dock
    /// redraws at every frame of the wave, and a cover that cannot be read is not tried again until
    /// the track changes.
    /// The cover it replaces leaves GPUI too; the icon of an application stays, the Dock may
    /// draw the same pixels on a tile.
    fn track_picture(&mut self, urls: Vec<String>, side: u32) -> Option<Arc<gpui::Image>> {
        if let Some((known, known_side, picture, _)) = &self.content.cover
            && *known == urls
            && *known_side == side
        {
            return picture.clone();
        }
        let (picture, cover) = urls
            .iter()
            .find_map(|url| {
                load_icon(&self.icons, url, side, None)
                    .map(|image| (Some(image), url.contains("/media-cover-")))
            })
            .unwrap_or((None, false));
        if let Some((_, _, Some(replaced), true)) = self.content.cover.take() {
            crate::image_release::release(vec![replaced], picture.iter());
        }
        self.content.cover = Some((urls, side, picture.clone(), cover));
        picture
    }

    /// The glyph of the weather and the temperature, as the `display` option says.
    fn weather_face(
        &self,
        options: &Value,
        theme: &Theme,
        peak: f32,
        wave: f32,
    ) -> Option<AnyElement> {
        let options_value = options;
        let options = weather::Options::parse(options);
        let face = weather::face(&options, self.content.weather.as_ref());
        let icon = theme.icon;
        let ink = tile_ink(theme);
        let color = if face.dim {
            Rgba {
                a: ink.a * DIM,
                ..ink
            }
        } else {
            ink
        };
        let glyph = |side: f32| {
            img(crate::glyphs::weather(
                &face.icon,
                theme.icons.weather,
                color,
                side * peak,
                self.scale,
            ))
            .flex_none()
            .size(px(side))
        };
        Some(match options.display {
            weather::Display::Icon => glyph(icon).into_any_element(),
            weather::Display::Temperature => text_line(
                face.temperature.clone(),
                theme.text_fit.size.min(icon * TEXT_ALONE),
                color,
                wave,
            )
            .into_any_element(),
            // The natural reading of the Bar: the glyph then the temperature, in a longer tile.
            weather::Display::IconTemperature if self.weather_in_a_row(options_value) => div()
                .flex()
                .items_center()
                .gap(px(icon * GLYPH_BESIDE_TEXT))
                .child(
                    // A tile longer than an icon's stays upright: its glyph leans in the wind on
                    // its own, as on a Bar.
                    if super::turns_whole(self.theme.size() + self.row_extra(), self.theme.size()) {
                        glyph(icon).into_any_element()
                    } else {
                        self.glyph_in_wind(glyph(icon))
                    },
                )
                .child(
                    div()
                        .flex_none()
                        .w(px(self.figure_room()))
                        .flex()
                        .justify_center()
                        .child(text_line(
                            face.temperature.clone(),
                            self.figure_size(),
                            color,
                            wave,
                        )),
                )
                .into_any_element(),
            weather::Display::IconTemperature => div()
                .flex()
                .flex_col()
                .items_center()
                .child(glyph(icon * GLYPH_OVER_TEXT))
                .child(text_line(
                    face.temperature.clone(),
                    theme.text_fit.size.min(icon * TEXT_UNDER_GLYPH),
                    color,
                    wave,
                ))
                .into_any_element(),
        })
    }

    /// Whether the Volume Module in `slot` opens the Windows tool rather than its Flyout.
    fn opens_tool(&self, slot: usize) -> bool {
        let place = self
            .declared
            .instance(self.app_zone, self.modules.0.len(), slot);
        self.content
            .direct_tools
            .contains(&format!("bar-{}", place.replace(':', "-")))
    }

    /// The feed of the Flyouts of this Dock, from the values it has received so far.
    fn module_feed(&mut self, cx: &mut Context<Self>) -> Entity<ModuleFeed> {
        let values = &self.content.values;
        let icons = &self.icons;
        self.content
            .feed
            .get_or_insert_with(|| {
                cx.new(|_| ModuleFeed {
                    values: values.clone(),
                    icons: icons.clone(),
                    loaded: HashMap::new(),
                })
            })
            .clone()
    }

    /// Opens the Flyout of `module` from its tile in `slot`, pressed at `position`, unless it is
    /// already open from it (the press that closed it).
    fn open_module_flyout(
        &mut self,
        slot: usize,
        module: DetailModule,
        position: gpui::Point<gpui::Pixels>,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let owner = format!("module-flyout:{}:{slot}", self.surface);
        if crate::popup::is_open_from(&owner) {
            return;
        }
        self.menu_owner = Some(owner.clone());
        let options = match self.module_at(slot) {
            Some(Module::Extra(Kind::Weather, options)) => weather::with_route(
                options,
                &loof_ipc::weather::dock_settings_route(self.surface.as_ref()),
            ),
            Some(module) => module.flyout_options(),
            None => Value::Null,
        };
        let parts = crate::module_flyout::Parts {
            module,
            anchor: self.module_anchor(slot, position, window, cx),
            owner,
            source: crate::module_flyout::Source::Dock(self.module_feed(cx).downgrade()),
            commands: self.commands.clone(),
            resource_monitor: false,
            icons: self.theme.icons,
            warn: crate::popup_theme::current().warn,
            options,
        };
        cx.defer(move |cx| crate::module_flyout::open(cx, parts));
    }

    /// What the tile of a shared Module answers, the same gestures as its chip.
    pub(super) fn module_gestures(
        &self,
        slot: usize,
        module: &Module,
        tile: gpui::Stateful<gpui::Div>,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let flyout = |tile: gpui::Stateful<gpui::Div>, module: DetailModule| {
            tile.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |dock, event: &gpui::MouseDownEvent, window, cx| {
                    dock.open_module_flyout(slot, module, event.position, window, cx)
                }),
            )
        };
        // A tile with a Flyout is an item with its own menu: the capsule behind it offers Carve.
        let right_flyout = |tile: gpui::Stateful<gpui::Div>, module: DetailModule| {
            tile.on_mouse_down(
                MouseButton::Right,
                cx.listener(move |dock, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    dock.open_module_flyout(slot, module, event.position, window, cx)
                }),
            )
        };
        match module {
            Module::Brand { left, right, .. } => {
                use crate::bar::GloofyClick;
                let (left, right) = (*left, *right);
                let tile = match left {
                    GloofyClick::None => tile,
                    // On the press, like the menus of the Dock: see `StartClick::sends`.
                    left if left.on_press() => tile.on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |dock, _, _, _| {
                            left.run(|method, params| dock.send(method, params))
                        }),
                    ),
                    left => tile.on_click(cx.listener(move |dock, _, _, _| {
                        left.run(|method, params| dock.send(method, params))
                    })),
                };
                // Without an action the right click is not taken: it reaches the menu of the
                // module around Gloofy.
                match right {
                    GloofyClick::None => tile,
                    right => tile.on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |dock, _, _, cx| {
                            cx.stop_propagation();
                            right.run(|method, params| dock.send(method, params))
                        }),
                    ),
                }
            }
            Module::Volume(_) => {
                let tile = if self.opens_tool(slot) {
                    tile.on_click(
                        cx.listener(|dock, _, _, _| dock.send(method::QUICK_SETTINGS, json!({}))),
                    )
                } else {
                    flyout(tile, DetailModule::Vol)
                };
                right_flyout(tile, DetailModule::Vol).on_scroll_wheel(
                    cx.listener(|dock, event: &ScrollWheelEvent, _, _| dock.volume_wheel(event)),
                )
            }
            Module::Extra(Kind::Media, options) => {
                let options = media::Options::parse(options);
                let tile = match options.click {
                    media::Click::Flyout => flyout(tile, DetailModule::Media),
                    media::Click::PlayPause => tile.on_click(cx.listener(|dock, _, _, _| {
                        dock.send(loof_ipc::media::method::PLAY_PAUSE, json!({}))
                    })),
                };
                let tile = right_flyout(tile, DetailModule::Media);
                if options.wheel {
                    tile.on_scroll_wheel(
                        cx.listener(|dock, event: &ScrollWheelEvent, _, _| dock.media_wheel(event)),
                    )
                } else {
                    tile
                }
            }
            // With a place or not: without one, its Flyout asks for it.
            Module::Extra(Kind::Weather, _) => {
                right_flyout(flyout(tile, DetailModule::Weather), DetailModule::Weather)
            }
            _ => tile,
        }
    }

    /// `module` of layout `slot`, with its menu: `Customize Clock`, `Remove Clock`, `Add a
    /// module…`, on a right-click with the Customize key, before any part of it that takes the right
    /// button for itself (a Flyout, a Gloofy with an action, an icon of the tray). A right-click
    /// alone is the module's, or the capsule's. A module the shell does not know has no menu of its
    /// own.
    pub(super) fn with_module_menu(
        &self,
        element: gpui::AnyElement,
        slot: usize,
        module: &Module,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let Some(segment) = crate::carve_menu::module_segment(module) else {
            return element;
        };
        crate::carve_menu::RightClick::new(
            element,
            cx.listener(move |dock, event: &gpui::MouseDownEvent, window, cx| {
                dock.module_menu(slot, segment, event.position, window, cx);
            }),
        )
        .into_any_element()
    }

    /// An icon of the applications, with the menu of the `applications` module it is in on a
    /// right-click with the Customize key; a right-click alone is the icon's own menu.
    pub(super) fn with_applications_menu(
        &self,
        element: gpui::AnyElement,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        crate::carve_menu::RightClick::new(
            element,
            cx.listener(move |dock, event: &gpui::MouseDownEvent, window, cx| {
                let module = dock
                    .declared
                    .applications_instance(dock.app_zone)
                    .and_then(|slot| crate::carve_menu::ModuleAt::of_slot("applications", &slot));
                if let Some(module) = module {
                    dock.open_module_menu(&module, event.position, window, cx);
                }
            }),
        )
        .into_any_element()
    }

    /// Opens the menu of the module of layout `slot`, named by where it is declared, as Pick names
    /// it.
    fn module_menu(
        &mut self,
        slot: usize,
        segment: &'static str,
        position: gpui::Point<gpui::Pixels>,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let instance = self
            .declared
            .instance(self.app_zone, self.modules.0.len(), slot);
        if let Some(module) = crate::carve_menu::ModuleAt::of_slot(segment, &instance) {
            self.open_module_menu(&module, position, window, cx);
        }
    }

    /// Opens the menu of `module`. Not during a gesture of an item.
    fn open_module_menu(
        &mut self,
        module: &crate::carve_menu::ModuleAt,
        position: gpui::Point<gpui::Pixels>,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) {
        crate::preview::hide();
        self.hover += 1;
        if self.drag.is_some() || self.press.is_some() {
            return;
        }
        crate::carve_menu::open_module(
            cx,
            crate::carve_menu::Kind::Dock,
            self.surface.as_ref(),
            module,
            position,
            window,
            self.options.edge,
            crate::surface::DOCK_HEADROOM,
            crate::popup::link(self.surface.clone()),
        );
    }

    /// Wheel on the Volume Module: one step per notch of 120, five at most per event.
    fn volume_wheel(&mut self, event: &ScrollWheelEvent) {
        let delta = match event.delta {
            ScrollDelta::Lines(lines) => f32::from(px(lines.y * 40.)),
            ScrollDelta::Pixels(pixels) => f32::from(pixels.y),
        };
        let (steps, rest) = crate::bar::wheel_steps(self.content.wheel + delta);
        self.content.wheel = rest;
        // Wheel up (positive delta in GPUI): louder volume.
        let command = if steps > 0 {
            method::VOLUME_UP
        } else {
            method::VOLUME_DOWN
        };
        for _ in 0..steps.unsigned_abs() {
            self.send(command, json!({}));
        }
    }

    /// Wheel on the Media Module: down for the next track and up for the previous one.
    fn media_wheel(&mut self, event: &ScrollWheelEvent) {
        let delta = match event.delta {
            ScrollDelta::Lines(lines) => lines.y,
            ScrollDelta::Pixels(pixels) => f32::from(pixels.y),
        };
        if delta == 0. || !media::wheel_may_skip() {
            return;
        }
        // Wheel down (negative delta in GPUI) is the next track, up the previous one.
        let command = if delta < 0. {
            loof_ipc::media::method::NEXT
        } else {
            loof_ipc::media::method::PREVIOUS
        };
        self.send(command, json!({}));
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{dock_with_commands, test_dock};
    use super::*;

    const LYON: (&str, &str) = ("45.764", "4.8357");

    /// An icon cache with the covers of `tracks` (the pixels of each given by its shade) and the
    /// icon of an application.
    fn covers(name: &str, tracks: &[(u32, u8)]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("loof-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("icons folder");
        let png = |shade: u8| {
            let pixels: Vec<u8> = (0..16 * 16).flat_map(|_| [shade, 90, 160, 255]).collect();
            crate::dock::encode_rgba(&pixels, 16, 16).expect("a png")
        };
        for (track, shade) in tracks {
            std::fs::write(dir.join(format!("media-cover-{track}.png")), png(*shade))
                .expect("a cover");
        }
        std::fs::write(dir.join("app-music.png"), png(250)).expect("an icon");
        dir
    }

    fn cover(track: u32) -> String {
        format!("https://loof.icons/media-cover-{track}.png")
    }

    /// The cover of an earlier track leaves the Flyout's pictures and GPUI too; the next
    /// track of the same album, the same pixels under another address, is not released; the
    /// icon of the application stays.
    #[test]
    fn the_flyout_forgets_earlier_covers_in_gpui_too() {
        let tracks: Vec<(u32, u8)> = (1..=40).map(|track| (track, (track / 2) as u8)).collect();
        let icons = covers("feed-covers", &tracks);
        let mut feed = ModuleFeed {
            values: HashMap::new(),
            icons,
            loaded: HashMap::new(),
        };
        let app = "https://loof.icons/app-music.png";
        let icon = feed.media_image(app, 64).expect("the icon");
        let mut shown: Option<Arc<gpui::Image>> = None;
        for (track, _) in &tracks {
            let before = crate::image_release::queued();
            let image = feed.media_image(&cover(*track), 64).expect("a cover");
            let queued = crate::image_release::queued();
            if let Some(shown) = &shown {
                if shown.id() == image.id() {
                    assert_eq!(queued, before, "track {track}: same album, still shown");
                } else {
                    assert!(queued.contains(&shown.id()), "track {track}");
                }
            }
            assert!(!queued.contains(&image.id()) && !queued.contains(&icon.id()));
            assert_eq!(
                feed.loaded.len(),
                2,
                "track {track}: its cover and the icon"
            );
            shown = Some(image);
        }
        // 21 albums of one or two tracks: the 20 left, each once.
        assert_eq!(
            crate::image_release::queued().len(),
            20,
            "one per album left"
        );
    }

    /// The Dock's Media Module lets go of the cover it replaces, in GPUI too, never of the
    /// icon of the application it falls back to.
    #[test]
    fn the_dock_forgets_the_cover_it_replaces_in_gpui_too() {
        let icons = covers("dock-covers", &[(1, 1), (2, 2), (3, 2)]);
        let (commands, _receiver) = std::sync::mpsc::channel();
        let mut dock = Dock::new(
            loof_ipc::SurfaceId::new_public("dock").expect("test surface"),
            icons,
            commands,
            false,
            crate::dock::Options::default(),
        );
        let app = "https://loof.icons/app-music.png".to_owned();
        let picture = |dock: &mut Dock, urls: Vec<String>| dock.track_picture(urls, 32).unwrap();
        let first = picture(&mut dock, vec![cover(1), app.clone()]);
        assert!(crate::image_release::queued().is_empty());
        // Drawn again at each frame: nothing new.
        picture(&mut dock, vec![cover(1), app.clone()]);
        assert!(crate::image_release::queued().is_empty());
        let second = picture(&mut dock, vec![cover(2), app.clone()]);
        assert_eq!(crate::image_release::queued(), vec![first.id()]);
        // The same album: the same pixels, still shown.
        picture(&mut dock, vec![cover(3), app.clone()]);
        assert_eq!(crate::image_release::queued(), vec![first.id()]);
        // A track without a cover: the icon of the application, which is never released.
        let icon = picture(&mut dock, vec![app.clone()]);
        assert_eq!(
            crate::image_release::queued(),
            vec![first.id(), second.id()]
        );
        picture(&mut dock, vec![cover(1), app]);
        assert!(!crate::image_release::queued().contains(&icon.id()));
    }

    fn config(modules: Value) -> Value {
        json!({ "center": [{ "type": "applications", "options": {} }], "end": modules })
    }

    fn after_applications(modules: Value) -> Dock {
        let mut center = vec![json!({ "type": "applications", "options": {} })];
        center.extend(modules.as_array().cloned().unwrap_or_default());
        let mut dock = test_dock();
        dock.configure(&json!({ "center": center }), true);
        dock
    }

    /// The entrance counts along the edge: the capsule of the start zone, then in the
    /// applications capsule its leading modules, the applications and its trailing modules, then the
    /// capsule of the end zone. A media module without a session shows nothing and has no turn.
    #[test]
    fn the_entrance_counts_the_items_in_their_visual_order() {
        let mut dock = test_dock();
        dock.configure(
            &json!({
                "start": [{ "type": "vol", "options": {} }],
                "center": [
                    { "type": "vol", "options": {} },
                    { "type": "applications", "options": {} },
                    { "type": "media", "options": {} },
                    { "type": "vol", "options": {} },
                ],
                "end": [{ "type": "vol", "options": {} }, { "type": "vol", "options": {} }],
            }),
            true,
        );
        dock.sync(vec![
            super::super::tests::entry("a", true, 1),
            super::super::tests::entry("b", false, 1),
        ]);
        assert_eq!(
            dock.entrance_order(),
            super::super::EntranceOrder {
                sides: [0, 0, 5],
                leading: 1,
                apps: 2,
                trailing: 4,
                count: 7,
            }
        );
    }

    fn lyon_weather() -> Value {
        json!({ "type": "weather", "options": { "latitude": LYON.0, "longitude": LYON.1 } })
    }

    fn forecast() -> Value {
        json!({
            "latitude": 45.764, "longitude": 4.8357, "state": "ready", "offline": false,
            "now": { "temperature": 14.0, "icon": "partly" }
        })
    }

    fn track() -> Value {
        json!({ "present": true, "title": "Song", "artist": "Band", "playback": "playing" })
    }

    #[test]
    fn a_dock_holds_the_four_modules_in_every_zone_and_still_ignores_the_others() {
        let layout = super::super::layout_modules(&json!({
            "start": [{ "type": "brand", "options": {} }],
            "center": [
                { "type": "vol", "options": {} },
                { "type": "applications", "options": {} },
                { "type": "media", "options": {} },
            ],
            "end": [
                { "type": "weather", "options": {} },
                { "type": "cpu", "options": {} },
                { "type": "gpu", "options": {} },
            ],
        }));
        assert!(matches!(layout.sides[0][..], [Module::Brand { .. }]));
        assert!(matches!(layout.before[..], [Module::Volume(_)]));
        assert!(matches!(layout.after[..], [Module::Extra(Kind::Media, _)]));
        assert!(matches!(
            layout.sides[2][..],
            [Module::Extra(Kind::Weather, _)]
        ));
    }

    #[test]
    fn a_dock_subscribes_only_to_the_topics_of_the_modules_it_declares() {
        let mut dock = test_dock();
        assert!(dock.content_topics().is_empty());
        dock.configure(
            &config(json!([
                { "type": "vol", "options": {} },
                { "type": "brand", "options": {} },
                { "type": "weather", "options": {} },
                { "type": "vol", "options": {} },
            ])),
            true,
        );
        assert_eq!(dock.content_topics(), ["vol", "weather"]);
        dock.configure(
            &json!({ "start": [{ "type": "media", "options": {} }] }),
            true,
        );
        assert_eq!(dock.content_topics(), ["media"]);
        dock.configure(&config(json!([])), true);
        assert!(dock.content_topics().is_empty());
    }

    #[test]
    fn the_weather_module_tells_the_core_its_place_and_a_dock_without_one_says_nothing() {
        let (mut dock, commands) = dock_with_commands();
        dock.configure(&config(json!([{ "type": "vol", "options": {} }])), true);
        assert_eq!(commands.try_iter().count(), 0);
        dock.configure(&config(json!([lyon_weather()])), true);
        let sent: Vec<_> = commands.try_iter().collect();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].method, loof_ipc::weather::WATCH);
        assert_eq!(sent[0].params["latitude"], 45.764);
    }

    #[test]
    fn a_tile_takes_the_room_of_an_application_and_the_wave_enlarges_it() {
        let mut dock = after_applications(json!([{ "type": "vol", "options": {} }]));
        dock.width = 1_000.;
        let module = dock.modules.1[0].clone();
        let theme = dock.theme.clone();
        assert_eq!(dock.module_body(&module), theme.size() + 2. * theme.margin);
        assert_eq!(
            dock.module_across(&module),
            theme.size() + 2. * theme.margin
        );
        assert_eq!(dock.module_centers().len(), 1);
        assert!(dock.module_centers()[0].is_some());
        let now = Instant::now();
        dock.module_waves = vec![crate::tween::Transition::at_rest(1.5)];
        assert_eq!(
            dock.module_width_at(0, &module, now),
            dock.module_body(&module) + theme.size() * 0.5
        );
    }

    #[test]
    fn media_takes_no_room_without_a_session_and_a_tile_with_one() {
        let mut dock = after_applications(json!([{ "type": "media", "options": {} }]));
        let module = dock.modules.1[0].clone();
        let now = Instant::now();
        let theme = dock.theme.clone();
        let empty = dock.capsule_width(&theme, now);
        assert!(!dock.module_shown(&module));
        assert_eq!(dock.module_width(&module), 0.);
        assert_eq!(dock.module_across(&module), 0.);
        assert_eq!(dock.module_centers(), [None]);
        assert!(dock.bare(), "nothing to draw: no capsule");

        dock.content.record("media", &track());
        assert!(dock.module_shown(&module));
        assert!(!dock.bare());
        assert!(dock.module_centers()[0].is_some());
        assert_eq!(
            dock.capsule_width(&theme, now),
            empty + theme.size() + 2. * theme.margin
        );

        dock.content.record("media", &json!({ "present": false }));
        assert_eq!(dock.capsule_width(&theme, now), empty);
    }

    #[test]
    fn weather_waits_for_the_forecast_of_its_place_and_invites_to_set_one() {
        let mut dock = after_applications(json!([lyon_weather()]));
        let module = dock.modules.1[0].clone();
        // The wait keeps the tile: a dim cloud, never a gap.
        assert!(dock.module_shown(&module));
        dock.content.record("weather", &forecast());
        assert!(dock.module_shown(&module));
        // The forecast of another place says nothing of this one, but the tile stays.
        dock.content.record(
            "weather",
            &json!({ "latitude": 1.0, "longitude": 2.0, "state": "ready" }),
        );
        assert!(dock.module_shown(&module));
        // Without a place, a dim cloud whose Flyout asks for one.
        let dock = after_applications(json!([{ "type": "weather", "options": {} }]));
        assert!(dock.module_shown(&dock.modules.1[0].clone()));
    }

    #[test]
    fn weather_reads_in_a_row_in_a_longer_tile_and_the_wave_scales_the_whole_of_it() {
        let weather =
            |display: &str| json!([{ "type": "weather", "options": { "display": display } }]);
        // The glyph then the temperature, as in a Bar: the tile is longer than a square by the
        // room of the widest figure.
        let mut dock = after_applications(weather("icon_temperature"));
        dock.figure_width = Some(30.);
        let module = dock.modules.1[0].clone();
        let (size, margin) = (dock.theme.size(), dock.theme.margin);
        let extra = dock.theme.icon * GLYPH_BESIDE_TEXT + 30.;
        assert_eq!(dock.tile_extra(&module), extra);
        assert_eq!(dock.module_body(&module), size + extra + 2. * margin);
        let now = Instant::now();
        dock.module_waves = vec![crate::tween::Transition::at_rest(1.5)];
        assert!(
            (dock.module_width_at(0, &module, now) - ((size + extra) * 1.5 + 2. * margin)).abs()
                < 0.01
        );
        // Down a side there is no room for a row: the square tile, the temperature under.
        dock.options.edge = crate::args::Edge::Left;
        assert_eq!(dock.tile_extra(&module), 0.);
        // One thing alone fits a square on every edge.
        for display in ["icon", "temperature"] {
            let dock = after_applications(weather(display));
            assert_eq!(dock.tile_extra(&dock.modules.1[0].clone()), 0.);
        }
    }

    #[test]
    fn a_hidden_module_leaves_no_gap_in_a_capsule_of_its_own() {
        let mut dock = test_dock();
        dock.configure(
            &json!({
                "center": [{ "type": "applications", "options": {} }],
                "end": [
                    { "type": "media", "options": {} },
                    { "type": "vol", "options": {} },
                ],
            }),
            true,
        );
        let modules = dock.sides[2].clone();
        let theme = dock.theme.clone();
        let (alone, _) = dock.side_capsule(0, &modules);
        dock.content.record("media", &track());
        let (both, _) = dock.side_capsule(0, &modules);
        assert_eq!(both - alone, theme.size() + 2. * theme.margin + theme.gap);
        // A zone with nothing to show has no capsule to glaze.
        let hidden = modules[..1].to_vec();
        dock.content.record("media", &json!({ "present": false }));
        assert!(!dock.any_module_shown(&hidden));
    }

    #[test]
    fn a_click_of_the_volume_opens_the_flyout_or_the_tool_as_its_option_says() {
        let mut dock = test_dock();
        dock.configure(
            &json!({
                "center": [{ "type": "applications", "options": {} }],
                "end": [
                    { "type": "cpu", "options": {} },
                    { "type": "vol", "options": { "click": "tool" } },
                    { "type": "vol", "options": { "click": "flyout" } },
                ],
            }),
            true,
        );
        let (zone, slot) = (2, super::super::SIDE_SLOTS * 3);
        assert!(matches!(
            dock.sides[zone][..],
            [Module::Volume(_), Module::Volume(_)]
        ));
        // The place is the declaration's: `cpu`, which the Dock does not draw, counts in it.
        assert!(dock.opens_tool(slot));
        assert!(!dock.opens_tool(slot + 1));
    }

    #[test]
    fn a_face_takes_the_text_of_the_dock_unless_it_would_not_read_on_the_tile() {
        let mut theme = test_dock().theme.clone();
        assert_eq!(tile_ink(&theme), theme.text, "the night palette reads");
        theme.text = Rgba::new(1., 1., 1., 0.94);
        theme.fill = Rgba::new(0.93, 0.88, 0.83, 0.87);
        theme.background = Rgba::new(0.96, 0.95, 0.93, 0.59);
        let ink = tile_ink(&theme);
        assert!(ink.r < 0.4 && ink.g < 0.4 && ink.b < 0.4, "{ink:?}");
        assert_eq!(ink.a, theme.text.a);
    }

    #[test]
    fn a_topic_that_is_not_a_shared_module_is_not_kept() {
        let mut dock = test_dock();
        assert!(!dock.content.record("cpu", &json!({ "pct": 12 })));
        assert!(dock.content.values.is_empty());
        assert!(
            dock.content
                .record("vol", &json!({ "pct": 40, "muted": false }))
        );
        assert_eq!(dock.content.values["vol"]["pct"], 40);
    }

    /// One truth for what a Dock hosts. The registry says which Modules a Dock takes
    /// (`applies_to`, which the Add sheet, the Library and the move of a module from an object to
    /// another read) and the layout of the Dock says which it draws: a Module the model lets onto a Dock
    /// that the Dock then ignores is a promise broken, and a Module the Dock draws that the registry
    /// does not list has no Options to edit. Every Module of the catalog is declared in a Dock and the
    /// two must agree; a Module with no face in the Dock is a Module `applies_to` leaves to the Bar.
    #[test]
    fn the_modules_the_registry_gives_a_dock_are_the_modules_the_dock_draws() {
        let registry = loof_registry::Registry;
        let mut gaps = Vec::new();
        let mut seen = 0;
        for node in registry.nodes() {
            let Some(segment) = node
                .id
                .strip_prefix("modules.")
                .filter(|segment| !segment.contains('.'))
            else {
                continue;
            };
            // A catalog entry has a description; `modules.common` and the like are shared bases.
            if node.description.is_none() {
                continue;
            }
            seen += 1;
            let module_type = node.key.filter(|key| !key.is_empty()).unwrap_or(segment);
            // As the model reads it: a Module with no `applies_to` is hosted by both.
            let hosted = node
                .applies_to
                .filter(|applies| !applies.is_empty())
                .unwrap_or("bar,dock")
                .split(',')
                .any(|kind| kind == "dock");
            let layout = super::super::layout_modules(&json!({
                "center": [{ "type": module_type, "options": {} }],
            }));
            let drawn = layout.applications
                || !layout.before.is_empty()
                || !layout.after.is_empty()
                || layout.sides.iter().any(|side| !side.is_empty());
            if drawn != hosted {
                gaps.push(format!(
                    "{module_type}: the registry {} it, the Dock {} it",
                    if hosted {
                        "gives the Dock"
                    } else {
                        "keeps from the Dock"
                    },
                    if drawn { "draws" } else { "ignores" },
                ));
            }
        }
        assert!(seen >= 10, "the catalog was read ({seen} Modules)");
        assert!(gaps.is_empty(), "{gaps:#?}");
    }

    /// The Dock a module is moved out of may be left with nothing: it draws nothing, holds
    /// nothing for the glass to sit behind, and is the footprint Place and Pick reach it by, as a Dock
    /// that never had a module. The Dock the module goes to draws it where it was aimed.
    #[test]
    fn a_dock_a_module_moved_out_of_is_left_bare_and_the_one_it_went_to_draws_it() {
        let mut origin = test_dock();
        origin.configure(&json!({ "end": [{ "type": "vol", "options": {} }] }), true);
        assert!(!origin.holds_nothing(), "the volume is drawn");
        // The write of the move: the module is in the other configuration, none in this one.
        origin.configure(&json!({ "start": [], "center": [], "end": [] }), true);
        assert!(origin.holds_nothing(), "nothing is left to draw");
        assert!(
            origin.content_topics().is_empty(),
            "and nothing to listen to"
        );
        let mut target = test_dock();
        target.configure(
            &json!({ "start": [{ "type": "vol", "options": {} }] }),
            true,
        );
        assert!(!target.holds_nothing());
        assert_eq!(target.content_topics(), ["vol"]);
        // A module in standby leaves it bare too: the same state, reached the same way.
        let mut waiting = test_dock();
        waiting.configure(
            &json!({ "end": [{ "type": "vol", "options": { "enabled": false } }] }),
            true,
        );
        assert!(waiting.holds_nothing());
    }

    #[test]
    fn a_new_declaration_keeps_a_gloofy_only_at_its_place_with_its_options() {
        let brand = || json!([{ "type": "brand", "options": { "motion": "still" } }]);
        let mut dock = after_applications(brand());
        let options = crate::gloofy::Options::parse(&json!({ "motion": "still" }));
        let state = crate::gloofy::State::new(options, false, Instant::now());
        dock.content.gloofy.insert(gloofy_key(0), state);
        dock.configure(
            &json!({
                "center": [{ "type": "applications", "options": {} }, brand()[0].clone()]
            }),
            true,
        );
        assert!(dock.content.gloofy.contains_key(&gloofy_key(0)));
        // Other options: it starts from zero.
        dock.configure(
            &json!({
                "center": [
                    { "type": "applications", "options": {} },
                    { "type": "brand", "options": { "motion": "reactive" } },
                ]
            }),
            true,
        );
        assert!(dock.content.gloofy.is_empty());
    }
}
