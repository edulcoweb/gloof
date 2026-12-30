//! Contrast of the ink of a shipped light Theme: text and glyphs on the grounds they sit on.
//!
//! The Bar, the Dock and the Popups are tints over a blurred wallpaper. A light Theme draws dark ink,
//! so its worst wallpaper is a dark one: the test composites every tint over black (and over
//! white), as the renderer does (non-premultiplied sRGB), and asks 4.5:1 for each pair.

use std::collections::BTreeMap;

use loof_style::{Rgba, Value};

const AA_TEXT: f64 = 4.5;

fn style_of(id: &str) -> loof_style::Style {
    let profile = crate::themes::bundled_profiles()
        .into_iter()
        .find(|profile| profile.id == id)
        .unwrap_or_else(|| panic!("the `{id}` preset"));
    let values: BTreeMap<String, String> = profile.values;
    crate::style::LegacyResolution::new().resolve(&values)
}

fn color(style: &loof_style::Style, id: &str) -> Rgba {
    match style.get(id) {
        Some(Value::Color(color)) => color,
        other => panic!("`{id}` is not a colour: {other:?}"),
    }
}

/// `tint` over an opaque `ground`, in sRGB.
fn over(tint: Rgba, ground: [f64; 3]) -> [f64; 3] {
    let a = f64::from(tint.a);
    [
        f64::from(tint.r) * a + ground[0] * (1. - a),
        f64::from(tint.g) * a + ground[1] * (1. - a),
        f64::from(tint.b) * a + ground[2] * (1. - a),
    ]
}

fn luminance(rgb: [f64; 3]) -> f64 {
    let [r, g, b] = rgb.map(|c| {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn ratio(a: [f64; 3], b: [f64; 3]) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Every `(ink, ground)` pair of the shell's chrome, as `(what, ratio)`, over `wallpaper`.
fn pairs(style: &loof_style::Style, wallpaper: [f64; 3]) -> Vec<(String, f64)> {
    let mut out = Vec::new();
    let mut check = |what: String, ink: Rgba, ground: [f64; 3]| {
        // An ink with an alpha is drawn over its ground.
        out.push((what, ratio(over(ink, ground), ground)));
    };
    let hover = color(style, "palette.semantic.elevated-hover");
    let feedback = |id: &str| color(style, id);
    let inks = [
        "palette.text.strong",
        "palette.text.default",
        "palette.text.muted",
        "palette.primary.500",
        "palette.feedback.danger",
        "palette.feedback.info",
        "palette.feedback.ok",
        "palette.feedback.warn",
    ];

    // The Bar, and the chips of its modules on it, at rest and hovered.
    let bar = over(color(style, "bar.background.color"), wallpaper);
    let chip = over(color(style, "modules.common.chip.background.color"), bar);
    let chip_hover = over(hover, chip);
    for id in inks {
        check(format!("{id} on the Bar"), feedback(id), bar);
        check(format!("{id} on a chip"), feedback(id), chip);
        check(format!("{id} on a hovered chip"), feedback(id), chip_hover);
    }
    for id in ["bar.composed.text", "bar.composed.muted-text"] {
        check(format!("{id} on the Bar"), color(style, id), bar);
        check(format!("{id} on a chip"), color(style, id), chip);
        check(
            format!("{id} on a hovered chip"),
            color(style, id),
            chip_hover,
        );
    }
    check(
        "modules.common.chip.text.color on a chip".to_owned(),
        color(style, "modules.common.chip.text.color"),
        chip,
    );
    check(
        "bar.composed.accent on the Bar".to_owned(),
        color(style, "bar.composed.accent"),
        bar,
    );

    // The Dock: its labels in the palette's text color, the letter of an icon in its muted text.
    let dock = over(color(style, "dock.background.color"), wallpaper);
    for id in ["palette.semantic.text", "dock.composed.muted-text"] {
        check(format!("{id} on the Dock"), color(style, id), dock);
    }
    for id in inks {
        check(format!("{id} on the Dock"), feedback(id), dock);
    }

    // The Popups: each Surface layer, and its items (opaque).
    for layer in ["common", "flyout", "overlay", "panel"] {
        let ground = over(
            color(style, &format!("surfaces.{layer}.background.color")),
            wallpaper,
        );
        let items = over(
            color(style, &format!("surfaces.{layer}.items.background.color")),
            ground,
        );
        for id in inks {
            check(format!("{id} on the {layer} popup"), feedback(id), ground);
            check(format!("{id} on {layer} popup items"), feedback(id), items);
        }
        // The ink each popup draws its text, its secondary text and its accent in.
        for ink in ["text", "muted-text", "accent"] {
            let id = format!("surfaces.{layer}.composed.{ink}");
            check(
                format!("{id} on the {layer} popup"),
                color(style, &id),
                ground,
            );
        }
    }

    // Text on a fill of the accent or of a notification.
    for fill in ["palette.primary.500", "palette.primary.600"] {
        check(
            format!("palette.accent.on on {fill}"),
            color(style, "palette.accent.on"),
            over(color(style, fill), wallpaper),
        );
    }
    check(
        "palette.semantic.on-notification on the notification".to_owned(),
        color(style, "palette.semantic.on-notification"),
        over(color(style, "palette.semantic.notification"), wallpaper),
    );
    out
}

fn assert_readable(id: &str) {
    let style = style_of(id);
    let mut failures = Vec::new();
    for (name, wallpaper) in [("black", [0.; 3]), ("white", [1.; 3])] {
        let all = pairs(&style, wallpaper);
        // The lowest pair of each wallpaper, for whoever tunes the Theme (`--nocapture`).
        if let Some((what, lowest)) = all.iter().min_by(|a, b| a.1.total_cmp(&b.1)) {
            eprintln!(
                "{id} over {name}: lowest {lowest:.2}:1 ({what}), {} pairs",
                all.len()
            );
        }
        for (what, ratio) in all {
            if ratio < AA_TEXT {
                failures.push(format!("{what} over {name}: {ratio:.2}:1"));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{id}: below {AA_TEXT}:1\n{}",
        failures.join("\n")
    );
}

/// Latte drew dark ink on 30 % tints, so over a dark desktop the Bar and its chips were dark
/// with dark text (1.2 to 1.7:1).
#[test]
fn catppuccin_latte_ink_reads_over_any_wallpaper() {
    assert_readable("catppuccin-latte");
}

/// The measure is not vacuous: Latte as it was drawn failed it, and the ratio of a known pair is
/// the WCAG one.
#[test]
fn the_measure_is_the_wcag_ratio() {
    assert!((ratio([0.; 3], [1.; 3]) - 21.).abs() < 1e-9);
    assert!((ratio([1.; 3], [1.; 3]) - 1.).abs() < 1e-9);
    // #4c4f69 on a 30 % tint of #e6e9ef over black, the Bar of the first Latte.
    let tint = Rgba::new(0.902, 0.914, 0.937, 0.3);
    let ink = [0.298, 0.31, 0.412];
    assert!(ratio(ink, over(tint, [0.; 3])) < 1.5);
}
