//! The release notes of the Updates page: the blocks and spans of
//! [`loof_settings_model::release_notes`] drawn flat under *What's new*.
//!
//! Each text block is one [`StyledText`] whose runs carry the inline marks (semibold for bold, the
//! italic face, the monospace face on a subtle background for code, the link colour). A block that
//! holds links is an [`InteractiveText`] over the link ranges: the pointer shows a hand, a link is
//! underlined and brightens under it, and a click opens it, after the model's [`safe_https_url`] has agreed
//! once more. Nothing here parses: the words and the rules come from the model.

use std::ops::Range;

use gpui::{
    AnyElement, App, ElementId, Entity, Font, FontFeatures, FontStyle, FontWeight, Hsla,
    InteractiveText, IntoElement, SharedString, StyledText, TextRun, UnderlineStyle, div,
    prelude::*, px,
};
use loof_gpui_kit::tokens::Tokens;
use loof_settings_model::release_notes::{self as notes, Block, Span};

use crate::app::Shell;

/// The measure of the notes: the page fills the window, the text keeps a width easy to read.
const NOTES_WIDTH: f32 = 760.;

/// Where the text of a bullet starts: the list's indent.
const BULLET_INDENT: f32 = 16.;

/// How far a second-level item is pushed in.
const NESTED_INDENT: f32 = 16.;

/// The width of the column that holds the number of an ordered item.
const ORDINAL_WIDTH: f32 = 20.;

/// The link being pointed at: the block (in the shown slice) and the link inside it.
pub(crate) type HoveredLink = (usize, usize);

/// What the box needs from the page: whether the notes are unfolded, and the link under the pointer.
#[derive(Clone, Copy)]
pub(crate) struct View {
    pub expanded: bool,
    pub hovered: Option<HoveredLink>,
}

/// The notes, flat under their section title (no box, no "Release notes" caption), and
/// whether they fold past their first blocks; nothing when they hold no block to show. The page
/// draws *Show all* itself, next to the link of the full changelog.
pub(crate) fn notes_flat(
    t: &Tokens,
    blocks: &[Block],
    view: View,
    entity: &Entity<Shell>,
) -> Option<(AnyElement, bool)> {
    let preview = notes::preview(blocks, view.expanded);
    if preview
        .shown
        .iter()
        .all(|block| matches!(block, Block::Title(_)))
    {
        return None;
    }
    let mut body = div()
        .pt(px(12.))
        .w_full()
        .max_w(px(NOTES_WIDTH))
        .flex()
        .flex_col()
        .gap(px(4.))
        .text_size(px(t.typography.body))
        .line_height(px(20.));
    for (index, block) in preview.shown.iter().enumerate() {
        body = body.child(block_element(t, index, block, view.hovered, entity));
    }
    Some((body.into_any_element(), preview.foldable))
}
fn block_element(
    t: &Tokens,
    index: usize,
    block: &Block,
    hovered: Option<HoveredLink>,
    entity: &Entity<Shell>,
) -> AnyElement {
    let hovered = hovered
        .filter(|(block, _)| *block == index)
        .map(|(_, link)| link);
    let text = |spans: &[Span], color: Hsla, weight: FontWeight| {
        rich_text(t, index, spans, color, weight, hovered, entity)
    };
    match block {
        // The page already shows the version: the title is not drawn.
        Block::Title(_) => div().into_any_element(),
        Block::Heading2(spans) => div()
            .pt(if index <= 1 { px(4.) } else { px(12.) })
            .text_size(px(t.typography.label))
            .text_color(t.colors.text_strong)
            .font_weight(FontWeight::SEMIBOLD)
            .child(text(spans, t.colors.text_strong, FontWeight::SEMIBOLD))
            .into_any_element(),
        Block::Heading3(spans) => div()
            .pt(if index <= 1 { px(0.) } else { px(8.) })
            .text_color(t.colors.text)
            .font_weight(FontWeight::SEMIBOLD)
            .child(text(spans, t.colors.text, FontWeight::SEMIBOLD))
            .into_any_element(),
        Block::Paragraph(spans) => div()
            .pb(px(4.))
            .max_w(px(NOTES_WIDTH))
            .text_color(t.colors.text_muted)
            .child(text(spans, t.colors.text_muted, FontWeight::NORMAL))
            .into_any_element(),
        Block::Bullet {
            level,
            ordinal,
            spans,
        } => {
            // The marker hangs in the indent, out of the flow: the text is a plain block of the
            // indented width, so that it wraps where it is measured (a flex row would measure it
            // at the row's width and let it overflow). The block caps its own width: the cap of
            // the column alone is not enough (checked on the captures, a text kept the wider
            // measure of the page and ran past the column up to the window edge).
            let nested = if *level >= 2 { NESTED_INDENT } else { 0. };
            let marker = match ordinal {
                Some(number) => div()
                    .absolute()
                    .top_0()
                    .left(px(nested))
                    .w(px(ORDINAL_WIDTH))
                    .flex()
                    .justify_end()
                    .text_color(t.colors.text_muted)
                    .child(SharedString::from(format!("{number}."))),
                None => div()
                    .absolute()
                    .top_0()
                    .left(px(nested + 4.))
                    .text_color(t.colors.text_faint)
                    .child("\u{2022}"),
            };
            let indent = if ordinal.is_some() {
                ORDINAL_WIDTH + 4.
            } else {
                BULLET_INDENT
            };
            div()
                .relative()
                .max_w(px(NOTES_WIDTH))
                .pl(px(nested + indent))
                .text_color(t.colors.text)
                .child(marker)
                .child(text(spans, t.colors.text, FontWeight::NORMAL))
                .into_any_element()
        }
        Block::CodeBlock(code) => div()
            .p(px(8.))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(t.radii.sm))
            .bg(t.colors.raised)
            .font_family(t.typography.mono.clone())
            .text_size(px(t.typography.caption))
            .line_height(px(16.))
            .text_color(t.colors.text)
            .children(code.lines().map(|line| {
                div()
                    .min_h(px(16.))
                    .whitespace_nowrap()
                    .child(SharedString::from(line.to_owned()))
            }))
            .into_any_element(),
    }
}

/// A line of spans as one text: runs for the marks, and a click on each link.
fn rich_text(
    t: &Tokens,
    block: usize,
    spans: &[Span],
    color: Hsla,
    weight: FontWeight,
    hovered: Option<usize>,
    entity: &Entity<Shell>,
) -> AnyElement {
    let text = SharedString::from(notes::plain_text(spans));
    let (runs, links) = runs_and_links(t, spans, color, weight, hovered);
    let styled = StyledText::new(text).with_runs(runs);
    if links.is_empty() {
        return styled.into_any_element();
    }
    let ranges: Vec<Range<usize>> = links.iter().map(|(range, _)| range.clone()).collect();
    let urls: Vec<String> = links.iter().map(|(_, url)| url.clone()).collect();
    let hover_ranges = ranges.clone();
    let hover_entity = entity.clone();
    let leave_entity = entity.clone();
    let id = ElementId::named_usize("update-notes-text", block);
    let interactive = InteractiveText::new(id, styled)
        .on_click(ranges, move |link, _, cx: &mut App| {
            // The model only keeps https links; the click does not take that for granted.
            if let Some(url) = urls.get(link).filter(|url| notes::safe_https_url(url)) {
                cx.open_url(url);
            }
        })
        .on_hover(move |at, _, _, cx| {
            let link = at.and_then(|at| hover_ranges.iter().position(|range| range.contains(&at)));
            hover_entity.update(cx, |shell, cx| {
                let next = link.map(|link| (block, link));
                if shell.updates.hovered_link != next {
                    shell.updates.hovered_link = next;
                    cx.notify();
                }
            });
        });
    // The text only reports a pointer that moves over it: leaving the block clears the link.
    div()
        .id(ElementId::named_usize("update-notes-block", block))
        .on_hover(move |hovered, _, cx| {
            if !*hovered {
                leave_entity.update(cx, |shell, cx| {
                    if shell
                        .updates
                        .hovered_link
                        .is_some_and(|(at, _)| at == block)
                    {
                        shell.updates.hovered_link = None;
                        cx.notify();
                    }
                });
            }
        })
        .child(interactive)
        .into_any_element()
}

/// The runs of some spans (one each, in order, so that they cover the whole text) and the byte range
/// and target of each link that may be opened. `hovered` is the rank of the link under the pointer.
fn runs_and_links(
    t: &Tokens,
    spans: &[Span],
    color: Hsla,
    weight: FontWeight,
    hovered: Option<usize>,
) -> (Vec<TextRun>, Vec<(Range<usize>, String)>) {
    let mut runs = Vec::with_capacity(spans.len());
    let mut links: Vec<(Range<usize>, String)> = Vec::new();
    let mut start = 0;
    for span in spans {
        let end = start + span.text.len();
        let link = span
            .link
            .as_ref()
            .filter(|url| notes::safe_https_url(url))
            .map(|url| {
                links.push((start..end, url.clone()));
                links.len() - 1
            });
        runs.push(run(
            t,
            span,
            color,
            weight,
            link.is_some(),
            link.is_some() && link == hovered,
        ));
        start = end;
    }
    (runs, links)
}

/// The text run of a span.
fn run(
    t: &Tokens,
    span: &Span,
    color: Hsla,
    weight: FontWeight,
    link: bool,
    pointed: bool,
) -> TextRun {
    let bold = span.bold && weight < FontWeight::SEMIBOLD;
    let font = Font {
        family: if span.code {
            t.typography.mono.clone()
        } else {
            t.typography.font.clone()
        },
        features: FontFeatures::default(),
        fallbacks: None,
        weight: if bold { FontWeight::SEMIBOLD } else { weight },
        style: if span.italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        },
    };
    // A link is the orchid text step, underlined; one step stronger under the pointer.
    let color = if link {
        let colors = loof_gpui_kit::link::colors(t);
        if pointed { colors.hover } else { colors.rest }
    } else if span.bold || span.code {
        t.colors.text_strong
    } else {
        color
    };
    TextRun {
        len: span.text.len(),
        font,
        color,
        background_color: span.code.then_some(t.colors.raised),
        underline: link.then(|| UnderlineStyle {
            thickness: px(1.),
            color: None,
            wavy: false,
        }),
        strikethrough: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spans_of(markdown: &str) -> Vec<Span> {
        let blocks = notes::parse(markdown);
        blocks
            .iter()
            .flat_map(|block| block.spans().unwrap_or_default().to_vec())
            .collect()
    }

    #[test]
    fn the_notes_keep_the_measure_of_760_px_in_a_page_that_fills_the_window() {
        assert_eq!(NOTES_WIDTH, 760.);
    }

    #[test]
    fn the_runs_cover_the_text_and_carry_the_marks() {
        let t = Tokens::fallback();
        let spans = spans_of("a **b** *c* `d` [e](https://gloof.app/e) f");
        let (runs, links) = runs_and_links(&t, &spans, t.colors.text, FontWeight::NORMAL, None);
        let text = notes::plain_text(&spans);
        assert_eq!(runs.iter().map(|run| run.len).sum::<usize>(), text.len());
        assert_eq!(runs.len(), spans.len());
        assert_eq!(runs[1].font.weight, FontWeight::SEMIBOLD);
        assert_eq!(runs[3].font.style, FontStyle::Italic);
        assert_eq!(runs[5].font.family, t.typography.mono);
        assert!(runs[5].background_color.is_some());
        assert_eq!(runs[7].color, t.colors.accent_text, "a link is orchid");
        assert!(runs[7].underline.is_some());
        assert!(runs[6].underline.is_none());
        assert_eq!(links.len(), 1);
        assert_eq!(&text[links[0].0.clone()], "e");
        assert_eq!(links[0].1, "https://gloof.app/e");
    }

    #[test]
    fn the_link_under_the_pointer_brightens() {
        let t = Tokens::fallback();
        let spans = spans_of("[a](https://x.y/a) and [b](https://x.y/b)");
        let (runs, _) = runs_and_links(&t, &spans, t.colors.text, FontWeight::NORMAL, Some(1));
        assert!(runs[0].underline.is_some() && runs[2].underline.is_some());
        assert_eq!(runs[2].color, t.colors.accent_text_strong);
        assert_ne!(runs[0].color, runs[2].color);
    }

    #[test]
    fn only_https_targets_are_clickable() {
        let t = Tokens::fallback();
        // The model drops other schemes, and a span that still carried one would not be clickable.
        let spans = vec![
            Span {
                text: "x".into(),
                link: Some("javascript:alert(1)".into()),
                ..Span::default()
            },
            Span {
                text: "y".into(),
                link: Some("https://gloof.app".into()),
                ..Span::default()
            },
        ];
        let (_, links) = runs_and_links(&t, &spans, t.colors.text, FontWeight::NORMAL, None);
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].1, "https://gloof.app");
    }

    #[test]
    fn the_real_notes_become_runs_that_fit_their_text() {
        let t = Tokens::fallback();
        let source = include_str!("../../../packaging/release-notes/0.1.0-alpha.8.md");
        for block in notes::parse(source) {
            if let Some(spans) = block.spans() {
                let (runs, _) = runs_and_links(&t, spans, t.colors.text, FontWeight::NORMAL, None);
                let total: usize = runs.iter().map(|run| run.len).sum();
                assert_eq!(total, notes::plain_text(spans).len());
            }
        }
    }
}
