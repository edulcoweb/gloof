//! Flyout, Panel and Overlay frames and items inherit from `surfaces.common.*`
//! instead of pointing at the foundations directly, and the Dock padding is a `sides` composition.
//! The move must not change a single resolved default: each moved parameter still ends on the
//! foundation reference (or literal) it had before.

use loof_registry::{Compose, Registry};

/// Follows pure `{other.id}` defaults from `id` and returns the chain of ids walked, `id` first.
fn chain(registry: &Registry, id: &str) -> Vec<&'static str> {
    let mut out = Vec::new();
    let mut current = registry
        .param(id)
        .unwrap_or_else(|| panic!("param not found: {id}"));
    loop {
        out.push(current.id);
        let Some(next) = registry.inherits_from(current.id) else {
            return out;
        };
        assert!(!out.contains(&next), "alias cycle on {id}: {out:?}");
        current = registry.param(next).expect("alias resolved to a param");
    }
}

/// The literal a chain ends on, or the id of the last param when it ends on a non-literal.
fn terminal_default(registry: &Registry, id: &str) -> &'static str {
    let last = *chain(registry, id).last().unwrap();
    registry.param(last).unwrap().default
}

/// `(parameter, default it had before, the common parameter it now goes through)`.
const MOVED: &[(&str, &str, &str)] = &[
    (
        "surfaces.flyout.frame.radius",
        "{shape.radius-lg}",
        "surfaces.common.frame.radius",
    ),
    (
        "surfaces.flyout.frame.border.color",
        "color-mix(in srgb, {palette.primary.500} calc({material.border.opacity} * 100%), transparent)",
        "surfaces.common.frame.border.color",
    ),
    (
        "surfaces.panel.frame.radius",
        "{shape.radius-lg}",
        "surfaces.common.frame.radius",
    ),
    (
        "surfaces.panel.frame.border.color",
        "color-mix(in srgb, {palette.primary.500} calc({material.border.opacity} * 100%), transparent)",
        "surfaces.common.frame.border.color",
    ),
    (
        "surfaces.flyout.items.background.color",
        "{palette.plane.raised}",
        "surfaces.common.items.background.color",
    ),
    (
        "surfaces.panel.items.background.color",
        "{palette.plane.raised}",
        "surfaces.common.items.background.color",
    ),
    (
        "surfaces.overlay.items.background.color",
        "{palette.plane.raised}",
        "surfaces.common.items.background.color",
    ),
];

/// The sides of a border, in the order of the CSS shorthand.
const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];

/// The border width of the Flyouts and Panels, split by side: each side of a surface
/// is the alias of the same side of the common frame, which ends on `{material.border.width}`.
fn moved_widths() -> Vec<(String, &'static str, String)> {
    let mut out = Vec::new();
    for surface in ["flyout", "panel"] {
        for side in SIDES {
            out.push((
                format!("surfaces.{surface}.frame.border.width.{side}"),
                "{material.border.width}",
                format!("surfaces.common.frame.border.width.{side}"),
            ));
        }
    }
    out
}

#[test]
fn moved_surface_parameters_resolve_to_what_they_resolved_to_before() {
    let registry = Registry;
    let mut moved: Vec<(String, &str, String)> = MOVED
        .iter()
        .map(|&(id, before, common)| (id.to_owned(), before, common.to_owned()))
        .collect();
    moved.extend(moved_widths());
    for (id, before, common) in moved {
        let (id, common) = (id.as_str(), common.as_str());
        let param = registry.param(id).unwrap();
        assert_eq!(
            param.default,
            format!("{{{common}}}"),
            "{id} must be a pure alias of {common}"
        );
        assert_eq!(registry.inherits_from(id), Some(param_id(common)));
        assert!(
            registry.heirs(common).contains(&param.id),
            "{id} must be an heir of {common}"
        );

        // The common parameter carries exactly the reference the surface used to carry.
        let common_param = registry.param(common).unwrap();
        assert_eq!(common_param.default, before, "default of {common}");

        // Same end of chain as the former direct default: a foundation reference resolves like the
        // foundation itself, a literal stays that literal.
        let expected = match before
            .strip_prefix('{')
            .and_then(|rest| rest.strip_suffix('}'))
        {
            Some(foundation) => terminal_default(&registry, foundation),
            None => before,
        };
        assert_eq!(terminal_default(&registry, id), expected, "resolved {id}");
        if let Some(foundation) = before
            .strip_prefix('{')
            .and_then(|rest| rest.strip_suffix('}'))
        {
            let walked = chain(&registry, id);
            assert_eq!(
                walked.last(),
                chain(&registry, foundation).last(),
                "{id} must end on the same parameter as {foundation}: {walked:?}"
            );
            assert!(walked.contains(&param_id(foundation)), "{walked:?}");
        }

        // The ids themselves, their kind, bounds and level are unchanged by the move.
        assert_eq!(common_param.kind, param.kind, "kind of {common}");
        assert_eq!(common_param.min, param.min, "min of {common}");
        assert_eq!(common_param.max, param.max, "max of {common}");
        assert_eq!(common_param.step, param.step, "step of {common}");
        assert_eq!(common_param.level, param.level, "level of {common}");
    }
}

/// The Overlay frame differs from Flyout and Panel on every token it has (square corners, no
/// border), so it keeps its own literals rather than inheriting a value it would not render with.
#[test]
fn overlay_frame_keeps_its_own_literal_defaults() {
    let registry = Registry;
    for (id, literal) in [
        ("surfaces.overlay.frame.radius", "0px"),
        ("surfaces.overlay.frame.border.color", "rgba(0, 0, 0, 0)"),
    ] {
        assert_eq!(registry.param(id).unwrap().default, literal, "{id}");
        assert_eq!(registry.inherits_from(id), None, "{id}");
    }
    for side in SIDES {
        let id = format!("surfaces.overlay.frame.border.width.{side}");
        assert_eq!(registry.param(&id).unwrap().default, "0px", "{id}");
        assert_eq!(registry.inherits_from(&id), None, "{id}");
    }
}

#[test]
fn common_frame_and_items_are_nodes_with_the_expected_children() {
    let registry = Registry;
    for node in [
        "surfaces.common.frame",
        "surfaces.common.frame.border",
        "surfaces.common.items",
        "surfaces.common.items.background",
    ] {
        assert!(registry.node(node).is_some(), "missing node: {node}");
    }
    let frame = registry.children("surfaces.common.frame");
    let mut leaves: Vec<_> = frame.params.iter().map(|p| p.id).collect();
    leaves.sort_unstable();
    // The shadow opacity of the frame was never drawn, it is gone.
    assert_eq!(leaves, ["surfaces.common.frame.radius"]);
    let border = registry.children("surfaces.common.frame.border");
    let mut leaves: Vec<_> = border.params.iter().map(|p| p.id).collect();
    leaves.sort_unstable();
    // The width is a node of four sides, like the padding of the Dock.
    assert_eq!(leaves, ["surfaces.common.frame.border.color"]);
    assert_eq!(
        registry
            .node("surfaces.common.frame.border.width")
            .unwrap()
            .compose,
        Some(Compose::Sides)
    );
    let mut sides: Vec<_> = registry
        .children("surfaces.common.frame.border.width")
        .params
        .iter()
        .map(|p| p.id)
        .collect();
    sides.sort_unstable();
    assert_eq!(
        sides,
        [
            "surfaces.common.frame.border.width.bottom",
            "surfaces.common.frame.border.width.left",
            "surfaces.common.frame.border.width.right",
            "surfaces.common.frame.border.width.top"
        ]
    );
}

/// The keys of a frame that Settings sets by side or by corner are `compose` nodes of four
/// members, and the single key leaves the registry with its CSS name, as the Dock padding did.
#[test]
fn the_frame_keys_set_by_side_or_corner_are_compositions_without_the_single_key() {
    let registry = Registry;
    let corners = ["top-left", "top-right", "bottom-right", "bottom-left"];
    // (id, how it composes, its former CSS name, the slice that reads its members)
    let split: &[(&str, Compose, &str, &str)] = &[
        (
            "dock.frame.radius",
            Compose::Corners,
            "--dock-frame-radius",
            "dock",
        ),
        (
            "dock.frame.border.width",
            Compose::Sides,
            "--dock-frame-border-width",
            "dock",
        ),
        ("launcher.frame.padding", Compose::Sides, "", "popup"),
        ("launcher.frame.border.width", Compose::Sides, "", "popup"),
        (
            "surfaces.common.frame.border.width",
            Compose::Sides,
            "--popup-surface-frame-border-width",
            "",
        ),
        (
            "surfaces.flyout.frame.border.width",
            Compose::Sides,
            "--flyout-border-width",
            "popup",
        ),
        (
            "surfaces.panel.frame.border.width",
            Compose::Sides,
            "--panel-border-width",
            "popup",
        ),
        (
            "surfaces.overlay.frame.border.width",
            Compose::Sides,
            "--overlay-border-width",
            "popup",
        ),
    ];
    for &(id, compose, old_css, consumer) in split {
        assert!(
            registry.param(id).is_none(),
            "{id} is a node now, not a key"
        );
        assert_eq!(registry.node(id).unwrap().compose, Some(compose), "{id}");
        if !old_css.is_empty() {
            assert!(
                registry
                    .params()
                    .iter()
                    .all(|p| !p.aliases.contains(&old_css)),
                "{old_css} must not alias a parameter"
            );
        }
        let members: &[&str] = match compose {
            Compose::Corners => &corners,
            Compose::Sides => &SIDES,
        };
        let mut found: Vec<_> = registry.children(id).params.iter().map(|p| p.id).collect();
        found.sort_unstable();
        let mut expected: Vec<String> = members.iter().map(|m| format!("{id}.{m}")).collect();
        expected.sort_unstable();
        assert_eq!(found, expected, "{id}");
        for member in members {
            let member_id = format!("{id}.{member}");
            let param = registry.param(&member_id).unwrap();
            assert_eq!(
                param.consumers.first().copied().unwrap_or(""),
                consumer,
                "{member_id}"
            );
        }
    }
    // A surface that followed another follows the member of the same name.
    for side in SIDES {
        assert_eq!(
            param_default(&registry, &format!("launcher.frame.border.width.{side}")),
            format!("{{surfaces.flyout.frame.border.width.{side}}}")
        );
        assert_eq!(
            param_default(
                &registry,
                &format!("surfaces.flyout.frame.border.width.{side}")
            ),
            format!("{{surfaces.common.frame.border.width.{side}}}")
        );
        assert_eq!(
            param_default(
                &registry,
                &format!("surfaces.common.frame.border.width.{side}")
            ),
            "{material.border.width}"
        );
    }
    for corner in corners {
        assert_eq!(
            param_default(&registry, &format!("dock.frame.radius.{corner}")),
            "{shape.radius-lg}"
        );
    }
    // The radius of the Launcher and of the popups stays one key.
    for id in [
        "launcher.frame.radius",
        "surfaces.flyout.frame.radius",
        "surfaces.panel.frame.radius",
        "surfaces.overlay.frame.radius",
        "surfaces.common.frame.radius",
    ] {
        assert!(registry.param(id).is_some(), "{id} stays one key");
    }
}

fn param_default(registry: &Registry, id: &str) -> String {
    registry
        .param(id)
        .unwrap_or_else(|| panic!("{id}"))
        .default
        .to_owned()
}

#[test]
fn dock_frame_padding_is_one_sides_composition_without_the_legacy_shorthand() {
    let registry = Registry;
    assert_eq!(
        registry.node("dock.frame.padding").unwrap().compose,
        Some(Compose::Sides)
    );
    assert!(
        registry.param("dock.frame.padding.all").is_none(),
        "dock.frame.padding.all is retired"
    );
    // The former CSS name of the shorthand no longer belongs to any parameter.
    assert!(
        registry
            .params()
            .iter()
            .all(|p| !p.aliases.contains(&"--dock-pad")),
        "--dock-pad must not alias a parameter"
    );
    let mut sides: Vec<_> = registry
        .children("dock.frame.padding")
        .params
        .iter()
        .map(|p| p.id)
        .collect();
    sides.sort_unstable();
    assert_eq!(
        sides,
        [
            "dock.frame.padding.bottom",
            "dock.frame.padding.left",
            "dock.frame.padding.right",
            "dock.frame.padding.top"
        ]
    );
}

fn param_id(id: &str) -> &'static str {
    Registry.param(id).unwrap_or_else(|| panic!("{id}")).id
}
