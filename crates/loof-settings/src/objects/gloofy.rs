//! The gallery of Gloofy expressions (`expressions` option of the Brand module): each expression
//! plays in a loop in its tile, offset from the others, with a pause between two passes; a click
//! keeps or discards it. The kept expressions have the background of a chosen card, like the
//! frequency chips. The Bar's draw is random: the value follows the registry order.
//!
//! The poses come from the data shared with the Bar (`loof_style::gloofy`): a tile shows the image
//! that the Bar would paint. With "Effets d'animation" turned off (Windows), nothing loops;
//! hovering plays the expression once.
//!
//! Performance: a 25 frames/s clock runs only while the gallery is painted
//! (it stops by itself as soon as a frame goes by without the gallery) and something moves. The
//! frames are sampled on this 40 ms grid: each frame of an expression is
//! rasterized once, then reread from the cache.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Context, FontWeight, Image, ImageFormat, IntoElement, RenderOnce,
    SharedString, Task, Window, div, img, prelude::*, px,
};
use loof_gpui_kit::choice_cards::card_looks;
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::interaction::{event_is_activation, stateful};
use loof_gpui_kit::tokens::Tokens;
use loof_gpui_kit::tooltip::tooltip_text;
use loof_settings_model::objects::{Field, string_list, string_list_value};
use loof_style::gloofy;

use super::fields::{Commit, RowCtx};
use crate::app::Shell;
use crate::motion::reduced_motion;

/// A frame of the animation.
const FRAME: Duration = Duration::from_millis(40);
/// The rest between two passes of an expression.
const PAUSE: Duration = Duration::from_millis(1_600);
/// The first pass, then the offset from one tile to the next.
const FIRST: Duration = Duration::from_millis(300);
const STAGGER: Duration = Duration::from_millis(240);
/// A frame went by without the gallery: the clock stops.
const STALE: Duration = Duration::from_millis(250);

/// Preview size: the Bar's mark (26 × 24 px, margins included) doubled.
const PREVIEW_WIDTH: f32 = gloofy::WIDTH * 2.;
const PREVIEW_HEIGHT: f32 = (gloofy::HEIGHT + 2. * gloofy::BLEED) * 2.;
/// Width of a tile: "Double blink" fits on one line.
const TILE_WIDTH: f32 = 96.;

/// Is the page field the `expressions` option of the Brand module.
pub(crate) fn is_expressions_field(field: &Field) -> bool {
    field.id == "modules.brand.expressions"
}

/// The previews' clock.
#[derive(Default)]
pub(crate) struct Previews {
    /// The start of the loops, taken at the first paint of the gallery.
    started: Option<Instant>,
    /// The last paint of the gallery.
    drawn: Option<Instant>,
    /// Something was moving at the last paint.
    moving: bool,
    /// The hovered expression, replayed from the instant of the hover.
    hovered: Option<(String, Instant)>,
    ticking: bool,
    ticker: Option<Task<()>>,
}

/// The time elapsed in the current pass of tile `index`, or `None` during its pause.
fn loop_elapsed(index: usize, length: Duration, since: Duration) -> Option<Duration> {
    let offset = FIRST + STAGGER * index as u32;
    let since = since.checked_sub(offset)?;
    let cycle = (length + PAUSE).as_millis().max(1);
    let within = Duration::from_millis((since.as_millis() % cycle) as u64);
    (within < length).then_some(within)
}

/// The frame of `elapsed` on the [`FRAME`] grid: the frame number.
fn frame_of(elapsed: Duration) -> u32 {
    (elapsed.as_millis() / FRAME.as_millis()) as u32
}

thread_local! {
    static FRAMES: RefCell<HashMap<String, Arc<Image>>> = RefCell::new(HashMap::new());
}

/// Cache bound: eight expressions of a few dozen frames, at one or two scales and in
/// one or two Themes.
const FRAMES_LIMIT: usize = 2_048;

/// The image of a pose, rasterized once per document.
fn frame_image(pose: &gloofy::Pose, primary: &str, strong: &str, scale: f32) -> Arc<Image> {
    let (body, view_box) = gloofy::document(pose, primary, strong);
    let document =
        loof_gpui_kit::svg_image::document(&body, &view_box, PREVIEW_WIDTH, PREVIEW_HEIGHT, scale);
    FRAMES.with_borrow_mut(|frames| {
        if let Some(image) = frames.get(&document) {
            return image.clone();
        }
        if frames.len() >= FRAMES_LIMIT {
            frames.clear();
        }
        let image = Arc::new(Image::from_bytes(
            ImageFormat::Png,
            loof_gpui_kit::svg_image::rasterize(&document).unwrap_or_default(),
        ));
        frames.insert(document, image.clone());
        image
    })
}

/// The preview of an expression at a given frame (`None`: at rest), at the window's scale.
#[derive(IntoElement)]
struct Preview {
    name: String,
    frame: Option<u32>,
    primary: String,
    strong: String,
}

impl RenderOnce for Preview {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let pose = match self.frame {
            Some(frame) => gloofy::expression_pose(&self.name, FRAME * frame),
            None => gloofy::rest(),
        };
        img(frame_image(
            &pose,
            &self.primary,
            &self.strong,
            window.scale_factor(),
        ))
        .w(px(PREVIEW_WIDTH))
        .h(px(PREVIEW_HEIGHT))
    }
}

impl Shell {
    /// Restarts the previews' clock if it sleeps.
    fn obj_gloofy_tick(&mut self, cx: &mut Context<Self>) {
        if self.objects.gloofy.ticking {
            return;
        }
        self.objects.gloofy.ticking = true;
        self.objects.gloofy.ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(FRAME).await;
                let going = this
                    .update(cx, |shell, cx| {
                        let previews = &mut shell.objects.gloofy;
                        let shown = previews.drawn.is_some_and(|drawn| drawn.elapsed() < STALE);
                        if shown && previews.moving {
                            cx.notify();
                            return true;
                        }
                        previews.ticking = false;
                        if !shown {
                            // The gallery returns: the loops restart from the beginning.
                            previews.started = None;
                        }
                        false
                    })
                    .unwrap_or(false);
                if !going {
                    break;
                }
            }
        }));
    }

    /// The gallery of expressions.
    pub(crate) fn obj_gloofy_gallery(
        &mut self,
        t: &Tokens,
        ctx: &RowCtx,
        field: &Field,
        commit: Commit,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity();
        let c = &t.colors;
        let now = Instant::now();
        let reduced = reduced_motion();
        let previews = &mut self.objects.gloofy;
        let since = now.saturating_duration_since(*previews.started.get_or_insert(now));
        previews.drawn = Some(now);
        let ink = super::pictograms::Ink::from_tokens(t);
        let chosen = string_list(field.effective());
        let order: Vec<String> = field
            .choices
            .iter()
            .map(|(value, _)| value.clone())
            .collect();
        let mut moving = false;
        let tiles: Vec<AnyElement> = field
            .choices
            .iter()
            .enumerate()
            .map(|(index, (value, label))| {
                let length = gloofy::duration(value);
                let hovered = previews
                    .hovered
                    .as_ref()
                    .filter(|(name, _)| name == value)
                    .map(|(_, start)| now.saturating_duration_since(*start))
                    .filter(|elapsed| *elapsed < length);
                let elapsed = hovered.or_else(|| {
                    (!reduced)
                        .then(|| loop_elapsed(index, length, since))
                        .flatten()
                });
                moving |= hovered.is_some() || !reduced;
                let selected = chosen.contains(value);
                let style = card_looks(selected, t).style(false, false, None);
                let toggle: Rc<dyn Fn(&mut App)> = {
                    let (commit, chosen, order, value) =
                        (commit.clone(), chosen.clone(), order.clone(), value.clone());
                    Rc::new(move |cx: &mut App| {
                        let next: Vec<String> = order
                            .iter()
                            .filter(|candidate| {
                                (**candidate == value) != chosen.contains(candidate)
                            })
                            .cloned()
                            .collect();
                        commit(string_list_value(&next), cx);
                    })
                };
                let (click, key) = (toggle.clone(), toggle);
                let hover = {
                    let (entity, value) = (entity.clone(), value.clone());
                    move |inside: &bool, _: &mut Window, cx: &mut App| {
                        let inside = *inside;
                        let value = value.clone();
                        entity.update(cx, |shell, cx| {
                            let previews = &mut shell.objects.gloofy;
                            if inside {
                                previews.hovered = Some((value, Instant::now()));
                                previews.moving = true;
                                shell.obj_gloofy_tick(cx);
                            } else if previews
                                .hovered
                                .as_ref()
                                .is_some_and(|(name, _)| *name == value)
                            {
                                previews.hovered = None;
                            }
                        });
                    }
                };
                let tile = div()
                    .id(SharedString::from(format!(
                        "{}-{}-expression-{value}",
                        ctx.id, field.key
                    )))
                    .relative()
                    .w(px(TILE_WIDTH))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.))
                    .px(px(6.))
                    .pt(px(12.))
                    .pb(px(10.))
                    .border_1()
                    .rounded(px(t.radii.md))
                    .cursor_pointer()
                    .tab_index(0)
                    .on_click(move |_, _, cx| click(cx))
                    .on_key_down(move |event, _, cx| {
                        if event_is_activation(event) {
                            key(cx);
                            cx.stop_propagation();
                        }
                    })
                    .on_hover(hover)
                    .when_some(field.choice_description(value), |tile, description| {
                        tile.tooltip(tooltip_text(description.to_owned()))
                    });
                stateful(tile, &style)
                    .when(selected, |tile| {
                        tile.child(
                            div()
                                .absolute()
                                .top(px(5.))
                                .right(px(5.))
                                .child(icon(Icon::Check, px(14.)).text_color(c.accent_text)),
                        )
                    })
                    .child(Preview {
                        name: value.clone(),
                        frame: elapsed.map(frame_of),
                        primary: ink.artwork.primary.clone(),
                        strong: ink.artwork.strong.clone(),
                    })
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_size(px(t.typography.small))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(style.base.text)
                            .child(SharedString::from(label.clone())),
                    )
                    .into_any_element()
            })
            .collect();
        previews.moving = moving;
        if moving {
            self.obj_gloofy_tick(cx);
        }
        let count = order.iter().filter(|value| chosen.contains(value)).count();
        let status = match count {
            0 => "None selected: Gloofy stays reactive".to_owned(),
            _ => format!("{count} of {} selected", order.len()),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .id(SharedString::from(format!(
                        "{}-{}-expressions-status",
                        ctx.id, field.key
                    )))
                    .text_size(px(t.typography.caption))
                    .text_color(c.text_muted)
                    .child(SharedString::from(status)),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .children(tiles),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_loop_staggered_with_a_pause() {
        let length = Duration::from_millis(1_000);
        assert_eq!(loop_elapsed(0, length, Duration::ZERO), None, "not yet");
        assert_eq!(
            loop_elapsed(0, length, FIRST + Duration::from_millis(10)),
            Some(Duration::from_millis(10))
        );
        // The next tile starts one offset later.
        assert_eq!(
            loop_elapsed(1, length, FIRST + Duration::from_millis(10)),
            None
        );
        // During the pause, the tile rests; then it replays.
        assert_eq!(loop_elapsed(0, length, FIRST + length + PAUSE / 2), None);
        assert_eq!(
            loop_elapsed(0, length, FIRST + length + PAUSE + Duration::from_millis(5)),
            Some(Duration::from_millis(5))
        );
        assert_eq!(frame_of(Duration::from_millis(119)), 2);
    }

    #[test]
    fn every_expression_of_the_registry_has_a_preview() {
        let expressions = [
            "wink",
            "double_blink",
            "look_left",
            "look_right",
            "surprised",
            "squint",
            "bounce",
            "sleepy",
        ];
        for name in expressions {
            assert!(gloofy::duration(name) > Duration::ZERO, "{name}");
            // In the middle of its pass, an expression is no longer at rest.
            let middle = gloofy::expression_pose(name, gloofy::duration(name) / 2);
            assert_ne!(middle, gloofy::rest(), "{name}");
        }
    }
}
