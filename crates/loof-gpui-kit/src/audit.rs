//! Contrast audit of the looks of all the widgets (compiled in test only), no exception
//! tolerated: WCAG 2.x AA.
//!
//! - **normal text: 4.5:1** in each state (rest, hover, focus, error) on each background where the
//!   widget can sit, tertiary hints included (`text-faint` is text);
//! - **3:1** for large text (>= 24 px, or >= 18.66 px bold: [`text_contrast_floor`]) and for
//!   the non-text elements that carry information: the limit of a control (border or
//!   fill), the focus indicator (border or ring); meaningful icons
//!   are displayed in the widget's text color, hence at least 4.5:1;
//! - only the disabled states are exempt (WCAG 1.4.3 and 1.4.11).
//!
//! The audit runs on the fallback set **and** on sets derived from user Themes (light, washed-out,
//! low-contrast palettes): the fallback rule of [`crate::tokens`] (`ensure_contrast`) then adjusts
//! the luminance of the text or of the line, never the Theme's color.

use gpui::{Hsla, Rgba};

use crate::interaction::{Look, Looks};
use crate::tokens::{
    NON_TEXT_CONTRAST, Palette, Radii, TEXT_CONTRAST, Tokens, contrast_ratio, hex, over,
    text_contrast_floor,
};

fn rgba(color: Hsla) -> Rgba {
    color.to_rgb()
}

/// What the audit demands of a look.
#[derive(Clone, Copy)]
struct Wants {
    /// The widget carries text (or an icon in the text color).
    text: bool,
    /// Its limit (border or fill) is what identifies it: 3:1 at rest and on hover.
    boundary: bool,
}

const TEXT_AND_BOUNDARY: Wants = Wants {
    text: true,
    boundary: true,
};
const TEXT_ONLY: Wants = Wants {
    text: true,
    boundary: false,
};
const BOUNDARY_ONLY: Wants = Wants {
    text: false,
    boundary: true,
};

/// Contrast of the text of a look against its background, set on `backdrop`.
fn text_contrast(look: &Look, backdrop: Rgba) -> f32 {
    let bg = over(rgba(look.bg), backdrop);
    contrast_ratio(rgba(look.text), bg)
}

/// Contrast of the limit of a look with its surroundings: the best of the border and the
/// fill, each on `backdrop`.
fn boundary_contrast(look: &Look, backdrop: Rgba) -> f32 {
    let fill = contrast_ratio(rgba(look.bg), backdrop);
    let border = contrast_ratio(rgba(look.border), backdrop);
    fill.max(border)
}

/// Contrast of the focus indicator: the best of the border, the ring and the fill.
fn focus_contrast(look: &Look, backdrop: Rgba) -> f32 {
    let ring = look
        .ring
        .as_ref()
        .map_or(1., |ring| contrast_ratio(rgba(ring.color), backdrop));
    boundary_contrast(look, backdrop).max(ring)
}

fn check(
    name: &str,
    looks: &Looks,
    wants: Wants,
    grounds: &[(&str, Rgba)],
    failures: &mut Vec<String>,
) {
    for (ground_name, ground) in grounds {
        // The disabled state is exempt; the four other states carry text to read.
        if wants.text {
            for (state, look) in [
                ("normal", &looks.normal),
                ("hover", &looks.hover),
                ("focus", &looks.focus),
                ("error", &looks.error),
            ] {
                let ratio = text_contrast(look, *ground);
                // No widget sets large text: the floor is that of normal text.
                let floor = text_contrast_floor(0., false);
                if ratio < floor {
                    failures.push(format!(
                        "{name} / {state} / text on {ground_name}: {ratio:.2} < {floor}"
                    ));
                }
            }
        }
        if wants.boundary {
            for (state, look) in [("normal", &looks.normal), ("hover", &looks.hover)] {
                let ratio = boundary_contrast(look, *ground);
                if ratio < NON_TEXT_CONTRAST {
                    failures.push(format!(
                        "{name} / {state} / boundary on {ground_name}: {ratio:.2} < {NON_TEXT_CONTRAST}"
                    ));
                }
            }
        }
        let ratio = focus_contrast(&looks.focus, *ground);
        if ratio < NON_TEXT_CONTRAST {
            failures.push(format!(
                "{name} / focus / indicator on {ground_name}: {ratio:.2} < {NON_TEXT_CONTRAST}"
            ));
        }
    }
}

/// All the contrast gaps of a set of tokens.
fn audit(t: &Tokens) -> Vec<String> {
    let c = &t.colors;
    let grounds: Vec<(&str, Rgba)> = vec![
        ("bg", rgba(c.bg)),
        ("surface", rgba(c.surface)),
        ("raised", rgba(c.raised)),
        ("overlay", rgba(c.overlay)),
        ("sidebar", rgba(c.sidebar_bg)),
        ("card", rgba(c.card_bg)),
    ];
    let mut failures = Vec::new();
    {
        use crate::button::{ButtonKind, button_looks};
        for kind in [
            ButtonKind::Primary,
            ButtonKind::Secondary,
            ButtonKind::Ghost,
            ButtonKind::Danger,
        ] {
            let wants = match kind {
                ButtonKind::Ghost => TEXT_ONLY,
                _ => TEXT_AND_BOUNDARY,
            };
            check(
                &format!("button {kind:?}"),
                &button_looks(kind, t),
                wants,
                &grounds,
                &mut failures,
            );
        }
    }
    for (name, looks, wants) in [
        (
            "choice card",
            crate::choice_cards::card_looks(false, t),
            TEXT_AND_BOUNDARY,
        ),
        (
            "choice card (selected)",
            crate::choice_cards::card_looks(true, t),
            TEXT_AND_BOUNDARY,
        ),
        (
            "segment",
            crate::segmented::segment_looks(false, t),
            TEXT_ONLY,
        ),
        (
            "segment (selected)",
            crate::segmented::segment_looks(true, t),
            TEXT_ONLY,
        ),
        ("tab", crate::tabs::tab_looks(false, t), TEXT_ONLY),
        ("tab (selected)", crate::tabs::tab_looks(true, t), TEXT_ONLY),
        ("field", crate::field::field_looks(t), TEXT_AND_BOUNDARY),
        (
            "number field − / + button",
            crate::number_field::stepper_looks(t),
            TEXT_ONLY,
        ),
        (
            "sidebar entry",
            crate::sidebar::nav_looks(false, t),
            TEXT_ONLY,
        ),
        (
            "sidebar entry (current)",
            crate::sidebar::nav_looks(true, t),
            TEXT_ONLY,
        ),
        (
            "breadcrumb (header)",
            crate::breadcrumb::crumb_looks(crate::breadcrumb::BreadcrumbSize::Header, t),
            TEXT_ONLY,
        ),
        (
            "breadcrumb (compact)",
            crate::breadcrumb::crumb_looks(crate::breadcrumb::BreadcrumbSize::Compact, t),
            TEXT_ONLY,
        ),
        (
            "checkbox (empty)",
            crate::checkbox::checkbox_looks(crate::checkbox::Checked::No, t),
            BOUNDARY_ONLY,
        ),
        (
            "checkbox (checked)",
            crate::checkbox::checkbox_looks(crate::checkbox::Checked::Yes, t),
            BOUNDARY_ONLY,
        ),
        (
            "switch (off)",
            crate::switch::switch_looks(false, t),
            BOUNDARY_ONLY,
        ),
        (
            "switch (on)",
            crate::switch::switch_looks(true, t),
            BOUNDARY_ONLY,
        ),
        ("slider", crate::slider::slider_looks(t), BOUNDARY_ONLY),
    ] {
        check(name, &looks, wants, &grounds, &mut failures);
    }
    // The texts of the derived palette, on each background (`text-faint` is text: 4.5:1).
    for (ground_name, ground) in &grounds {
        for (text_name, text) in [
            ("text", c.text),
            ("text-strong", c.text_strong),
            ("text-muted", c.text_muted),
            ("text-faint", c.text_faint),
            ("text-subtle", c.text_subtle),
        ] {
            let ratio = contrast_ratio(rgba(text), *ground);
            if ratio < TEXT_CONTRAST {
                failures.push(format!(
                    "{text_name} on {ground_name}: {ratio:.2} < {TEXT_CONTRAST}"
                ));
            }
        }
        // A page title is large and bold: 3:1 would suffice, it has far more.
        let title = contrast_ratio(rgba(c.text_strong), *ground);
        let floor = text_contrast_floor(t.typography.title, true);
        if title < floor {
            failures.push(format!("title on {ground_name}: {title:.2} < {floor}"));
        }
    }
    // The cost marks: tint color on its tinted chip.
    let page = rgba(c.bg);
    for cost in crate::cost::Cost::ALL {
        let tint = cost.color(t);
        let pill = over(rgba(crate::tokens::alpha_hsla(tint, 0.15)), page);
        let ratio = contrast_ratio(rgba(tint), pill);
        if ratio < TEXT_CONTRAST {
            failures.push(format!("cost mark {cost:?}: {ratio:.2} < {TEXT_CONTRAST}"));
        }
    }
    failures
}

fn assert_clean(label: &str, t: &Tokens) {
    let failures = audit(t);
    assert!(
        failures.is_empty(),
        "insufficient contrast ({label}):\n{}",
        failures.join("\n")
    );
}

#[test]
fn the_shipped_tokens_pass_the_contrast_audit() {
    assert_clean("fallback set", &Tokens::fallback());
}

/// User Themes that produce insufficient contrast: the fallback rule adjusts the luminance of the
/// text and of the lines, not the Theme's color (the backgrounds stay the Theme's).
#[test]
fn themes_that_would_break_the_contrast_are_repaired_by_the_text_not_the_theme() {
    let theme = |edit: &dyn Fn(&mut Palette)| {
        let mut palette = Palette::fallback();
        edit(&mut palette);
        palette
    };
    let palettes = [
        (
            "washed-out text on a dark background",
            theme(&|p| {
                p.text = hex(0x2a2d36);
                p.text_strong = hex(0x3a3d48);
                p.text_muted = hex(0x1c1e26);
                p.border = hex(0x1a1c22);
            }),
        ),
        (
            "light Theme",
            theme(&|p| {
                p.bg = hex(0xf4f5f7);
                p.surface = hex(0xffffff);
                p.raised = hex(0xeceef2);
                p.overlay = hex(0xffffff);
                p.border_subtle = hex(0xe1e3e8);
                p.border = hex(0xc9ccd4);
                p.text_muted = hex(0x6b7080);
                p.text = hex(0x2a2d36);
                p.text_strong = hex(0x0b0c10);
            }),
        ),
        (
            "Daylight v1: light, opaque planes and dark text",
            theme(&|p| {
                p.bg = hex(0xf4f1ec);
                p.surface = hex(0xfbfaf7);
                p.raised = hex(0xffffff);
                p.overlay = hex(0xece8e1);
                p.border_subtle = hex(0xe4dfd7);
                p.border = hex(0xcfc8bd);
                p.text_muted = hex(0x6b665e);
                p.text = hex(0x2f2b26);
                p.text_strong = hex(0x1a1815);
                p.primary_200 = hex(0xecd3f0);
                p.primary_300 = hex(0xd39ade);
                p.primary_400 = hex(0xb964c9);
                p.primary_500 = hex(0xa347b5);
                p.primary_600 = hex(0x87309a);
                p.primary_700 = hex(0x6c2580);
            }),
        ),
        (
            "light Theme with pale text",
            theme(&|p| {
                p.bg = hex(0xfafafa);
                p.surface = hex(0xffffff);
                p.raised = hex(0xf0f0f0);
                p.overlay = hex(0xffffff);
                p.text_muted = hex(0xb8b8b8);
                p.text = hex(0xd0d0d0);
                p.text_strong = hex(0xe0e0e0);
            }),
        ),
        (
            "pale primary",
            theme(&|p| {
                p.primary_600 = hex(0xe6d3ee);
                p.primary_500 = hex(0xf0e0f5);
                p.primary_400 = hex(0xf5ecf8);
                p.primary_200 = hex(0xffffff);
                p.primary_300 = hex(0xfaf5fc);
            }),
        ),
        (
            "dark primary",
            theme(&|p| {
                p.primary_600 = hex(0x1a0f20);
                p.primary_500 = hex(0x2a1733);
                p.primary_400 = hex(0x3a2045);
                p.primary_200 = hex(0x0e0712);
                p.primary_300 = hex(0x150b1a);
            }),
        ),
    ];
    for (label, palette) in palettes {
        let tokens = Tokens::from_palette(&palette, Radii::FALLBACK);
        // The Theme's backgrounds are never touched up.
        let near = |a: Rgba, b: Rgba| {
            (a.r - b.r).abs() < 0.005 && (a.g - b.g).abs() < 0.005 && (a.b - b.b).abs() < 0.005
        };
        assert!(near(tokens.colors.bg.to_rgb(), palette.bg), "{label}");
        assert!(
            near(tokens.colors.surface.to_rgb(), palette.surface),
            "{label}"
        );
        assert_clean(label, &tokens);
    }
}

#[test]
fn a_readable_palette_keeps_its_own_text_colors() {
    // The fallback rule only touches what is insufficient: the fallback set keeps its text.
    let palette = Palette::fallback();
    let tokens = Tokens::from_palette(&palette, Radii::FALLBACK);
    for (derived, own) in [
        (tokens.colors.text, palette.text),
        (tokens.colors.text_strong, palette.text_strong),
        (tokens.colors.text_muted, palette.text_muted),
    ] {
        let (a, b) = (derived.to_rgb(), own);
        assert!(
            (a.r - b.r).abs() < 0.005 && (a.g - b.g).abs() < 0.005 && (a.b - b.b).abs() < 0.005
        );
    }
}
