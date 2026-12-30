//! Pick in Carve: the funnel levels of the chains a prototype
//! reported, what the shell outlines, `Tab` across objects and the drop of a module.

use loof_ipc::pick::{Link, Target};
use loof_settings_model::carve::{
    Face, Object, Reach, Selection, config_module_type, registry_module_segment,
};
use loof_settings_model::carve_pick::{
    DropAction, DropRefusal, DropRequest, Fate, THREAD_MAX, click_level, cycle_object,
    dragged_module, drop_plan, drop_plan_with, funnel_level, levels, outline_of, parse_slot,
    scope_targets, slot, thread, walk, zone_of_target, zone_targets,
};
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::objects::{self, Zone};
use loof_settings_model::options::Scope;
use loof_settings_model::registry::Registry;
use loof_settings_model::{SettingsModel, Snapshot};
use serde_json::{Value, json};

const DOCK: ObjectKind = ObjectKind::Dock;
const BAR: ObjectKind = ObjectKind::StatusBar;

/// `node` or `node[instance]`.
fn chain(text: &str) -> Vec<Link> {
    text.split(" > ")
        .map(|part| {
            let (node, instance) = match part.split_once('[') {
                Some((node, rest)) => (node, Some(rest.trim_end_matches(']').to_owned())),
                None => (part, None),
            };
            Link {
                node: node.to_owned(),
                instance,
                bounds: None,
            }
        })
        .collect()
}

fn target(node: &str, instance: Option<&str>) -> Target {
    Target {
        node: node.to_owned(),
        instance: instance.map(str::to_owned),
    }
}

fn with_part(object: Object, part: &str) -> Selection {
    let mut selection = Selection::new(object);
    assert!(selection.descend_part(part), "{part}");
    selection
}

fn main_dock() -> Object {
    Object::instance(DOCK, "main-dock")
}

fn main_bar() -> Object {
    Object::instance(BAR, "main-bar")
}

/// The `applications` module of the Dock `main-dock`, declared at the center, second.
fn applications() -> Object {
    Object::module(DOCK, "main-dock", Zone::Center, 1, "applications")
}

const INDICATORS: &str = "dock.modules.applications.indicators";

// -- The chains of the spike ------------------------------------------------------------------------

/// One chain, the surface that reported it, and the selections of its levels, widest first, each
/// with the outline the shell draws for it.
type Case = (&'static str, &'static str, Vec<(Selection, Target)>);

fn cases() -> Vec<Case> {
    let bat = Object::module(BAR, "main-bar", Zone::Start, 2, "bat");
    vec![
        (
            "an item of the Dock",
            "dock.items[firefox] > dock.items > dock[main-dock]",
            vec![
                (
                    Selection::new(main_dock()),
                    target("dock", Some("main-dock")),
                ),
                (
                    with_part(main_dock(), "dock.items"),
                    target("dock.items", Some("firefox")),
                ),
            ],
        ),
        (
            "the border band of the Dock",
            "dock.frame[main-dock] > dock[main-dock]",
            vec![
                (
                    Selection::new(main_dock()),
                    target("dock", Some("main-dock")),
                ),
                (
                    with_part(main_dock(), "dock.frame"),
                    target("dock.frame", Some("main-dock")),
                ),
            ],
        ),
        (
            "the background of the Status bar",
            "bar.background[main-bar] > bar[main-bar]",
            vec![
                (Selection::new(main_bar()), target("bar", Some("main-bar"))),
                (
                    with_part(main_bar(), "bar.background"),
                    target("bar.background", Some("main-bar")),
                ),
            ],
        ),
        (
            "a module with a chip",
            "modules.cpu.chip[2:1] > modules.cpu.chip > modules.cpu > bar[main-bar]",
            vec![
                (Selection::new(main_bar()), target("bar", Some("main-bar"))),
                (
                    Selection::new(Object::module(BAR, "main-bar", Zone::End, 1, "cpu")),
                    target("modules.cpu.chip", Some("2:1")),
                ),
                (
                    with_part(
                        Object::module(BAR, "main-bar", Zone::End, 1, "cpu"),
                        "modules.cpu.chip",
                    ),
                    target("modules.cpu.chip", Some("2:1")),
                ),
            ],
        ),
        (
            "a module with no chip",
            "modules.bat[0:2] > modules > bar[main-bar]",
            vec![
                (Selection::new(main_bar()), target("bar", Some("main-bar"))),
                (Selection::new(bat), target("modules.bat", Some("0:2"))),
            ],
        ),
        (
            "the Tray of the Dock",
            "dock.modules.tray[1:0] > dock.modules.tray > dock.modules > dock[main-dock]",
            vec![
                (
                    Selection::new(main_dock()),
                    target("dock", Some("main-dock")),
                ),
                (
                    // The selection holds the type the configuration names; the outline, the registry's.
                    Selection::new(Object::module(
                        DOCK,
                        "main-dock",
                        Zone::Center,
                        0,
                        "systray",
                    )),
                    target("dock.modules.tray", Some("1:0")),
                ),
                // What the Dock keeps for the Tray is a part of its page: its size.
                (
                    with_part(
                        Object::module(DOCK, "main-dock", Zone::Center, 0, "systray"),
                        "dock.modules.tray",
                    ),
                    target("dock.modules.tray", Some("1:0")),
                ),
            ],
        ),
        (
            "the dot of an open window, in the icon of an application",
            "dock.modules.applications.indicators.open-window[1:1] > \
             dock.modules.applications.indicators.open-window > \
             dock.modules.applications.indicators > dock.modules.applications > dock.modules > \
             dock.items[firefox] > dock.items > dock[main-dock]",
            vec![
                (
                    Selection::new(main_dock()),
                    target("dock", Some("main-dock")),
                ),
                (
                    with_part(main_dock(), "dock.items"),
                    target("dock.items", Some("firefox")),
                ),
                (
                    Selection::new(applications()),
                    target(
                        "dock.modules.applications.indicators.open-window",
                        Some("1:1"),
                    ),
                ),
                (
                    with_part(applications(), INDICATORS),
                    target(
                        "dock.modules.applications.indicators.open-window",
                        Some("1:1"),
                    ),
                ),
                (
                    with_part(
                        applications(),
                        "dock.modules.applications.indicators.open-window",
                    ),
                    target(
                        "dock.modules.applications.indicators.open-window",
                        Some("1:1"),
                    ),
                ),
            ],
        ),
        (
            "the focus indicator, over the icons",
            "dock.modules.applications.indicators.focus[1:1] > dock.modules.applications.indicators.focus > \
             dock.modules.applications.indicators > dock.modules.applications > dock.modules > \
             dock[main-dock]",
            vec![
                (
                    Selection::new(main_dock()),
                    target("dock", Some("main-dock")),
                ),
                (
                    Selection::new(applications()),
                    target("dock.modules.applications.indicators.focus", Some("1:1")),
                ),
                (
                    with_part(applications(), INDICATORS),
                    target("dock.modules.applications.indicators.focus", Some("1:1")),
                ),
                (
                    with_part(applications(), "dock.modules.applications.indicators.focus"),
                    target("dock.modules.applications.indicators.focus", Some("1:1")),
                ),
            ],
        ),
        (
            "a separator of the Status bar",
            "bar.modules.separator[end:3] > bar.modules > bar[main-bar]",
            vec![
                (Selection::new(main_bar()), target("bar", Some("main-bar"))),
                (
                    Selection::new(Object::module(BAR, "main-bar", Zone::End, 3, "separator")),
                    target("bar.modules.separator", Some("end:3")),
                ),
            ],
        ),
        (
            "a Dock module that still carries a bare slot",
            "modules.cpu[3] > dock[main-dock]",
            vec![(
                Selection::new(main_dock()),
                target("dock", Some("main-dock")),
            )],
        ),
        (
            "a popup part (two levels)",
            "surfaces.flyout.background > surfaces.flyout",
            vec![
                (
                    with_part(Object::Popups, "surfaces.flyout"),
                    target("surfaces.flyout", None),
                ),
                (
                    with_part(Object::Popups, "surfaces.flyout.background"),
                    target("surfaces.flyout.background", None),
                ),
            ],
        ),
        (
            "the Dock named by the surface alone",
            "dock.items[chrome]",
            vec![
                (
                    Selection::new(main_dock()),
                    target("dock", Some("main-dock")),
                ),
                (
                    with_part(main_dock(), "dock.items"),
                    target("dock.items", Some("chrome")),
                ),
            ],
        ),
    ]
}

fn surface_of(chain: &str) -> &'static str {
    if chain.contains("bar") {
        "main-bar"
    } else {
        "main-dock"
    }
}

#[test]
fn each_chain_of_the_spike_gives_its_levels_widest_first() {
    for (name, text, expected) in cases() {
        let got: Vec<(Selection, Target)> = levels(surface_of(text), &chain(text))
            .into_iter()
            .map(|level| (level.selection, level.outline))
            .collect();
        assert_eq!(got, expected, "{name}: {text}");
    }
}

#[test]
fn from_chain_takes_the_level_and_stays_on_the_narrowest() {
    for (name, text, expected) in cases() {
        let surface = surface_of(text);
        for (at, (selection, _)) in expected.iter().enumerate() {
            let got = Selection::from_chain(surface, &chain(text), at);
            assert_eq!(&got, selection, "{name}: level {at}");
        }
        let last = &expected.last().expect("a level").0;
        assert_eq!(
            &Selection::from_chain(surface, &chain(text), 99),
            last,
            "{name}"
        );
    }
}

#[test]
fn a_chain_that_names_no_object_selects_nothing() {
    assert_eq!(Selection::from_chain("main-bar", &[], 0), Selection::root());
    let loose = chain("modules.cpu.chip[2:1] > modules.cpu");
    assert!(levels("main-bar", &loose).is_empty());
    assert_eq!(
        Selection::from_chain("main-bar", &loose, 1),
        Selection::root()
    );
    // Grouping nodes alone are not objects either.
    assert!(levels("x", &chain("dock.modules > modules")).is_empty());
}

// -- The funnel -------------------------------------------------------------------------------------

#[test]
fn a_first_click_takes_the_object_and_each_click_inside_goes_one_level_down() {
    let text = "modules.cpu.chip[2:1] > modules.cpu.chip > modules.cpu > bar[main-bar]";
    let levels = levels("main-bar", &chain(text));
    assert_eq!(funnel_level(&levels, None), 0);
    let mut current = levels[funnel_level(&levels, None)].selection.clone();
    let mut visited = vec![current.clone()];
    for _ in 0..3 {
        let next = funnel_level(&levels, Some(&current));
        current = levels[next].selection.clone();
        visited.push(current.clone());
    }
    // The object, the module, its chip, and then it stays.
    assert_eq!(visited[0], Selection::new(main_bar()));
    assert_eq!(visited[1].object().module_type_key(), Some("cpu"));
    assert_eq!(visited[2].part(), Some("modules.cpu.chip"));
    assert_eq!(visited[3], visited[2]);
}

#[test]
fn a_click_outside_the_selection_starts_again_from_the_object() {
    let items = levels(
        "main-dock",
        &chain("dock.items[firefox] > dock.items > dock[main-dock]"),
    );
    let elsewhere = Selection::new(main_bar());
    assert_eq!(funnel_level(&items, Some(&elsewhere)), 0);
    // Another Dock item while the part is selected stays on the part.
    let part = with_part(main_dock(), "dock.items");
    assert_eq!(funnel_level(&items, Some(&part)), 1);
    // The face and the state of the previous selection do not matter.
    let options = Selection::new(main_dock()).with_face(Face::Options);
    assert_eq!(funnel_level(&items, Some(&options)), 1);
    assert_eq!(funnel_level(&[], None), 0);
}

// -- Walking the levels -----------------------------------------------------------------

/// The dot of an open window in the icon of an application: five levels, the Dock down to the mark.
const DOT: &str = "dock.modules.applications.indicators.open-window[1:1] > \
                   dock.modules.applications.indicators.open-window > \
                   dock.modules.applications.indicators > dock.modules.applications > dock.modules > \
                   dock.items[firefox] > dock.items > dock[main-dock]";

/// The registry labels the thread reads, as the funnel names them.
fn label_of(id: &str) -> Option<String> {
    let label = match id {
        "dock.items" => "Items",
        "modules.applications" => "Applications",
        "dock.modules.applications.indicators" => "Indicators",
        "dock.modules.applications.indicators.open-window" => "Open window",
        "modules.cpu" => "CPU",
        "modules.cpu.chip" => "Chip",
        _ => return None,
    };
    Some(label.to_owned())
}

#[test]
fn the_wheel_walks_the_chain_from_the_narrowest_and_stops_at_both_ends() {
    let levels = levels("main-dock", &chain(DOT));
    assert_eq!(levels.len(), 5);
    let last = levels.len() - 1;
    // A hover stands on the narrowest: toward the child there is nowhere to go.
    assert_eq!(walk(&levels, None, true), last);
    // Toward the parent, one level at a time, down to the object and no further.
    let mut at = None;
    let mut seen = Vec::new();
    for _ in 0..7 {
        let next = walk(&levels, at, false);
        seen.push(next);
        at = Some(next);
    }
    assert_eq!(seen, [3, 2, 1, 0, 0, 0, 0]);
    // And back toward the child.
    assert_eq!(walk(&levels, Some(0), true), 1);
    assert_eq!(walk(&levels, Some(last), true), last);
    // A level that is past the end (a chain that got shorter) is brought back to it.
    assert_eq!(walk(&levels, Some(9), false), last - 1);
}

#[test]
fn a_chain_with_no_level_or_one_level_has_nowhere_to_walk() {
    assert_eq!(walk(&[], None, true), 0);
    assert_eq!(walk(&[], Some(3), false), 0);
    let alone = levels("main-dock", &chain("dock[main-dock]"));
    assert_eq!(alone.len(), 1);
    assert_eq!(walk(&alone, None, false), 0);
    assert_eq!(walk(&alone, None, true), 0);
}

#[test]
fn the_links_the_editor_does_not_know_are_no_stop() {
    // `dock.modules` and the node of the type without a slot are in the chain of the shell, not in
    // the levels: the walk goes from the Applications module to the Items without stopping on them.
    let levels = levels("main-dock", &chain(DOT));
    let nodes: Vec<Option<&str>> = levels
        .iter()
        .map(|level| level.selection.kept_part())
        .collect();
    assert_eq!(
        nodes,
        [
            None,
            Some("dock.items"),
            None,
            Some(INDICATORS),
            Some("dock.modules.applications.indicators.open-window"),
        ]
    );
}

#[test]
fn a_click_selects_the_level_walked_to_and_the_funnel_when_nothing_was_walked() {
    let levels = levels("main-dock", &chain(DOT));
    // Nothing walked: the funnel, the object for a first click.
    assert_eq!(click_level(&levels, None, None), 0);
    let items = with_part(main_dock(), "dock.items");
    assert_eq!(click_level(&levels, Some(&items), None), 2);
    // Walked: that level, whatever the selection was.
    assert_eq!(click_level(&levels, None, Some(3)), 3);
    assert_eq!(click_level(&levels, Some(&items), Some(0)), 0);
    // Never past the narrowest.
    assert_eq!(click_level(&levels, None, Some(40)), 4);
    assert_eq!(click_level(&[], None, Some(2)), 0);
    // The selection it makes is the level's own.
    let picked = &levels[click_level(&levels, None, Some(3))];
    assert_eq!(picked.selection, with_part(applications(), INDICATORS));
}

#[test]
fn the_thread_names_the_levels_from_the_dock_down_to_the_one_walked_to() {
    let levels = levels("main-dock", &chain(DOT));
    let said = |at: usize| thread(&levels, at, &label_of);
    assert_eq!(said(0), "Dock");
    assert_eq!(said(1), "Dock \u{203a} Items");
    assert_eq!(said(2), "Dock \u{203a} Items \u{203a} Applications");
    // The level itself is the last name: the thread stops there, not at the narrowest.
    assert_eq!(
        said(3),
        "Dock \u{203a} Items \u{203a} Applications \u{203a} Indicators"
    );
    // Beyond the narrowest it is the narrowest.
    assert_eq!(said(40), said(4));
}

#[test]
fn a_thread_too_long_loses_its_widest_names_and_keeps_the_level() {
    let levels = levels("main-dock", &chain(DOT));
    // Whole it would be 54 characters.
    let cut = thread(&levels, 4, &label_of);
    assert_eq!(
        cut,
        "\u{2026} \u{203a} Applications \u{203a} Indicators \u{203a} Open window"
    );
    assert!(cut.chars().count() <= THREAD_MAX);
    // A name longer than the room is kept whole, alone: the level is always said.
    let long = |_: &str| Some("A very long name that would never fit in a pill at all".to_owned());
    let alone = thread(&levels, 1, &long);
    assert!(alone.starts_with("\u{2026} \u{203a} "), "{alone}");
    assert!(alone.ends_with("pill at all"), "{alone}");
    assert_eq!(thread(&[], 0, &label_of), "");
}

// -- Outlines ---------------------------------------------------------------------------------------

#[test]
fn the_object_and_its_part_are_outlined_where_the_shell_tagged_them() {
    assert_eq!(
        outline_of(&Selection::new(main_dock())),
        vec![target("dock", Some("main-dock"))]
    );
    // The band belongs to one surface, the items to the node as a whole.
    assert_eq!(
        outline_of(&with_part(main_dock(), "dock.frame")),
        vec![target("dock.frame", Some("main-dock"))]
    );
    assert_eq!(
        outline_of(&with_part(main_dock(), "dock.items")),
        vec![target("dock.items", None)]
    );
    assert_eq!(
        outline_of(&with_part(Object::Popups, "surfaces.flyout.background")),
        vec![target("surfaces.flyout.background", None)]
    );
    assert_eq!(outline_of(&Selection::root()), vec![]);
    assert_eq!(outline_of(&Selection::new(Object::Launcher)), vec![]);
}

#[test]
fn the_marks_of_the_dock_lead_from_the_module_to_the_part_then_the_sub_part() {
    let text = "dock.modules.applications.indicators.counter[1:1] > \
                dock.modules.applications.indicators.counter > \
                dock.modules.applications.indicators > dock.modules.applications > dock.modules > \
                dock[main-dock]";
    let levels = levels("main-dock", &chain(text));
    assert_eq!(levels.len(), 4);
    // A first click takes the Dock, and each click inside goes one level down, to the last.
    let mut current = levels[funnel_level(&levels, None)].selection.clone();
    let mut visited = vec![current.clone()];
    for _ in 0..4 {
        let next = funnel_level(&levels, Some(&current));
        current = levels[next].selection.clone();
        visited.push(current.clone());
    }
    assert_eq!(visited[0], Selection::new(main_dock()));
    assert_eq!(visited[1], Selection::new(applications()));
    assert_eq!(visited[2], with_part(applications(), INDICATORS));
    assert_eq!(
        visited[3],
        with_part(
            applications(),
            "dock.modules.applications.indicators.counter"
        )
    );
    assert_eq!(visited[4], visited[3], "and then it stays");
    // `‹` climbs back the same way.
    let mut back = visited[3].clone();
    assert!(back.up());
    assert_eq!(back, visited[2]);
    assert!(back.up());
    assert_eq!(back, visited[1]);
    assert!(back.up());
    assert_eq!(back.object(), &main_dock());
}

#[test]
fn the_part_of_the_marks_is_outlined_as_the_three_of_them_and_a_sub_part_as_itself() {
    let slot = Some("1:1");
    let marks = |tail: &[&str], instance: Option<&str>| -> Vec<Target> {
        tail.iter()
            .map(|node| target(&format!("{INDICATORS}{node}"), instance))
            .collect()
    };
    let indicators = with_part(applications(), INDICATORS);
    assert_eq!(
        outline_of(&indicators),
        marks(&[".open-window", ".focus", ".counter", ""], slot)
    );
    let focus = with_part(applications(), "dock.modules.applications.indicators.focus");
    assert_eq!(outline_of(&focus), marks(&[".focus"], slot));
    // The scope: the part in every Dock, the instance not named.
    assert_eq!(
        scope_targets(&indicators, Scope::All),
        marks(&[".open-window", ".focus", ".counter", ""], None)
    );
    assert_eq!(scope_targets(&focus, Scope::Here), vec![]);
    // The module type has no slot.
    let by_type = with_part(Object::module_type("applications"), INDICATORS);
    assert_eq!(
        outline_of(&by_type),
        marks(&[".open-window", ".focus", ".counter", ""], None)
    );
}

#[test]
fn a_module_is_outlined_by_its_slot_whichever_node_the_shell_tagged() {
    let module = Selection::new(Object::module(BAR, "main-bar", Zone::End, 1, "cpu"));
    assert_eq!(
        outline_of(&module),
        vec![
            target("modules.cpu.chip", Some("2:1")),
            target("modules.cpu", Some("2:1")),
            target("bar.modules.cpu", Some("2:1")),
        ]
    );
    let chip = with_part(
        Object::module(BAR, "main-bar", Zone::End, 1, "cpu"),
        "modules.cpu.chip",
    );
    assert_eq!(
        outline_of(&chip),
        vec![target("modules.cpu.chip", Some("2:1"))]
    );
}

#[test]
fn the_scope_outlines_every_place_of_the_node_only_for_all() {
    let items = with_part(main_dock(), "dock.items");
    assert_eq!(scope_targets(&items, Scope::Here), vec![]);
    assert_eq!(
        scope_targets(&items, Scope::All),
        vec![target("dock.items", None)]
    );
    assert_eq!(
        scope_targets(&Selection::new(main_dock()), Scope::All),
        vec![target("dock", None)]
    );
    // « Every Battery »: the module wherever it is placed.
    let module = Selection::new(Object::module(BAR, "main-bar", Zone::Start, 2, "bat"));
    let all = scope_targets(&module, Scope::All);
    assert!(all.iter().all(|target| target.instance.is_none()));
    assert_eq!(all[0].node, "modules.bat.chip");
    // The band is a place of every Dock under « All Docks ».
    assert_eq!(
        scope_targets(&with_part(main_dock(), "dock.frame"), Scope::All),
        vec![target("dock.frame", None)]
    );
}

#[test]
fn the_drop_zones_of_an_object_are_its_three_zones() {
    assert_eq!(
        zone_targets(BAR, "main-bar"),
        vec![
            target("bar.start", Some("main-bar")),
            target("bar.center", Some("main-bar")),
            target("bar.end", Some("main-bar")),
        ]
    );
    assert_eq!(zone_targets(DOCK, "d")[2], target("dock.end", Some("d")));
    for (zone, expected) in Zone::ALL.into_iter().zip(zone_targets(BAR, "b")) {
        assert_eq!(zone_of_target(&expected), Some(zone));
    }
    assert_eq!(zone_of_target(&target("bar", None)), None);
    assert_eq!(zone_of_target(&target("bar.frame", None)), None);
    assert_eq!(zone_of_target(&target("modules.start", None)), None);
}

// -- Slots ------------------------------------------------------------------------------------------

#[test]
fn a_slot_is_the_zone_number_and_the_index() {
    for zone in Zone::ALL {
        for index in [0, 1, 17] {
            assert_eq!(parse_slot(&slot(zone, index)), Some((zone, index)));
        }
    }
    assert_eq!(slot(Zone::End, 1), "2:1");
    assert_eq!(parse_slot("center:4"), Some((Zone::Center, 4)));
    for bad in ["", "3", "3:1", "1:x", "x:1", "1:-1", ":1", "1:"] {
        assert_eq!(parse_slot(bad), None, "{bad:?}");
    }
}

// -- Routes -----------------------------------------------------------------------------------------

// -- Tab --------------------------------------------------------------------------------------------

fn desktop() -> Value {
    json!({ "surface": [
        { "type": "dock", "name": "main-dock",
          "start": ["start"], "center": ["applications"], "end": ["systray", "clock"] },
        { "type": "bar", "name": "top", "start": ["start", "bat", "cpu"], "center": [], "end": ["clock"] },
        { "type": "bar", "name": "side", "start": ["clock"], "center": [], "end": [] },
        { "type": "dock", "name": "second", "start": [], "center": [], "end": [] }
    ]})
}

fn instance(kind: ObjectKind, name: &str) -> Selection {
    Selection::new(Object::instance(kind, name))
}

#[test]
fn tab_goes_through_the_status_bars_then_the_docks_and_wraps() {
    let config = desktop();
    let order = [
        instance(BAR, "top"),
        instance(BAR, "side"),
        instance(DOCK, "main-dock"),
        instance(DOCK, "second"),
    ];
    // From the root, forward starts at the front and backward at the back.
    assert_eq!(
        cycle_object(&config, &Selection::root(), 1),
        Some(order[0].clone())
    );
    assert_eq!(
        cycle_object(&config, &Selection::root(), -1),
        Some(order[3].clone())
    );
    for (at, current) in order.iter().enumerate() {
        assert_eq!(
            cycle_object(&config, current, 1),
            Some(order[(at + 1) % 4].clone())
        );
        assert_eq!(
            cycle_object(&config, current, -1),
            Some(order[(at + 3) % 4].clone())
        );
    }
}

#[test]
fn tab_skips_the_launcher_keeps_the_face_and_leaves_the_part_behind() {
    let config = desktop();
    let launcher = Selection::new(Object::Launcher).with_face(Face::Options);
    // The Launcher on `Options`: the next object opens on it, since it has it too.
    assert_eq!(
        cycle_object(&config, &launcher, 1),
        Some(instance(BAR, "top").with_face(Face::Options))
    );
    // A Bar is one page: the next one opens on its page, for this one only when the Bar
    // left was.
    let designated = instance(BAR, "top").designated();
    let next = cycle_object(&config, &designated, 1).expect("the next object");
    assert_eq!(next.object(), &Object::instance(BAR, "side"));
    assert_eq!(next.face(), Face::Look);
    assert_eq!(next, instance(BAR, "side").designated());
    let part = with_part(Object::instance(DOCK, "second"), "dock.items");
    assert_eq!(cycle_object(&config, &part, 1), Some(instance(BAR, "top")));
    // A module goes on from its instance.
    let module = Selection::new(Object::module(BAR, "top", Zone::Start, 1, "bat"));
    assert_eq!(
        cycle_object(&config, &module, 1),
        Some(instance(BAR, "side").designated())
    );
}

#[test]
fn tab_has_nowhere_to_go_without_objects_or_with_a_lone_object() {
    assert_eq!(cycle_object(&json!({}), &Selection::root(), 1), None);
    assert_eq!(cycle_object(&desktop(), &Selection::root(), 0), None);
    let lone = json!({ "surface": [{ "type": "bar", "name": "top" }] });
    assert_eq!(cycle_object(&lone, &instance(BAR, "top"), 1), None);
    assert_eq!(
        cycle_object(&lone, &Selection::root(), 1),
        Some(instance(BAR, "top"))
    );
}

// -- The drop ---------------------------------------------------------------------------------------

fn request(from: (Zone, usize), to: Option<(Zone, usize)>, outside: bool) -> DropRequest {
    DropRequest {
        surface: "top".to_owned(),
        module_type: ["start", "bat", "cpu"]
            .get(from.1)
            .unwrap_or(&"?")
            .to_string(),
        from,
        to,
        to_surface: None,
        fate: if outside { Fate::Remove } else { Fate::Zone },
    }
}

fn zone_types(config: &Value, name: &str, zone: Zone) -> Vec<String> {
    objects::occurrences(config, BAR, name, zone)
        .into_iter()
        .map(|occurrence| occurrence.module_type)
        .collect()
}

#[test]
fn a_module_dropped_in_another_zone_moves_there() {
    let mut config = desktop();
    let plan = drop_plan(
        &mut config,
        &request((Zone::Start, 1), Some((Zone::End, 0)), false),
    )
    .expect("a move");
    assert_eq!(plan.action, DropAction::Moved);
    assert_eq!(plan.sentence, "Bat moved to the End zone");
    assert_eq!(
        plan.line(),
        "Bat moved to the End zone · restarts the shell"
    );
    assert_eq!(plan.placed, Some((Zone::End, 0)));
    assert_eq!(zone_types(&config, "top", Zone::Start), ["start", "cpu"]);
    assert_eq!(zone_types(&config, "top", Zone::End), ["bat", "clock"]);
    assert_eq!(
        plan.selection().object(),
        &Object::module(BAR, "top", Zone::End, 0, "bat")
    );
}

#[test]
fn the_label_of_the_module_comes_from_the_caller() {
    let mut config = desktop();
    let label = |module_type: &str| (module_type == "bat").then(|| "Battery".to_owned());
    let plan = drop_plan_with(
        &mut config,
        &request((Zone::Start, 1), Some((Zone::Start, 0)), false),
        &label,
    )
    .expect("a reorder");
    assert_eq!(plan.sentence, "Battery moved within the Start zone");
    assert_eq!(
        zone_types(&config, "top", Zone::Start),
        ["bat", "start", "cpu"]
    );
}

#[test]
fn the_position_is_read_before_the_move_within_a_zone() {
    // Start zone: start, bat, cpu. A position counts the modules before the caret, the dragged one
    // included.
    for (from, to, expected) in [
        (1, 0, ["bat", "start", "cpu"]),
        (1, 3, ["start", "cpu", "bat"]),
        (0, 2, ["bat", "start", "cpu"]),
        (0, 3, ["bat", "cpu", "start"]),
        (2, 0, ["cpu", "start", "bat"]),
    ] {
        let mut config = desktop();
        let plan = drop_plan(
            &mut config,
            &request((Zone::Start, from), Some((Zone::Start, to)), false),
        )
        .expect("a reorder");
        assert_eq!(plan.action, DropAction::Reordered, "{from} to {to}");
        assert_eq!(
            zone_types(&config, "top", Zone::Start),
            expected,
            "{from} to {to}"
        );
        let (zone, index) = plan.placed.expect("a place");
        assert_eq!(zone, Zone::Start);
        let placed = objects::occurrence_at(&config, BAR, "top", zone, index).expect("the module");
        assert_eq!(placed.module_type, plan.module_type, "{from} to {to}");
    }
}

#[test]
fn dropping_on_itself_or_right_after_changes_nothing() {
    for to in [1, 2] {
        let mut config = desktop();
        let before = config.clone();
        let asked = request((Zone::Start, 1), Some((Zone::Start, to)), false);
        assert_eq!(
            drop_plan(&mut config, &asked),
            Err(DropRefusal::Unchanged),
            "to {to}"
        );
        assert_eq!(config, before);
    }
}

#[test]
fn a_module_dropped_outside_every_object_is_removed() {
    let mut config = desktop();
    let plan = drop_plan(&mut config, &request((Zone::Start, 1), None, true)).expect("a removal");
    assert_eq!(plan.action, DropAction::Removed);
    assert_eq!(plan.sentence, "Bat removed from Bar top");
    assert_eq!(plan.placed, None);
    assert_eq!(plan.selection(), instance(BAR, "top"));
    assert_eq!(zone_types(&config, "top", Zone::Start), ["start", "cpu"]);

    let mut dock = desktop();
    let mut asked = request((Zone::End, 0), None, true);
    asked.surface = "main-dock".to_owned();
    asked.module_type = "systray".to_owned();
    let label = |_: &str| Some("Tray".to_owned());
    let plan = drop_plan_with(&mut dock, &asked, &label).expect("a removal");
    assert_eq!(plan.sentence, "Tray removed from main-dock");
    assert_eq!(plan.kind, DOCK);
}

#[test]
fn a_drop_is_refused_when_it_cannot_be_trusted() {
    let refuse = |asked: DropRequest| {
        let mut config = desktop();
        let before = config.clone();
        let result = drop_plan(&mut config, &asked);
        assert_eq!(config, before, "a refusal writes nothing: {asked:?}");
        result.expect_err("a refusal")
    };
    // Not on a zone and not outside: no removal by accident.
    assert_eq!(
        refuse(request((Zone::Start, 1), None, false)),
        DropRefusal::NoTarget
    );
    assert_eq!(
        refuse(request((Zone::Start, 1), Some((Zone::End, 0)), true)),
        DropRefusal::Ambiguous
    );
    let mut both = request((Zone::Start, 1), Some((Zone::End, 0)), false);
    both.fate = Fate::Standby;
    assert_eq!(refuse(both), DropRefusal::Ambiguous);
    // Stale: nothing at the place, another module there, a position past the end of the zone.
    assert_eq!(
        refuse(request((Zone::Start, 9), None, true)),
        DropRefusal::Stale
    );
    assert_eq!(
        refuse(request((Zone::Center, 0), None, true)),
        DropRefusal::Stale
    );
    let mut other = request((Zone::Start, 1), None, true);
    other.module_type = "cpu".to_owned();
    assert_eq!(refuse(other), DropRefusal::Stale);
    assert_eq!(
        refuse(request((Zone::Start, 1), Some((Zone::End, 5)), false)),
        DropRefusal::Stale
    );
    let mut unknown = request((Zone::Start, 1), None, true);
    unknown.surface = "nowhere".to_owned();
    assert_eq!(refuse(unknown), DropRefusal::UnknownObject);
    // Every refusal has a sentence for the toast.
    assert!(!DropRefusal::Stale.to_string().is_empty());
    assert_eq!(
        DropRefusal::NoTarget.to_string(),
        "Drop the module on a zone, Turn off or Remove"
    );
}

fn standby_request(from: (Zone, usize)) -> DropRequest {
    DropRequest {
        fate: Fate::Standby,
        ..request(from, None, false)
    }
}

#[test]
fn a_module_dropped_on_standby_stays_declared_at_its_place_and_is_not_shown() {
    let mut config = desktop();
    let label = |module_type: &str| (module_type == "bat").then(|| "Battery".to_owned());
    let plan =
        drop_plan_with(&mut config, &standby_request((Zone::Start, 1)), &label).expect("a standby");
    assert_eq!(plan.action, DropAction::Standby);
    assert_eq!(plan.sentence, "Battery turned off on Bar top");
    assert_eq!(plan.placed, Some((Zone::Start, 1)));
    assert_eq!(
        plan.selection().object(),
        &Object::module(BAR, "top", Zone::Start, 1, "bat")
    );
    // The rank is kept, the others do not move.
    assert_eq!(
        zone_types(&config, "top", Zone::Start),
        ["start", "bat", "cpu"]
    );
    let put = objects::occurrence_at(&config, BAR, "top", Zone::Start, 1).expect("the module");
    assert!(put.standby());
    assert_eq!(
        config["surface"][1]["start"][1],
        json!({ "type": "bat", "enabled": false })
    );
    // Again: nothing to do.
    let before = config.clone();
    assert_eq!(
        drop_plan(&mut config, &standby_request((Zone::Start, 1))),
        Err(DropRefusal::Unchanged)
    );
    assert_eq!(config, before);
}

#[test]
fn the_applications_of_a_dock_can_be_put_in_standby_and_removed() {
    let mut config = desktop();
    let before = config.clone();
    let asked = DropRequest {
        surface: "main-dock".to_owned(),
        module_type: "applications".to_owned(),
        fate: Fate::Standby,
        ..request((Zone::Center, 0), None, false)
    };
    let plan = drop_plan(&mut config, &asked).expect("the applications go to standby");
    assert_eq!(plan.action, DropAction::Standby);
    assert_ne!(config, before);
    // And still removed.
    let removed = DropRequest {
        fate: Fate::Remove,
        ..asked
    };
    assert!(drop_plan(&mut config, &removed).is_ok());
}

#[test]
fn a_module_is_named_as_the_configuration_where_the_draft_is_written_and_as_the_registry_where_the_theme_is_read()
 {
    // The chain comes from the desktop: registry segments.
    let from = chain(
        "modules.active-window.chip[0:0] > modules.active-window.chip > modules.active-window > bar[top]",
    );
    assert_eq!(
        dragged_module(&from),
        Some(("active_window".to_owned(), (Zone::Start, 0)))
    );
    let end = target("bar.end", Some("top"));
    let built = DropRequest::from_chain("top", &from, Some((&end, 0)), false).expect("a request");
    assert_eq!(built.module_type, "active_window");
    // The selection of the click is the draft's module, and its Theme node the registry's.
    let clicked = Selection::from_chain("top", &from, 1);
    assert_eq!(clicked.object().module_type_key(), Some("active_window"));
    assert_eq!(
        clicked.object().theme_node().as_deref(),
        Some("modules.active-window")
    );
    // What the shell is told to outline is the registry's node again, for the module and for its
    // type as a whole.
    let outline: Vec<_> = outline_of(&clicked).into_iter().map(|t| t.node).collect();
    assert_eq!(
        outline,
        [
            "modules.active-window.chip",
            "modules.active-window",
            "bar.modules.active-window"
        ]
    );
    let all: Vec<_> = scope_targets(&clicked, Scope::All)
        .into_iter()
        .map(|t| t.node)
        .collect();
    assert_eq!(all[0], "modules.active-window.chip");
    // A Dock's tray: the draft says `systray`, the desktop `tray`.
    let tray = chain("dock.modules.tray[1:0] > dock.modules.tray > dock.modules > dock[main-dock]");
    let (module_type, _) = dragged_module(&tray).expect("a module");
    assert_eq!(module_type, "systray");
    let picked = Selection::from_chain("main-dock", &tray, 1);
    assert_eq!(
        outline_of(&picked).last().map(|t| t.node.as_str()),
        Some("dock.modules.tray")
    );
    // Both directions are the identity on a type that is named the same, and on a form already
    // converted.
    for name in [
        "cpu",
        "systray",
        "tray",
        "active_window",
        "active-window",
        "nothing",
    ] {
        assert_eq!(
            config_module_type(config_module_type(name)),
            config_module_type(name)
        );
        assert_eq!(
            registry_module_segment(registry_module_segment(name)),
            registry_module_segment(name)
        );
    }
}

#[test]
fn the_names_agree_with_the_keys_of_the_compiled_registry() {
    let registry = Registry::from_value(&loof_registry::Registry.to_json()).expect("the registry");
    for node in registry.nodes() {
        let Some(segment) = node
            .id
            .strip_prefix("modules.")
            .filter(|segment| !segment.contains('.'))
        else {
            continue;
        };
        let real = node.key.as_deref().filter(|key| !key.is_empty());
        // Only the nodes that declare a module (`applies_to`) have a type; the others are shared.
        if node.applies_to.is_none() {
            continue;
        }
        let expected = real.unwrap_or(segment);
        assert_eq!(config_module_type(segment), expected, "{}", node.id);
        assert_eq!(registry_module_segment(expected), segment, "{}", node.id);
    }
}

#[test]
fn a_request_is_built_from_the_chain_of_the_dragged_module() {
    let from = chain("modules.bat.chip[0:1] > modules.bat.chip > modules.bat > bar[top]");
    assert_eq!(
        dragged_module(&from),
        Some(("bat".to_owned(), (Zone::Start, 1)))
    );
    let end = target("bar.end", Some("top"));
    let built = DropRequest::from_chain("top", &from, Some((&end, 2)), false).expect("a request");
    assert_eq!(
        built,
        request((Zone::Start, 1), Some((Zone::End, 2)), false)
    );
    let outside = DropRequest::from_chain("top", &from, None, true).expect("a request");
    assert_eq!(outside, request((Zone::Start, 1), None, true));
    let standby =
        DropRequest::from_chain_fate("top", &from, None, Fate::Standby).expect("a request");
    assert_eq!(standby, standby_request((Zone::Start, 1)));

    // A zone of another object is a move to that object: the model decides if it takes it.
    let other = target("bar.end", Some("side"));
    assert_eq!(
        DropRequest::from_chain("top", &from, Some((&other, 0)), false),
        Ok(DropRequest {
            to_surface: Some("side".to_owned()),
            ..request((Zone::Start, 1), Some((Zone::End, 0)), false)
        })
    );
    let frame = target("bar.frame", Some("top"));
    assert_eq!(
        DropRequest::from_chain("top", &from, Some((&frame, 0)), false),
        Err(DropRefusal::NotAZone)
    );
    let item = chain("dock.items[firefox] > dock[main-dock]");
    assert_eq!(
        DropRequest::from_chain("main-dock", &item, None, true),
        Err(DropRefusal::NotAModule)
    );
}

#[test]
fn the_model_applies_a_drop_to_the_draft_with_the_label_of_the_module() {
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "r".into(),
            config: desktop(),
            registry: loof_registry::Registry.to_json(),
            appearance: json!({ "available": false }),
            effects: json!({}),
        })
        .expect("the snapshot");
    let bat = DropRequest {
        module_type: "bat".to_owned(),
        ..request((Zone::Start, 1), Some((Zone::End, 0)), false)
    };
    let before = model.config().draft().clone();
    let stale = DropRequest {
        from: (Zone::Start, 7),
        ..bat.clone()
    };
    assert_eq!(model.apply_drop(&stale), Err(DropRefusal::Stale));
    assert_eq!(
        model.config().draft(),
        &before,
        "a refusal leaves the draft alone"
    );

    let plan = model.apply_drop(&bat).expect("a move");
    let label = plan
        .sentence
        .strip_suffix(" moved to the End zone")
        .expect("the sentence");
    assert!(
        !label.is_empty() && label != "Bat",
        "the registry label, got {label:?}"
    );
    assert_ne!(model.config().draft(), &before);
    assert_eq!(
        zone_types(model.config().draft(), "top", Zone::End),
        ["bat", "clock"]
    );
}

// -- The drop on another object --------------------------------------------------------------

/// Two Status bars and two Docks: what moves between them, and what each takes.
fn world() -> Value {
    json!({ "surface": [
        { "type": "bar", "name": "top",
          "start": ["start", { "type": "vol", "value_display": "radial" }, "bat"],
          "center": [],
          "end": [{ "type": "active_window" }, { "type": "applications", "windows": "this_monitor", "max_visible": 6 }] },
        { "type": "bar", "name": "side", "start": ["cpu"], "center": [], "end": [] },
        { "type": "dock", "name": "main-dock",
          "start": ["start"], "center": ["applications"], "end": ["systray", { "type": "datetime", "enabled": false }, "weather"] },
        { "type": "dock", "name": "second", "start": [], "center": [], "end": [] }
    ]})
}

fn world_model() -> SettingsModel {
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "r".into(),
            config: world(),
            registry: loof_registry::Registry.to_json(),
            appearance: json!({ "available": false }),
            effects: json!({}),
        })
        .expect("the snapshot");
    model
}

/// A drop of the module `from` of `surface` on `zone` of `to_surface`.
fn across(
    surface: &str,
    module_type: &str,
    from: (Zone, usize),
    to_surface: &str,
    to: (Zone, usize),
) -> DropRequest {
    DropRequest {
        surface: surface.to_owned(),
        module_type: module_type.to_owned(),
        from,
        to: Some(to),
        to_surface: Some(to_surface.to_owned()),
        fate: Fate::Zone,
    }
}

#[test]
fn a_module_goes_from_a_bar_to_a_dock_where_it_was_aimed_with_its_options_and_is_selected_there() {
    let mut model = world_model();
    let plan = model
        .apply_drop(&across(
            "top",
            "vol",
            (Zone::Start, 1),
            "main-dock",
            (Zone::End, 1),
        ))
        .expect("a move");
    let draft = model.config().draft();
    assert_eq!(zone_types(draft, "top", Zone::Start), ["start", "bat"]);
    assert_eq!(
        objects::occurrences(draft, DOCK, "main-dock", Zone::End)
            .into_iter()
            .map(|occurrence| occurrence.module_type)
            .collect::<Vec<_>>(),
        ["systray", "vol", "datetime", "weather"]
    );
    // The options travel with the module.
    let moved = objects::occurrence_at(draft, DOCK, "main-dock", Zone::End, 1).expect("the module");
    assert_eq!(moved.options.get("value_display"), Some(&json!("radial")));
    assert_eq!(plan.action, DropAction::Moved);
    assert_eq!(plan.placed, Some((Zone::End, 1)));
    assert_eq!(plan.moved_to, Some((DOCK, "main-dock".to_owned())));
    assert!(
        plan.sentence
            .ends_with(" moved to the End zone of main-dock"),
        "{}",
        plan.sentence
    );
    assert_eq!(
        plan.selection().object(),
        &Object::module(DOCK, "main-dock", Zone::End, 1, "vol")
    );
}

#[test]
fn a_module_goes_from_a_dock_to_a_dock_and_back_to_a_bar_at_the_end_of_a_zone() {
    let mut model = world_model();
    // Dock to Dock, into a Dock that has nothing: the first module of the Center.
    model
        .apply_drop(&across(
            "main-dock",
            "weather",
            (Zone::End, 2),
            "second",
            (Zone::Center, 0),
        ))
        .expect("a move");
    let draft = model.config().draft();
    assert_eq!(
        objects::occurrences(draft, DOCK, "second", Zone::Center)
            .into_iter()
            .map(|occurrence| occurrence.module_type)
            .collect::<Vec<_>>(),
        ["weather"]
    );
    // And from there to a Status bar, past the end of a zone: at the end.
    let plan = model
        .apply_drop(&across(
            "second",
            "weather",
            (Zone::Center, 0),
            "side",
            (Zone::Start, 1),
        ))
        .expect("a move back to a bar");
    assert_eq!(plan.kind, DOCK);
    assert_eq!(plan.moved_to, Some((BAR, "side".to_owned())));
    assert_eq!(
        zone_types(model.config().draft(), "side", Zone::Start),
        ["cpu", "weather"]
    );
    assert_eq!(
        plan.selection().object(),
        &Object::module(BAR, "side", Zone::Start, 1, "weather")
    );
}

#[test]
fn the_rank_counts_the_modules_in_standby_and_the_standby_of_the_module_is_kept() {
    let mut model = world_model();
    // main-dock End: systray, datetime (in standby), weather. Between the second and the third.
    model
        .apply_drop(&across(
            "top",
            "vol",
            (Zone::Start, 1),
            "main-dock",
            (Zone::End, 2),
        ))
        .expect("a move");
    let draft = model.config().draft();
    let end: Vec<_> = objects::occurrences(draft, DOCK, "main-dock", Zone::End)
        .into_iter()
        .map(|occurrence| (occurrence.module_type.clone(), occurrence.standby()))
        .collect();
    assert_eq!(
        end,
        [
            ("systray".to_owned(), false),
            ("datetime".to_owned(), true),
            ("vol".to_owned(), false),
            ("weather".to_owned(), false),
        ]
    );
    // A module in standby that is moved stays in standby where it lands.
    let mut model = world_model();
    model
        .apply_drop(&across(
            "main-dock",
            "datetime",
            (Zone::End, 1),
            "top",
            (Zone::Center, 0),
        ))
        .expect("a move");
    let landed = objects::occurrence_at(model.config().draft(), BAR, "top", Zone::Center, 0)
        .expect("the module");
    assert_eq!(landed.module_type, "datetime");
    assert!(landed.standby());
}

#[test]
fn an_option_that_means_nothing_to_the_other_kind_of_object_is_left_behind() {
    // `max_visible` is the Status bar's, `windows` is common to both.
    let mut model = world_model();
    model
        .apply_drop(&across(
            "top",
            "applications",
            (Zone::End, 1),
            "second",
            (Zone::Center, 0),
        ))
        .expect("the applications go to a Dock that has none");
    let moved = objects::occurrence_at(model.config().draft(), DOCK, "second", Zone::Center, 0)
        .expect("the module");
    assert_eq!(moved.module_type, "applications");
    assert_eq!(moved.options.get("windows"), Some(&json!("this_monitor")));
    assert!(
        !moved.options.contains_key("max_visible"),
        "{:?}",
        moved.options
    );
}

#[test]
fn an_object_that_does_not_take_the_module_refuses_it_by_name_and_nothing_is_written() {
    let mut model = world_model();
    let before = model.config().draft().clone();
    let refuse = |model: &mut SettingsModel, request: DropRequest| {
        let refusal = model.apply_drop(&request).expect_err("a refusal");
        assert_eq!(refusal, DropRefusal::NotOffered, "{request:?}");
        assert_eq!(model.config().draft(), &before, "a refusal writes nothing");
        model.drop_refusal_line(&request, refusal)
    };
    // The battery is the Status bar's alone: the Registry does not give it to a Dock.
    let line = refuse(
        &mut model,
        across("top", "bat", (Zone::Start, 2), "main-dock", (Zone::End, 0)),
    );
    assert_eq!(line, "main-dock does not take Battery");
    // The applications of a Dock are placed once.
    let line = refuse(
        &mut model,
        across(
            "top",
            "applications",
            (Zone::End, 1),
            "main-dock",
            (Zone::Start, 0),
        ),
    );
    assert!(line.starts_with("main-dock already has "), "{line}");
    // So is the active window, in a Status bar.
    let line = refuse(
        &mut model,
        across("top", "bat", (Zone::Start, 2), "second", (Zone::Start, 0)),
    );
    assert_eq!(line, "Dock second does not take Battery");
    // The same module in the same kind of object that holds one already (once-only).
    let mut config = world();
    config["surface"][1]["end"] = json!(["active_window"]);
    let mut crowded = SettingsModel::new();
    crowded
        .adopt_snapshot(&Snapshot {
            revision: "r".into(),
            config,
            registry: loof_registry::Registry.to_json(),
            appearance: json!({ "available": false }),
            effects: json!({}),
        })
        .expect("the snapshot");
    let asked = across(
        "top",
        "active_window",
        (Zone::End, 0),
        "side",
        (Zone::Start, 0),
    );
    let refusal = crowded.apply_drop(&asked).expect_err("a refusal");
    assert_eq!(refusal, DropRefusal::NotOffered);
    assert!(
        crowded
            .drop_refusal_line(&asked, refusal)
            .starts_with("Bar side already has ")
    );
    // A refusal that is not about the destination says what it always said.
    let stale = across("top", "vol", (Zone::Start, 9), "main-dock", (Zone::End, 0));
    assert_eq!(model.apply_drop(&stale), Err(DropRefusal::Stale));
    let nowhere = across("top", "vol", (Zone::Start, 1), "nowhere", (Zone::End, 0));
    assert_eq!(model.apply_drop(&nowhere), Err(DropRefusal::UnknownObject));
    let past = across("top", "vol", (Zone::Start, 1), "main-dock", (Zone::End, 9));
    assert_eq!(model.apply_drop(&past), Err(DropRefusal::Stale));
    assert_eq!(model.config().draft(), &before);
}

#[test]
fn the_move_between_objects_goes_back_with_the_draft_and_costs_what_a_drop_costs() {
    let mut model = world_model();
    let before = model.config().draft().clone();
    let plan = model
        .apply_drop(&across(
            "top",
            "vol",
            (Zone::Start, 1),
            "main-dock",
            (Zone::End, 0),
        ))
        .expect("a move");
    assert_ne!(model.config().draft(), &before);
    // The line of the toast says it, with the cost of every drop.
    assert!(plan.line().starts_with(&plan.sentence));
    // Undo is the draft as it was, whole.
    model.config_mut().set_draft(before.clone());
    assert_eq!(model.config().draft(), &before);
    assert_eq!(
        zone_types(&before, "top", Zone::Start),
        ["start", "vol", "bat"]
    );
}

#[test]
fn the_shell_is_told_where_each_module_type_of_the_draft_may_go() {
    let model = world_model();
    let table = model.module_accepts();
    let zones_of = |segment: &str| -> Vec<(String, Option<String>)> {
        table
            .iter()
            .find(|(module, _)| module == segment)
            .map(|(_, targets)| {
                targets
                    .iter()
                    .map(|target| (target.node.clone(), target.instance.clone()))
                    .collect()
            })
            .unwrap_or_default()
    };
    let objects_of = |segment: &str| -> Vec<String> {
        let mut names: Vec<String> = zones_of(segment)
            .into_iter()
            .filter_map(|(_, instance)| instance)
            .collect();
        names.dedup();
        names
    };
    // The battery: the Status bars only, with their three zones each.
    assert_eq!(objects_of("bat"), ["top", "side"]);
    assert_eq!(zones_of("bat").len(), 6);
    assert_eq!(
        zones_of("bat")[0],
        ("bar.start".to_owned(), Some("top".to_owned()))
    );
    // The volume: all four.
    assert_eq!(objects_of("vol"), ["top", "side", "main-dock", "second"]);
    // The tray is named as the desktop names it, not as the configuration does.
    assert_eq!(objects_of("tray"), ["top", "side", "main-dock", "second"]);
    assert!(table.iter().all(|(module, _)| module != "systray"));
    // The applications of a Dock are placed once: the Docks other than the one that holds them, and the
    // Status bars (which place them freely).
    assert_eq!(objects_of("applications"), ["top", "side", "second"]);
    // The active window is placed once in a Status bar: the one that has it is not offered it again.
    assert_eq!(objects_of("active-window"), ["side"]);
    // A type the draft does not hold has no entry.
    assert!(table.iter().all(|(module, _)| module != "cpu-graph"));
}

#[test]
fn the_outline_of_a_popup_follows_the_level_of_the_page() {
    let nodes = |selection: &Selection| -> Vec<String> {
        scope_targets(selection, Scope::All)
            .into_iter()
            .map(|target| target.node)
            .collect()
    };
    let flyout = with_part(Object::Popups, "surfaces.flyout.background");
    // At the parent a gesture changes every popup; the part follows.
    assert_eq!(
        nodes(&flyout),
        [
            "surfaces.flyout.background",
            "surfaces.overlay.background",
            "surfaces.panel.background"
        ]
    );
    // At a narrower level, the popup it names. The selection itself stays the Flyout's.
    let overlay = flyout.clone().with_reach(Reach::narrow("overlay"));
    assert_eq!(nodes(&overlay), ["surfaces.overlay.background"]);
    assert_eq!(
        outline_of(&overlay),
        vec![target("surfaces.flyout.background", None)]
    );
    // The popups by the root: every popup, or the one the level names.
    assert_eq!(
        nodes(&Selection::new(Object::Popups)),
        ["surfaces.flyout", "surfaces.overlay", "surfaces.panel"]
    );
}

#[test]
fn the_outline_of_every_module_of_a_type_names_its_root_and_both_variations() {
    let separator = Selection::new(Object::module_type("separator"));
    let nodes = |selection: &Selection| -> Vec<String> {
        scope_targets(selection, Scope::All)
            .into_iter()
            .map(|target| target.node)
            .collect()
    };
    let every = nodes(&separator);
    for node in [
        "modules.separator",
        "dock.modules.separator",
        "bar.modules.separator",
    ] {
        assert!(every.contains(&node.to_owned()), "{node} in {every:?}");
    }
}

#[test]
fn a_click_on_a_flyout_selects_the_page_of_the_flyouts() {
    let selection = Selection::from_chain(
        "",
        &chain("surfaces.flyout.background[0] > surfaces.flyout[0]"),
        0,
    );
    assert_eq!(selection.object(), &Object::Popups);
    assert_eq!(
        selection.part(),
        None,
        "a kind of popup has no page of its own"
    );
    assert_eq!(selection.reach(), &Reach::narrow("flyout"));
}
