//! Permanent regression coverage for the registry's
//! `document = "config"` domain, the former config schema — retired along with
//! the former Settings schema parser once Settings and `loof-core`'s validation both read
//! the registry directly.
//! These assertions were checked against the source file while it still existed (its 87
//! `[[param]]`/17 `[[module]]` entries); now that it is gone, the expected numbers are pinned here as
//! plain literals instead.

use loof_registry::{Document, Registry};

/// The number of parameters of the `config` domain, pinned: an option added to or removed from the
/// registry changes it knowingly, here, and never by accident.
#[test]
fn registry_has_exactly_186_config_params() {
    let registry = Registry;
    let count = registry
        .params()
        .iter()
        .filter(|p| p.document == Document::Config)
        .count();
    assert_eq!(count, 186);
}

/// Spot-checks (key, default, values, bounds) across a representative param from every scope
/// that fanned out (defaults, surface) and one that doesn't (module).
#[test]
fn spot_checked_config_params_carry_the_expected_defaults_values_and_bounds() {
    let registry = Registry;

    // scope = "defaults" fan-out: bar.defaults.reserved / dock.defaults.reserved, contextual
    // default "44 (bar) / 64 (dock)" in the source becomes two scalar defaults. A Status bar fills
    // its reserved space unless it has a height of its own, and may reserve nothing.
    let bar_defaults_reserved = registry.param("bar.defaults.reserved").expect("declared");
    let dock_defaults_reserved = registry.param("dock.defaults.reserved").expect("declared");
    assert_eq!(bar_defaults_reserved.default, "44");
    assert_eq!(dock_defaults_reserved.default, "64");
    assert_eq!(bar_defaults_reserved.min, Some(0.0));
    assert_eq!(bar_defaults_reserved.max, Some(4096.0));
    assert_eq!(bar_defaults_reserved.key, Some("reserved"));
    assert_eq!(
        registry.param("bar.thickness").expect("declared").min,
        Some(1.0)
    );
    assert_eq!(
        registry
            .param("dock.defaults.reserved")
            .expect("declared")
            .min,
        Some(1.0)
    );

    // scope = "surface" fan-out: bar.edge / dock.edge, contextual default "top (bar) / bottom
    // (dock)" becomes two scalar defaults.
    assert_eq!(registry.param("bar.edge").expect("declared").default, "top");
    assert_eq!(
        registry.param("dock.edge").expect("declared").default,
        "bottom"
    );

    // scope = "surface", dock-only (no bar.pinned).
    assert!(registry.param("dock.pinned").is_some());
    assert!(registry.param("bar.pinned").is_none());

    // scope = "module" (1:1, no fan-out) — systray's 3 options, values/labels intact, real
    // Module type ("systray") carried on the shared node's `key`, not its Theme id ("tray").
    let overflow = registry
        .param("modules.tray.overflow-mode")
        .expect("declared");
    assert_eq!(overflow.values, Some(["inline", "flyout"].as_slice()));
    assert_eq!(overflow.default, "inline");
    assert_eq!(overflow.key, Some("overflow_mode"));
    assert_eq!(
        registry.node("modules.tray").and_then(|node| node.key),
        Some("systray")
    );

    // The overflow of the Flyout list: two values, today's behaviour by default, shown
    // only for the list layout.
    let list_overflow = registry
        .param("modules.tray.list-overflow")
        .expect("declared");
    assert_eq!(list_overflow.values, Some(["grow", "columns"].as_slice()));
    assert_eq!(list_overflow.default, "grow");
    assert_eq!(list_overflow.key, Some("list_overflow"));
    assert_eq!(
        list_overflow.when,
        Some("modules.tray.flyout-layout = list")
    );

    // The options nothing reads any more are not declared: the size and the distance of a
    // popup (the Theme's), the artwork of the Start and System menu buttons and the label
    // and description overrides of the System menu, Gloofy's `open_settings`. The
    // core takes them out of a file that still holds one.
    for registry_id in [
        "modules.notifications.width",
        "modules.notifications.height",
        "modules.notifications.gap",
        "modules.start.design",
        "modules.system-menu.design",
        "modules.system-menu.gap",
        "modules.system-menu.width",
        "modules.system-menu.height",
        "modules.system-menu.labels",
        "modules.system-menu.descriptions",
        "modules.brand.open-settings",
    ] {
        assert!(registry.param(registry_id).is_none(), "{registry_id}");
    }
}

/// `key = "type"` (`scope = "surface"` in the source) is the one param deliberately excluded
/// rather than ported — it would only ever mirror which registry file/node it lives in.
#[test]
fn surface_type_is_deliberately_not_a_registry_param() {
    let registry = Registry;
    assert!(registry.param("bar.type").is_none());
    assert!(registry.param("dock.type").is_none());
}

/// The disjunction grammar (`<id> = v1 or v2 or ...`) the config domain's `when` needed (the
/// source's `requires`) round-trips through `build.rs`'s validation — this test exercises it by
/// simply loading the compiled registry: `modules.applications.separator`'s `when` uses it.
#[test]
fn module_requires_disjunction_survives_as_a_when_expression() {
    let registry = Registry;
    let param = registry
        .param("modules.applications.separator")
        .expect("declared");
    assert_eq!(
        param.when,
        Some("modules.applications.group-pinned = start or end")
    );
}
