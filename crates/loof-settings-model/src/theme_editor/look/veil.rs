//! The veil of Acrylic and Thin: one line, `Veil`, for the three settings of the
//! node `<object>.background.veil`.
//!
//! ```text
//! [mark]  Veil                         [■ Default · 35 % · 25 %  ▾]
//!         ⛓ Shared background
//! ```
//!
//! Windows lays the veil over Acrylic and Thin, under the tint of the Theme: a color, its strength
//! (how much of the color covers the glass, 0 to 1) and its depth (the luminosity of Windows, 0 to
//! 1). The three are chosen together in one control, the color picker whose `Strength` and `Depth`
//! take the place of the alpha, and written together.
//!
//! The line is the row of the color ([`build_row`]) standing for the three keys, the way the row of
//! a `compose` block stands for its four sides: its reading says the three values once (`Default ·
//! 35 % · 25 %`), and its mark, its source, its levels that keep their own and its layer are those
//! of the three keys together. Its id is the key of the color, so that Why, the sentence after a
//! gesture and `… instead` work on it as on any line. The line only shows with Acrylic or Thin: the
//! three keys carry the `when` of the material, and a dead line is left out of a short list.
//!
//! # Cost
//!
//! Three rows ([`build_row`]) and a walk up the registry defaults of the color (a few lookups):
//! about three times a row, built at most once per list and cached with it.

use super::level::Keeper;
use super::reading::hex_of;
use super::row::{RowMark, RowMeta, RowModel, build_row};
use super::source::LookInput;
use crate::engine::js_number_to_string;
use crate::registry::{Registry, pure_alias};
use crate::theme_editor::hierarchy::label_of;

/// The last segment of a veil node (`dock.background.veil`).
const SEGMENT: &str = "veil";
/// The three settings of a veil node, in the order of the line.
const MEMBERS: [&str; 3] = ["color", "strength", "depth"];
/// What a color equal to the one the registry gives reads as.
pub const DEFAULT_NAME: &str = "Default";
/// How many registry defaults are followed to find the literal a color comes from (a cycle guard).
const MAX_HOPS: usize = 8;

/// The three values of a veil line, as the control edits them.
#[derive(Clone, Debug, PartialEq)]
pub struct Veil {
    /// The node (`dock.background.veil`).
    pub node: String,
    /// The keys of the three settings, at the level of the line.
    pub color: String,
    pub strength: String,
    pub depth: String,
    /// The color the picker edits: the references followed (`#58506e`).
    pub color_value: String,
    /// How much of the color covers the glass, from 0 to 1.
    pub strength_value: f64,
    /// How much the glass is deepened in the color, from 0 to 1.
    pub depth_value: f64,
    /// The color in words: `Default`, the name of a Theme color (`Raised`), or its code.
    pub name: String,
}

impl Veil {
    /// The three keys, the color first.
    pub fn keys(&self) -> [&str; 3] {
        [&self.color, &self.strength, &self.depth]
    }

    /// `Default · 35 % · 25 %`: the line says the three values once.
    pub fn text(&self) -> String {
        format!(
            "{} · {} · {}",
            self.name,
            percent(self.strength_value),
            percent(self.depth_value)
        )
    }

    /// What a choice writes: the color as the picker gives it (`#58506e`, `{palette.plane.raised}`),
    /// the strength and the depth as fractions with no float noise (`0.35`).
    pub fn writes(&self, color: &str, strength: f64, depth: f64) -> [(String, String); 3] {
        [
            (self.color.clone(), color.to_owned()),
            (self.strength.clone(), fraction(strength)),
            (self.depth.clone(), fraction(depth)),
        ]
    }
}

/// `35 %`: a fraction said to the nearest percent, as the color picker says an alpha.
pub fn percent(fraction: f64) -> String {
    format!("{} %", (fraction.clamp(0., 1.) * 100.).round() as i64)
}

/// `0.35`: a fraction from 0 to 1, two decimals at most.
fn fraction(value: f64) -> String {
    js_number_to_string((value.clamp(0., 1.) * 100.).round() / 100.)
}

/// The keys of the veil node `node`: its color, its strength and its depth. `None` when `node` is not
/// a node of the registry named `veil` holding the three settings.
pub fn veil_keys(registry: &Registry, node: &str) -> Option<[String; 3]> {
    if node.rsplit('.').next() != Some(SEGMENT) || registry.node(node).is_none() {
        return None;
    }
    let keys = MEMBERS.map(|member| format!("{node}.{member}"));
    let kinds = ["color", "number", "number"];
    keys.iter()
        .zip(kinds)
        .all(|(key, kind)| registry.param(key).is_some_and(|param| param.kind == kind))
        .then_some(keys)
}

/// The veil node `id` is, or that it is a setting of: `dock.background.veil` for
/// `dock.background.veil.strength`. `None` for anything else.
pub fn veil_node_of(registry: &Registry, id: &str) -> Option<String> {
    if veil_keys(registry, id).is_some() {
        return Some(id.to_owned());
    }
    let (parent, _) = id.rsplit_once('.')?;
    veil_keys(registry, parent).map(|_| parent.to_owned())
}

/// The veil a node lists as one of its lines: `dock.background.veil` under `dock.background`.
pub fn veil_under(registry: &Registry, node: &str) -> Option<String> {
    let veil = format!("{node}.{SEGMENT}");
    veil_keys(registry, &veil).map(|_| veil)
}

/// The literal the registry gives the setting `id`, its references followed: `#58506e` for
/// `bar.background.veil.color`, which follows the Shared background's.
fn registry_literal<'a>(registry: &'a Registry, id: &str) -> Option<&'a str> {
    let mut param = registry.param(id)?;
    for _ in 0..MAX_HOPS {
        match pure_alias(&param.default) {
            Some(target) => param = registry.param(target)?,
            None => return Some(param.default.as_str()),
        }
    }
    None
}

/// The color in words: the name of the Theme color it is, `Default` when it is the color the
/// registry gives, its code otherwise.
fn color_name(registry: &Registry, row: &RowModel) -> String {
    let text = &row.reading.text;
    if !row.reading.unreadable && !text.starts_with('#') {
        return text.clone();
    }
    let default = registry_literal(registry, &row.id).and_then(hex_of);
    match hex_of(&row.value) {
        Some(hex) if Some(&hex) == default.as_ref() => DEFAULT_NAME.to_owned(),
        Some(hex) => hex,
        None => text.clone(),
    }
}

/// The one sign of the three keys: the diamond when one of them changed since the save, the disc
/// when one of them is written and saved.
fn mark_of(rows: &[RowModel]) -> RowMark {
    if rows.iter().any(|row| row.mark == RowMark::Unsaved) {
        RowMark::Unsaved
    } else if rows.iter().any(|row| row.mark == RowMark::Changed) {
        RowMark::Changed
    } else {
        RowMark::None
    }
}

/// The levels that keep their own value of one of the three keys, each once.
fn keepers_of(rows: &[RowModel]) -> Vec<Keeper> {
    let mut found: Vec<Keeper> = Vec::new();
    for keeper in rows.iter().flat_map(|row| &row.keepers) {
        match found.iter_mut().find(|known| known.reach == keeper.reach) {
            Some(known) => {
                known.written |= keeper.written;
                if known.object_key.is_none() {
                    known.object_key.clone_from(&keeper.object_key);
                }
            }
            None => found.push(keeper.clone()),
        }
    }
    found
}

/// The line `Veil` of the veil node `id` is, or that `id` is a setting of (the color, in practice):
/// the row of the color standing for the three keys. `None` when `id` is no veil, or the registry
/// has no control for one of its settings. A dead line still has a row ([`RowModel::dead`]): the
/// caller filters, as for [`build_row`].
pub fn build_veil_row(input: &LookInput<'_>, id: &str) -> Option<RowModel> {
    let registry = input.registry();
    let node = veil_node_of(registry, id)?;
    let [color, strength, depth] = veil_keys(registry, &node)?;
    let rows = [
        build_row(input, &color)?,
        build_row(input, &strength)?,
        build_row(input, &depth)?,
    ];
    let number = |row: &RowModel| row.value.trim().parse::<f64>().unwrap_or(0.).clamp(0., 1.);
    let veil = Veil {
        name: color_name(registry, &rows[0]),
        color_value: rows[0].value.clone(),
        strength_value: number(&rows[1]),
        depth_value: number(&rows[2]),
        node: node.clone(),
        color,
        strength,
        depth,
    };
    let mut row = rows[0].clone();
    row.label = label_of(registry, &node);
    row.key = node;
    row.reading.text = veil.text();
    row.mark = mark_of(&rows);
    row.inherited = rows.iter().all(|member| member.inherited);
    row.meta = RowMeta {
        source: rows.iter().find_map(|member| member.meta.source.clone()),
        custom: rows.iter().any(|member| member.meta.custom),
    };
    row.provenance.written = rows.iter().any(|member| member.provenance.written);
    row.provenance.draft = rows.iter().any(|member| member.provenance.draft);
    row.keepers = keepers_of(&rows);
    row.in_layer = rows.iter().any(|member| member.in_layer);
    row.broken = rows.iter().find_map(|member| member.broken.clone());
    row.veil = Some(veil);
    Some(row)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Values;

    fn registry() -> Registry {
        let veil = |object: &str, default: [&str; 3]| {
            let when = format!("{object}.background.material in [acrylic, thin]");
            serde_json::json!([
                { "id": format!("{object}.background.veil.color"), "label": "Veil color", "kind": "color", "default": default[0], "document": "theme", "level": "simple", "when": when },
                { "id": format!("{object}.background.veil.strength"), "label": "Veil strength", "kind": "number", "default": default[1], "min": 0, "max": 1, "document": "theme", "level": "simple", "when": when },
                { "id": format!("{object}.background.veil.depth"), "label": "Veil depth", "kind": "number", "default": default[2], "min": 0, "max": 1, "document": "theme", "level": "simple", "when": when }
            ])
        };
        let mut params = vec![
            serde_json::json!({ "id": "palette.plane.raised", "label": "Raised", "kind": "color", "default": "#14161c", "document": "theme", "level": "simple" }),
            serde_json::json!({ "id": "shell.background.material", "label": "Material", "kind": "material", "default": "acrylic", "values": ["wallpaper", "acrylic", "thin"], "document": "theme", "level": "simple" }),
            serde_json::json!({ "id": "dock.background.material", "label": "Material", "kind": "material", "default": "{shell.background.material}", "values": ["wallpaper", "acrylic", "thin"], "document": "theme", "level": "simple" }),
        ];
        for list in [
            veil("shell", ["#58506e", "0.35", "0.25"]),
            veil(
                "dock",
                [
                    "{shell.background.veil.color}",
                    "{shell.background.veil.strength}",
                    "{shell.background.veil.depth}",
                ],
            ),
        ] {
            params.extend(list.as_array().cloned().unwrap_or_default());
        }
        Registry::from_value(&serde_json::json!({
            "facets": [], "roots": [], "macros": [],
            "nodes": [
                { "id": "shell", "label": "Shell", "facet": "frame" },
                { "id": "shell.background", "label": "Background", "facet": "background" },
                { "id": "shell.background.veil", "label": "Veil", "facet": "background" },
                { "id": "dock", "label": "Dock", "facet": "frame" },
                { "id": "dock.background", "label": "Background", "facet": "background" },
                { "id": "dock.background.veil", "label": "Veil", "facet": "background", "link": "shell.background.veil" }
            ],
            "params": params
        }))
        .unwrap()
    }

    fn values(entries: &[(&str, &str)]) -> Values {
        entries
            .iter()
            .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
            .collect()
    }

    fn row(registry: &Registry, draft: &Values, saved: &Values, id: &str) -> RowModel {
        build_veil_row(&LookInput::new(registry, draft, saved), id).expect("a veil line")
    }

    #[test]
    fn a_veil_is_a_node_named_veil_with_its_color_strength_and_depth() {
        let registry = registry();
        assert_eq!(
            veil_keys(&registry, "dock.background.veil"),
            Some([
                "dock.background.veil.color".to_owned(),
                "dock.background.veil.strength".to_owned(),
                "dock.background.veil.depth".to_owned(),
            ])
        );
        assert_eq!(veil_keys(&registry, "dock.background"), None);
        assert_eq!(
            veil_node_of(&registry, "dock.background.veil.depth").as_deref(),
            Some("dock.background.veil")
        );
        assert_eq!(veil_node_of(&registry, "dock.background.material"), None);
        assert_eq!(
            veil_under(&registry, "shell.background").as_deref(),
            Some("shell.background.veil")
        );
        assert_eq!(veil_under(&registry, "dock"), None);
    }

    #[test]
    fn the_line_reads_the_three_values_once_and_the_registry_color_as_default() {
        let registry = registry();
        let none = Values::new();
        let shared = row(&registry, &none, &none, "shell.background.veil.color");
        assert_eq!(shared.label, "Veil");
        assert_eq!(shared.id, "shell.background.veil.color");
        assert_eq!(shared.key, "shell.background.veil");
        assert_eq!(shared.reading.text, "Default · 35 % · 25 %");
        assert!(
            shared.meta.is_empty(),
            "the Shared background has nothing to say"
        );
        assert!(shared.inherited);
        let veil = shared.veil.expect("the three values");
        assert_eq!(veil.color_value, "#58506e");
        assert!((veil.strength_value - 0.35).abs() < 1e-9);
        assert!((veil.depth_value - 0.25).abs() < 1e-9);
        // The Dock follows it, and says so once.
        let dock = row(&registry, &none, &none, "dock.background.veil");
        assert_eq!(dock.reading.text, "Default · 35 % · 25 %");
        assert_eq!(dock.meta.text(), "⛓ Shared background");
    }

    #[test]
    fn a_theme_color_reads_by_its_name_and_a_free_one_by_its_code() {
        let registry = registry();
        let named = values(&[("shell.background.veil.color", "{palette.plane.raised}")]);
        let line = row(&registry, &named, &named, "shell.background.veil.color");
        assert_eq!(line.reading.text, "Raised · 35 % · 25 %");
        // The Dock follows the name, not the code.
        let dock = row(&registry, &named, &named, "dock.background.veil.color");
        assert_eq!(dock.reading.text, "Raised · 35 % · 25 %");
        let free = values(&[
            ("dock.background.veil.color", "#123456"),
            ("dock.background.veil.depth", "0"),
        ]);
        let line = row(
            &registry,
            &free,
            &Values::new(),
            "dock.background.veil.color",
        );
        assert_eq!(line.reading.text, "#123456 · 35 % · 0 %");
        assert_eq!(line.mark, RowMark::Unsaved);
        assert!(!line.inherited);
        assert!(line.meta.custom, "a free value where the line has a source");
    }

    #[test]
    fn one_written_key_marks_the_line_and_the_others_still_follow() {
        let registry = registry();
        let draft = values(&[("dock.background.veil.strength", "0.6")]);
        let line = row(&registry, &draft, &draft, "dock.background.veil.color");
        assert_eq!(line.mark, RowMark::Changed);
        assert!(!line.inherited, "one of the three is the line's own");
        assert!(line.provenance.written);
        assert_eq!(line.reading.text, "Default · 60 % · 25 %");
        assert_eq!(line.meta.text(), "⛓ Shared background · Custom");
    }

    #[test]
    fn the_line_is_dead_without_acrylic_or_thin() {
        let registry = registry();
        let blur = values(&[("shell.background.material", "wallpaper")]);
        assert!(
            row(&registry, &blur, &blur, "dock.background.veil.color")
                .dead
                .is_some()
        );
        let thin = values(&[("dock.background.material", "thin")]);
        assert!(
            row(&registry, &thin, &thin, "dock.background.veil.color")
                .dead
                .is_none()
        );
    }

    #[test]
    fn a_choice_writes_the_three_keys_as_the_control_gives_them() {
        let registry = registry();
        let none = Values::new();
        let veil = row(&registry, &none, &none, "dock.background.veil.color")
            .veil
            .expect("a veil");
        assert_eq!(
            veil.writes("{palette.plane.raised}", 0.5, 0.123_456),
            [
                (
                    "dock.background.veil.color".to_owned(),
                    "{palette.plane.raised}".to_owned()
                ),
                ("dock.background.veil.strength".to_owned(), "0.5".to_owned()),
                ("dock.background.veil.depth".to_owned(), "0.12".to_owned()),
            ]
        );
        assert_eq!(
            veil.keys(),
            [
                "dock.background.veil.color",
                "dock.background.veil.strength",
                "dock.background.veil.depth"
            ]
        );
        assert_eq!(percent(0.354), "35 %");
        assert_eq!(percent(1.2), "100 %");
    }
}
