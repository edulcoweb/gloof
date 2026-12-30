//! Translation between legacy CSS custom-property names and canonical registry ids. Since format 4
//! ([`crate::themes`]), a Theme profile's `values` map is keyed by
//! canonical registry id (`"dock.items.radius"`), not by CSS custom-property name
//! (`"--dock-item-radius"`). Everything inside `crate::themes` (composition, sparse diffing,
//! snapshots) is generic `BTreeMap<String, String>` plumbing and does not care which key space it
//! moves data in.
//!
//! This module was also the single translation point at the boundary
//! with Settings, which still spoke CSS names over IPC. Then that boundary itself moved to
//! ids end to end (`crate::settings`'s `settings.theme.preview`/`.save`/import/export), so what's
//! left here are the lookups other call sites genuinely still need in CSS-name terms: the Theme
//! document format migrations (`crate::themes` reads a stored format 1 to 3 profile keyed by CSS
//! name and rewrites it to ids), and `crate::effects`' own `[values]` binding (a *different*,
//! still CSS-named wire format: the `var(--name)` text an Effect writes into its style layer).

use std::collections::BTreeMap;

use loof_style::registry::Registry;

/// Canonical id for a legacy CSS custom-property name, or `None` when the registry doesn't
/// recognize it (an orphaned/unused property, or free-form user CSS with no registry meaning).
/// Only ever matches an *unqualified* alias: a qualified one (`"bar.css:--bg"`) only served a
/// file-scoped CSS read, which a Theme document — carrying only editable tokens — never produces
/// as a literal key.
pub(crate) fn id_for_css_name(name: &str) -> Option<&'static str> {
    Registry.by_alias(name).map(|param| param.id)
}

/// First CSS alias of a canonical id, dequalified — the inverse of [`id_for_css_name`]. Mirrors
/// `loof_style::derive::own_name`'s convention (strip a `qualifier:` prefix, fall back to the id
/// itself when the param has no CSS alias at all — true only for a handful of params introduced
/// directly by the registry, never for a token a v3 Theme document could have carried).
pub(crate) fn css_name_for_id(id: &str) -> Option<&'static str> {
    Registry.param(id).map(|param| match param.aliases.first() {
        Some(alias) => alias.rsplit(':').next().unwrap_or(alias),
        None => param.id,
    })
}

/// Renames every key of a CSS-name-keyed map to its canonical registry id. A name the registry
/// doesn't recognize keeps its original key (an unknown key is kept as it
/// is) and is also returned in `unknown`, in encounter order, for the caller to log/report.
pub(crate) fn to_ids(values: BTreeMap<String, String>) -> (BTreeMap<String, String>, Vec<String>) {
    let mut renamed = BTreeMap::new();
    let mut unknown = Vec::new();
    for (name, value) in values {
        match id_for_css_name(&name) {
            Some(id) => {
                renamed.insert(id.to_owned(), value);
            }
            None => {
                unknown.push(name.clone());
                renamed.insert(name, value);
            }
        }
    }
    (renamed, unknown)
}

/// Reads the `var(--name[, fallback])` call that starts at byte `start` of `text`: `(name, fallback,
/// end)`, `end` being just past the closing parenthesis. `None` when `text` has no such call there
/// (`var(` followed by anything but a `--name`, an unbalanced call).
fn var_call_at(text: &str, start: usize) -> Option<(&str, Option<&str>, usize)> {
    let rest = text[start..].strip_prefix("var(")?;
    let offset = start + 4;
    let inner = rest.trim_start();
    let name_start = offset + (rest.len() - inner.len());
    let name_len = inner
        .strip_prefix("--")
        .map(|after| {
            2 + after
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
                .unwrap_or(after.len())
        })
        .filter(|len| *len > 2)?;
    let name = &text[name_start..name_start + name_len];
    let after_name = text[name_start + name_len..].trim_start();
    let cursor = text.len() - after_name.len();
    match after_name.chars().next()? {
        ')' => Some((name, None, cursor + 1)),
        ',' => {
            // The fallback runs to the closing parenthesis of this call, nested calls included.
            let mut depth = 1usize;
            for (index, character) in after_name.char_indices().skip(1) {
                match character {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            let fallback = after_name[1..index].trim();
                            return Some((name, Some(fallback), cursor + index + 1));
                        }
                    }
                    _ => {}
                }
            }
            None
        }
        _ => None,
    }
}

/// Rewrites the legacy `var(--alias)` references of a Theme value into the canonical ones: a value
/// that is exactly one reference becomes `{id}` (what the editor reads as
/// « ↖ Palette · Background »), a reference inside an expression becomes `var({id})`, the form every
/// composed registry default already uses, and a fallback is kept as written, its own references
/// rewritten too. An alias the registry does not know is left as written and returned in `unknown`.
fn canonicalize_value(value: &str, unknown: &mut Vec<String>) -> String {
    let trimmed = value.trim();
    if let Some((name, _, end)) = var_call_at(trimmed, 0)
        && end == trimmed.len()
        && let Some(id) = id_for_css_name(name)
    {
        return format!("{{{id}}}");
    }
    let mut out = String::with_capacity(value.len());
    let mut index = 0;
    while index < value.len() {
        let at_call = value[index..].starts_with("var(")
            && !value[..index]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if at_call && let Some((name, fallback, end)) = var_call_at(value, index) {
            let fallback = fallback.map(|text| canonicalize_value(text, unknown));
            match id_for_css_name(name) {
                Some(id) => {
                    out.push_str("var({");
                    out.push_str(id);
                    out.push('}');
                }
                None => {
                    unknown.push(name.to_owned());
                    out.push_str("var(");
                    out.push_str(name);
                }
            }
            if let Some(fallback) = fallback {
                out.push_str(", ");
                out.push_str(&fallback);
            }
            out.push(')');
            index = end;
            continue;
        }
        let character = value[index..].chars().next().expect("index is in bounds");
        out.push(character);
        index += character.len_utf8();
    }
    out
}

/// Canonicalizes every value of a Theme document (see [`canonicalize_value`]). Idempotent. Returns
/// the legacy names that no registry param answers to (`"<id>: --name"`), their `var()` left as
/// written for the caller's loss report. A value that would point at its own key is left as written
/// too: a reference to itself is a cycle for the editor, while the legacy `var(--x)` read the layer
/// below.
pub(crate) fn canonicalize_values(values: &mut BTreeMap<String, String>) -> Vec<String> {
    let mut report = Vec::new();
    for (id, value) in values.iter_mut() {
        if !value.contains("var(") {
            continue;
        }
        let mut unknown = Vec::new();
        let rewritten = canonicalize_value(value, &mut unknown);
        let cycle = rewritten.contains(&format!("{{{id}}}"));
        for name in unknown {
            report.push(format!("{id}: {name}"));
        }
        if cycle {
            report.push(format!("{id}: refers to itself"));
            continue;
        }
        *value = rewritten;
    }
    report
}

/// Rewrites every `{former.id}` reference of `value` into the id that replaced it. A reference is the
/// whole value (`{id}`) or sits inside an expression (`var({id})`, `calc({id} * 2)`); text outside
/// braces is never touched.
pub(crate) fn rename_references(value: &str, renames: &BTreeMap<&str, &str>) -> Option<String> {
    if !value.contains('{') {
        return None;
    }
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    let mut changed = false;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let id = &after[..end];
        match renames.get(id) {
            Some(current) => {
                out.push('{');
                out.push_str(current);
                out.push('}');
                changed = true;
            }
            None => {
                out.push('{');
                out.push_str(id);
                out.push('}');
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    changed.then_some(out)
}

/// Theme format 8: a parameter the registry renamed keeps its former id as an alias
/// (migration by aliases), and a stored document follows it. Every key that is a former
/// id becomes the id that replaced it, and every `{former.id}` reference inside a value is rewritten
/// to the new id. When the document already holds the new key, that one wins and the former one is
/// dropped (the user edited it after the rename). Returns how many keys were renamed. Idempotent.
pub(crate) fn rename_former_ids(values: &mut BTreeMap<String, String>) -> usize {
    let registry = Registry;
    let renames: BTreeMap<&str, &str> = registry
        .former_ids()
        .map(|(former, param)| (former, param.id))
        .collect();
    if renames.is_empty() {
        return 0;
    }
    let mut renamed = 0;
    for (former, current) in &renames {
        if let Some(value) = values.remove(*former) {
            values.entry((*current).to_owned()).or_insert(value);
            renamed += 1;
        }
    }
    for value in values.values_mut() {
        if let Some(rewritten) = rename_references(value, &renames) {
            *value = rewritten;
        }
    }
    renamed
}

/// Presents an id-keyed map back as CSS-name-keyed. The Theme IPC protocol itself stopped needing
/// this (`settings.rs` submits and reads ids end to end) — kept
/// `#[cfg(test)]` only, for the round-trip test of [`to_ids`]. A key that isn't a known registry id
/// (already a bare CSS name kept as-is by a prior [`to_ids`] on an unrecognized legacy key) passes
/// through unchanged.
#[cfg(test)]
pub(crate) fn to_css_names(values: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    values
        .iter()
        .map(|(id, value)| {
            let name = css_name_for_id(id).unwrap_or(id.as_str());
            (name.to_owned(), value.clone())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_css_name_resolves_to_its_canonical_id() {
        assert_eq!(
            id_for_css_name("--dock-item-radius"),
            Some("dock.items.radius")
        );
    }

    #[test]
    fn unknown_css_name_has_no_id() {
        assert_eq!(id_for_css_name("--not-a-real-token"), None);
    }

    #[test]
    fn to_ids_renames_known_keys_and_reports_unknown_ones() {
        let values = BTreeMap::from([
            ("--dock-item-radius".to_owned(), "28px".to_owned()),
            ("--not-a-real-token".to_owned(), "1".to_owned()),
        ]);
        let (renamed, unknown) = to_ids(values);
        assert_eq!(renamed["dock.items.radius"], "28px");
        assert_eq!(renamed["--not-a-real-token"], "1");
        assert_eq!(unknown, ["--not-a-real-token"]);
    }

    #[test]
    fn to_ids_then_to_css_names_round_trips_known_keys() {
        let values = BTreeMap::from([("--dock-item-radius".to_owned(), "28px".to_owned())]);
        let (renamed, unknown) = to_ids(values);
        assert!(unknown.is_empty());
        let back = to_css_names(&renamed);
        assert_eq!(back["--dock-item-radius"], "28px");
    }

    #[test]
    fn css_name_for_id_falls_back_to_the_id_when_unknown() {
        assert_eq!(css_name_for_id("not.a.real.id"), None);
    }

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn a_pure_var_becomes_the_canonical_reference() {
        let mut values = map(&[
            ("dock.items.shadow.color", "var(--bg)"),
            ("dock.items.radius", " var( --radius-sm ) "),
            ("bar.background.color", "var(--surface, #0e0f13)"),
        ]);
        let unknown = canonicalize_values(&mut values);
        assert!(unknown.is_empty(), "{unknown:?}");
        assert_eq!(values["dock.items.shadow.color"], "{palette.plane.bg}");
        assert_eq!(values["dock.items.radius"], "{shape.radius-sm}");
        assert_eq!(values["bar.background.color"], "{palette.plane.surface}");
    }

    #[test]
    fn a_var_inside_an_expression_keeps_the_composed_form() {
        let mut values = map(&[(
            "dock.items.shadow.color",
            "color-mix(in srgb, var(--primary-500) 40%, var(--bg, #000))",
        )]);
        assert!(canonicalize_values(&mut values).is_empty());
        assert_eq!(
            values["dock.items.shadow.color"],
            "color-mix(in srgb, var({palette.primary.500}) 40%, var({palette.plane.bg}, #000))"
        );
    }

    #[test]
    fn an_unknown_alias_is_left_as_written_and_reported() {
        let mut values = map(&[
            ("dock.items.shadow.color", "var(--nope)"),
            (
                "bar.background.color",
                "color-mix(in srgb, var(--nope, var(--bg)) 40%, transparent)",
            ),
        ]);
        let unknown = canonicalize_values(&mut values);
        assert_eq!(values["dock.items.shadow.color"], "var(--nope)");
        assert_eq!(
            values["bar.background.color"],
            "color-mix(in srgb, var(--nope, {palette.plane.bg}) 40%, transparent)"
        );
        assert_eq!(
            unknown,
            [
                "bar.background.color: --nope".to_owned(),
                "dock.items.shadow.color: --nope".to_owned()
            ]
        );
    }

    #[test]
    fn canonicalizing_twice_changes_nothing_and_literals_are_untouched() {
        let mut values = map(&[
            ("dock.items.shadow.color", "var(--bg)"),
            ("dock.items.radius", "12px"),
            ("bar.background.color", "{palette.plane.raised}"),
            ("dock.items.gap", "calc(var(--radius) + 2px)"),
        ]);
        assert!(canonicalize_values(&mut values).is_empty());
        let once = values.clone();
        assert!(canonicalize_values(&mut values).is_empty());
        assert_eq!(values, once);
        assert_eq!(values["dock.items.radius"], "12px");
        assert_eq!(values["bar.background.color"], "{palette.plane.raised}");
        assert_eq!(values["dock.items.gap"], "calc(var({shape.radius}) + 2px)");
    }

    #[test]
    fn a_renamed_id_follows_its_alias_in_keys_and_in_references() {
        let mut values = map(&[
            ("dock.frame.background.color", "{palette.plane.overlay}"),
            ("dock.items.radius", "12px"),
            (
                "dock.items.background.color",
                "{dock.frame.background.color}",
            ),
            (
                "dock.items.shadow.color",
                "color-mix(in srgb, var({dock.frame.background.color}) 40%, transparent)",
            ),
        ]);
        assert_eq!(rename_former_ids(&mut values), 1);
        assert_eq!(values["dock.background.color"], "{palette.plane.overlay}");
        assert_eq!(values["dock.items.radius"], "12px");
        assert_eq!(
            values["dock.items.background.color"],
            "{dock.background.color}"
        );
        assert_eq!(
            values["dock.items.shadow.color"],
            "color-mix(in srgb, var({dock.background.color}) 40%, transparent)"
        );
        assert!(
            !values
                .keys()
                .any(|key| key.starts_with("dock.frame.background."))
        );
        // Idempotent: nothing is left to rename.
        let once = values.clone();
        assert_eq!(rename_former_ids(&mut values), 0);
        assert_eq!(values, once);
    }

    #[test]
    fn bar_module_pills_become_module_chips() {
        // Theme format 9: the "Module chips" section leaves Bar > Modules; format 11: it becomes
        // the `chip` part of the common base of the modules.
        let mut values = map(&[
            ("bar.modules.pill.enabled", "1"),
            ("bar.modules.pill.inset", "2px"),
            ("bar.modules.pill.radius", "{bar.modules.pill.inset}"),
            ("bar.modules.pill.islands", "1"),
            ("bar.modules.pill.text-color", "{palette.plane.bg}"),
        ]);
        assert_eq!(rename_former_ids(&mut values), 5);
        assert_eq!(values["modules.common.chip.enabled"], "1");
        assert_eq!(values["modules.common.chip.size.inset"], "2px");
        assert_eq!(
            values["modules.common.chip.radius"],
            "{modules.common.chip.size.inset}"
        );
        assert_eq!(values["bar.background.islands"], "1");
        assert_eq!(
            values["modules.common.chip.text.color"],
            "{palette.plane.bg}"
        );
        assert!(!values.keys().any(|key| key.starts_with("bar.modules.pill")));
    }

    #[test]
    fn the_key_a_document_already_holds_under_the_new_id_wins() {
        let mut values = map(&[
            ("dock.frame.background.color", "#000000"),
            ("dock.background.color", "#ffffff"),
        ]);
        assert_eq!(rename_former_ids(&mut values), 1);
        assert_eq!(values.len(), 1);
        assert_eq!(values["dock.background.color"], "#ffffff");
    }

    #[test]
    fn an_unknown_key_and_an_unrelated_reference_are_left_alone() {
        let mut values = map(&[
            ("dock.frame.not-a-param", "{dock.frame.also-not}"),
            ("dock.items.radius", "{shape.radius}"),
            ("dock.items.gap", "{unclosed"),
        ]);
        let before = values.clone();
        assert_eq!(rename_former_ids(&mut values), 0);
        assert_eq!(values, before);
    }

    #[test]
    fn the_css_names_of_the_dock_tint_resolve_to_the_merged_node() {
        assert_eq!(
            id_for_css_name("--dock-frame-background-color"),
            Some("dock.background.color")
        );
        let (renamed, unknown) = to_ids(map(&[("--dock-frame-background-color", "#102030")]));
        assert!(unknown.is_empty());
        assert_eq!(renamed["dock.background.color"], "#102030");
    }

    #[test]
    fn a_value_pointing_at_its_own_key_is_kept_and_reported() {
        let mut values = map(&[("dock.items.radius", "var(--dock-item-radius)")]);
        let report = canonicalize_values(&mut values);
        assert_eq!(values["dock.items.radius"], "var(--dock-item-radius)");
        assert_eq!(report, ["dock.items.radius: refers to itself".to_owned()]);
    }
}
