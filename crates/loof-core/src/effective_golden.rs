//! Proof that the shipped Themes and layers render the same before and after the
//! alpha moved into the colours.
//!
//! The golden `tests/fixtures/theme-alpha/effective.txt` was written by the code *before* the change
//! (commit `adb3a596`: every colour as the renderer draws it, i.e. multiplied by its sibling opacity,
//! and the grain and highlight opacities as read, for the starter Theme, the eight shipped Themes
//! and every shipped layer over Gloof): it is frozen, not regenerated.
//! The highlight lines were taken out of it: the diagonal reflection over a material is gone and
//! nothing reads its opacity. So were the lines of the composed values that fed the former
//! CSS host: those parameters left the registry, and nothing resolves them. Next to it,
//! `tests/fixtures/theme-alpha/format-10/*.toml` are the shipped documents of that commit.
//!
//! After the change, the same ids are read from the new style: a colour as it is, the grain and
//! the highlight as they are (the layer opacity that faded the three is folded into
//! them, format 16). Two routes must land on the golden: the shipped documents as they are written
//! now, and the frozen format 10 documents run through the Theme migration. The format 15 documents
//! (`format-15/`) have their own proof, `crate::theme_layer_opacity`.
//!
//! One section was added by hand afterwards: `[daylight]`, a Theme born after the merge of
//! opacities into colours, so it
//! has no "before" and no format 10 document. Its lines are written from the tints of its mockup
//! (its v2 of 2026-10-28), its tints and its white
//! Surface hairline, not from the code: they check that the preset draws what it says. Its Surface
//! tint was rewritten by hand once more on 2026-11-10: the owner chose a real tint, the Dock's
//! milky glass at 25 %, and from the code on 2026-11-18, when Daylight took the owner's
//! profile again: neutral beige accents, the shared background tinted by the accent.
//!
//! A second one, `[catppuccin-latte]`, was written from the code the day the Theme
//! was born: it has no mockup, so it only freezes what the preset draws from then on.
//! `[vivid-neon]` was written the same way, from the owner's profile,
//! then from the code again on 2026-12-30 when it took that profile once more, with `[red]` and
//! `[windy-glass]`, born that day.
//!
//! That day Gloof and Dark 11 Glassy took the owner's profile too. Their documents of format 10 still
//! migrate to what they drew, so the sections of the golden stay, and what the shipped documents draw
//! now (and the layers over Gloof) is in `theme-alpha/effective-since-2026-12-30.txt`.

use std::collections::BTreeMap;

use loof_style::Value;

/// The `(colour, opacity)` pairs that existed before the merge of opacities into colours, in
/// registry order. The renderer drew
/// `colour.a * opacity` for each. The first seven opacities are the layer opacities that remain.
pub(crate) const OLD_PAIRS: &[(&str, &str)] = &[
    ("shell.background.color", "shell.background.opacity"),
    ("bar.background.color", "bar.background.opacity"),
    ("dock.background.color", "dock.background.opacity"),
    (
        "surfaces.common.background.color",
        "surfaces.common.background.opacity",
    ),
    (
        "surfaces.flyout.background.color",
        "surfaces.flyout.background.opacity",
    ),
    (
        "surfaces.overlay.background.color",
        "surfaces.overlay.background.opacity",
    ),
    (
        "surfaces.panel.background.color",
        "surfaces.panel.background.opacity",
    ),
    ("bar.chips.background.color", "bar.chips.background.opacity"),
    ("bar.chips.border.color", "bar.chips.border.opacity"),
    ("bar.chips.shadow.color", "bar.chips.shadow.opacity"),
    (
        "bar.modules.separator.background.color",
        "bar.modules.separator.background.opacity",
    ),
    (
        "bar.modules.separator.border.color",
        "bar.modules.separator.border.opacity",
    ),
    (
        "bar.modules.separator.shadow.color",
        "bar.modules.separator.shadow.opacity",
    ),
    ("dock.frame.border.color", "dock.frame.border.opacity"),
    (
        "dock.items.background.color",
        "dock.items.background.opacity",
    ),
    ("dock.items.border.color", "dock.items.border.opacity"),
    ("dock.items.shadow.color", "dock.items.shadow.opacity"),
    (
        "dock.modules.applications.indicators.counter.shadow.color",
        "dock.modules.applications.indicators.counter.shadow.opacity",
    ),
    (
        "dock.modules.applications.indicators.focus.shadow.color",
        "dock.modules.applications.indicators.focus.shadow.opacity",
    ),
    (
        "dock.modules.applications.indicators.open-window.shadow.color",
        "dock.modules.applications.indicators.open-window.shadow.opacity",
    ),
    (
        "dock.modules.separator.background.color",
        "dock.modules.separator.background.opacity",
    ),
    (
        "dock.modules.separator.border.color",
        "dock.modules.separator.border.opacity",
    ),
    (
        "dock.modules.separator.shadow.color",
        "dock.modules.separator.shadow.opacity",
    ),
    (
        "modules.separator.background.color",
        "modules.separator.background.opacity",
    ),
    (
        "modules.separator.border.color",
        "modules.separator.border.opacity",
    ),
    (
        "modules.separator.shadow.color",
        "modules.separator.shadow.opacity",
    ),
    (
        "surfaces.common.frame.border.color",
        "surfaces.common.frame.border.opacity",
    ),
    (
        "surfaces.flyout.frame.border.color",
        "surfaces.flyout.frame.border.opacity",
    ),
    (
        "surfaces.panel.frame.border.color",
        "surfaces.panel.frame.border.opacity",
    ),
    (
        "surfaces.common.items.background.color",
        "surfaces.common.items.background.opacity",
    ),
    (
        "surfaces.flyout.items.background.color",
        "surfaces.flyout.items.background.opacity",
    ),
    (
        "surfaces.overlay.items.background.color",
        "surfaces.overlay.items.background.opacity",
    ),
    (
        "surfaces.panel.items.background.color",
        "surfaces.panel.items.background.opacity",
    ),
];

/// How many of [`OLD_PAIRS`] are layers (their opacity stayed until layer opacities were removed).
const LAYER_PAIRS: usize = 7;

/// Whether `id` is a colour that had a sibling opacity before the merge, or the opacity of a layer: the
/// ids whose value is not comparable one to one with a pre-change capture, the alpha having moved.
pub(crate) fn alpha_moved(id: &str) -> bool {
    OLD_PAIRS
        .iter()
        .enumerate()
        .any(|(index, (color, opacity))| {
            *color == id || current_id(color) == id || (index < LAYER_PAIRS && *opacity == id)
        })
}

/// `id` as the registry names it now. The golden is frozen with the ids of its time: one the
/// registry renamed since (the chip colours, `bar.chips.*` → `modules.common.chip.*`, Theme format
/// 12) is read under its current id, which answers to the former one as an alias.
pub(crate) fn current_id(id: &str) -> &str {
    loof_registry::Registry
        .renamed_to(id)
        .map_or(id, |param| param.id)
}

/// The new colour of the Dock frame shadow, which was a bare opacity on a hard-coded black: the golden
/// records it as that black at the old opacity.
pub(crate) const DOCK_SHADOW_COLOR: &str = "dock.frame.shadow.color";

/// Floats in a `Debug` text, rounded to three decimals so that two writings of the same colour
/// compare equal (`0.82 * 0.98` and `0.8036`).
pub(crate) fn normalize(text: &str) -> String {
    let bytes: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        let starts_number =
            c.is_ascii_digit() || (c == '-' && bytes.get(i + 1).is_some_and(char::is_ascii_digit));
        let previous_is_word = i > 0 && (bytes[i - 1].is_alphanumeric() || bytes[i - 1] == '_');
        if starts_number && !previous_is_word {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == '.') {
                i += 1;
            }
            if i < bytes.len()
                && (bytes[i] == 'e' || bytes[i] == 'E')
                && bytes
                    .get(i + 1)
                    .is_some_and(|n| n.is_ascii_digit() || *n == '-')
            {
                i += 2;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
            }
            let token: String = bytes[start..i].iter().collect();
            match token.parse::<f64>() {
                Ok(number) if token.contains('.') || token.contains('e') => {
                    let rounded = format!("{number:.3}");
                    out.push_str(if rounded == "-0.000" {
                        "0.000"
                    } else {
                        &rounded
                    });
                }
                _ => out.push_str(&token),
            }
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

/// A fully transparent colour is the same whatever its channels: `Rgba { r: 0.7, …, a: 0.000 }` and
/// the black the evaluator gives `color-mix(… 0%, transparent)` draw nothing, both.
pub(crate) fn transparent_as_nothing(text: &str) -> String {
    const OPEN: &str = "Rgba { r: ";
    const CLOSE: &str = ", a: 0.000 }";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(OPEN) {
        let after = &rest[start..];
        let end = after.find('}').map_or(after.len(), |i| i + 1);
        let color = &after[..end];
        out.push_str(&rest[..start]);
        if color.ends_with(CLOSE) {
            out.push_str("Rgba { r: 0.000, g: 0.000, b: 0.000, a: 0.000 }");
        } else {
            out.push_str(color);
        }
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

/// A colour (or any other value) as one comparable line.
pub(crate) fn describe(value: Value) -> String {
    normalize(&format!("{value:?}"))
}

/// Cases of the golden: the shipped Themes and the layers over Gloof.
pub(crate) fn case_values() -> Vec<(String, BTreeMap<String, String>)> {
    let profiles = crate::themes::bundled_profiles();
    let gloof = profiles
        .iter()
        .find(|profile| profile.id == "gloof")
        .expect("the Gloof preset")
        .values
        .clone();
    let mut cases = vec![("starter".to_owned(), BTreeMap::new())];
    for profile in &profiles {
        if profile.kind == crate::themes::ThemeProfileKind::Base {
            cases.push((profile.id.clone(), profile.values.clone()));
        }
    }
    let mut layers: Vec<(String, BTreeMap<String, String>)> = profiles
        .iter()
        .filter(|profile| profile.kind == crate::themes::ThemeProfileKind::Layer)
        .map(|profile| (profile.id.clone(), profile.values.clone()))
        .collect();
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for path in [
        "mods/dock-primary-frame/dock-primary-frame.gloof-theme",
        "mods/separator-appearance/separator-appearance.gloof-theme",
    ] {
        let body = std::fs::read_to_string(repo.join(path)).expect("a shipped layer mod");
        let profile: crate::themes::ThemeProfile = toml::from_str(&body).expect("a layer mod");
        layers.push((profile.id, profile.values));
    }
    for (id, values) in layers {
        let mut composed = gloof.clone();
        composed.extend(values);
        cases.push((format!("gloof+{id}"), composed));
    }
    cases
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::themes::{ThemeProfile, ThemeProfileKind};
    use loof_style::Style;

    type Golden = BTreeMap<String, BTreeMap<String, String>>;

    const GOLDEN: &str = include_str!("../tests/fixtures/theme-alpha/effective.txt");
    /// The sections of the shipped documents whose values changed since the golden.
    const SINCE: &str =
        include_str!("../tests/fixtures/theme-alpha/effective-since-2026-12-30.txt");

    /// What the documents of before the change drew.
    fn golden() -> Golden {
        sections(GOLDEN)
    }

    /// What the documents shipped now draw.
    fn shipped_golden() -> Golden {
        let mut cases = golden();
        cases.extend(sections(SINCE));
        cases
    }

    fn sections(text: &str) -> Golden {
        let mut cases = Golden::new();
        let mut current = String::new();
        for line in text.lines() {
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                current = name.to_owned();
                cases.entry(current.clone()).or_default();
            } else if let Some((id, value)) = line.split_once(" = ") {
                cases
                    .get_mut(&current)
                    .expect("a section")
                    .insert(id.to_owned(), value.to_owned());
            }
        }
        cases
    }

    /// What the renderer draws for the recorded `ids`: every value as it resolves, the
    /// tint with its alpha, the grain and the highlight with their opacity.
    fn effective(style: &Style, ids: &[String]) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for id in ids {
            let Some(value) = style.get(current_id(id)) else {
                continue;
            };
            out.insert(id.clone(), describe(value));
        }
        if let Some(shadow) = style.get(DOCK_SHADOW_COLOR) {
            out.insert(DOCK_SHADOW_COLOR.to_owned(), describe(shadow));
        }
        out
    }

    fn check(
        golden: &Golden,
        case: &str,
        values: &BTreeMap<String, String>,
        failures: &mut Vec<String>,
    ) {
        let expected = golden
            .get(case)
            .unwrap_or_else(|| panic!("no golden for `{case}`"));
        let resolution = crate::style::LegacyResolution::new();
        let style = resolution.resolve(values);
        let ids: Vec<String> = expected.keys().cloned().collect();
        let actual = effective(&style, &ids);
        for (id, want) in expected {
            let want = &transparent_as_nothing(want);
            match actual.get(id).map(|got| transparent_as_nothing(got)) {
                Some(got) if &got == want => {}
                Some(got) => {
                    failures.push(format!("{case}: {id}\n    before {want}\n    after  {got}"))
                }
                None => failures.push(format!("{case}: {id} is no longer resolved (was {want})")),
            }
        }
    }

    /// The shipped Themes and layers, as they are written now, draw what the code before the change
    /// drew, or what was recorded when their values changed since: every colour with its alpha, every
    /// grain and highlight.
    #[test]
    fn the_shipped_themes_and_layers_render_as_before() {
        let mut failures = Vec::new();
        let golden = shipped_golden();
        let cases = case_values();
        // The golden also holds the Themes and the layers gloof no longer ships: they are only
        // reached through the migration of a copy a user kept.
        let retired = [
            "rose-pine",
            "tokyo-night",
            "gloof+sharp-corners",
            "gloof+soft-shadows",
        ];
        assert_eq!(
            cases.len(),
            golden
                .keys()
                .filter(|case| !retired.contains(&case.as_str()))
                .count(),
            "a case of the golden is missing"
        );
        for (case, values) in &cases {
            check(&golden, case, values, &mut failures);
        }
        assert!(
            failures.is_empty(),
            "{} difference(s):\n{}",
            failures.len(),
            failures.join("\n")
        );
    }

    fn frozen(name: &str) -> ThemeProfile {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/theme-alpha/format-10")
            .join(format!("{name}.toml"));
        let body =
            std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        toml::from_str(&body).expect("a frozen document")
    }

    /// The frozen documents of the shipped Themes and layers (format 10), run through the Theme
    /// migration, draw what they drew before: it is the route a user's copy of them takes.
    #[test]
    fn the_migration_of_the_shipped_documents_renders_as_before() {
        let migrate = |name: &str| {
            let profile = frozen(name);
            assert_eq!(profile.format, 10, "{name}");
            let (migrated, unknown, _) =
                crate::themes::migrate_profile_to_current(profile).expect("migrates");
            assert!(unknown.is_empty(), "{name}: {unknown:?}");
            migrated
        };
        let golden = golden();
        let gloof = migrate("gloof");
        let mut failures = Vec::new();
        check(&golden, "starter", &BTreeMap::new(), &mut failures);
        for case in golden.keys() {
            // Daylight was born in format 12: it has no format 10 document to migrate.
            if case == "starter" || crate::themes::BORN_AFTER_THE_GOLDENS.contains(&case.as_str()) {
                continue;
            }
            let values = match case.strip_prefix("gloof+") {
                Some(layer) => {
                    let layer = migrate(layer);
                    assert_eq!(layer.kind, ThemeProfileKind::Layer);
                    let mut composed = gloof.values.clone();
                    composed.extend(layer.values);
                    composed
                }
                None => migrate(case).values,
            };
            check(&golden, case, &values, &mut failures);
        }
        // A layer composes over a base it does not know. `separator-appearance` set only the opacity of
        // the separator border: over Gloof, which colours that border itself, the migrated layer
        // fades the registry colour instead (the only such case among the shipped documents). The
        // layer shipped in `mods/` is written for Gloof and has no difference (see above).
        let known: Vec<String> = [
            "bar.modules.separator.border.color",
            "dock.modules.separator.border.color",
            "modules.separator.border.color",
        ]
        .iter()
        .map(|id| format!("gloof+separator-appearance-layer: {id}"))
        .collect();
        let unexpected: Vec<&str> = failures
            .iter()
            .map(String::as_str)
            .filter(|failure| {
                !known
                    .iter()
                    .any(|known| failure.starts_with(known.as_str()))
            })
            .collect();
        assert!(
            unexpected.is_empty(),
            "{} difference(s):\n{}",
            unexpected.len(),
            unexpected.join("\n")
        );
        assert_eq!(
            failures.len(),
            known.len(),
            "the known layer limit changed: {failures:#?}"
        );
    }
}
