//! The icon of one module: the line `Icons` of a module's Look face.
//!
//! Two keys say it: `modules.<type>.icon.pack`, the pack the module draws its states from instead of
//! Foundations' (`icons.pack`), and `modules.<type>.icon`, one free icon, `"<pack>:<name>"`, drawn in
//! every state. A free icon wins over a pack. The line follows the Theme when neither is written
//! (parent first): choosing leaves Foundations, and `Follow Foundations again` removes both.

use super::level::level_key;
use crate::carve::Reach;
use crate::engine::{self, EngineResult, Values};
use crate::registry::Registry;

/// The modules whose glyphs an icon pack draws, in the order of the Bar: each follows the Theme'
/// pack until it is given its own.
pub const ICON_MODULES: [&str; 8] = [
    "cpu",
    "ram",
    "disk",
    "net",
    "vol",
    "notifications",
    "media",
    "weather",
];

/// The modules a pack draws but no free icon replaces: their glyphs are several controls or
/// conditions at once, never one icon.
pub const PACK_ONLY: [&str; 2] = ["media", "weather"];

/// The modules with one optional icon and no pack: Date & time, whose icon sits before its text and
/// follows nothing. Choosing nothing (`None`) is its default.
pub const ICON_ONLY: [&str; 1] = ["datetime"];

/// Whether `kind` has an `Icons` line on its Look face.
pub fn has_icons_line(kind: &str) -> bool {
    ICON_MODULES.contains(&kind) || ICON_ONLY.contains(&kind)
}

/// The segment of the modules' base in the registry (`modules.common.<rest>`): `All modules`.
const COMMON: &str = "common";

/// The setting `Icon color` of a module, after `modules.<segment>.`. It is not under
/// `icon`: the registry's type axis would put a node there, where the modules that have a free icon
/// hold a setting.
pub const ICON_COLOR_REST: &str = "icon-color";

/// What the line `Icon color` says under its label when the icon is the Windows mark: it keeps its blue.
pub const WINDOWS_KEEPS_ITS_BLUE: &str = "Windows keeps its blue";

/// The key of `Icon color` for the module of the registry segment `segment` (`cpu`, `system-menu`), or
/// for `All modules` with `common`.
pub fn icon_color_key(segment: &str) -> String {
    format!("modules.{segment}.{ICON_COLOR_REST}")
}

/// The key of `Icon color` the page of `object` lists, if the registry declares one: `All modules`'s
/// own, or the one of a module type whose glyph is drawn in one ink (the `types` of the base). None
/// for any other page.
pub fn icon_color_of(registry: &Registry, object: &crate::carve::Object) -> Option<String> {
    let segment = match object {
        crate::carve::Object::AllModules => COMMON,
        other => crate::carve::registry_module_segment(other.module_type_key()?),
    };
    let key = icon_color_key(segment);
    registry.param(&key).map(|param| param.id.clone())
}

/// The segment (`cpu`, `common`) of a key that is the `Icon color` of a module or of All modules.
fn icon_color_segment(id: &str) -> Option<&str> {
    id.strip_prefix("modules.")?
        .strip_suffix(ICON_COLOR_REST)?
        .strip_suffix('.')
}

/// Whether `id` is an `Icon color` key: the one value that is a colour or the word `auto`, which the
/// colour picker offers as its first entry.
pub fn is_icon_color(id: &str) -> bool {
    icon_color_segment(id).is_some()
}

/// The segment `id` belongs to when it is the `Icon color` of the Windows-capable modules, `Start` and
/// `System menu`.
fn windows_capable(id: &str) -> Option<&str> {
    icon_color_segment(id).filter(|segment| matches!(*segment, "start" | "system-menu"))
}

/// Whether the line `Icon color` `id` says `Windows keeps its blue`: it is the line of the Start or
/// System menu button, and its icon is the Windows mark (`gloof:windows`), which no colour paints.
pub fn windows_keeps_its_blue(values: &Values, id: &str) -> bool {
    windows_capable(id).is_some_and(|segment| {
        values
            .get(&format!("modules.{segment}.icon"))
            .map(|text| text.trim().trim_matches('"'))
            == Some("gloof:windows")
    })
}

/// What a module draws its glyph from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModuleIcon {
    /// Foundations' pack: neither key is written.
    Follow,
    /// A pack of its own (`gloof`, `lucide`, `fluent`, `phosphor`), every state.
    Pack(String),
    /// One free icon, `"<pack>:<name>"`, in every state.
    Free(String),
}

fn icon_key(kind: &str) -> String {
    format!("modules.{kind}.icon")
}

fn pack_key(kind: &str) -> String {
    format!("modules.{kind}.icon.pack")
}

/// What `kind` draws its glyph from in `values`. A free icon that names nothing of the catalogues is
/// ignored, as the Bar ignores it; a pack that is not one, or that is a reference (`{icons.pack}`),
/// is the foundation's.
pub fn module_icon(values: &Values, kind: &str) -> ModuleIcon {
    let free = values
        .get(&icon_key(kind))
        .map(|text| text.trim().trim_matches('"'))
        .filter(|text| loof_style::IconKey::parse(text).is_some());
    if let Some(free) = free {
        return ModuleIcon::Free(free.to_owned());
    }
    match values.get(&pack_key(kind)) {
        Some(pack) if loof_style::IconPack::parse(pack.trim()).is_some() => {
            ModuleIcon::Pack(pack.trim().to_owned())
        }
        _ => ModuleIcon::Follow,
    }
}

/// The document after `kind` draws from `choice`: a pack removes the free icon, a free icon removes
/// the pack (it is the one choice), and following Foundations removes both. A pack equal to the
/// foundation's is not written, as for any inherited value.
pub fn module_icon_writes(
    registry: &Registry,
    values: &Values,
    kind: &str,
    choice: &ModuleIcon,
) -> EngineResult<Values> {
    apply_writes(registry, values, &module_icon_ops(kind, choice))
}

/// One key of the Theme and what it becomes: `Some` writes a value, `None` removes the key.
pub type KeyWrite = (String, Option<String>);

/// What the choice `choice` writes, on the root keys of `kind`, in order: a pack removes the free
/// icon, a free icon removes the pack, and following Foundations removes both.
pub fn module_icon_ops(kind: &str, choice: &ModuleIcon) -> Vec<KeyWrite> {
    let (icon, pack) = (icon_key(kind), pack_key(kind));
    match choice {
        ModuleIcon::Follow => vec![(icon, None), (pack, None)],
        ModuleIcon::Pack(name) => vec![(icon, None), (pack, Some(name.clone()))],
        ModuleIcon::Free(key) => vec![(icon, Some(key.clone())), (pack, None)],
    }
}

/// The document after `writes`, each value checked and normalized as the Theme does it.
pub fn apply_writes(
    registry: &Registry,
    values: &Values,
    writes: &[KeyWrite],
) -> EngineResult<Values> {
    let mut next = values.clone();
    for (key, value) in writes {
        next = match value {
            Some(value) => engine::set_value(registry, &next, key, value)?,
            None => engine::reset(&next, key),
        };
    }
    Ok(next)
}

/// The writes `ops`, which name the root keys of the lines `Icons`, on the keys the page writes:
/// on the page of a module placed in a Bar or a Dock, the variation of that object where
/// the registry has one (`bar.modules.vol.icon`), which follows the root until it is written; anywhere
/// else (`reach` is `None` or the parent) the root itself.
///
/// A pack chosen on a variation whose root holds a free icon writes an empty icon beside it: the
/// variation would otherwise follow the root's free icon, which wins over any pack. `in_layer`: the
/// page writes the own appearance of the object, which falls to `theme` for what it does not hold.
pub fn page_writes(
    registry: &Registry,
    theme: &Values,
    reach: Option<&Reach>,
    in_layer: bool,
    ops: Vec<KeyWrite>,
) -> Vec<KeyWrite> {
    let Some(reach) = reach else {
        return ops;
    };
    let mut writes: Vec<KeyWrite> = ops
        .iter()
        .map(|(key, value)| (level_key(registry, reach, key), value.clone()))
        .collect();
    for (at, (root, value)) in ops.iter().enumerate() {
        let pack = format!("{root}.pack");
        let chooses_pack = ops
            .iter()
            .any(|(key, value)| *key == pack && value.is_some());
        let page = &writes[at].0;
        if value.is_some() || !chooses_pack || page == root || !root.ends_with(".icon") {
            continue;
        }
        let inherited = if in_layer {
            theme.get(page).or_else(|| theme.get(root))
        } else {
            theme.get(root)
        };
        let free = inherited
            .map(|text| text.trim().trim_matches('"'))
            .is_some_and(|text| loof_style::IconKey::parse(text).is_some());
        if free {
            writes[at].1 = Some(String::new());
        }
    }
    writes
}

/// `Follow Foundations again`: the module's own icon and pack are removed in one step.
pub fn follow_foundations_again(registry: &Registry, values: &Values, kind: &str) -> Values {
    module_icon_writes(registry, values, kind, &ModuleIcon::Follow)
        .unwrap_or_else(|_| values.clone())
}

/// The words the registry declares for the icons `kind` can wear (`modules.<kind>.icon`'s
/// `keywords`): the source of the modal's `Suggested for <module>`. Empty for a module without
/// glyphs.
pub fn icon_keywords<'a>(registry: &'a Registry, kind: &str) -> Vec<&'a str> {
    registry
        .param(&icon_key(kind))
        .map(|param| param.keywords.iter().map(String::as_str).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(pairs: &[(&str, &str)]) -> Values {
        pairs
            .iter()
            .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
            .collect()
    }

    fn registry() -> Registry {
        Registry::from_value(&loof_registry::Registry.to_json()).expect("the compiled registry")
    }

    #[test]
    fn a_module_follows_foundations_until_it_is_given_a_pack_or_a_free_icon() {
        assert_eq!(module_icon(&values(&[]), "net"), ModuleIcon::Follow);
        let pack = values(&[("modules.net.icon.pack", "fluent")]);
        assert_eq!(module_icon(&pack, "net"), ModuleIcon::Pack("fluent".into()));
        // A free icon wins, and one that names nothing is ignored.
        let both = values(&[
            ("modules.net.icon.pack", "fluent"),
            ("modules.net.icon", "phosphor:wifi-high"),
        ]);
        assert_eq!(
            module_icon(&both, "net"),
            ModuleIcon::Free("phosphor:wifi-high".into())
        );
        let invalid = values(&[
            ("modules.net.icon.pack", "{icons.pack}"),
            ("modules.net.icon", "lucide:no-such-icon-at-all"),
        ]);
        assert_eq!(module_icon(&invalid, "net"), ModuleIcon::Follow);
    }

    #[test]
    fn choosing_leaves_foundations_and_following_removes_both_keys() {
        let registry = registry();
        let start = values(&[("icons.pack", "lucide")]);
        let free = module_icon_writes(
            &registry,
            &start,
            "net",
            &ModuleIcon::Free("phosphor:wifi-high".into()),
        )
        .unwrap();
        assert_eq!(
            free.get("modules.net.icon").map(String::as_str),
            Some("phosphor:wifi-high")
        );
        assert!(!free.contains_key("modules.net.icon.pack"));
        // A pack removes the free icon.
        let pack = module_icon_writes(&registry, &free, "net", &ModuleIcon::Pack("fluent".into()))
            .unwrap();
        assert!(!pack.contains_key("modules.net.icon"));
        assert_eq!(
            pack.get("modules.net.icon.pack").map(String::as_str),
            Some("fluent")
        );
        // The other settings are untouched.
        assert_eq!(pack.get("icons.pack").map(String::as_str), Some("lucide"));
        // Why: Follow Foundations again removes both keys, in one document.
        let both = values(&[
            ("icons.pack", "lucide"),
            ("modules.net.icon", "phosphor:wifi-high"),
            ("modules.net.icon.pack", "fluent"),
            ("modules.cpu.icon.pack", "phosphor"),
        ]);
        let followed = follow_foundations_again(&registry, &both, "net");
        assert_eq!(
            followed,
            values(&[
                ("icons.pack", "lucide"),
                ("modules.cpu.icon.pack", "phosphor")
            ])
        );
    }

    #[test]
    fn icon_color_is_on_all_modules_and_on_the_modules_that_draw_an_icon() {
        use crate::carve::Object;
        let registry = registry();
        assert_eq!(
            icon_color_of(&registry, &Object::AllModules).as_deref(),
            Some("modules.common.icon-color")
        );
        for kind in [
            "cpu",
            "start",
            "system_menu",
            "notifications",
            "weather",
            "media",
            "datetime",
        ] {
            let found = icon_color_of(&registry, &Object::module_type(kind));
            assert!(found.is_some(), "{kind}");
        }
        // The registry segment, not the configuration key.
        assert_eq!(
            icon_color_of(&registry, &Object::module_type("system_menu")).as_deref(),
            Some("modules.system-menu.icon-color")
        );
        // A module that draws no icon in one ink has none.
        // The Systray's icons, gloof's included, are bitmaps: Icon treatment recolors them.
        for kind in ["applications", "systray", "privacy", "windows_update"] {
            assert_eq!(
                icon_color_of(&registry, &Object::module_type(kind)),
                None,
                "{kind}"
            );
        }
    }

    #[test]
    fn the_windows_mark_says_it_keeps_its_blue_on_the_buttons_that_can_draw_it() {
        let windows = values(&[("modules.start.icon", "gloof:windows")]);
        assert!(windows_keeps_its_blue(&windows, "modules.start.icon-color"));
        // The other button, and every other module, are not on the Windows mark.
        assert!(!windows_keeps_its_blue(
            &windows,
            "modules.system-menu.icon-color"
        ));
        assert!(!windows_keeps_its_blue(&windows, "modules.cpu.icon-color"));
        assert!(!windows_keeps_its_blue(
            &windows,
            "modules.common.icon-color"
        ));
        // Windows colored, the default, takes the colour.
        let colored = values(&[("modules.start.icon", "gloof:windows-colored")]);
        assert!(!windows_keeps_its_blue(
            &colored,
            "modules.start.icon-color"
        ));
        assert!(!windows_keeps_its_blue(
            &values(&[]),
            "modules.start.icon-color"
        ));
        let menu = values(&[("modules.system-menu.icon", "\"gloof:windows\"")]);
        assert!(windows_keeps_its_blue(
            &menu,
            "modules.system-menu.icon-color"
        ));
    }

    #[test]
    fn the_registry_declares_the_keywords_of_each_module() {
        let registry = registry();
        for kind in ICON_MODULES
            .iter()
            .chain(&ICON_ONLY)
            .filter(|kind| !PACK_ONLY.contains(kind))
        {
            assert!(!icon_keywords(&registry, kind).is_empty(), "{kind}");
        }
        assert!(icon_keywords(&registry, "net").contains(&"wifi"));
        assert!(icon_keywords(&registry, "datetime").contains(&"clock"));
        // A pack-only module has no free icon, so no words for one.
        assert!(icon_keywords(&registry, "media").is_empty());
        assert!(icon_keywords(&registry, "clock").is_empty());
    }

    #[test]
    fn the_registry_holds_the_keys_each_kind_of_module_writes() {
        let registry = registry();
        for kind in ICON_MODULES {
            assert!(registry.param(&pack_key(kind)).is_some(), "{kind}");
            assert_eq!(
                registry.param(&icon_key(kind)).is_some(),
                !PACK_ONLY.contains(&kind),
                "{kind}"
            );
        }
        for kind in ICON_ONLY {
            assert!(registry.param(&icon_key(kind)).is_some(), "{kind}");
            assert!(registry.param(&pack_key(kind)).is_none(), "{kind}");
        }
        assert!(has_icons_line("datetime") && has_icons_line("weather") && !has_icons_line("bat"));
    }

    #[test]
    fn date_and_time_takes_an_icon_and_none_removes_it() {
        let registry = registry();
        let start = values(&[("icons.pack", "lucide")]);
        assert_eq!(module_icon(&start, "datetime"), ModuleIcon::Follow);
        let set = module_icon_writes(
            &registry,
            &start,
            "datetime",
            &ModuleIcon::Free("lucide:clock".into()),
        )
        .unwrap();
        assert_eq!(
            module_icon(&set, "datetime"),
            ModuleIcon::Free("lucide:clock".into())
        );
        let none = module_icon_writes(&registry, &set, "datetime", &ModuleIcon::Follow).unwrap();
        assert_eq!(none, start);
    }
}
