//! Configuration changes a running shell applies without a restart.
//!
//! A Module option the registry declares `live = true` reaches the running surfaces with their
//! next declaration, a live setting of another table (the Launcher's) its owner, and so do the live
//! properties of a surface (the Dock's auto-hide, the geometry of a Bar or a Dock) and the
//! live keys of the document root (`fullscreen_saving`, `customize_modifier`). The set of surfaces
//! itself (a surface that comes, goes or is renamed, its presence, its screen) is applied at Save by
//! relaunching the host alone, never the core. A save restarts the shell as soon as
//! anything else differs: the core decides it, Settings announces it, both through
//! [`differs_only_by_live_options`].

use std::collections::BTreeSet;

use serde_json::Value;

/// The options a running shell applies without a restart, as `gloof.toml` writes them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LiveOptions {
    /// `(Module type, option key)`: a Module option, in the Module defaults or an occurrence.
    pub modules: BTreeSet<(String, String)>,
    /// `(table, key)`: a setting of a table at the root of the document, such as
    /// `("launcher", "width")`.
    pub settings: BTreeSet<(String, String)>,
    /// `(surface type, key)`: a property of a surface, in the defaults of its type
    /// (`[defaults.dock]`) or in an occurrence (`[[surface]]`), such as `("dock", "auto_hide")`.
    /// The zones are `composition`, not a property.
    pub surfaces: BTreeSet<(String, String)>,
    /// A key at the root of the document, such as `fullscreen_saving`.
    pub root: BTreeSet<String>,
    /// The Modules of a surface may be added, removed, reordered or moved between its zones:
    /// the host rebuilds them from its next declaration.
    pub composition: bool,
    /// `(surface type, key)`: a property of a surface the core applies at Save by relaunching its
    /// host with the new set of surfaces, one of [`RELAUNCH_KEYS`], in the defaults
    /// of its type or in an occurrence. A preview shows none of it. With the `name` of a type among
    /// them, its surfaces may also come, go and be reordered: a rename is one that goes and one
    /// that comes.
    pub relaunch: BTreeSet<(String, String)>,
}

/// The keys of a surface the core applies by relaunching its host alone: its name,
/// its presence on the desktop and its screen. They decide which windows the host opens, where.
pub const RELAUNCH_KEYS: [&str; 3] = ["name", "enabled", "monitor"];

impl LiveOptions {
    /// What a Settings preview can show of a draft: all of it but [`Self::relaunch`], which waits
    /// for the Save.
    pub fn shown_by_a_preview(&self) -> Self {
        Self {
            relaunch: BTreeSet::new(),
            ..self.clone()
        }
    }
}

const ZONES: [&str; 3] = ["start", "center", "end"];
/// Former names of `start` and `end`, which `gloof.toml` still accepts.
const ZONE_ALIASES: [&str; 2] = ["left", "right"];
/// Where a surface keeps, once its zones are set aside, its occurrences as a restart would read them
/// (no key of `gloof.toml` starts with `#`).
const RESIDUE: &str = "#modules";
/// The topic the core announces the live `fullscreen_saving` on, to the Popup connection of the
/// host. The payload is `{ "mode": "normal" | "economy" | "standby" }`.
pub const FULLSCREEN_SAVING_TOPIC: &str = "fullscreen_saving";
/// The topic the core announces the live `customize_modifier` on, to the Popup connection of the
/// host. The payload is `{ "modifier": "shift" | "ctrl" }`.
pub const CUSTOMIZE_MODIFIER_TOPIC: &str = "customize_modifier";
/// The option that puts a Module in standby when it is `false`. Every Module has it and the registry
/// declares it for none: the host alone reads it, from the next declaration.
pub const STANDBY_OPTION: &str = "enabled";

/// Do two `gloof.toml` documents (as JSON) differ only by the Module options in `live`, in the
/// Module defaults or in an occurrence? Two equal documents do too. With `composition`, Modules may
/// also come, go, move between zones and objects, or go in standby (see [`composition_is_live`]);
/// with the name of a surface type in `relaunch`, its surfaces may come and go (see
/// [`surfaces_come_and_go`]).
pub fn differs_only_by_live_options(
    running: &Value,
    candidate: &Value,
    live: &LiveOptions,
) -> bool {
    let (mut running, mut candidate) = (
        without_live_options(running, live),
        without_live_options(candidate, live),
    );
    let (was, is) = (take_residue(&mut running), take_residue(&mut candidate));
    let surfaces = surfaces_come_and_go(&mut running, &mut candidate, live);
    surfaces && running == candidate && composition_is_live(was, &is)
}

/// With the name of a surface type live ([`LiveOptions::relaunch`]), its surfaces may come, go, be
/// renamed or reordered: the core relaunches its host with the new set. Takes them out of
/// both documents, already without their live keys and Modules, and says whether what is left of
/// them allows it: a surface that goes costs nothing, one that comes must carry nothing a restart
/// applies (its type alone is left).
fn surfaces_come_and_go(running: &mut Value, candidate: &mut Value, live: &LiveOptions) -> bool {
    let movable = |surface: &Value| {
        surface
            .get("type")
            .and_then(Value::as_str)
            .is_some_and(|kind| {
                live.relaunch
                    .contains(&(kind.to_owned(), "name".to_owned()))
            })
    };
    let take = |config: &mut Value| -> Vec<Value> {
        let Some(surfaces) = config.get_mut("surface").and_then(Value::as_array_mut) else {
            return Vec::new();
        };
        let (moved, kept): (Vec<Value>, Vec<Value>) =
            std::mem::take(surfaces).into_iter().partition(movable);
        let emptied = kept.is_empty();
        *surfaces = kept;
        if emptied && let Some(root) = config.as_object_mut() {
            root.remove("surface");
        }
        moved
    };
    let (mut left, came) = (take(running), take(candidate));
    came.iter().all(
        |surface| match left.iter().position(|gone| gone == surface) {
            Some(position) => {
                left.swap_remove(position);
                true
            }
            None => surface
                .as_object()
                .is_some_and(|properties| properties.keys().all(|key| key == "type")),
        },
    )
}

/// What a running shell can show of `candidate` before a restart: `running`, with the live
/// part of `candidate` alone. Live settings and live Module options take the value of `candidate`;
/// with `composition`, the surfaces that already run take its Modules, each keeping from the Module
/// it stands for the options a restart applies (a new one comes in bare). Anything else stays as it
/// runs: a surface that comes, goes or is renamed, its presence and its screen (what the Save applies
/// by relaunching the host, [`LiveOptions::relaunch`]), an option a restart applies. The live
/// properties of a surface (its edge and thickness among them) and the live keys of the root
/// follow the candidate as well.
pub fn live_projection(running: &Value, candidate: &Value, live: &LiveOptions) -> Value {
    let mut projected = running.clone();
    let Some(root) = projected.as_object_mut() else {
        return projected;
    };
    for (table, key) in &live.settings {
        let value = candidate.get(table).and_then(|table| table.get(key));
        put(root, &[table.as_str()], key, value);
    }
    for key in &live.root {
        put(root, &[], key, candidate.get(key));
    }
    for (kind, key) in &live.surfaces {
        let value = candidate
            .get("defaults")
            .and_then(|defaults| defaults.get(kind))
            .and_then(|table| table.get(key));
        put(root, &["defaults", kind.as_str()], key, value);
    }
    let identity = |surface: &Value| (surface.get("type").cloned(), surface.get("name").cloned());
    let surfaces = root.get_mut("surface").and_then(Value::as_array_mut);
    for surface in surfaces.into_iter().flatten() {
        let wanted = candidate
            .get("surface")
            .and_then(Value::as_array)
            .and_then(|all| {
                all.iter()
                    .find(|other| identity(other) == identity(surface))
            });
        let (Some(wanted), Some(surface)) = (wanted, surface.as_object_mut()) else {
            continue;
        };
        let kind = wanted
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        for (_, key) in live.surfaces.iter().filter(|(of, _)| of == kind) {
            match wanted.get(key) {
                Some(value) => surface.insert(key.clone(), value.clone()),
                None => surface.remove(key),
            };
        }
    }
    let defaults_of =
        |config: &Value, kind: &str| config.get("defaults")?.get("modules")?.get(kind).cloned();
    for (kind, key) in &live.modules {
        let value = defaults_of(candidate, kind).and_then(|options| options.get(key).cloned());
        put(
            root,
            &["defaults", "modules", kind.as_str()],
            key,
            value.as_ref(),
        );
    }
    // The Module defaults of a surface type (`defaults.<surface>.modules.<type>`) follow the
    // same rule as the generic ones.
    let mut holders = kind_module_holders(running);
    for holder in kind_module_holders(candidate) {
        if !holders.contains(&holder) {
            holders.push(holder);
        }
    }
    for holder in &holders {
        for (kind, key) in &live.modules {
            let value = candidate
                .get("defaults")
                .and_then(|defaults| defaults.get(holder)?.get("modules")?.get(kind)?.get(key));
            put(
                root,
                &["defaults", holder.as_str(), "modules", kind.as_str()],
                key,
                value,
            );
        }
    }
    if !live.composition {
        return projected;
    }
    // The running occurrences a Module of the candidate may stand for, with their surface.
    let mut pool: Vec<(usize, Value)> = Vec::new();
    let surfaces = running.get("surface").and_then(Value::as_array);
    for (index, surface) in surfaces.into_iter().flatten().enumerate() {
        for zone in ZONES.iter().chain(&ZONE_ALIASES) {
            let modules = surface.get(*zone).and_then(Value::as_array);
            pool.extend(
                modules
                    .into_iter()
                    .flatten()
                    .cloned()
                    .map(|module| (index, module)),
            );
        }
    }
    let surfaces = root.get_mut("surface").and_then(Value::as_array_mut);
    for (index, surface) in surfaces.into_iter().flatten().enumerate() {
        let wanted = candidate
            .get("surface")
            .and_then(Value::as_array)
            .and_then(|all| {
                all.iter()
                    .find(|other| identity(other) == identity(surface))
            });
        let (Some(wanted), Some(surface)) = (wanted, surface.as_object_mut()) else {
            continue;
        };
        for (zone, alias) in [
            ("start", Some("left")),
            ("center", None),
            ("end", Some("right")),
        ] {
            let modules = wanted
                .get(zone)
                .or_else(|| wanted.get(alias?))
                .and_then(Value::as_array);
            if let Some(alias) = alias {
                surface.remove(alias);
            }
            match modules {
                Some(modules) => {
                    let modules = modules
                        .iter()
                        .map(|module| projected_occurrence(module, index, &mut pool, live))
                        .collect();
                    surface.insert(zone.to_owned(), Value::Array(modules));
                }
                None => {
                    surface.remove(zone);
                }
            }
        }
    }
    projected
}

/// The surface types whose defaults carry Module defaults of their own in `config`
/// (`defaults.<surface>.modules`): `bar`, `dock`.
fn kind_module_holders(config: &Value) -> Vec<String> {
    config
        .get("defaults")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(name, table)| {
            name.as_str() != "modules" && table.get("modules").is_some_and(Value::is_object)
        })
        .map(|(name, _)| name.clone())
        .collect()
}

/// Sets `key` of the table at `path` under `root` to `value`, or removes it; a table left empty goes
/// with it, and a missing one is made for a value.
fn put(root: &mut serde_json::Map<String, Value>, path: &[&str], key: &str, value: Option<&Value>) {
    let Some((head, rest)) = path.split_first() else {
        match value {
            Some(value) => root.insert(key.to_owned(), value.clone()),
            None => root.remove(key),
        };
        return;
    };
    if value.is_none() && !root.get(*head).is_some_and(Value::is_object) {
        return;
    }
    let table = root
        .entry((*head).to_owned())
        .or_insert_with(|| Value::Object(Default::default()));
    if !table.is_object() {
        *table = Value::Object(Default::default());
    }
    let Some(inner) = table.as_object_mut() else {
        return;
    };
    put(inner, rest, key, value);
    if inner.is_empty() {
        root.remove(*head);
    }
}

/// `module` of the candidate as the running shell can show it: its type, its live options and its
/// standby, over the options a restart applies of the running occurrence it stands for, taken out
/// of `pool` (the same Module on the same surface first, then one of its type).
fn projected_occurrence(
    module: &Value,
    surface: usize,
    pool: &mut Vec<(usize, Value)>,
    live: &LiveOptions,
) -> Value {
    let kind_of = |module: &Value| {
        module
            .as_str()
            .or_else(|| module.get("type").and_then(Value::as_str))
            .map(str::to_owned)
    };
    let Some(kind) = kind_of(module) else {
        return module.clone();
    };
    let is_live =
        |key: &str| key == STANDBY_OPTION || live.modules.contains(&(kind.clone(), key.to_owned()));
    let kept = |module: &Value| -> serde_json::Map<String, Value> {
        module
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(key, _)| key.as_str() != "type" && !is_live(key))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect()
    };
    let wanted = kept(module);
    let same_kind = |other: &Value| kind_of(other).as_deref() == Some(kind.as_str());
    let position = pool
        .iter()
        .position(|(at, other)| *at == surface && same_kind(other) && kept(other) == wanted)
        .or_else(|| {
            pool.iter()
                .position(|(_, other)| same_kind(other) && kept(other) == wanted)
        })
        .or_else(|| {
            pool.iter()
                .position(|(at, other)| *at == surface && same_kind(other))
        })
        .or_else(|| pool.iter().position(|(_, other)| same_kind(other)));
    let mut occurrence = position
        .map(|position| kept(&pool.remove(position).1))
        .unwrap_or_default();
    for (key, value) in module.as_object().into_iter().flatten() {
        if is_live(key) {
            occurrence.insert(key.clone(), value.clone());
        }
    }
    if occurrence.is_empty() {
        return Value::String(kind);
    }
    occurrence.insert("type".to_owned(), Value::String(kind));
    Value::Object(occurrence)
}

/// The occurrences set aside by [`set_zones_aside`], all surfaces together.
fn take_residue(config: &mut Value) -> Vec<Value> {
    let surfaces = config.get_mut("surface").and_then(Value::as_array_mut);
    surfaces
        .into_iter()
        .flatten()
        .filter_map(|surface| surface.as_object_mut()?.remove(RESIDUE))
        .filter_map(|modules| match modules {
            Value::Array(modules) => Some(modules),
            _ => None,
        })
        .flatten()
        .collect()
}

/// Whether going from the occurrences `was` to `is` only makes Modules come and go: one that leaves
/// costs nothing, whatever it carries, and a new one comes in bare. What a restart would apply still
/// asks for one: a new occurrence with such an option, or an occurrence whose options changed, which
/// reads as the same type both leaving and coming.
fn composition_is_live(was: Vec<Value>, is: &[Value]) -> bool {
    let mut left = was;
    let mut came = Vec::new();
    for module in is {
        match left.iter().position(|other| other == module) {
            Some(position) => {
                left.swap_remove(position);
            }
            None => came.push(module),
        }
    }
    let type_of = |module: &Value| {
        module
            .as_str()
            .or_else(|| module.get("type").and_then(Value::as_str))
            .map(str::to_owned)
    };
    came.iter().all(|module| {
        module.is_string() && !left.iter().any(|gone| type_of(gone) == type_of(module))
    })
}

/// `config` minus the options in `live`. An occurrence left with its type only reads as its short
/// form, and Module defaults or a table left empty as absent, as `gloof.toml` may write either.
fn without_live_options(config: &Value, live: &LiveOptions) -> Value {
    let is_live = |kind: &str, key: &str| live.modules.contains(&(kind.to_owned(), key.to_owned()));
    let mut config = config.clone();
    if let Some(root) = config.as_object_mut() {
        for (table, key) in &live.settings {
            let Some(settings) = root.get_mut(table).and_then(Value::as_object_mut) else {
                continue;
            };
            settings.remove(key);
            if settings.is_empty() {
                root.remove(table);
            }
        }
        for key in &live.root {
            root.remove(key);
        }
        if let Some(defaults) = root.get_mut("defaults").and_then(Value::as_object_mut) {
            for (kind, key) in live.surfaces.iter().chain(&live.relaunch) {
                if let Some(table) = defaults.get_mut(kind).and_then(Value::as_object_mut) {
                    table.remove(key);
                }
            }
            // A table of defaults left empty reads as absent, as `gloof.toml` may write either.
            for kind in live
                .surfaces
                .iter()
                .chain(&live.relaunch)
                .map(|(kind, _)| kind)
            {
                if defaults
                    .get(kind)
                    .and_then(Value::as_object)
                    .is_some_and(serde_json::Map::is_empty)
                {
                    defaults.remove(kind);
                }
            }
        }
    }
    // The Module defaults: the generic table, then the one of each surface type
    // (`defaults.<surface>.modules`). A table left empty reads as absent.
    let strip = |holder: &mut serde_json::Map<String, Value>| {
        let Some(modules) = holder.get_mut("modules").and_then(Value::as_object_mut) else {
            return;
        };
        for (kind, options) in modules.iter_mut() {
            if let Some(options) = options.as_object_mut() {
                options.retain(|key, _| key != STANDBY_OPTION && !is_live(kind, key));
            }
        }
        modules.retain(|_, options| {
            options
                .as_object()
                .is_none_or(|options| !options.is_empty())
        });
        if modules.is_empty() {
            holder.remove("modules");
        }
    };
    let holders = kind_module_holders(&config);
    if let Some(defaults) = config.get_mut("defaults").and_then(Value::as_object_mut) {
        strip(defaults);
        for holder in holders {
            if let Some(table) = defaults.get_mut(&holder).and_then(Value::as_object_mut) {
                strip(table);
                if table.is_empty() {
                    defaults.remove(&holder);
                }
            }
        }
    }
    if config
        .get("defaults")
        .and_then(Value::as_object)
        .is_some_and(serde_json::Map::is_empty)
        && let Some(root) = config.as_object_mut()
    {
        root.remove("defaults");
    }
    let surfaces = config.get_mut("surface").and_then(Value::as_array_mut);
    for surface in surfaces.into_iter().flatten() {
        let kind = surface
            .get("type")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if let (Some(kind), Some(properties)) = (kind, surface.as_object_mut()) {
            let live_keys = live.surfaces.iter().chain(&live.relaunch);
            for (_, key) in live_keys.filter(|(of, _)| *of == kind) {
                properties.remove(key);
            }
        }
        for zone in ZONES {
            let modules = surface.get_mut(zone).and_then(Value::as_array_mut);
            for module in modules.into_iter().flatten() {
                let Some(occurrence) = module.as_object_mut() else {
                    continue;
                };
                let Some(kind) = occurrence
                    .get("type")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                else {
                    continue;
                };
                occurrence.retain(|key, _| {
                    key == "type" || (key != STANDBY_OPTION && !is_live(&kind, key))
                });
                if occurrence.len() == 1 {
                    *module = Value::String(kind);
                }
            }
        }
        if live.composition {
            set_zones_aside(surface);
        }
    }
    config
}

/// Replaces the zones of `surface` by its occurrences: where the Modules sit no longer counts, what a
/// restart would apply still does.
fn set_zones_aside(surface: &mut Value) {
    let Some(surface) = surface.as_object_mut() else {
        return;
    };
    let residue: Vec<Value> = ZONES
        .iter()
        .chain(&ZONE_ALIASES)
        .filter_map(|zone| surface.remove(*zone))
        .filter_map(|zone| match zone {
            Value::Array(modules) => Some(modules),
            _ => None,
        })
        .flatten()
        .collect();
    if !residue.is_empty() {
        surface.insert(RESIDUE.to_owned(), Value::Array(residue));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn live() -> LiveOptions {
        LiveOptions {
            modules: [("applications".to_owned(), "preview_layout".to_owned())].into(),
            settings: [("launcher".to_owned(), "width".to_owned())].into(),
            surfaces: [("dock".to_owned(), "auto_hide_delay".to_owned())].into(),
            root: ["fullscreen_saving".to_owned()].into(),
            composition: true,
            relaunch: BTreeSet::new(),
        }
    }

    fn dock(applications: Value) -> Value {
        json!({ "surface": [{ "type": "dock", "name": "dock", "center": [applications] }] })
    }

    #[test]
    fn a_live_option_alone_needs_no_restart() {
        let running = dock(json!("applications"));
        let candidate = dock(json!({ "type": "applications", "preview_layout": "grid" }));
        assert!(differs_only_by_live_options(&running, &candidate, &live()));
        assert!(differs_only_by_live_options(&candidate, &running, &live()));
        assert!(differs_only_by_live_options(&running, &running, &live()));
    }

    #[test]
    fn any_other_change_beside_it_needs_one() {
        let running = dock(json!({ "type": "applications", "preview_layout": "list" }));
        let candidate =
            dock(json!({ "type": "applications", "preview_layout": "grid", "show": "pinned" }));
        assert!(!differs_only_by_live_options(&running, &candidate, &live()));
        // The same key in another Module type is not the live one.
        let clock = |format: &str| dock(json!({ "type": "clock", "preview_layout": format }));
        assert!(!differs_only_by_live_options(
            &clock("a"),
            &clock("b"),
            &live()
        ));
        // Nor is a surface property.
        let mut thicker = running.clone();
        thicker["surface"][0]["thickness"] = json!(64);
        assert!(!differs_only_by_live_options(&running, &thicker, &live()));
    }

    #[test]
    fn a_live_setting_of_a_table_alone_needs_no_restart() {
        let launcher = |settings: Value| json!({ "launcher": settings });
        assert!(differs_only_by_live_options(
            &json!({}),
            &launcher(json!({ "width": 700 })),
            &live()
        ));
        assert!(!differs_only_by_live_options(
            &launcher(json!({ "width": 560, "enabled": false })),
            &launcher(json!({ "width": 700, "enabled": true })),
            &live()
        ));
    }

    #[test]
    fn adding_removing_reordering_or_moving_modules_needs_no_restart() {
        let bar = |start: Value, center: Value| json!({ "surface": [{ "type": "bar", "name": "top", "start": start, "center": center }] });
        let running = bar(json!(["datetime"]), json!(["cpu", "ram"]));
        // Added, removed, reordered, moved to another zone, with a live option.
        for candidate in [
            bar(json!(["datetime", "brand"]), json!(["cpu", "ram"])),
            bar(json!(["datetime"]), json!(["cpu"])),
            bar(json!(["datetime"]), json!(["ram", "cpu"])),
            bar(json!([]), json!(["datetime", "cpu", "ram"])),
            bar(
                json!(["datetime", { "type": "applications", "preview_layout": "grid" }]),
                json!(["cpu", "ram"]),
            ),
        ] {
            assert!(
                differs_only_by_live_options(&running, &candidate, &live()),
                "{candidate}"
            );
        }
        // An option a restart applies still asks for one, wherever its Module sits.
        let seeded = |zone: &str| {
            let mut config = running.clone();
            config["surface"][0][zone] =
                json!(["datetime", { "type": "systray", "pinned": ["a"] }]);
            config
        };
        assert!(!differs_only_by_live_options(
            &running,
            &seeded("start"),
            &live()
        ));
        assert!(differs_only_by_live_options(
            &seeded("start"),
            &seeded("end"),
            &live()
        ));
        // A new surface, or the same surface elsewhere, too.
        let mut two = running.clone();
        two["surface"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "type": "bar", "name": "bottom" }));
        assert!(!differs_only_by_live_options(&running, &two, &live()));
        let mut moved = running.clone();
        moved["surface"][0]["edge"] = json!("bottom");
        assert!(!differs_only_by_live_options(&running, &moved, &live()));
        // Without the composition, a new Module asks for a restart.
        let fixed = LiveOptions {
            composition: false,
            ..live()
        };
        assert!(!differs_only_by_live_options(
            &running,
            &bar(json!(["datetime", "brand"]), json!(["cpu", "ram"])),
            &fixed
        ));
    }

    #[test]
    fn standby_and_a_module_that_leaves_need_no_restart() {
        let bar =
            |start: Value| json!({ "surface": [{ "type": "bar", "name": "top", "start": start }] });
        let seeded = json!({ "type": "systray", "pinned": ["a"] });
        let with = bar(json!(["cpu", seeded]));
        // In standby and back, in the short form and with an option a restart applies.
        for candidate in [
            bar(json!([{ "type": "cpu", "enabled": false }, seeded])),
            bar(json!(["cpu", { "type": "systray", "pinned": ["a"], "enabled": false }])),
        ] {
            assert!(differs_only_by_live_options(&with, &candidate, &live()));
            assert!(differs_only_by_live_options(&candidate, &with, &live()));
        }
        // It leaves, whatever it carries.
        assert!(differs_only_by_live_options(
            &with,
            &bar(json!(["cpu"])),
            &live()
        ));
        // An option a restart applies, gone from a Module that stays, is no departure.
        assert!(!differs_only_by_live_options(
            &with,
            &bar(json!(["cpu", "systray"])),
            &live()
        ));
        // Nor is another value of it.
        assert!(!differs_only_by_live_options(
            &with,
            &bar(json!(["cpu", { "type": "systray", "pinned": ["b"] }])),
            &live()
        ));
    }

    #[test]
    fn a_module_moved_to_another_object_needs_no_restart() {
        let two = |top: Value, side: Value| {
            json!({ "surface": [
                { "type": "bar", "name": "top", "center": top },
                { "type": "dock", "name": "side", "center": side },
            ] })
        };
        let seeded = json!({ "type": "systray", "pinned": ["a"] });
        assert!(differs_only_by_live_options(
            &two(json!(["cpu", seeded]), json!([])),
            &two(json!(["cpu"]), json!([seeded])),
            &live()
        ));
    }

    #[test]
    fn the_projection_keeps_the_live_part_of_a_draft_alone() {
        let running = json!({
            "launcher": { "width": 560, "enabled": false },
            "surface": [{
                "type": "dock", "name": "dock", "thickness": 48,
                "start": [{ "type": "systray", "pinned": ["a"] }],
                "center": [{ "type": "applications", "preview_layout": "list", "show": "all" }],
            }],
        });
        let candidate = json!({
            "launcher": { "width": 700, "enabled": true },
            "defaults": { "modules": { "applications": { "preview_layout": "row", "separator": false } } },
            "surface": [
                {
                    "type": "dock", "name": "dock", "thickness": 90, "edge": "left",
                    "start": [],
                    "center": [
                        { "type": "applications", "preview_layout": "grid", "show": "pinned" },
                        { "type": "systray", "pinned": ["b"], "enabled": false },
                        { "type": "clock", "format": "x" },
                    ],
                },
                { "type": "bar", "name": "new" },
            ],
        });
        let projected = live_projection(&running, &candidate, &live());
        assert_eq!(
            projected,
            json!({
                "launcher": { "width": 700, "enabled": false },
                "defaults": { "modules": { "applications": { "preview_layout": "row" } } },
                "surface": [{
                    "type": "dock", "name": "dock", "thickness": 48,
                    "start": [],
                    "center": [
                        { "type": "applications", "preview_layout": "grid", "show": "all" },
                        { "type": "systray", "pinned": ["a"], "enabled": false },
                        "clock",
                    ],
                }],
            })
        );
        // What it shows never asks for a restart, and a live draft projects to itself.
        assert!(differs_only_by_live_options(&running, &projected, &live()));
        let live_draft = dock(json!({ "type": "applications", "preview_layout": "grid" }));
        assert_eq!(
            live_projection(&dock(json!("applications")), &live_draft, &live()),
            live_draft
        );
    }

    #[test]
    fn module_defaults_follow_the_same_rule() {
        let defaults =
            |options: Value| json!({ "defaults": { "modules": { "applications": options } } });
        assert!(differs_only_by_live_options(
            &json!({}),
            &defaults(json!({ "preview_layout": "row" })),
            &live()
        ));
        assert!(!differs_only_by_live_options(
            &json!({}),
            &defaults(json!({ "preview_layout": "row", "separator": false })),
            &live()
        ));
    }

    #[test]
    fn the_module_defaults_of_a_surface_type_follow_the_same_rule() {
        // `defaults.dock.modules.<type>`: live options show before the Save.
        let defaults = |options: Value| json!({ "defaults": { "dock": { "modules": { "applications": options } } } });
        let draft = defaults(json!({ "preview_layout": "row" }));
        assert!(differs_only_by_live_options(&json!({}), &draft, &live()));
        assert_eq!(live_projection(&json!({}), &draft, &live()), draft);
        // Taken back, the table goes with it.
        assert_eq!(live_projection(&draft, &json!({}), &live()), json!({}));
        let mixed = defaults(json!({ "preview_layout": "row", "separator": false }));
        assert!(!differs_only_by_live_options(&json!({}), &mixed, &live()));
        assert_eq!(live_projection(&json!({}), &mixed, &live()), draft);
    }

    #[test]
    fn a_live_surface_property_alone_needs_no_restart() {
        let dock = |surface: Value, defaults: Value| {
            let mut config = json!({ "surface": [{ "type": "dock", "name": "dock" }] });
            config["surface"][0]
                .as_object_mut()
                .unwrap()
                .extend(surface.as_object().unwrap().clone());
            if !defaults.is_null() {
                config["defaults"] = json!({ "dock": defaults });
            }
            config
        };
        let running = dock(json!({}), Value::Null);
        // In the occurrence, in the defaults of its type, set and unset.
        for candidate in [
            dock(json!({ "auto_hide_delay": 1500 }), Value::Null),
            dock(json!({}), json!({ "auto_hide_delay": 1500 })),
            dock(
                json!({ "auto_hide_delay": 1500 }),
                json!({ "auto_hide_delay": 300 }),
            ),
        ] {
            assert!(
                differs_only_by_live_options(&running, &candidate, &live()),
                "{candidate}"
            );
            assert!(
                differs_only_by_live_options(&candidate, &running, &live()),
                "{candidate}"
            );
        }
        // Beside another property, or for a key that is not live, a restart is still due.
        for candidate in [
            dock(
                json!({ "auto_hide_delay": 1500, "thickness": 90 }),
                Value::Null,
            ),
            dock(json!({ "auto_hide": true }), Value::Null),
            dock(
                json!({}),
                json!({ "auto_hide_delay": 1500, "reserves_space": true }),
            ),
        ] {
            assert!(
                !differs_only_by_live_options(&running, &candidate, &live()),
                "{candidate}"
            );
        }
        // The same key of another surface type is not the live one.
        let bar = |delay: u32| json!({ "surface": [{ "type": "bar", "name": "top", "auto_hide_delay": delay }] });
        assert!(!differs_only_by_live_options(&bar(1), &bar(2), &live()));
    }

    #[test]
    fn a_live_key_of_the_root_alone_needs_no_restart() {
        let saving = |mode: Value| {
            let mut config = json!({ "surface": [{ "type": "bar", "name": "top" }] });
            if !mode.is_null() {
                config["fullscreen_saving"] = mode;
            }
            config
        };
        assert!(differs_only_by_live_options(
            &saving(Value::Null),
            &saving(json!("standby")),
            &live()
        ));
        assert!(differs_only_by_live_options(
            &saving(json!("normal")),
            &saving(json!("standby")),
            &live()
        ));
        let mut hidden = saving(json!("standby"));
        hidden["hide_taskbar"] = json!(true);
        assert!(!differs_only_by_live_options(
            &saving(json!("standby")),
            &hidden,
            &live()
        ));
    }

    #[test]
    fn the_projection_follows_the_live_surface_properties_and_root_keys() {
        let running = json!({
            "fullscreen_saving": "economy",
            "defaults": { "dock": { "auto_hide_delay": 800, "thickness": 48 } },
            "surface": [
                { "type": "dock", "name": "dock", "auto_hide_delay": 500, "edge": "bottom" },
                { "type": "dock", "name": "side", "edge": "left" },
            ],
        });
        let candidate = json!({
            "fullscreen_saving": "standby",
            "defaults": { "dock": { "auto_hide_delay": 300, "thickness": 90 } },
            "surface": [
                { "type": "dock", "name": "dock", "edge": "top" },
                { "type": "dock", "name": "side", "auto_hide_delay": 2000, "edge": "right" },
                { "type": "dock", "name": "new", "auto_hide_delay": 9 },
            ],
        });
        let projected = live_projection(&running, &candidate, &live());
        assert_eq!(
            projected,
            json!({
                "fullscreen_saving": "standby",
                "defaults": { "dock": { "auto_hide_delay": 300, "thickness": 48 } },
                "surface": [
                    { "type": "dock", "name": "dock", "edge": "bottom" },
                    { "type": "dock", "name": "side", "auto_hide_delay": 2000, "edge": "left" },
                ],
            })
        );
        assert!(differs_only_by_live_options(&running, &projected, &live()));
        // A key that goes from the candidate leaves the projection.
        let bare = json!({ "surface": [{ "type": "dock", "name": "dock", "edge": "bottom" }] });
        assert_eq!(
            live_projection(&running, &bare, &live())["fullscreen_saving"],
            Value::Null
        );
    }

    /// The live geometry of a Bar and a Dock, as the registry declares it.
    fn geometry() -> LiveOptions {
        let dock = ["edge", "thickness", "reserved", "reserves_space"];
        let bar = ["edge", "thickness", "reserved"];
        LiveOptions {
            surfaces: dock
                .iter()
                .map(|key| ("dock".to_owned(), (*key).to_owned()))
                .chain(bar.iter().map(|key| ("bar".to_owned(), (*key).to_owned())))
                .collect(),
            ..live()
        }
    }

    fn seated(bar: Value, dock: Value, defaults: Value) -> Value {
        let mut config = json!({ "surface": [
            { "type": "bar", "name": "top", "center": ["clock"] },
            { "type": "dock", "name": "dock", "center": ["applications"] },
        ] });
        for (index, properties) in [bar, dock].into_iter().enumerate() {
            config["surface"][index]
                .as_object_mut()
                .unwrap()
                .extend(properties.as_object().unwrap().clone());
        }
        if !defaults.is_null() {
            config["defaults"] = defaults;
        }
        config
    }

    #[test]
    fn the_edge_thickness_and_band_of_a_surface_need_no_restart() {
        let running = seated(json!({}), json!({}), Value::Null);
        for candidate in [
            seated(json!({ "edge": "bottom" }), json!({}), Value::Null),
            seated(
                json!({ "thickness": 32, "reserved": 0 }),
                json!({}),
                Value::Null,
            ),
            seated(
                json!({}),
                json!({ "edge": "left", "thickness": 72, "reserved": 80, "reserves_space": true }),
                Value::Null,
            ),
            seated(
                json!({}),
                json!({}),
                json!({ "bar": { "thickness": 50 }, "dock": { "edge": "right", "reserves_space": true } }),
            ),
            // With a Module that comes, and a live Module option.
            seated(
                json!({ "edge": "bottom", "center": ["clock", "cpu"] }),
                json!({ "thickness": 90, "center": [{ "type": "applications", "preview_layout": "grid" }] }),
                Value::Null,
            ),
        ] {
            assert!(
                differs_only_by_live_options(&running, &candidate, &geometry()),
                "{candidate}"
            );
            assert!(
                differs_only_by_live_options(&candidate, &running, &geometry()),
                "{candidate}"
            );
        }
        // Its screen, its name and its presence still need one; so does the band a Bar has no key
        // for, which follows its `reserved`.
        for candidate in [
            seated(
                json!({ "monitor": "\\\\.\\DISPLAY2" }),
                json!({}),
                Value::Null,
            ),
            seated(
                json!({}),
                json!({ "edge": "top", "enabled": false }),
                Value::Null,
            ),
            seated(json!({ "reserves_space": false }), json!({}), Value::Null),
            seated(
                json!({}),
                json!({}),
                json!({ "dock": { "monitor": "primary" } }),
            ),
        ] {
            assert!(
                !differs_only_by_live_options(&running, &candidate, &geometry()),
                "{candidate}"
            );
        }
    }

    #[test]
    fn the_projection_moves_a_surface_but_never_to_another_screen() {
        let running = seated(
            json!({ "monitor": "primary" }),
            json!({ "edge": "bottom" }),
            json!({ "dock": { "thickness": 110 } }),
        );
        let candidate = seated(
            json!({ "monitor": "\\\\.\\DISPLAY2", "edge": "bottom", "reserved": 0 }),
            json!({ "edge": "left", "reserves_space": true }),
            json!({ "dock": { "thickness": 72, "monitor": "\\\\.\\DISPLAY2" } }),
        );
        let projected = live_projection(&running, &candidate, &geometry());
        assert_eq!(
            projected,
            seated(
                json!({ "monitor": "primary", "edge": "bottom", "reserved": 0 }),
                json!({ "edge": "left", "reserves_space": true }),
                json!({ "dock": { "thickness": 72 } }),
            )
        );
        assert!(differs_only_by_live_options(
            &running,
            &projected,
            &geometry()
        ));
        // An edge the candidate no longer sets goes back to the default of its type.
        let bare = seated(json!({}), json!({}), Value::Null);
        assert_eq!(
            live_projection(&running, &bare, &geometry())["surface"][1]["edge"],
            Value::Null
        );
    }

    /// The geometry, and the set of surfaces the Save applies by relaunching the host, as the
    /// registry declares them.
    fn relaunched() -> LiveOptions {
        LiveOptions {
            relaunch: ["bar", "dock"]
                .iter()
                .flat_map(|kind| {
                    RELAUNCH_KEYS
                        .iter()
                        .map(move |key| ((*kind).to_owned(), (*key).to_owned()))
                })
                .collect(),
            ..geometry()
        }
    }

    #[test]
    fn the_set_of_surfaces_needs_no_restart() {
        let running = seated(json!({}), json!({}), Value::Null);
        let with = |change: &dyn Fn(&mut Value)| {
            let mut config = running.clone();
            change(&mut config);
            config
        };
        for candidate in [
            // Renamed, on another screen, in standby, with the defaults of its type.
            with(&|config| config["surface"][1]["name"] = json!("side")),
            with(&|config| config["surface"][0]["monitor"] = json!("\\\\.\\DISPLAY2")),
            with(&|config| config["surface"][1]["enabled"] = json!(false)),
            with(&|config| config["defaults"] = json!({ "dock": { "monitor": "primary" } })),
            // Removed, whatever it carries; reordered.
            with(&|config| {
                config["surface"].as_array_mut().unwrap().remove(1);
            }),
            with(&|config| config["surface"].as_array_mut().unwrap().reverse()),
            // Added: with its geometry and bare Modules, which the relaunched host shows.
            with(&|config| {
                config["surface"].as_array_mut().unwrap().push(json!({
                    "type": "dock", "name": "second", "edge": "left", "monitor": "\\\\.\\DISPLAY2",
                    "center": ["applications"],
                }))
            }),
            // Renamed and moved at once, with a live option of one of its Modules.
            with(&|config| {
                config["surface"][1]["name"] = json!("side");
                config["surface"][1]["edge"] = json!("left");
                config["surface"][1]["center"] =
                    json!([{ "type": "applications", "preview_layout": "grid" }]);
            }),
        ] {
            assert!(
                differs_only_by_live_options(&running, &candidate, &relaunched()),
                "{candidate}"
            );
            assert!(
                differs_only_by_live_options(&candidate, &running, &relaunched()),
                "{candidate}"
            );
        }
        // A surface that comes with what a restart applies still asks for one: a property that is
        // not live, or a Module occurrence with an option that is not.
        let thick = LiveOptions {
            surfaces: BTreeSet::new(),
            ..relaunched()
        };
        let added = |surface: Value| {
            with(&|config| {
                config["surface"]
                    .as_array_mut()
                    .unwrap()
                    .push(surface.clone())
            })
        };
        assert!(!differs_only_by_live_options(
            &running,
            &added(json!({ "type": "dock", "name": "second", "thickness": 90 })),
            &thick
        ));
        assert!(!differs_only_by_live_options(
            &running,
            &added(
                json!({ "type": "dock", "name": "second", "center": [{ "type": "systray", "pinned": ["a"] }] })
            ),
            &relaunched()
        ));
        // Without the relaunch keys, all of it asks for a restart, as before.
        assert!(!differs_only_by_live_options(
            &running,
            &with(&|config| config["surface"][1]["name"] = json!("side")),
            &geometry()
        ));
        // Only the type whose names are live may come and go.
        let docks_only = LiveOptions {
            relaunch: [("dock".to_owned(), "name".to_owned())].into(),
            ..geometry()
        };
        assert!(differs_only_by_live_options(
            &running,
            &with(&|config| config["surface"][1]["name"] = json!("side")),
            &docks_only
        ));
        assert!(!differs_only_by_live_options(
            &running,
            &with(&|config| config["surface"][0]["name"] = json!("main")),
            &docks_only
        ));
    }

    #[test]
    fn a_preview_shows_nothing_of_the_set_of_surfaces() {
        let running = seated(json!({ "monitor": "primary" }), json!({}), Value::Null);
        let candidate = json!({ "surface": [
            { "type": "bar", "name": "top", "center": ["clock"], "monitor": "\\\\.\\DISPLAY2", "edge": "bottom" },
            { "type": "dock", "name": "side", "center": ["applications"], "thickness": 90 },
            { "type": "dock", "name": "second", "enabled": false },
        ] });
        assert!(differs_only_by_live_options(
            &running,
            &candidate,
            &relaunched()
        ));
        // The draft is not all shown by a preview: its screen, its new name, its new surface.
        let shown = relaunched().shown_by_a_preview();
        assert!(shown.relaunch.is_empty());
        assert!(!differs_only_by_live_options(&running, &candidate, &shown));
        let projected = live_projection(&running, &candidate, &relaunched());
        assert_eq!(
            projected,
            seated(
                json!({ "monitor": "primary", "edge": "bottom" }),
                json!({}),
                Value::Null
            ),
            "the Bar moves on its screen; the renamed Dock and the new one wait for the Save"
        );
        assert!(differs_only_by_live_options(&running, &projected, &shown));
    }
}
