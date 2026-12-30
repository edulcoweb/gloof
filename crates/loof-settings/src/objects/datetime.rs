//! The editor of the date blocks of the date-time Module (`blocks` option): the
//! preview, the **full format** (`%YYYY-%MM…`), the row of blocks reordered by drag and drop (a
//! free text opens on click and is edited under the row), the palette and the "Custom text" field.
//!
//! The full format is only a projection of the blocks (`loof_settings_model::datetime`): typing a
//! valid format rewrites the blocks, changing the blocks rewrites the format. An invalid format
//! touches nothing and is flagged under the field, without losing what was entered.

use std::rc::Rc;

use gpui::{AnyElement, App, Context, FontWeight, IntoElement, SharedString, div, prelude::*, px};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::tokens::Tokens;
use loof_settings_model::datetime::{
    self, BlockEdit, MAX_BLOCKS, MAX_LITERAL_CHARS, Moment, edit_blocks, format_blocks,
    format_from_blocks, is_valid_literal, literal_text, parse_format,
};
use loof_settings_model::objects::{Field, loosely_equal, string_list, string_list_value};

use super::fields::RowCtx;
use super::lists::{Chip, ChipEdit, OnChipEdit, chip_row};
use super::{Binding, InputSpec, Target};
use crate::app::Shell;

/// The label of a row of this editor keeps at least this room, the field next to it is as wide as
/// the line allows up to [`FIELD_MAX`]: no width is written for the line itself, so the editor fits
/// the single column of Carve (400 px) as well as a page of Settings.
const LABEL_MIN: f32 = 80.;
const FIELD_MAX: f32 = 260.;

/// What the full format flags: the error, and the blocks that were in force when it
/// appeared (another gesture on the blocks makes it stale).
#[derive(Clone, Debug)]
pub(crate) struct FormatNote {
    pub error: datetime::FormatError,
    pub blocks: Vec<String>,
}

/// The local time, for the preview.
pub(crate) fn local_moment() -> Moment {
    // SAFETY: `GetLocalTime` reads nothing and fills a structure returned by value.
    let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    Moment {
        year: now.wYear,
        month: now.wMonth as u8,
        day: now.wDay as u8,
        hour: now.wHour as u8,
        minute: now.wMinute as u8,
        second: now.wSecond as u8,
    }
}

/// Is the page field the `blocks` option of the date-time Module.
pub(crate) fn is_blocks_field(field: &Field) -> bool {
    field.id == "modules.datetime.blocks"
}

impl Shell {
    fn obj_typed(&self, slot: &str, cx: &App) -> Option<String> {
        self.objects
            .inputs
            .get(slot)
            .map(|slot| slot.entity.read(cx).value().to_owned())
    }

    /// The blocks of a target, for the self-test of Carve's Options.
    pub(crate) fn obj_datetime_blocks_for_test(&self, target: &Target) -> Vec<String> {
        self.obj_datetime_blocks(target, "blocks")
    }

    fn obj_datetime_blocks(&self, target: &Target, key: &str) -> Vec<String> {
        self.obj_field_for(target, key)
            .map(|field| string_list(field.effective()))
            .unwrap_or_default()
    }

    /// Writes the blocks; a list equal to the one the row inherits removes the override.
    fn obj_datetime_commit(
        &mut self,
        target: &Target,
        key: &str,
        blocks: &[String],
        cx: &mut Context<Self>,
    ) {
        let value = string_list_value(blocks);
        let inherited = self
            .obj_field_for(target, key)
            .filter(|field| field.inherits)
            .and_then(|field| field.inherited);
        let write = match inherited {
            Some(inherited) if loosely_equal(&inherited, &value) => None,
            _ => Some(value),
        };
        self.obj_write_field(target, key, write, cx);
    }

    /// A gesture of the block editor (buttons, free text, palette).
    pub(crate) fn obj_datetime_edit(
        &mut self,
        target: &Target,
        key: &str,
        edit: &BlockEdit,
        cx: &mut Context<Self>,
    ) {
        let current = self.obj_datetime_blocks(target, key);
        if let Some(next) = edit_blocks(&current, edit) {
            self.obj_datetime_commit(target, key, &next, cx);
        }
        cx.notify();
    }

    /// The full format changed: valid, it rewrites the blocks; otherwise it is flagged.
    pub(crate) fn obj_datetime_format_typed(
        &mut self,
        target: &Target,
        key: &str,
        slot: &str,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        let current = self.obj_datetime_blocks(target, key);
        match parse_format(text) {
            Ok(blocks) => {
                self.objects.format_notes.remove(slot);
                if blocks != current {
                    self.obj_datetime_commit(target, key, &blocks, cx);
                }
            }
            Err(error) => {
                self.objects.format_notes.insert(
                    slot.to_owned(),
                    FormatNote {
                        error,
                        blocks: current,
                    },
                );
            }
        }
        cx.notify();
    }

    /// The text of a free-text block changed (empty: nothing applies, the field keeps it).
    pub(super) fn obj_datetime_text_typed(
        &mut self,
        target: &Target,
        key: &str,
        index: usize,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        self.obj_datetime_edit(target, key, &BlockEdit::SetText(index, text.to_owned()), cx);
    }

    /// Adds the text of the "Custom text" field and clears it.
    pub(super) fn obj_datetime_add_draft(
        &mut self,
        target: &Target,
        key: &str,
        slot: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(text) = self.obj_typed(slot, cx) else {
            return;
        };
        let current = self.obj_datetime_blocks(target, key);
        if edit_blocks(&current, &BlockEdit::AddText(text.clone())).is_none() {
            return;
        }
        self.obj_datetime_edit(target, key, &BlockEdit::AddText(text), cx);
        if let Some(input) = self.objects.inputs.get(slot) {
            input.entity.update(cx, |input, cx| input.set_value("", cx));
        }
    }

    pub(crate) fn obj_datetime_editor(
        &mut self,
        t: &Tokens,
        ctx: &RowCtx,
        field: &Field,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity();
        let c = &t.colors;
        let key = field.key.clone();
        let blocks = string_list(field.effective());
        let full = blocks.len() >= MAX_BLOCKS;
        let id = |what: &str| SharedString::from(format!("{}-{key}-{what}", ctx.id));
        let caption = |text: &str| {
            div()
                .text_size(px(t.typography.caption))
                .text_color(c.text_muted)
                .child(SharedString::from(text.to_owned()))
        };

        // Preview.
        let preview = if blocks.is_empty() {
            "Add a block to preview".to_owned()
        } else {
            format_blocks(&blocks, &local_moment())
        };
        let preview_row = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .flex_none()
                    .min_w(px(LABEL_MIN))
                    .text_size(px(t.typography.small))
                    .text_color(c.text_muted)
                    .child("Preview"),
            )
            .child(
                div()
                    .id(id("preview"))
                    .flex_1()
                    .min_w_0()
                    .text_size(px(t.typography.label))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.text_strong)
                    .child(SharedString::from(preview)),
            );

        // Full format.
        let format_slot = format!("{}-{key}-format", ctx.id);
        let expected = if blocks.is_empty() {
            String::new()
        } else {
            format_from_blocks(&blocks)
        };
        let note = self
            .objects
            .format_notes
            .get(&format_slot)
            .filter(|note| note.blocks == blocks)
            .cloned();
        if note.is_none() {
            self.objects.format_notes.remove(&format_slot);
        }
        // Do not replace what is being typed: an invalid format, or a format that already compiles
        // to the blocks in force (another spelling of the same format, an en dash…).
        let hold = note.is_some()
            || self
                .obj_typed(&format_slot, cx)
                .is_some_and(|typed| parse_format(&typed).is_ok_and(|parsed| parsed == blocks));
        let format_input = self.obj_input(
            &format_slot,
            Binding::DateFormat(ctx.target.clone(), key.clone(), format_slot.clone()),
            InputSpec {
                expected: &expected,
                placeholder: "%YYYY-%MM-%DD %HH:%mm",
                max_chars: Some(512),
                hold,
            },
            cx,
        );
        let format_help = match &note {
            Some(note) => div()
                .id(id("format-error"))
                .text_size(px(t.typography.caption))
                .text_color(c.danger)
                .child(SharedString::from(note.error.message.clone())),
            None => div()
                .id(id("format-help"))
                .text_size(px(t.typography.caption))
                .line_height(px(15.))
                .text_color(c.text_muted)
                .child(
                    "Use %YYYY, %MM, %DD, %HH, %hh, %mm, %ss, %ddd, %dddd, %MMM, %MMMM and %A. \
                     Write punctuation and text directly; %% inserts a percent sign.",
                ),
        };
        let format_row = div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(
                div()
                    .text_size(px(t.typography.small))
                    .text_color(c.text_muted)
                    .child("Complete format"),
            )
            .child(div().w_full().child(format_input))
            .child(format_help);

        // Row of blocks: drag and drop to reorder, a free text opens on click.
        let apply = {
            let entity = entity.clone();
            let (target, key) = (ctx.target.clone(), key.clone());
            Rc::new(move |edit: BlockEdit, cx: &mut App| {
                let (target, key) = (target.clone(), key.clone());
                entity.update(cx, |shell, cx| {
                    shell.obj_datetime_edit(&target, &key, &edit, cx)
                });
            })
        };
        let row_id = format!("{}-{key}", ctx.id);
        let open = self
            .objects
            .open_text
            .as_ref()
            .filter(|(row, index)| {
                *row == row_id
                    && blocks
                        .get(*index)
                        .is_some_and(|block| literal_text(block).is_some())
            })
            .map(|(_, index)| *index);
        let chips = blocks
            .iter()
            .enumerate()
            .map(|(index, block)| {
                let label = match literal_text(block) {
                    Some(text) => format!("\u{201c}{text}\u{201d}"),
                    None if block == "space" || block.starts_with("separator_") => {
                        datetime::block_syntax(block)
                    }
                    None => datetime::block_label(block),
                };
                let tooltip = format!(
                    "{} \u{b7} {}",
                    datetime::block_label(block),
                    datetime::block_syntax(block)
                );
                let mut chip = Chip::new(label, tooltip);
                if literal_text(block).is_some() {
                    chip.open = open == Some(index);
                    let entity = entity.clone();
                    let row_id = row_id.clone();
                    chip.on_open = Some(Rc::new(move |_, cx: &mut App| {
                        let row_id = row_id.clone();
                        entity.update(cx, |shell, cx| {
                            let next = Some((row_id.clone(), index));
                            shell.objects.open_text = if shell.objects.open_text == next {
                                None
                            } else {
                                next
                            };
                            cx.notify();
                        });
                    }));
                }
                chip
            })
            .collect();
        let on_edit: OnChipEdit = {
            let apply = apply.clone();
            let entity = entity.clone();
            Rc::new(move |edit: ChipEdit, cx: &mut App| {
                // A block that moves or disappears closes the open free text.
                entity.update(cx, |shell, _| shell.objects.open_text = None);
                apply(
                    match edit {
                        ChipEdit::MoveTo(from, to) => BlockEdit::MoveTo(from, to),
                        ChipEdit::Step(index, delta) => BlockEdit::Move(index, delta),
                        ChipEdit::Remove(index) => BlockEdit::Remove(index),
                    },
                    cx,
                );
            })
        };
        let row = chip_row(t, &row_id, chips, "Add at least one block", on_edit);

        // The open free text, editable under the row.
        let mut held_text = false;
        let open_editor = open.and_then(|index| {
            let text = literal_text(&blocks[index])?;
            let slot = format!("{}-{key}-text-{index}", ctx.id);
            let held = self
                .obj_typed(&slot, cx)
                .is_some_and(|typed| !is_valid_literal(&typed));
            held_text = held;
            let input = self.obj_input(
                &slot,
                Binding::DateText(ctx.target.clone(), key.clone(), index),
                InputSpec {
                    expected: text,
                    placeholder: "Text",
                    max_chars: Some(MAX_LITERAL_CHARS),
                    hold: held,
                },
                cx,
            );
            Some(
                div()
                    .id(id(&format!("text-editor-{index}")))
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_none()
                            .min_w(px(LABEL_MIN))
                            .text_size(px(t.typography.small))
                            .text_color(c.text_muted)
                            .child("Text block"),
                    )
                    // Never overwritten by a content measurement; it takes the room
                    // of the line up to `FIELD_MAX`, so it fits the 400 px column of Carve.
                    .child(div().flex_1().min_w_0().max_w(px(FIELD_MAX)).child(input)),
            )
        });
        let status = if full {
            format!("{} of {MAX_BLOCKS} blocks · maximum reached", blocks.len())
        } else if blocks.len() == 1 {
            "1 block".to_owned()
        } else {
            format!("{} blocks", blocks.len())
        };

        // Palette of the closed blocks.
        let palette: Vec<AnyElement> = field
            .choices
            .iter()
            .map(|(token, _)| {
                let apply = apply.clone();
                let token = token.clone();
                Button::new(
                    id(&format!("add-{token}")),
                    format!("+ {}", datetime::block_label(&token)),
                )
                .small()
                .ghost()
                .disabled(full)
                .on_click(move |_, cx| apply(BlockEdit::Add(token.clone()), cx))
                .into_any_element()
            })
            .collect();

        // Free text.
        let draft_slot = format!("{}-{key}-draft", ctx.id);
        let draft = self.obj_typed(&draft_slot, cx).unwrap_or_default();
        let draft_input = self.obj_input(
            &draft_slot,
            Binding::DateDraft(ctx.target.clone(), key.clone(), draft_slot.clone()),
            InputSpec {
                expected: "",
                placeholder: "Custom text",
                max_chars: Some(MAX_LITERAL_CHARS),
                hold: true,
            },
            cx,
        );
        let add_text = {
            let entity = entity.clone();
            let (target, key, slot) = (ctx.target.clone(), key.clone(), draft_slot.clone());
            Button::new(id("add-text"), "Add text")
                .small()
                .disabled(full || !is_valid_literal(&draft))
                .on_click(move |_, cx| {
                    let (target, key, slot) = (target.clone(), key.clone(), slot.clone());
                    entity.update(cx, |shell, cx| {
                        shell.obj_datetime_add_draft(&target, &key, &slot, cx)
                    });
                })
        };
        let text_row = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .max_w(px(FIELD_MAX))
                    .child(draft_input),
            )
            .child(add_text);

        let mut column = div().w_full().flex().flex_col().gap(px(10.));
        column = column
            .child(preview_row)
            .child(format_row)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(caption(&status).id(id("status"))),
            )
            // In a parent in a flex column, as in the lists: otherwise the row takes the width
            // of its blocks instead of the whole line.
            .child(div().flex().flex_col().child(row))
            .children(open_editor);
        if held_text {
            column = column.child(
                div()
                    .id(id("text-error"))
                    .text_size(px(t.typography.caption))
                    .text_color(c.danger)
                    .child(SharedString::from(format!(
                        "A text block needs 1 to {MAX_LITERAL_CHARS} characters; remove the block to delete it."
                    ))),
            );
        }
        column
            .child(div().flex().flex_wrap().gap(px(6.)).children(palette))
            .child(text_row)
            .into_any_element()
    }
}
