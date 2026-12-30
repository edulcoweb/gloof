//! The page of Popup motion in Carve (mockup "v3, origin in a modal" of 4 Dec):
//!
//! - the tabs `Entrance` and `Exit`; `Exit` opens on `Mirror the entrance`;
//! - in each tab, its presets, a card each (`presets`): accelerators of that act;
//! - the preview, always in sight, plays the act of the tab; under it `Origin: Center` and the
//!   action that opens its modal, then the `Duration` of the act;
//! - the list of the nine components, each with its switch, its name and its range: the one
//!   chosen is set on the right (its values and its curve, by its handles); a component off keeps
//!   its values and folds them away;
//! - the timeline of the act, a track per component on.
//!
//! While the exit mirrors the entrance, the tab `Exit` has nothing to set: under the switch, its
//! presets, the preview (the entrance backwards) and the exit's duration, no list, pane or timeline.
//!
//! The preview, the list and the pane share a line while it holds them; narrower, the pane goes under
//! them, then the list under the preview: nothing is ever cut at the right (owner's recipe of 10 Dec).

use gpui::{AnyElement, Context, FontWeight, IntoElement, SharedString, div, prelude::*, px};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::icons::Icon;
use loof_gpui_kit::slider::Slider;
use loof_gpui_kit::switch::Switch;
use loof_gpui_kit::tabs::{TabItem, Tabs};
use loof_gpui_kit::tokens::{Tokens, alpha_hsla};
use loof_settings_model::effects::{Assignment, EffectInfo};
use loof_style::popup_score::{Act, Origin, Span};
use serde_json::Value;

use super::curve::CurveEditor;
use super::timeline::{Event, Timeline, Track};
use super::{CURVE_ENDS, Component, EFFECT, Phase, Values, presets, put, put_number};
use crate::app::Shell;

/// What the page remembers between two frames.
#[derive(Clone, Debug, Default)]
pub(crate) struct Ui {
    /// The tab shown.
    pub phase: Phase,
    /// The component set on the right.
    pub selected: Component,
    /// The modal of the origin is open.
    pub origin_open: bool,
    /// The preview held at this instant of the act (captures).
    pub frozen: Option<f32>,
    /// The width of the page as last laid out, px: where the pane goes.
    pub width: Option<f32>,
    /// Counts the picks of a preset: the preview plays again from its start at each, even when the
    /// preset was already the one written.
    pub replay: u64,
}

/// The column of the preview and that of the list, px.
const PREVIEW_COLUMN: f32 = 216.;
const LIST_COLUMN: f32 = 208.;
/// The least the pane keeps: a row with a slider, its label at its least and Carve's control column
/// ([`crate::carve::look::row_view::layout`]). Narrower, it would cut its fields: it goes under.
const PANE_MIN: f32 = {
    use crate::carve::look::row_view::layout::{CONTROL, GAP, SLIDER_LABEL_MIN};
    SLIDER_LABEL_MIN + GAP + CONTROL
};

/// The width the pane takes beside the preview and the list in a page `width` wide, `None` when it
/// does not have [`PANE_MIN`] there and goes under them.
pub(super) fn pane_beside(width: f32, gap: f32) -> Option<f32> {
    let left = width - PREVIEW_COLUMN - LIST_COLUMN - 2. * gap;
    (left >= PANE_MIN).then_some(left)
}

/// The preview, the list and the pane: on one line while the pane has its least width there, the
/// pane under them otherwise, always at a width in px (`width`: the page's, once it is known).
fn parts_block(
    t: &Tokens,
    width: Option<f32>,
    preview: impl IntoElement,
    list: AnyElement,
    pane: gpui::Div,
) -> AnyElement {
    let gap = t.spacing.md;
    match width.and_then(|width| pane_beside(width, gap)) {
        Some(room) => div()
            .w_full()
            .flex()
            .items_start()
            .gap(px(gap))
            .child(preview)
            .child(list)
            .child(pane.flex_none().w(px(room)))
            .into_any_element(),
        None => div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(gap))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_start()
                    .gap(px(gap))
                    .child(preview)
                    .child(list),
            )
            .child(match width {
                Some(width) => pane.w(px(width)),
                None => pane.w_full(),
            })
            .into_any_element(),
    }
}

/// The name of `origin`, as the page says it.
pub fn origin_label(origin: Origin) -> &'static str {
    match origin {
        Origin::Trigger => "Trigger",
        Origin::Cursor => "Cursor",
        Origin::Point(index) => match index {
            0 => "Top left",
            1 => "Top",
            2 => "Top right",
            3 => "Left",
            5 => "Right",
            6 => "Bottom left",
            7 => "Bottom",
            8 => "Bottom right",
            _ => "Center",
        },
    }
}

/// The range of `span`, in % of the act: `0–100 %`.
fn range_text(span: &Span) -> String {
    let (start, end) = span.range();
    format!(
        "{}–{} %",
        (start * 100.).round() as i32,
        (end * 100.).round() as i32
    )
}

/// The label of a value of the pane: the registry's, without the `Exit ` of the exit's (the tab says
/// it).
fn pane_label(label: &str) -> String {
    match label.strip_prefix("Exit ") {
        Some(rest) => {
            let mut chars = rest.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect())
                .unwrap_or_default()
        }
        None => label.to_owned(),
    }
}

/// Where the two events of the funnel stand in `phase`, shares of the act: the funnel's bar `span`,
/// its `bend_end` and `slide_start` shares of it. The exit bends then travels; the entrance plays it
/// backwards.
pub fn funnel_events(
    phase: Phase,
    span: &Span,
    bend_end: f32,
    slide_start: f32,
) -> Vec<(Event, f32)> {
    let (start, end) = span.range();
    let length = end - start;
    let at = |share: f32| match phase {
        Phase::Exit => start + share * length,
        Phase::Entrance => end - share * length,
    };
    vec![
        (Event::SidesBent, at(bend_end)),
        (Event::TravelStarts, at(slide_start)),
    ]
}

/// The share of the funnel's bar an event dragged to `at` stands for.
fn event_share(phase: Phase, span: &Span, at: f32) -> f32 {
    let (start, end) = span.range();
    let length = (end - start).max(1e-3);
    match phase {
        Phase::Exit => (at - start) / length,
        Phase::Entrance => (end - at) / length,
    }
}

impl Shell {
    /// The page of Popup motion.
    pub(crate) fn opt_popup_motion(
        &mut self,
        t: &Tokens,
        effect: &EffectInfo,
        assignment: &Assignment,
        surface: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let values = Values::new(effect, assignment, surface);
        let reduced = crate::motion::reduced_motion();
        let ui = self.carve.options.motion.clone();
        let mut out = Vec::new();
        let phase = ui.phase;
        let mirrored = phase == Phase::Exit && values.mirrored();
        // The act the list, the pane and the timeline show: the exit, while it mirrors, is the
        // entrance backwards, which only the entrance sets.
        let act = match phase {
            Phase::Entrance => values.act(Phase::Entrance),
            Phase::Exit if mirrored => values.act(Phase::Entrance).mirrored(),
            Phase::Exit => values.act(Phase::Exit),
        };
        let score = super::score_of(effect, assignment, surface);
        let c = &t.colors;
        let tabs = {
            let entity = cx.entity();
            Tabs::new("pm-phase")
                .tab(TabItem::new("entrance", "Entrance"))
                .tab(TabItem::new("exit", "Exit"))
                .selected(match phase {
                    Phase::Entrance => "entrance",
                    Phase::Exit => "exit",
                })
                .on_select(move |id, _, cx| {
                    let phase = if id.as_ref() == "exit" {
                        Phase::Exit
                    } else {
                        Phase::Entrance
                    };
                    entity.update(cx, |shell, cx| {
                        shell.carve.options.motion.phase = phase;
                        cx.notify();
                    });
                })
        };
        let mirror = (phase == Phase::Exit)
            .then(|| self.popup_motion_mirror_row(t, effect, assignment, surface, &values, cx));
        // The presets of the act, at the level of the Effect: a surface sets its values one by one.
        let presets = surface.is_none().then(|| {
            div()
                .flex()
                .flex_col()
                .gap(px(t.spacing.xs))
                .child(
                    div()
                        .text_size(px(t.typography.label))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c.text_strong)
                        .child("Presets"),
                )
                .child(presets::row(
                    effect,
                    &values,
                    &cx.entity(),
                    surface,
                    reduced,
                    phase,
                ))
        });
        // The preview, its origin and its duration.
        let preview = {
            let player = super::player::player(
                SharedString::from(format!("pm-preview-{}", surface.unwrap_or("common"))),
                score,
                phase,
                reduced,
                ui.frozen,
                ui.replay,
            );
            let origin = {
                let entity = cx.entity();
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(t.spacing.xs))
                    .child(
                        div()
                            .text_size(px(t.typography.label))
                            .text_color(c.text)
                            .child(SharedString::from(format!(
                                "Origin: {}",
                                origin_label(values.origin())
                            ))),
                    )
                    .child(
                        Button::new("pm-origin-open", "Change origin")
                            .ghost()
                            .small()
                            .icon(Icon::Locate)
                            .on_click(move |_, cx| {
                                entity.update(cx, |shell, cx| {
                                    shell.carve.options.motion.origin_open = true;
                                    cx.notify();
                                });
                            }),
                    )
            };
            // The duration of the act, across the column: its slider has the room of the preview.
            let duration = {
                let name = phase.duration();
                let (min, max, step) = super::def(name)
                    .and_then(|def| def.bounds)
                    .unwrap_or((0., 1_200., 10.));
                let (entity, effect, surface) =
                    (cx.entity(), effect.clone(), surface.map(str::to_owned));
                div()
                    .flex()
                    .flex_col()
                    .gap(px(t.spacing.xxs))
                    .child(
                        div()
                            .text_size(px(t.typography.label))
                            .text_color(c.text)
                            .child("Duration"),
                    )
                    .child(
                        Slider::new(
                            SharedString::from(format!("pm-duration-{}", phase.prefix())),
                            values.number(name),
                        )
                        .range(min, max)
                        .step(step)
                        .unit("ms")
                        .without_steps()
                        .plain_field()
                        .field_width(loof_gpui_kit::slider::ROW_FIELD_WIDTH)
                        .min_track(loof_gpui_kit::slider::ROW_TRACK_MIN)
                        .on_change(move |value, _, cx| {
                            let (effect, surface) = (effect.clone(), surface.clone());
                            entity.update(cx, |shell, cx| {
                                shell.edit_effects(cx, |draft| {
                                    put_number(draft, &effect, surface.as_deref(), name, value);
                                });
                            });
                        }),
                    )
            };
            div()
                .flex_none()
                .w(px(PREVIEW_COLUMN))
                .flex()
                .flex_col()
                .gap(px(t.spacing.xs))
                .child(player)
                .child(origin)
                .child(duration)
        };
        // While the exit mirrors the entrance, there is nothing to set in it: the preview alone.
        let parts = (!mirrored).then(|| {
            self.popup_motion_parts(
                t,
                effect,
                assignment,
                surface,
                &values,
                phase,
                &act,
                ui.selected,
                cx,
            )
        });
        // The width of the page, as last laid out: the pane is given its width in px, so that its
        // rows shrink to it (a share of a wrapped line left their sliders at their full column).
        let probe = {
            let entity = cx.entity();
            gpui::canvas(
                move |bounds, _, cx| {
                    let width = f32::from(bounds.size.width);
                    cx.defer(move |cx| {
                        entity.update(cx, |shell, cx| {
                            let ui = &mut shell.carve.options.motion;
                            if ui.width.is_none_or(|known| (known - width).abs() > 0.5) {
                                ui.width = Some(width);
                                cx.notify();
                            }
                        });
                    });
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h(px(1.))
        };
        let body = div()
            .id("pm-body")
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(t.spacing.sm))
            .pt(px(t.spacing.sm))
            .child(tabs)
            .children(mirror.flatten())
            .children(presets);
        let body = match parts {
            Some((list, pane, timeline)) => body
                .child(parts_block(t, ui.width, preview, list, pane))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(t.spacing.xs))
                        .pt(px(t.spacing.xs))
                        .border_t_1()
                        .border_color(c.border_subtle)
                        .child(
                            div()
                                .text_size(px(t.typography.label))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c.text_strong)
                                .child("Timeline"),
                        )
                        .child(timeline),
                ),
            None => body.child(preview),
        };
        out.push(body.child(probe).into_any_element());
        out
    }

    /// The list of the components, the pane of the chosen one and the timeline of the act `phase`
    /// (an exit that does not mirror).
    #[allow(clippy::too_many_arguments)]
    fn popup_motion_parts(
        &mut self,
        t: &Tokens,
        effect: &EffectInfo,
        assignment: &Assignment,
        surface: Option<&str>,
        values: &Values,
        phase: Phase,
        act: &Act,
        selected: Component,
        cx: &mut Context<Self>,
    ) -> (AnyElement, gpui::Div, AnyElement) {
        let list = self.popup_motion_list(t, effect, surface, phase, act, selected, cx);
        let pane = div()
            .flex()
            .flex_col()
            .gap(px(t.spacing.xs))
            .children(self.popup_motion_pane(
                t, effect, assignment, surface, values, phase, act, selected, cx,
            ));
        let timeline = self.popup_motion_timeline(t, effect, surface, phase, act, selected, cx);
        (list, pane, timeline)
    }

    /// `Mirror the entrance`: a switch, which never takes the exit's own values away
    /// ([`super::set_mirror`]). The first time it is turned off, the exit takes the entrance
    /// backwards as components of its own, to be set apart from then on.
    fn popup_motion_mirror_row(
        &mut self,
        t: &Tokens,
        effect: &EffectInfo,
        assignment: &Assignment,
        surface: Option<&str>,
        values: &Values,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let spec = effect.param("exit-mirror")?;
        let on = values.mirrored();
        let control = {
            let (entity, effect, surface) =
                (cx.entity(), effect.clone(), surface.map(str::to_owned));
            Switch::new("pm-mirror", on)
                .on_toggle(move |on, _, cx| {
                    let (effect, surface) = (effect.clone(), surface.clone());
                    entity.update(cx, |shell, cx| {
                        let catalog = shell.settings.effects_catalog();
                        let Some(current) = catalog.effect(&effect.id).cloned() else {
                            return;
                        };
                        let assignment = shell.settings.effect_assignment(&current);
                        let values = Values::new(&current, &assignment, surface.as_deref());
                        shell.edit_effects(cx, |draft| {
                            super::set_mirror(draft, &effect, surface.as_deref(), &values, on);
                        });
                    });
                })
                .into_any_element()
        };
        Some(self.opt_effect_row_with(
            t,
            effect,
            assignment,
            spec,
            surface,
            None,
            Some(control),
            cx,
        ))
    }

    /// The list of the components of the act: a switch, the name, the range.
    #[allow(clippy::too_many_arguments)]
    fn popup_motion_list(
        &mut self,
        t: &Tokens,
        effect: &EffectInfo,
        surface: Option<&str>,
        phase: Phase,
        act: &Act,
        selected: Component,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &t.colors;
        let rows = Component::ALL.map(|component| {
            let span = component.span(act);
            let chosen = component == selected;
            let switch = {
                let (entity, effect, surface) =
                    (cx.entity(), effect.clone(), surface.map(str::to_owned));
                Switch::new(
                    SharedString::from(format!("pm-on-{}", component.word())),
                    span.on,
                )
                .compact()
                .on_toggle(move |on, _, cx| {
                    let (effect, surface) = (effect.clone(), surface.clone());
                    entity.update(cx, |shell, cx| {
                        shell.carve.options.motion.selected = component;
                        shell.edit_effects(cx, |draft| {
                            put(
                                draft,
                                &effect,
                                surface.as_deref(),
                                &phase.name(component.word()),
                                Value::Bool(on),
                            );
                        });
                    });
                })
            };
            let entity = cx.entity();
            div()
                .id(SharedString::from(format!(
                    "pm-component-{}",
                    component.word()
                )))
                .flex()
                .items_center()
                .gap(px(t.spacing.xs))
                .h(px(30.))
                .px(px(t.spacing.xs))
                .rounded(px(t.radii.sm))
                .cursor_pointer()
                .when(chosen, |row| row.bg(c.control_bg_selected))
                .when(!chosen, |row| row.hover(|row| row.bg(c.control_bg_hover)))
                .on_click(move |_, _, cx| {
                    entity.update(cx, |shell, cx| {
                        shell.carve.options.motion.selected = component;
                        cx.notify();
                    });
                })
                .child(div().flex_none().child(switch))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(t.typography.label))
                        .when(chosen, |name| name.font_weight(FontWeight::SEMIBOLD))
                        .text_color(if span.on { c.text_strong } else { c.text_muted })
                        .child(SharedString::from(component.label())),
                )
                .when(span.on, |row| {
                    row.child(
                        div()
                            .flex_none()
                            .text_size(px(t.typography.small))
                            .text_color(c.text_muted)
                            .child(SharedString::from(range_text(&span))),
                    )
                })
        });
        div()
            .flex_none()
            .w(px(LIST_COLUMN))
            .flex()
            .flex_col()
            .gap(px(1.))
            .children(rows)
            .into_any_element()
    }

    /// The settings of the chosen component: its values and its curve. Off, they are folded away.
    #[allow(clippy::too_many_arguments)]
    fn popup_motion_pane(
        &mut self,
        t: &Tokens,
        effect: &EffectInfo,
        assignment: &Assignment,
        surface: Option<&str>,
        values: &Values,
        phase: Phase,
        act: &Act,
        selected: Component,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let c = &t.colors;
        let span = selected.span(act);
        let note = |text: String| {
            div()
                .text_size(px(t.typography.small))
                .text_color(c.text_muted)
                .child(SharedString::from(text))
                .into_any_element()
        };
        let mut out = vec![
            div()
                .text_size(px(t.typography.label))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.text_strong)
                .child(SharedString::from(selected.label()))
                .into_any_element(),
        ];
        if !span.on {
            out.push(note(format!(
                "Turn {} on to set it: its settings are kept while it is off.",
                selected.label()
            )));
            return out;
        }
        for name in selected.rows() {
            let name = phase.name(name);
            if let Some(spec) = effect.param(&name) {
                let label = pane_label(&spec.label);
                out.push(self.opt_effect_row_with(
                    t,
                    effect,
                    assignment,
                    spec,
                    surface,
                    Some(&label),
                    None,
                    cx,
                ));
            }
        }
        let curve_block = |title: &str, editor: CurveEditor| {
            div()
                .flex()
                .flex_col()
                .gap(px(t.spacing.xxs))
                .pt(px(t.spacing.xs))
                .child(
                    div()
                        .text_size(px(t.typography.label))
                        .text_color(c.text)
                        .child(SharedString::from(title.to_owned())),
                )
                .child(editor)
                .into_any_element()
        };
        let writer = |stems: [String; 4]| {
            let (entity, effect, surface) =
                (cx.entity(), effect.clone(), surface.map(str::to_owned));
            move |curve: [f32; 4], _: &mut gpui::Window, cx: &mut gpui::App| {
                let (effect, surface, stems) = (effect.clone(), surface.clone(), stems.clone());
                entity.update(cx, |shell, cx| {
                    shell.edit_effects(cx, |draft| {
                        for (name, value) in stems.iter().zip(curve) {
                            put_number(draft, &effect, surface.as_deref(), name, f64::from(value));
                        }
                    });
                });
            }
        };
        if selected.curved() {
            let stem = selected.word();
            let stems = CURVE_ENDS.map(|end| phase.name(&format!("{stem}-curve-{end}")));
            let title = if selected == Component::Funnel {
                "Tempo"
            } else {
                "Curve"
            };
            out.push(curve_block(
                title,
                CurveEditor::new(SharedString::from(format!("pm-curve-{stem}")), span.curve)
                    .size(200., 120.)
                    .on_change(writer(stems)),
            ));
        }
        if selected == Component::Funnel {
            let stems = CURVE_ENDS.map(|end| phase.name(&format!("funnel-sides-{end}")));
            out.push(curve_block(
                "Sides",
                CurveEditor::new("pm-curve-sides", values.sides(phase))
                    .range((0., 1.), (0., 1.))
                    .size(200., 120.)
                    .on_change(writer(stems)),
            ));
        }
        out
    }

    /// The timeline of the act: a track per component on.
    #[allow(clippy::too_many_arguments)]
    fn popup_motion_timeline(
        &mut self,
        t: &Tokens,
        effect: &EffectInfo,
        surface: Option<&str>,
        phase: Phase,
        act: &Act,
        selected: Component,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let _ = t;
        let tracks: Vec<Track> = Component::ALL
            .into_iter()
            .filter_map(|component| {
                let span = component.span(act);
                span.on.then(|| {
                    let (start, end) = span.range();
                    Track {
                        component,
                        start,
                        end,
                    }
                })
            })
            .collect();
        let funnel = act.funnel;
        let events = funnel_events(phase, &funnel, act.deform.bend_end, act.deform.slide_start);
        let on_range = {
            let (entity, effect, surface) =
                (cx.entity(), effect.clone(), surface.map(str::to_owned));
            let act = *act;
            move |component: Component,
                  start: f32,
                  end: f32,
                  _: &mut gpui::Window,
                  cx: &mut gpui::App| {
                let (effect, surface) = (effect.clone(), surface.clone());
                let span = Span {
                    start,
                    end,
                    ..component.span(&act)
                };
                entity.update(cx, |shell, cx| {
                    shell.carve.options.motion.selected = component;
                    shell.edit_effects(cx, |draft| {
                        let stem = component.word();
                        put_number(
                            draft,
                            &effect,
                            surface.as_deref(),
                            &phase.name(&format!("{stem}-start")),
                            f64::from(span.start),
                        );
                        put_number(
                            draft,
                            &effect,
                            surface.as_deref(),
                            &phase.name(&format!("{stem}-end")),
                            f64::from(span.end),
                        );
                    });
                });
            }
        };
        let on_event = {
            let (entity, effect, surface) =
                (cx.entity(), effect.clone(), surface.map(str::to_owned));
            move |event: Event, at: f32, _: &mut gpui::Window, cx: &mut gpui::App| {
                let (effect, surface) = (effect.clone(), surface.clone());
                let share = event_share(phase, &funnel, at);
                let name = match event {
                    Event::SidesBent => "funnel-bend-end",
                    Event::TravelStarts => "funnel-slide-start",
                };
                entity.update(cx, |shell, cx| {
                    shell.carve.options.motion.selected = Component::Funnel;
                    shell.edit_effects(cx, |draft| {
                        put_number(
                            draft,
                            &effect,
                            surface.as_deref(),
                            &phase.name(name),
                            f64::from(share),
                        );
                    });
                });
            }
        };
        let on_select = {
            let entity = cx.entity();
            move |component: Component, _: &mut gpui::Window, cx: &mut gpui::App| {
                entity.update(cx, |shell, cx| {
                    shell.carve.options.motion.selected = component;
                    cx.notify();
                });
            }
        };
        Timeline::new("pm-timeline", tracks)
            .selected(selected)
            .events(events)
            .on_range(on_range)
            .on_event(on_event)
            .on_select(on_select)
            .into_any_element()
    }

    /// The modal of the origin, while it is open: the popup and its nine points, the trigger and
    /// the pointer.
    pub(crate) fn popup_motion_origin_modal(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.carve.options.motion.origin_open {
            return None;
        }
        let catalog = self.settings.effects_catalog();
        let effect = catalog.effect(EFFECT)?.clone();
        let assignment = self.settings.effect_assignment(&effect);
        let surface = self.opt_effect_surface();
        let origin = Values::new(&effect, &assignment, surface.as_deref()).origin();
        Some(super::origin_modal::modal(origin, effect, surface, cx))
    }

    /// Closes the modal of the origin.
    pub(crate) fn popup_motion_origin_close(&mut self, cx: &mut Context<Self>) {
        self.carve.options.motion.origin_open = false;
        cx.notify();
    }
}

/// Writes `origin` as the origin of the Effect.
pub(super) fn write_origin(
    shell: &mut Shell,
    effect: &EffectInfo,
    surface: Option<&str>,
    origin: Origin,
    cx: &mut Context<Shell>,
) {
    shell.edit_effects(cx, |draft| {
        put(
            draft,
            effect,
            surface,
            "origin",
            Value::String(origin.word().to_owned()),
        );
    });
}

/// The faint colour of what the modal shows but cannot be chosen.
pub(super) fn faint(t: &Tokens) -> gpui::Hsla {
    alpha_hsla(t.colors.text_muted, 0.35)
}
