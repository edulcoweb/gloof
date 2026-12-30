//! Theme format 15 → 16: the layer opacity leaves the Theme.
//!
//! Format 11 kept seven layer opacities, the background of the Shell, the Bar, the Dock
//! and the four Surfaces: the renderer multiplied the tint, the grain and the highlight of the layer
//! by it. That was the fourth factor applied to the same tint (token alpha × `material.opacity` ×
//! colour alpha × layer opacity), with no hold left when the tint is faint. This removes it: the
//! transparency of a background is the alpha of its tint, the grain and the highlight keep their own
//! opacity. A Theme written before must render the same after, so this step folds the effective
//! layer opacity `L` of every object into what it faded:
//!
//! - the tint: `alpha' = alpha × L`, also when the tint is a reference, where the factor is written
//!   into the expression (`calc({material.opacity} * 0.51 * 100%)`);
//! - the grain and the highlight opacities, when the object draws them (not zero);
//! - the Launcher's own tint, which the Flyout's layer opacity faded too.
//!
//! `L` is inherited the way the former registry inherited it: the Bar, the Dock and
//! `surfaces.common` from the Shell, the three Surfaces from `surfaces.common`, the Shell from 1.
//! A value an object does not set is inherited from its parent: it is only written when the
//! object's `L` differs from its parent's, otherwise the parent's folded value already carries it.
//! The keys of the layer opacities are removed, and a value that named one reads what it was.
//!
//! A layer (a document of kind `layer`) composes over a base it does not know: what it does not
//! set is taken from the registry default, as the format 11 migration did, and journaled.

use std::collections::BTreeMap;

use loof_registry::{Kind, Registry};
use loof_style::color_alpha::{AlphaPart, format_color_alpha};

use crate::theme_alpha::{combine, split, trim_number};

/// One object that had a layer opacity.
struct Layer {
    /// The id prefix of the object (`surfaces.flyout`).
    object: &'static str,
    /// The object its layer opacity, tint, grain and highlight were inherited from.
    parent: Option<&'static str>,
    /// The id of its layer opacity, then its former names (CSS custom properties, a former id).
    names: &'static [&'static str],
}

/// The seven objects, parents first.
const LAYERS: &[Layer] = &[
    Layer {
        object: "shell",
        parent: None,
        names: &["shell.background.opacity", "--shell-background-opacity"],
    },
    Layer {
        object: "bar",
        parent: Some("shell"),
        names: &["bar.background.opacity", "--bar-background-opacity"],
    },
    Layer {
        object: "dock",
        parent: Some("shell"),
        names: &[
            "dock.background.opacity",
            "--dock-frame-background-opacity",
            "dock.frame.background.opacity",
        ],
    },
    Layer {
        object: "surfaces.common",
        parent: Some("shell"),
        names: &[
            "surfaces.common.background.opacity",
            "--popup-surface-background-opacity",
        ],
    },
    Layer {
        object: "surfaces.flyout",
        parent: Some("surfaces.common"),
        names: &[
            "surfaces.flyout.background.opacity",
            "--flyout-background-opacity",
        ],
    },
    Layer {
        object: "surfaces.overlay",
        parent: Some("surfaces.common"),
        names: &[
            "surfaces.overlay.background.opacity",
            "--overlay-background-opacity",
        ],
    },
    Layer {
        object: "surfaces.panel",
        parent: Some("surfaces.common"),
        names: &[
            "surfaces.panel.background.opacity",
            "--panel-background-opacity",
        ],
    },
];

/// The decoration of a background, faded with its tint: `<object>.background.<leaf>`.
const DECOR: &[&str] = &["grain.opacity", "highlight-opacity"];

/// The Launcher's own tint: the layer opacity of the Flyout it borrows faded it.
const LAUNCHER_TINT: &str = "launcher.background.color";
const LAUNCHER_HOST: &str = "surfaces.flyout";
const LAUNCHER_FULLSCREEN_HOST: &str = "surfaces.overlay";

fn layer(object: &str) -> &'static Layer {
    LAYERS
        .iter()
        .find(|layer| layer.object == object)
        .expect("one of the seven objects")
}

/// The object whose layer opacity `name` is (its id, a CSS name or a former id).
fn layer_of_name(name: &str) -> Option<&'static Layer> {
    LAYERS.iter().find(|layer| layer.names.contains(&name))
}

fn is_one(alpha: &AlphaPart) -> bool {
    matches!(alpha, AlphaPart::Fixed(value) if (value - 1.0).abs() < 0.000_5)
}

fn same(a: &AlphaPart, b: &AlphaPart) -> bool {
    match (a, b) {
        (AlphaPart::Fixed(x), AlphaPart::Fixed(y)) => (x - y).abs() < 0.000_5,
        (AlphaPart::Linked(x), AlphaPart::Linked(y)) => x == y,
        _ => false,
    }
}

/// Every layer opacity, read once from the document being migrated.
struct Factors {
    by_object: BTreeMap<&'static str, AlphaPart>,
}

impl Factors {
    fn read(old: &BTreeMap<String, String>, journal: &mut Vec<String>) -> Self {
        let mut by_object: BTreeMap<&'static str, AlphaPart> = BTreeMap::new();
        for layer in LAYERS {
            let inherited = layer
                .parent
                .map_or(AlphaPart::Fixed(1.0), |parent| by_object[parent].clone());
            let own = layer
                .names
                .iter()
                .find_map(|name| old.get(*name).map(|raw| (*name, raw)));
            let factor = match own {
                None => inherited,
                Some((name, raw)) => match read_factor(old, raw, 0) {
                    Ok(factor) => factor,
                    Err(reason) => {
                        journal.push(format!(
                            "{name}: dropped, {reason}; read as the opacity it inherited"
                        ));
                        inherited
                    }
                },
            };
            by_object.insert(layer.object, factor);
        }
        Self { by_object }
    }

    fn of(&self, object: &str) -> &AlphaPart {
        &self.by_object[object]
    }
}

/// The factor a document value stands for: a number, a percentage, another layer opacity or an
/// opacity of the Theme (`{material.opacity}`), which stays linked.
fn read_factor(
    old: &BTreeMap<String, String>,
    raw: &str,
    depth: usize,
) -> Result<AlphaPart, String> {
    let text = raw.trim();
    if let Ok(number) = text.parse::<f32>() {
        return Ok(AlphaPart::Fixed(number.clamp(0.0, 1.0)));
    }
    if let Some(percent) = text
        .strip_suffix('%')
        .and_then(|number| number.trim().parse::<f32>().ok())
    {
        return Ok(AlphaPart::Fixed((percent / 100.0).clamp(0.0, 1.0)));
    }
    if let Some(id) = text
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
    {
        if let Some(target) = layer_of_name(id) {
            if depth > 8 {
                return Err(format!("`{id}` refers to itself"));
            }
            let own = target.names.iter().find_map(|name| old.get(*name));
            return match (own, target.parent) {
                (Some(raw), _) => read_factor(old, raw, depth + 1),
                (None, Some(parent)) => {
                    read_factor(old, &format!("{{{}}}", layer(parent).names[0]), depth + 1)
                }
                (None, None) => Ok(AlphaPart::Fixed(1.0)),
            };
        }
        if Registry
            .param(id)
            .is_some_and(|param| param.kind == Kind::Number)
        {
            return Ok(AlphaPart::Linked(id.to_owned()));
        }
        return Err(format!("it refers to `{id}`, which is not an opacity"));
    }
    Err(format!("`{text}` is not a number or a reference"))
}

/// The factor as a term of a product: `0.51`, `{material.opacity}`.
fn term(factor: &AlphaPart) -> String {
    match factor {
        AlphaPart::Fixed(value) => trim_number(*value),
        AlphaPart::Linked(id) => format!("{{{id}}}"),
    }
}

/// A colour (`base` at its own alpha `own`) with its alpha multiplied by `factor`.
fn faded_color(base: &str, own: &AlphaPart, factor: &AlphaPart) -> String {
    match (own, factor) {
        (AlphaPart::Fixed(_), AlphaPart::Fixed(_)) => combine(base, own, factor),
        (own, factor) if is_one(own) => format_color_alpha(base, factor),
        (own, factor) if is_one(factor) => format_color_alpha(base, own),
        (own, factor) => format!(
            "color-mix(in srgb, {} calc({} * {} * 100%), transparent)",
            base.trim(),
            term(own),
            term(factor)
        ),
    }
}

/// An opacity value (`raw`, as written) multiplied by `factor`.
fn faded_number(raw: &str, factor: &AlphaPart, journal: &mut Vec<String>, id: &str) -> String {
    let text = raw.trim();
    let own = if let Ok(number) = text.parse::<f32>() {
        Some(AlphaPart::Fixed(number))
    } else {
        text.strip_prefix('{')
            .and_then(|rest| rest.strip_suffix('}'))
            .map(|id| AlphaPart::Linked(id.to_owned()))
    };
    match (own, factor) {
        (Some(AlphaPart::Fixed(a)), AlphaPart::Fixed(b)) => trim_number(a * b),
        (Some(own), factor) => format!("calc({} * {})", term(&own), term(factor)),
        (None, factor) => {
            let inner = text
                .strip_prefix("calc(")
                .and_then(|rest| rest.strip_suffix(')'))
                .unwrap_or(text);
            journal.push(format!(
                "{id}: `{text}` multiplied by the layer opacity as a product"
            ));
            format!("calc({inner} * {})", term(factor))
        }
    }
}

/// Whether an opacity value is zero, so that fading it changes nothing: a number, or a reference to
/// an opacity the document sets to zero (`{material.grain.opacity}`).
fn is_zero(old: &BTreeMap<String, String>, raw: &str, depth: usize) -> bool {
    let text = raw.trim();
    if let Some(id) = text
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
    {
        return depth < 8
            && old
                .get(id)
                .is_some_and(|value| is_zero(old, value, depth + 1));
    }
    text.trim_end_matches('%')
        .parse::<f32>()
        .is_ok_and(|value| value.abs() < 0.000_05)
}

/// The value `<object>.background.<leaf>` had before the fold: the document's, else its parent's,
/// else the registry default of the Shell's.
fn old_value(old: &BTreeMap<String, String>, object: &str, leaf: &str) -> Option<String> {
    let id = format!("{object}.background.{leaf}");
    if let Some(raw) = old.get(&id) {
        return Some(raw.clone());
    }
    match layer(object).parent {
        Some(parent) => old_value(old, parent, leaf),
        None => Registry.param(&id).map(|param| param.default.to_owned()),
    }
}

/// Folds the layer opacities into the tints, the grains and the highlights (see the module
/// documentation). `values` is a document of format 15 or older, its keys already ids; returns the
/// journal, and removes from `unknown` the CSS names it handled. It runs once, when the format number
/// goes from 15 or less to 16.
pub(crate) fn fold_layer_opacity(
    values: &mut BTreeMap<String, String>,
    is_layer: bool,
    unknown: &mut Vec<String>,
) -> Vec<String> {
    let old = values.clone();
    let mut journal = Vec::new();
    let factors = Factors::read(&old, &mut journal);
    let layer_note = |line: &mut String, inherited: bool| {
        if is_layer && inherited {
            line.push_str(" [layer: the value below is assumed to be the default one]");
        }
    };

    for object in LAYERS {
        let factor = factors.of(object.object);
        let parent_factor = object.parent.map(|parent| factors.of(parent));
        // A value the object sets needs folding unless the factor is 1. A value it does not set
        // follows its parent's, already folded with the parent's factor: it needs writing only when
        // the two factors differ.
        let needs_fold = |own_set: bool| {
            if own_set {
                !is_one(factor)
            } else {
                match parent_factor {
                    Some(parent) => !same(factor, parent),
                    None => !is_one(factor),
                }
            }
        };

        let color_id = format!("{}.background.color", object.object);
        let own_color = old.get(&color_id);
        if needs_fold(own_color.is_some())
            && let Some(raw) = old_value(&old, object.object, "color")
        {
            if raw.trim_start().starts_with("var(") {
                journal.push(format!(
                    "{color_id}: `{raw}` left as written, the layer opacity is dropped"
                ));
            } else {
                let (base, own) = split(&raw);
                let text = faded_color(&base, &own, factor);
                let mut line = format!(
                    "{color_id}: folded the layer opacity {} into the colour ({} -> {text})",
                    term(factor),
                    own_color.map_or("inherited", String::as_str)
                );
                layer_note(&mut line, own_color.is_none());
                journal.push(line);
                values.insert(color_id, text);
            }
        }

        for leaf in DECOR {
            let id = format!("{}.background.{leaf}", object.object);
            let own = old.get(&id);
            if !needs_fold(own.is_some()) {
                continue;
            }
            let Some(raw) = old_value(&old, object.object, leaf) else {
                continue;
            };
            if is_zero(&old, &raw, 0) {
                continue;
            }
            let text = faded_number(&raw, factor, &mut journal, &id);
            let mut line = format!(
                "{id}: folded the layer opacity {} ({} -> {text})",
                term(factor),
                own.map_or("inherited", String::as_str)
            );
            layer_note(&mut line, own.is_none());
            journal.push(line);
            values.insert(id, text);
        }
    }

    // The Launcher's own tint was faded by the Flyout's layer opacity (or the Overlay's when the
    // Launcher is fullscreen, which the Theme does not know). Not set, it follows the Flyout tint,
    // folded already.
    if let Some(raw) = old.get(LAUNCHER_TINT) {
        let factor = factors.of(LAUNCHER_HOST);
        if !is_one(factor) && !raw.trim_start().starts_with("var(") {
            let (base, own) = split(raw);
            let text = faded_color(&base, &own, factor);
            journal.push(format!(
                "{LAUNCHER_TINT}: folded the Flyout layer opacity {} into the colour ({raw} -> {text})",
                term(factor)
            ));
            values.insert(LAUNCHER_TINT.to_owned(), text);
        }
        if !same(
            factors.of(LAUNCHER_HOST),
            factors.of(LAUNCHER_FULLSCREEN_HOST),
        ) {
            journal.push(format!(
                "{LAUNCHER_TINT}: the fullscreen Launcher was faded by the Overlay layer opacity {}, \
                 it now draws the Flyout's",
                term(factors.of(LAUNCHER_FULLSCREEN_HOST))
            ));
        }
    }

    for layer in LAYERS {
        for name in layer.names {
            values.remove(*name);
        }
        unknown.retain(|entry| !layer.names.contains(&entry.as_str()));
    }

    // A value that still names a layer opacity (`calc({shell.background.opacity} * 2)`) reads what
    // it was.
    let keys: Vec<String> = values.keys().cloned().collect();
    for key in keys {
        let value = &values[&key];
        if !value.contains('{') {
            continue;
        }
        let mut rewritten = value.clone();
        for layer in LAYERS {
            for name in layer.names {
                let reference = format!("{{{name}}}");
                if rewritten.contains(&reference) {
                    let text = term(factors.of(layer.object));
                    journal.push(format!("{key}: `{reference}` read as {text}"));
                    rewritten = rewritten.replace(&reference, &text);
                }
            }
        }
        if &rewritten != value {
            values.insert(key, rewritten);
        }
    }
    journal
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    fn fold(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        let mut values = doc(pairs);
        fold_layer_opacity(&mut values, false, &mut Vec::new());
        values
    }

    #[test]
    fn a_document_without_a_layer_opacity_is_unchanged() {
        let pairs = [
            ("bar.background.color", "#11223380"),
            ("surfaces.common.background.grain.opacity", "0.2"),
        ];
        assert_eq!(fold(&pairs), doc(&pairs));
    }

    #[test]
    fn an_object_layer_opacity_is_folded_into_its_own_colour_grain_and_highlight() {
        let folded = fold(&[
            ("bar.background.opacity", "0.5"),
            ("bar.background.color", "#11223380"),
            ("bar.background.grain.opacity", "0.2"),
            ("bar.background.highlight-opacity", "0"),
        ]);
        assert_eq!(folded["bar.background.color"], "#11223340");
        assert_eq!(folded["bar.background.grain.opacity"], "0.1");
        assert_eq!(folded["bar.background.highlight-opacity"], "0");
        assert!(!folded.contains_key("bar.background.opacity"));
        // The Shell and the other objects are untouched.
        assert!(!folded.contains_key("shell.background.color"));
        assert!(!folded.contains_key("dock.background.color"));
    }

    #[test]
    fn an_inherited_tint_is_written_where_the_factor_differs_from_the_parent() {
        let folded = fold(&[
            ("shell.background.opacity", "0.4"),
            ("shell.background.color", "#000000"),
            ("dock.background.opacity", "0.8"),
        ]);
        assert_eq!(folded["shell.background.color"], "#00000066");
        // The Bar and the Surfaces inherit the folded Shell tint, at the Shell's factor.
        assert!(!folded.contains_key("bar.background.color"));
        assert!(!folded.contains_key("surfaces.common.background.color"));
        // The Dock had its own factor over the Shell's colour.
        assert_eq!(folded["dock.background.color"], "#000000cc");
    }

    #[test]
    fn a_linked_alpha_takes_the_factor_into_its_expression() {
        let folded = fold(&[("surfaces.common.background.opacity", "0.51")]);
        assert_eq!(
            folded["surfaces.common.background.color"],
            "color-mix(in srgb, {palette.plane.surface} calc({material.opacity} * 0.51 * 100%), transparent)"
        );
        assert_eq!(
            folded["surfaces.common.background.grain.opacity"],
            "calc({material.grain.opacity} * 0.51)"
        );
    }

    #[test]
    fn a_reference_to_a_layer_opacity_reads_what_it_was() {
        let folded = fold(&[
            ("shell.background.opacity", "0.5"),
            ("bar.background.opacity", "{shell.background.opacity}"),
            (
                "bar.background.blur-radius",
                "calc({bar.background.opacity} * 4px)",
            ),
        ]);
        assert_eq!(folded["bar.background.blur-radius"], "calc(0.5 * 4px)");
        assert!(!folded.contains_key("bar.background.opacity"));
        // The Bar's factor is the Shell's: its tint follows the folded Shell tint.
        assert!(!folded.contains_key("bar.background.color"));
    }

    #[test]
    fn the_launcher_tint_follows_the_flyout_factor() {
        let folded = fold(&[
            ("surfaces.flyout.background.opacity", "0.5"),
            ("launcher.background.color", "#ffffff"),
        ]);
        assert_eq!(
            folded["launcher.background.color"],
            "rgba(255, 255, 255, 0.5)"
        );
    }

    /// The layer opacity of `object` in a format 15 document, read the way the renderer inherited
    /// it (written independently of [`Factors`], for the proof below).
    fn renderer_factor(values: &BTreeMap<String, String>, object: &str) -> f32 {
        let layer = layer(object);
        let inherited = || {
            layer
                .parent
                .map_or(1.0, |parent| renderer_factor(values, parent))
        };
        match values.get(layer.names[0]).map(|raw| raw.trim()) {
            None => inherited(),
            Some(raw) => match raw.parse::<f32>() {
                Ok(number) => number,
                Err(_) => {
                    let parent = raw
                        .strip_prefix('{')
                        .and_then(|rest| rest.strip_suffix(".background.opacity}"))
                        .expect("a number or a layer opacity");
                    renderer_factor(values, parent)
                }
            },
        }
    }

    /// E0 of the study as a test: for every format 15 document, every object draws the same
    /// tint, grain and highlight before and after the migration, to 1/255. Before is the renderer of
    /// format 15: the resolved value multiplied by the layer opacity; after is the resolved value.
    #[test]
    fn the_format_15_documents_draw_the_same_after_the_migration() {
        use loof_style::Value;
        let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/theme-alpha/format-15");
        let resolution = crate::style::LegacyResolution::new();
        let mut names: Vec<_> = std::fs::read_dir(&directory)
            .expect("the format 15 documents")
            .map(|entry| entry.unwrap().path())
            .collect();
        names.sort();
        assert_eq!(names.len(), 4, "{names:?}");
        let mut failures = Vec::new();
        for path in names {
            let body = std::fs::read_to_string(&path).unwrap();
            let profile: crate::themes::ThemeProfile = toml::from_str(&body).unwrap();
            assert_eq!(profile.format, 15, "{}", path.display());
            let mut without_layers = profile.values.clone();
            for layer in LAYERS {
                for name in layer.names {
                    without_layers.remove(*name);
                }
            }
            let before = resolution.resolve(&without_layers);
            let (migrated, unknown, _) =
                crate::themes::migrate_profile_to_current(profile.clone()).expect("migrates");
            assert!(unknown.is_empty(), "{}: {unknown:?}", profile.id);
            assert!(
                LAYERS
                    .iter()
                    .flat_map(|layer| layer.names.iter())
                    .all(|name| !migrated.values.values().any(|v| v.contains(name))
                        && !migrated.values.contains_key(*name)),
                "{}: a layer opacity is left",
                profile.id
            );
            let after = resolution.resolve(&migrated.values);
            let mut ids: Vec<(String, f32)> = Vec::new();
            for layer in LAYERS {
                let factor = renderer_factor(&profile.values, layer.object);
                ids.push((format!("{}.background.color", layer.object), factor));
                // The highlight is not drawn any more: its folded value is not compared.
                for leaf in DECOR.iter().filter(|leaf| **leaf != "highlight-opacity") {
                    ids.push((format!("{}.background.{leaf}", layer.object), factor));
                }
            }
            ids.push((
                LAUNCHER_TINT.to_owned(),
                renderer_factor(&profile.values, LAUNCHER_HOST),
            ));
            for (id, factor) in ids {
                let (Some(was), Some(is)) = (before.get(&id), after.get(&id)) else {
                    failures.push(format!("{}: {id} is not resolved", profile.id));
                    continue;
                };
                let close = |a: f32, b: f32| (a - b).abs() <= 1.0 / 255.0;
                let same = match (was, is) {
                    (Value::Color(was), Value::Color(is)) => {
                        (was.a * factor < 1.0 / 255.0 && is.a < 1.0 / 255.0)
                            || (close(was.r, is.r)
                                && close(was.g, is.g)
                                && close(was.b, is.b)
                                && close(was.a * factor, is.a))
                    }
                    (Value::Number(was), Value::Number(is)) => close(was * factor, is),
                    _ => false,
                };
                if !same {
                    failures.push(format!(
                        "{}: {id}\n    before {was:?} x {factor}\n    after  {is:?}",
                        profile.id
                    ));
                }
            }
            // A user's untouched copy of Daylight becomes the Daylight shipped now but for the
            // Surface tint, which the owner made a real one afterwards, and the values he
            // changed since in his own profile, with the Timer ring track that palette
            // needed: the update offers them. The copy still writes the highlight opacities that
            // was retired, which Daylight no longer does.
            if profile.id == "daylight" {
                let shipped = crate::themes::bundled_profiles()
                    .into_iter()
                    .find(|profile| profile.id == "daylight")
                    .expect("Daylight is shipped");
                let tint = "surfaces.common.background.color";
                let later = [
                    "bar.background.highlight-opacity",
                    "dock.background.highlight-opacity",
                    "dock.frame.border.color",
                    "dock.modules.applications.indicators.counter.background-color",
                    "dock.modules.applications.indicators.counter.dot.color",
                    "dock.modules.applications.indicators.counter.shadow.color",
                    "icons.pack",
                    "material.highlight-opacity",
                    "modules.applications.icons.idle-opacity",
                    // The chips keep their text when they start following the Bar's.
                    "modules.common.chip.text.color",
                    "modules.datetime.flyout.ring.background.color",
                    "modules.separator.background.color",
                    "palette.feedback.danger",
                    "palette.feedback.info",
                    "palette.feedback.ok",
                    "palette.feedback.warn",
                    "palette.primary.200",
                    "palette.primary.300",
                    "palette.primary.400",
                    "palette.primary.500",
                    "palette.primary.600",
                    "palette.primary.700",
                    "shell.background.color",
                    "shell.background.highlight-opacity",
                    "shell.background.veil.color",
                    "surfaces.common.background.highlight-opacity",
                    "surfaces.common.frame.border.color",
                ];
                let mut migrated = migrated.values.clone();
                let mut shipped = shipped.values;
                assert_ne!(migrated.remove(tint), shipped.remove(tint));
                for key in later {
                    migrated.remove(key);
                    shipped.remove(key);
                }
                // Daylight's Effects settings came later too.
                shipped.retain(|key, _| !key.starts_with("effects."));
                assert_eq!(migrated, shipped);
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn the_css_names_are_handled() {
        let mut values = doc(&[("--dock-frame-background-opacity", "0.5")]);
        let mut unknown = vec!["--dock-frame-background-opacity".to_owned()];
        fold_layer_opacity(&mut values, false, &mut unknown);
        assert!(unknown.is_empty());
        assert!(!values.contains_key("--dock-frame-background-opacity"));
        assert!(values.contains_key("dock.background.color"));
    }
}
