//! `Updates › Themes` (amended on November 10, 2026): the one place where the new
//! versions of the Themes and layers gloof ships are decided.
//!
//! ```text
//! Themes   This version of gloof ships new versions of 4 Themes you have. Nothing changes until you choose.   [ Update all ]
//! Update all takes what gloof changes to your draft.
//! ON YOUR DESKTOP
//! v Daylight  from gloof 0.1.0-beta.11  · Base Theme                    [ Keep mine ] [ Update ]
//!     WHAT CHANGES · 2
//!     Dock · Icon size                                   35 px → 38 px
//!     STAYS YOURS · 1
//!     Dock · Radius                  44 px  yours · gloof now 38 px  Use gloof's
//!     Update takes 2 changes to your draft: your desktop previews them, Save keeps them.
//! > Frosted dock  from gloof 0.1.0-beta.11  · Layer           1 change  [ Keep mine ] [ Update ]
//! NOT IN USE
//! ● Nord takes the update in your unsaved changes. Save keeps it.                                Undo
//! ```
//!
//! The release beside the name is the one that ships the update: the versions of the
//! documents gloof ships never change, so they are not shown. Until a release is packaged, the
//! header says the number of changes alone.
//!
//! No card: sections with a rule, like *What's new* and *History*. Every section is folded by
//! default, with its two answers in its header; the user unfolds one at a time to read what
//! changes. An
//! answered section is one line with its `Undo`. Every answer lives in the draft: the one Save keeps it, `Discard` takes it back,
//! and the desktop previews what it changes. The updates already saved come back as lines of *History*,
//! with `Go back` (the model does the work, see `loof_settings_model::updates`).
//!
//! Motion: the unfolding and the arrival of a line are 240 ms on `cubic-bezier(.2, 0, 0, 1)`,
//! and nothing under reduced motion.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, App, Context, Div, Entity, FontWeight, Hsla, IntoElement,
    SharedString, Window, div, prelude::*, px,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::focus::activatable_row;
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::toast::ToastKind;
use loof_gpui_kit::tokens::{Tokens, alpha_hsla, parse_hex};
use loof_settings_model::theme_editor::look::hex_of;
use loof_settings_model::updates::{
    ConflictLine, ReadableValue, ThemeUpdateSection, UpdateAnswer, UpdateGroup, UpdateLine,
};

use crate::app::Shell;
use crate::form_motion::EASE;
use crate::motion::reduced_motion;
use crate::objects::datetime::local_moment;

/// How long a section unfolds and a line arrives, in milliseconds.
const MOTION_MS: u64 = 240;
/// The body of a section is aligned under the name of its header: the chevron and its gap.
const BODY_INDENT: f32 = 28.;
/// The widest a value is written before it is cut: a colour mix is long.
const VALUE_WIDTH: f32 = 150.;
/// How much faster than the name the rest of a header gives way when the window is narrow.
const DETAILS_SHRINK: f32 = 1_000.;

/// A gesture on the section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ThemeGesture {
    /// `Update` on one Theme.
    Update(String),
    /// `Keep mine`.
    Keep(String),
    /// `Update all`.
    UpdateAll,
    /// `Undo` of an answer.
    Undo(String),
    /// `Go back`, on a line of *History*.
    GoBack(String),
    /// `Use gloof's` (`on`) or `Keep 44 px` on a conflict.
    UseGloofs { id: String, key: String, on: bool },
}

/// The day, as `YYYY-MM-DD`, on the local clock.
pub(crate) fn today() -> String {
    let now = local_moment();
    format!("{:04}-{:02}-{:02}", now.year, now.month, now.day)
}

impl Shell {
    // -----------------------------------------------------------------------------------------
    // Gestures
    // -----------------------------------------------------------------------------------------

    /// Plays a gesture on the draft. What follows a change of the draft of a Theme (the preview on the
    /// desktop, the foot) follows, as for an edit of the Theme. Whether it was taken.
    pub(crate) fn theme_gesture(&mut self, gesture: ThemeGesture, cx: &mut Context<Self>) -> bool {
        if self.refuse_while_trying_on(cx) {
            return false;
        }
        let outcome = match &gesture {
            ThemeGesture::Update(id) => self.settings.answer_update(id),
            ThemeGesture::Keep(id) => self.settings.answer_keep(id),
            ThemeGesture::UpdateAll => self.settings.answer_update_all().map(|_| ()),
            ThemeGesture::Undo(id) => self.settings.undo_update_answer(id),
            ThemeGesture::GoBack(id) => self.settings.answer_go_back(id),
            ThemeGesture::UseGloofs { id, key, on } => self.settings.set_use_gloofs(id, key, *on),
        };
        let ui = &mut self.updates;
        if outcome.is_ok() {
            match &gesture {
                // The section becomes its line; the others stay folded.
                ThemeGesture::Update(id) | ThemeGesture::Keep(id) => {
                    ui.theme_open = None;
                    ui.theme_entered = Some(id.clone());
                    ui.theme_epoch += 1;
                }
                ThemeGesture::GoBack(id) => {
                    ui.theme_entered = Some(id.clone());
                    ui.theme_epoch += 1;
                }
                ThemeGesture::UpdateAll => {
                    ui.theme_open = None;
                    ui.theme_entered = None;
                    ui.theme_epoch += 1;
                }
                // The section comes back, folded like the others.
                ThemeGesture::Undo(_) => {
                    ui.theme_open = None;
                    ui.theme_entered = None;
                    ui.theme_epoch += 1;
                }
                ThemeGesture::UseGloofs { .. } => {}
            }
        }
        let taken = outcome.is_ok();
        if let Err(error) = outcome {
            self.toast(ToastKind::Warning, error.words(), cx);
        }
        // Even a refusal can follow answers already given (`Update all` stops at the first refusal).
        if !matches!(gesture, ThemeGesture::UseGloofs { .. }) {
            self.look.after = None;
            self.changed(cx);
        }
        cx.notify();
        taken
    }

    /// The header of a section: it unfolds, or folds when it was the open one.
    fn theme_toggle(&mut self, id: &str, cx: &mut Context<Self>) {
        let sections = self.settings.theme_update_sections();
        let open = self.theme_open_id(&sections);
        self.updates.theme_open = Some((open.as_deref() != Some(id)).then(|| id.to_owned()));
        self.updates.theme_entered = None;
        self.updates.theme_epoch += 1;
        cx.notify();
    }

    /// From Composition and the Library: Updates, the section of this Theme unfolded.
    pub(crate) fn review_theme_update(&mut self, id: &str, cx: &mut Context<Self>) {
        self.updates.theme_open = Some(Some(id.to_owned()));
        self.updates.theme_entered = None;
        self.updates.theme_epoch += 1;
        self.navigate(
            loof_settings_model::route::Route::new(loof_settings_model::route::Element::Updates),
            cx,
        );
    }

    /// The section that is unfolded: the one the user chose or came for. Every section is folded by
    /// default, its two answers in its header.
    pub(crate) fn theme_open_id(&self, sections: &[ThemeUpdateSection]) -> Option<String> {
        let waiting = |id: &str| {
            sections
                .iter()
                .any(|section| section.id == id && section.answer.is_none())
        };
        self.updates
            .theme_open
            .clone()
            .flatten()
            .filter(|id| waiting(id))
    }

    /// The page shows the section `Themes`: a Theme waits, is answered, or can go back.
    pub(crate) fn theme_updates_shown(&self) -> bool {
        self.settings
            .theme_update_sections()
            .iter()
            .any(|section| section.answer != Some(UpdateAnswer::Back))
            || !self.settings.update_history().is_empty()
    }

    // -----------------------------------------------------------------------------------------
    // Page
    // -----------------------------------------------------------------------------------------

    /// The section `Themes`, under the status block and before *What's new*. `None` when no Theme has
    /// an update, waiting, answered or saved.
    pub(crate) fn theme_updates_block(
        &self,
        t: &Tokens,
        entity: &Entity<Shell>,
    ) -> Option<AnyElement> {
        let sections: Vec<ThemeUpdateSection> = self
            .settings
            .theme_update_sections()
            .into_iter()
            .filter(|section| section.answer != Some(UpdateAnswer::Back))
            .collect();
        if sections.is_empty() && self.settings.update_history().is_empty() {
            return None;
        }
        let c = t.colors;
        let reduced = reduced_motion();
        let waiting: Vec<&ThemeUpdateSection> = sections
            .iter()
            .filter(|section| section.answer.is_none())
            .collect();
        let count = waiting.len();
        let sentence = match count {
            0 => "Every Theme update is answered.".to_owned(),
            1 => "This version of gloof ships new versions of a Theme you have. Nothing changes until you choose.".to_owned(),
            n => format!(
                "This version of gloof ships new versions of {n} Themes you have. Nothing changes until you choose."
            ),
        };
        let mut head = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .pb(px(8.))
            .border_b_1()
            .border_color(c.border_subtle)
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(t.typography.label))
                    .text_color(c.text_muted)
                    .child("Themes"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(t.typography.small))
                    .text_color(c.text_muted)
                    .child(SharedString::from(sentence)),
            );
        if count > 1 {
            head = head.child(
                Button::new("themes-update-all", "Update all")
                    .small()
                    .on_click(gesture_handler(entity, ThemeGesture::UpdateAll)),
            );
        }
        let mut block = div().flex().flex_col().child(head);
        if count > 1 {
            block = block.child(
                div()
                    .mt(px(6.))
                    .text_size(px(t.typography.small))
                    .text_color(c.text_muted)
                    .child("Update all adds what gloof changes; Save keeps it."),
            );
        }
        let open = self.theme_open_id(&sections);
        for group in [UpdateGroup::OnYourDesktop, UpdateGroup::NotInUse] {
            let members: Vec<&ThemeUpdateSection> = sections
                .iter()
                .filter(|section| section.group == group)
                .collect();
            if members.is_empty() {
                continue;
            }
            block = block.child(
                div()
                    .mt(px(14.))
                    .mb(px(2.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(t.typography.caption))
                    .text_color(c.text_muted)
                    .child(group.title()),
            );
            for section in members {
                let is_open = open.as_deref() == Some(section.id.as_str());
                block = block.child(self.theme_section(t, section, is_open, entity, reduced));
            }
        }
        Some(block.into_any_element())
    }

    /// One Theme: its header and, unfolded, what changes and what stays the user's; or, answered, its
    /// one line.
    fn theme_section(
        &self,
        t: &Tokens,
        section: &ThemeUpdateSection,
        open: bool,
        entity: &Entity<Shell>,
        reduced: bool,
    ) -> AnyElement {
        let c = t.colors;
        let id = &section.id;
        let epoch = self.updates.theme_epoch;
        // A column stretches the header to the edge. As a block, this frame left it at the width of its
        // words, and its buttons stopped short.
        let frame = div()
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(c.border_subtle);
        if let Some(answer) = section.answer {
            let Some(text) = section.answered_line() else {
                return div().into_any_element();
            };
            let mark: AnyElement = match answer {
                UpdateAnswer::Keep => icon(Icon::Check, px(14.))
                    .flex_none()
                    .text_color(c.text_muted)
                    .into_any_element(),
                _ => div()
                    .flex_none()
                    .size(px(7.))
                    .rounded_full()
                    .bg(c.warn)
                    .into_any_element(),
            };
            let undo = Button::new(SharedString::from(format!("theme-undo-{id}")), "Undo")
                .small()
                .ghost()
                .on_click(gesture_handler(entity, ThemeGesture::Undo(id.clone())));
            let line = answered_line(t, mark, &section.name, &text, undo);
            let arriving = self.updates.theme_entered.as_deref() == Some(id.as_str());
            let line = if arriving {
                settle(line, format!("theme-arrive-{id}-{epoch}"), reduced)
            } else {
                line.into_any_element()
            };
            return frame.child(line).into_any_element();
        }
        let toggle = {
            let (entity, id) = (entity.clone(), id.clone());
            move |_: &mut Window, cx: &mut App| {
                let id = id.clone();
                entity.update(cx, |shell, cx| shell.theme_toggle(&id, cx));
            }
        };
        let veil = alpha_hsla(c.text_strong, 0.06);
        let mut header = activatable_row(
            div()
                .id(SharedString::from(format!("theme-update-{id}")))
                .flex()
                .items_center()
                .gap(px(8.))
                .min_h(px(36.))
                .mx(px(-6.))
                .px(px(5.))
                .border_1()
                .border_color(gpui::transparent_black())
                .rounded(px(t.radii.sm))
                .text_size(px(t.typography.body))
                .hover(move |style| style.bg(veil)),
            t,
            toggle,
        )
        .child(
            icon(
                if open {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                },
                px(14.),
            )
            .flex_none()
            .text_color(c.text_muted),
        )
        .child(header_words(t, section));
        if !open {
            header = header.child(
                div()
                    .flex_none()
                    .text_size(px(t.typography.small))
                    .text_color(c.text_muted)
                    .child(SharedString::from(section.summary())),
            );
        }
        // The two answers, folded or not: a click on them answers and does not fold the section.
        header = header.child(
            div()
                .id(SharedString::from(format!("theme-answers-{id}")))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.))
                .ml(px(6.))
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    Button::new(SharedString::from(format!("theme-keep-{id}")), "Keep mine")
                        .small()
                        .on_click(gesture_handler(entity, ThemeGesture::Keep(id.clone()))),
                )
                .child(
                    Button::new(SharedString::from(format!("theme-accept-{id}")), "Update")
                        .small()
                        .primary()
                        .on_click(gesture_handler(entity, ThemeGesture::Update(id.clone()))),
                ),
        );
        let mut frame = frame.child(header);
        if open {
            let body = self.theme_body(t, section, entity);
            frame = frame.child(settle(body, format!("theme-unfold-{id}-{epoch}"), reduced));
        }
        frame.into_any_element()
    }

    /// The unfolded part: the two lists and the sentence of what `Update` does. What the update leaves
    /// alone is not told: the lists are all that counts.
    fn theme_body(&self, t: &Tokens, section: &ThemeUpdateSection, entity: &Entity<Shell>) -> Div {
        let c = t.colors;
        let id = &section.id;
        let mut body = div()
            .flex()
            .flex_col()
            .pl(px(BODY_INDENT))
            .pb(px(6.))
            .child(caption(
                t,
                &format!("WHAT CHANGES \u{b7} {}", section.changes.len()),
            ))
            .children(section.changes.iter().map(|line| change_row(t, line)));
        if !section.conflicts.is_empty() {
            body = body
                .child(caption(
                    t,
                    &format!("STAYS YOURS \u{b7} {}", section.conflicts.len()),
                ))
                .children(
                    section
                        .conflicts
                        .iter()
                        .map(|conflict| conflict_row(t, id, conflict, entity)),
                );
        }
        body.child(
            div()
                .mt(px(10.))
                .mb(px(4.))
                .text_size(px(t.typography.small))
                .text_color(c.text_muted)
                .child(SharedString::from(section.consequence())),
        )
    }

    // -----------------------------------------------------------------------------------------
    // History
    // -----------------------------------------------------------------------------------------

    /// The lines of *History* that are Theme updates already saved: `Go back`, or, once asked,
    /// `Daylight as it was before the update is back in your unsaved changes` and its `Undo`.
    pub(crate) fn theme_history_rows(&self, t: &Tokens, entity: &Entity<Shell>) -> Vec<AnyElement> {
        let c = t.colors;
        let today = today();
        let reduced = reduced_motion();
        let epoch = self.updates.theme_epoch;
        self.settings
            .update_history()
            .iter()
            .map(|line| {
                let id = &line.id;
                let (mark, text, action): (AnyElement, String, Button) = if line.going_back {
                    (
                        div()
                            .flex_none()
                            .size(px(7.))
                            .rounded_full()
                            .bg(c.warn)
                            .into_any_element(),
                        line.going_back_text(),
                        Button::new(
                            SharedString::from(format!("theme-history-undo-{id}")),
                            "Undo",
                        )
                        .small()
                        .ghost()
                        .on_click(gesture_handler(entity, ThemeGesture::Undo(id.clone()))),
                    )
                } else {
                    (
                        icon(Icon::Check, px(14.))
                            .flex_none()
                            .text_color(c.ok)
                            .into_any_element(),
                        line.text(&today),
                        Button::new(
                            SharedString::from(format!("theme-history-back-{id}")),
                            line.go_back_label(),
                        )
                        .small()
                        .ghost()
                        .on_click(gesture_handler(entity, ThemeGesture::GoBack(id.clone()))),
                    )
                };
                let row = history_line(t, mark, &text, action);
                if line.going_back && self.updates.theme_entered.as_deref() == Some(id.as_str()) {
                    settle(row, format!("theme-history-arrive-{id}-{epoch}"), reduced)
                } else {
                    row.into_any_element()
                }
            })
            .collect()
    }
}

/// A click that plays `gesture`.
fn gesture_handler(
    entity: &Entity<Shell>,
    gesture: ThemeGesture,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let entity = entity.clone();
    move |_, cx| {
        let gesture = gesture.clone();
        entity.update(cx, |shell, cx| {
            shell.theme_gesture(gesture, cx);
        });
    }
}

/// The unfolding and the arrival: opacity and a short settle, 240 ms on the emphasized curve. Nothing
/// under reduced motion. `key` changes with each gesture, so that the motion plays again.
fn settle(element: Div, key: String, reduced: bool) -> AnyElement {
    if reduced {
        return element.into_any_element();
    }
    element
        .with_animation(
            SharedString::from(key),
            Animation::new(Duration::from_millis(MOTION_MS)).with_easing(|delta| EASE.at(delta)),
            |element, delta| {
                element
                    .relative()
                    .top(px(-4. * (1. - delta)))
                    .opacity(delta)
            },
        )
        .into_any_element()
}

/// The words of a header: the name, then where the update comes from (`from gloof 0.1.0-beta.11`, once
/// its release is known) and where the Theme is. They take the room the summary and the two answers
/// leave, and are cut there, the name last: a line too long for the window would push its buttons
/// out of the column.
fn header_words(t: &Tokens, section: &ThemeUpdateSection) -> Div {
    let c = t.colors;
    let details: String = section
        .origin()
        .into_iter()
        .chain([format!("\u{b7} {}", section.tag())])
        .collect::<Vec<_>>()
        .join("  ");
    let mut details = div()
        .min_w_0()
        .ellipsis()
        .text_size(px(t.typography.small))
        .text_color(c.text_muted)
        .child(SharedString::from(details));
    details.style().flex_shrink = Some(DETAILS_SHRINK);
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .min_w_0()
                .ellipsis()
                .text_size(px(t.typography.label))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.text_strong)
                .child(SharedString::from(section.name.clone())),
        )
        .child(details)
}

/// `WHAT CHANGES · 2`.
fn caption(t: &Tokens, text: &str) -> Div {
    div()
        .mt(px(8.))
        .mb(px(2.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(t.typography.caption))
        .text_color(t.colors.text_muted)
        .child(SharedString::from(text.to_owned()))
}

/// The line of an answered section: its mark, the sentence with the name strong, and the answer's `Undo`.
fn answered_line(t: &Tokens, mark: AnyElement, name: &str, text: &str, undo: Button) -> Div {
    let c = t.colors;
    let rest = text.strip_prefix(name).unwrap_or(text);
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .min_h(px(32.))
        .px(px(2.))
        .text_size(px(t.typography.body))
        .text_color(c.text)
        .child(mark)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .gap(px(4.))
                .child(
                    div()
                        .flex_none()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c.text_strong)
                        .child(SharedString::from(name.to_owned())),
                )
                .child(
                    div()
                        .min_w_0()
                        .ellipsis()
                        .child(SharedString::from(rest.trim_start().to_owned())),
                ),
        )
        .child(undo)
}

/// One line of *History*, in the grammar of the page's other lines.
fn history_line(t: &Tokens, mark: AnyElement, text: &str, action: Button) -> Div {
    let c = t.colors;
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .min_h(px(40.))
        .border_b_1()
        .border_color(c.border_subtle)
        .text_size(px(t.typography.body))
        .text_color(c.text)
        .child(mark)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .ellipsis()
                .child(SharedString::from(text.to_owned())),
        )
        .child(action)
}

/// `Dock · Icon size` on the left, on the right `35 px → 38 px`.
fn line(t: &Tokens, object: &str, setting: &str, values: Vec<AnyElement>) -> Div {
    let c = t.colors;
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .min_h(px(26.))
        .text_size(px(t.typography.body))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(
                    div()
                        .flex_none()
                        .text_color(c.text_muted)
                        .child(SharedString::from(format!("{object} \u{b7}"))),
                )
                .child(
                    div()
                        .min_w_0()
                        .ellipsis()
                        .text_color(c.text)
                        .child(SharedString::from(setting.to_owned())),
                ),
        )
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.))
                .children(values),
        )
}

/// The colour of a swatch, when the value is one.
fn swatch_color(value: &ReadableValue) -> Option<Hsla> {
    let hex = value.swatch.as_deref().and_then(hex_of)?;
    Some(parse_hex(&hex)?.into())
}

/// A small square of the value's colour.
fn swatch(t: &Tokens, value: &ReadableValue) -> Option<AnyElement> {
    let color = swatch_color(value)?;
    Some(
        div()
            .flex_none()
            .size(px(12.))
            .rounded(px(3.))
            .border_1()
            .border_color(t.colors.border)
            .bg(color)
            .into_any_element(),
    )
}

/// A value, with its swatch before it when it is a colour; cut when it is long.
fn value(t: &Tokens, value: &ReadableValue, color: Hsla) -> Vec<AnyElement> {
    swatch(t, value)
        .into_iter()
        .chain([div()
            .max_w(px(VALUE_WIDTH))
            .ellipsis()
            .text_color(color)
            .child(SharedString::from(value.text.clone()))
            .into_any_element()])
        .collect()
}

/// `Dock · Icon size    35 px → 38 px`: the value before muted, the value after strong.
fn change_row(t: &Tokens, change: &UpdateLine) -> AnyElement {
    let c = t.colors;
    let mut values = value(t, &change.before, c.text_muted);
    values.push(
        div()
            .text_color(c.text_muted)
            .child("\u{2192}")
            .into_any_element(),
    );
    values.extend(value(t, &change.after, c.text_strong));
    line(t, &change.object, &change.setting, values).into_any_element()
}

/// A conflict: the user's value strong and `yours · gloof now 38 px` with `Use gloof's`; once chosen, gloof's
/// value strong and `gloof's · yours was 44 px` with `Keep 44 px`.
fn conflict_row(
    t: &Tokens,
    id: &str,
    conflict: &ConflictLine,
    entity: &Entity<Shell>,
) -> AnyElement {
    let c = t.colors;
    let (shown, aside, label) = if conflict.use_gloofs {
        (
            &conflict.proposed,
            format!("gloof's \u{b7} yours was {}", conflict.yours.text),
            format!("Keep {}", conflict.yours.text),
        )
    } else {
        (
            &conflict.yours,
            format!("yours \u{b7} gloof now {}", conflict.proposed.text),
            "Use gloof's".to_owned(),
        )
    };
    let strong = c.text_strong;
    let accent_hover = c.accent_text_strong;
    let link = activatable_row(
        div()
            .id(SharedString::from(format!(
                "theme-use-{id}-{}",
                conflict.key
            )))
            .flex_none()
            .border_1()
            .border_color(gpui::transparent_black())
            .rounded(px(t.radii.sm))
            .px(px(2.))
            .text_size(px(t.typography.small))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(c.accent_text)
            .hover(move |style| style.text_color(accent_hover)),
        t,
        gesture_handler(
            entity,
            ThemeGesture::UseGloofs {
                id: id.to_owned(),
                key: conflict.key.clone(),
                on: !conflict.use_gloofs,
            },
        ),
    )
    .child(SharedString::from(label));
    let mut values = value(t, shown, strong);
    values.push(
        div()
            .flex_none()
            .text_color(c.text_muted)
            .child(SharedString::from(aside))
            .into_any_element(),
    );
    values.push(link.into_any_element());
    line(t, &conflict.object, &conflict.setting, values).into_any_element()
}
