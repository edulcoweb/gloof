//! The window of a row: the blocks, their order, their words and their actions, as
//! data. Each case of the validated mockup that the
//! model can express, then the rules the owner decided.

use loof_settings_model::carve::{Object, Reach, Selection};
use loof_settings_model::cost::Cost;
use loof_settings_model::inherit_mark::{
    Holder, InheritMark, MarkAct, MarkKind, kept_note, own_note,
};
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::options::Target;
use loof_settings_model::row_window::{
    ActionIcon, Block, BlockAct, BlockValues, EffectRowParts, LevelKeeper, LinkFact, RowParts,
    RowState, RowWindow, SettingPlace, UnsavedFact, ValueRow, WhyFact, effect_row_window,
    no_live_preview_note, shipped_own_block,
};
use loof_settings_model::theme_editor::look::{Why, WhyAction, WhyCase, WhyLine, build_row};
use loof_settings_model::{SettingsModel, Snapshot};
use serde_json::json;

const DOCK: ObjectKind = ObjectKind::Dock;

fn holder(name: &str) -> Holder {
    Holder {
        kind: DOCK,
        name: name.to_owned(),
    }
}

fn table(rows: &[(&str, &str, bool)]) -> BlockValues {
    BlockValues::Table(
        rows.iter()
            .map(|(label, value, current)| ValueRow {
                label: (*label).to_owned(),
                value: (*value).to_owned(),
                current: *current,
            })
            .collect(),
    )
}

fn labels(block: &Block) -> Vec<String> {
    block
        .actions
        .iter()
        .map(|action| action.label.plain())
        .collect()
}

fn parts(name: &str, level: &str, value: &str) -> RowParts {
    RowParts {
        name: name.to_owned(),
        crumb: "main_dock › Options".to_owned(),
        level: level.to_owned(),
        value: Some(value.to_owned()),
        ..RowParts::default()
    }
}

fn mark(own: Option<(&str, &str, &str)>, kept: &[(&str, &str)]) -> Option<InheritMark> {
    InheritMark::of(
        own.map(|(me, parent, value)| own_note(me, parent, Some(value))),
        kept.iter()
            .map(|(name, value)| kept_note(holder(name), name, value))
            .collect(),
    )
}

fn states(window: &RowWindow) -> Vec<Option<RowState>> {
    window.blocks.iter().map(|block| block.state).collect()
}

fn shared_background() -> SettingPlace {
    SettingPlace {
        object: Object::Root,
        part: Some("shell.background".to_owned()),
        key: "shell.background.tint".to_owned(),
        label: "Shared background".to_owned(),
    }
}

// -- The cases of the mockup ----------------------------------------------------------------------

#[test]
fn visibility_has_its_own_value_born_of_the_change_and_keeps_only_undo() {
    // The row followed All docks when it was saved: the value set here exists only because of the
    // change. The `Own` block says it without an action; the change carries `Undo` alone.
    let window = RowWindow::from_parts(RowParts {
        inherit: mark(Some(("main_dock", "all docks", "Always on top")), &[]),
        unsaved: Some(UnsavedFact {
            was: Some("Always on top".into()),
            now: Some("Auto-hide".into()),
            born_own: true,
        }),
        ..parts("Visibility", "main_dock", "Auto-hide")
    });
    assert_eq!(
        states(&window),
        [Some(RowState::Own), Some(RowState::Unsaved)]
    );
    assert_eq!(window.sign(), Some(RowState::Own));
    let own = &window.blocks[0];
    assert_eq!(
        own.says.plain(),
        "main_dock has its own value for this setting."
    );
    assert!(own.says.spans[0].strong, "the object name is strong");
    assert_eq!(
        own.values,
        table(&[
            ("All docks", "Always on top", false),
            ("main_dock", "Auto-hide", true)
        ])
    );
    assert!(
        own.actions.is_empty(),
        "no `Reset to …` for a value born of the change"
    );
    let change = &window.blocks[1];
    assert_eq!(change.says.plain(), "Changed since the last save.");
    assert_eq!(
        change.values,
        BlockValues::Change {
            was: "Always on top".into(),
            now: "Auto-hide".into()
        }
    );
    assert_eq!(labels(change), ["Undo"]);
    assert_eq!(change.actions[0].act, BlockAct::RestoreSaved);
    assert_eq!(change.actions[0].icon, ActionIcon::Undo);
}

#[test]
fn minimum_thickness_set_and_saved_offers_to_reset_to_all_docks() {
    let window = RowWindow::from_parts(RowParts {
        inherit: mark(Some(("main_dock", "all docks", "110 px")), &[]),
        ..parts("Minimum thickness", "main_dock", "64 px")
    });
    assert_eq!(states(&window), [Some(RowState::Own)]);
    let own = &window.blocks[0];
    assert_eq!(
        own.values,
        table(&[("All docks", "110 px", false), ("main_dock", "64 px", true)])
    );
    assert_eq!(labels(own), ["Use the value of all docks"]);
    assert_eq!(own.actions[0].act, BlockAct::Mark(MarkAct::UseParent));
    assert!(
        own.actions[0]
            .label
            .spans
            .last()
            .is_some_and(|span| span.strong)
    );
}

#[test]
fn tint_color_follows_shared_background_and_opens_it() {
    let window = RowWindow::from_parts(RowParts {
        link: Some(LinkFact {
            source: "Shared background".into(),
            value: Some("#14161c".into()),
            place: Some(shared_background()),
        }),
        ..parts("Tint color", "All docks", "#14161c")
    });
    assert_eq!(window.sign(), Some(RowState::Linked));
    let block = &window.blocks[0];
    assert_eq!(block.says.plain(), "Follows Shared background.");
    assert_eq!(
        block.values,
        table(&[("Shared background", "#14161c", true)])
    );
    assert_eq!(labels(block), ["Open Shared background"]);
    assert_eq!(block.actions[0].icon, ActionIcon::External);
    assert_eq!(
        block.actions[0].act,
        BlockAct::OpenSetting(shared_background())
    );
}

#[test]
fn material_set_on_all_docks_resets_to_the_theme() {
    let window = RowWindow::from_parts(RowParts {
        inherit: mark(Some(("All docks", "the Theme", "acrylic")), &[]),
        ..parts("Material", "All docks", "mica")
    });
    let own = &window.blocks[0];
    assert_eq!(
        own.values,
        table(&[("Theme", "acrylic", false), ("All docks", "mica", true)])
    );
    assert_eq!(labels(own), ["Use the value of the Theme"]);
}

#[test]
fn veil_is_own_partly_linked_and_changed_with_each_action_once() {
    let window = RowWindow::from_parts(RowParts {
        inherit: mark(Some(("All docks", "the Theme", "15 %")), &[]),
        link: Some(LinkFact {
            source: "Shared background".into(),
            value: Some("#14161c".into()),
            place: Some(shared_background()),
        }),
        unsaved: Some(UnsavedFact {
            was: Some("25 %".into()),
            now: Some("40 %".into()),
            born_own: false,
        }),
        ..parts("Veil", "All docks", "40 %")
    });
    assert_eq!(
        states(&window),
        [
            Some(RowState::Own),
            Some(RowState::Linked),
            Some(RowState::Unsaved)
        ]
    );
    assert_eq!(
        window.blocks[0].says.plain(),
        "All docks has its own value for this setting."
    );
    assert_eq!(labels(&window.blocks[0]), ["Use the value of the Theme"]);
    // A row of several settings, some set here: it follows partly, and says no value.
    assert_eq!(
        window.blocks[1].says.plain(),
        "Partly follows Shared background."
    );
    assert_eq!(window.blocks[1].values, BlockValues::None);
    assert_eq!(labels(&window.blocks[1]), ["Open Shared background"]);
    assert_eq!(labels(&window.blocks[2]), ["Undo"]);
    let all: Vec<String> = window.blocks.iter().flat_map(labels).collect();
    assert_eq!(all.len(), 3, "each action appears once: {all:?}");
}

#[test]
fn glass_grain_is_kept_by_a_dock_and_follows_the_shared_background() {
    let window = RowWindow::from_parts(RowParts {
        inherit: mark(None, &[("main_dock", "0.7")]),
        link: Some(LinkFact {
            source: "Shared background".into(),
            value: Some("0.3".into()),
            place: None,
        }),
        ..parts("Glass grain", "All docks", "0.3")
    });
    assert_eq!(
        states(&window),
        [Some(RowState::Kept), Some(RowState::Linked)]
    );
    assert_eq!(window.sign(), Some(RowState::Kept));
    let kept = &window.blocks[0];
    assert_eq!(
        kept.says.plain(),
        "main_dock has its own value for this setting. A change here does not reach it."
    );
    assert_eq!(
        kept.values,
        table(&[("All docks", "0.3", true), ("main_dock", "0.7", false)])
    );
    assert_eq!(
        labels(kept),
        ["Make main_dock use this value", "Open in main_dock"]
    );
    assert_eq!(kept.actions[0].icon, ActionIcon::Undo);
    assert_eq!(kept.actions[1].icon, ActionIcon::External);
    assert_eq!(
        kept.actions[0].act,
        BlockAct::Mark(MarkAct::MakeUse(holder("main_dock")))
    );
    // No place known: the link names its source and offers no way to it.
    assert!(window.blocks[1].actions.is_empty());
}

#[test]
fn icon_size_has_one_block_per_holder_that_keeps_its_value() {
    let window = RowWindow::from_parts(RowParts {
        inherit: mark(None, &[("main_dock", "56 px"), ("dock-right", "40 px")]),
        ..parts("Icon size", "All docks", "48 px")
    });
    assert_eq!(
        states(&window),
        [Some(RowState::Kept), Some(RowState::Kept)]
    );
    assert_eq!(
        window.blocks[0].values,
        table(&[("All docks", "48 px", true), ("main_dock", "56 px", false)])
    );
    assert_eq!(
        window.blocks[1].values,
        table(&[("All docks", "48 px", true), ("dock-right", "40 px", false)])
    );
    assert_eq!(
        labels(&window.blocks[1]),
        ["Make dock-right use this value", "Open in dock-right"]
    );
}

#[test]
fn opacity_changed_alone_wears_the_unsaved_sign_and_nothing_else() {
    let window = RowWindow::from_parts(RowParts {
        unsaved: Some(UnsavedFact {
            was: Some("80 %".into()),
            now: Some("90 %".into()),
            born_own: false,
        }),
        origin: Some((
            loof_settings_model::row_window::Text::new().text("Uses the value of all docks."),
            Vec::new(),
        )),
        ..parts("Opacity", "All docks", "90 %")
    });
    assert_eq!(window.sign(), Some(RowState::Unsaved));
    assert_eq!(
        window.blocks.len(),
        1,
        "the change is the news: no origin block"
    );
    assert_eq!(window.label(), "Opacity: Changed since the last save");
}

#[test]
fn theme_material_is_kept_by_all_docks() {
    let note = kept_note(holder("All docks"), "All docks", "mica");
    let window = RowWindow::from_parts(RowParts {
        inherit: InheritMark::of(None, vec![note]),
        ..parts("Material", "Theme", "acrylic")
    });
    let kept = &window.blocks[0];
    assert_eq!(
        kept.values,
        table(&[("Theme", "acrylic", true), ("All docks", "mica", false)])
    );
    assert_eq!(labels(kept)[0], "Make All docks use this value");
}

fn border_why() -> Why {
    Why {
        case: WhyCase::Leaves {
            source: "Accent".into(),
            by_you: true,
        },
        answer: "You set this border to #3a3d49, so it doesn't follow Accent.".into(),
        chain: vec![
            WhyLine {
                label: "Set by Daylight copy".into(),
                value: "#3a3d49".into(),
            },
            WhyLine {
                label: "The accent gives".into(),
                value: "#b853ca".into(),
            },
            WhyLine {
                label: "As it ships".into(),
                value: "#b853ca".into(),
            },
        ],
        actions: vec![
            WhyAction::FollowAgain {
                source: "Accent".into(),
            },
            WhyAction::ResetToTheme { value: None },
        ],
        keeps: Vec::new(),
    }
}

#[test]
fn border_color_no_longer_follows_the_accent() {
    let window = RowWindow::from_parts(RowParts {
        why: Some(WhyFact {
            why: border_why(),
            parent_value: None,
            siblings: Vec::new(),
        }),
        ..parts("Border color", "Theme", "#3a3d49")
    });
    assert_eq!(window.sign(), Some(RowState::Unlinked));
    let block = &window.blocks[0];
    assert_eq!(block.says.plain(), "Doesn't follow Accent.");
    assert_eq!(
        block.values,
        table(&[
            ("You", "#3a3d49", true),
            ("The accent gives", "#b853ca", false),
            ("As it ships", "#b853ca", false)
        ])
    );
    assert_eq!(
        labels(block),
        ["Use the value of Accent", "Reset to what the Theme ships"]
    );
    assert_eq!(block.actions[0].icon, ActionIcon::Link);
    assert_eq!(window.blocks.len(), 1, "one block, no stateless duplicate");
}

#[test]
fn accent_at_its_default_has_one_block_with_no_sign() {
    let why = Why {
        case: WhyCase::AtDefault,
        answer: "This color is at its default.".into(),
        chain: Vec::new(),
        actions: Vec::new(),
        keeps: Vec::new(),
    };
    let window = RowWindow::from_parts(RowParts {
        why: Some(WhyFact {
            why,
            parent_value: None,
            siblings: Vec::new(),
        }),
        description: Some("The one colour everything derives from.".into()),
        ..parts("Accent", "Theme", "#b853ca")
    });
    assert_eq!(window.sign(), None);
    assert_eq!(window.label(), "Accent");
    assert_eq!(window.blocks.len(), 1);
    assert_eq!(
        window.blocks[0].says.plain(),
        "This color is at its default."
    );
    assert_eq!(
        window.blocks[0].values,
        table(&[("Default", "#b853ca", true)])
    );
}

fn flyout_why() -> Why {
    Why {
        case: WhyCase::Level {
            name: "Flyout".into(),
            parent: "All popups".into(),
        },
        answer: "Flyout has its own radius, so it doesn't follow All popups.".into(),
        chain: vec![WhyLine {
            label: "Set by Daylight".into(),
            value: "8 px".into(),
        }],
        actions: vec![
            WhyAction::FollowLevel {
                parent: "All popups".into(),
            },
            WhyAction::MoveTo {
                key: "surfaces.common.frame.radius".into(),
                place: "All popups".into(),
            },
        ],
        keeps: Vec::new(),
    }
}

#[test]
fn popups_corner_radius_at_flyout_resets_or_hands_its_value_up() {
    let window = RowWindow::from_parts(RowParts {
        why: Some(WhyFact {
            why: flyout_why(),
            parent_value: Some("12 px".into()),
            siblings: vec!["Panel".into(), "Overlay".into()],
        }),
        ..parts("Corner radius", "Flyout", "8 px")
    });
    assert_eq!(states(&window), [Some(RowState::Own)]);
    let own = &window.blocks[0];
    assert_eq!(
        own.says.plain(),
        "Flyout has its own radius, so it doesn't follow All popups."
    );
    assert_eq!(
        own.values,
        table(&[("All popups", "12 px", false), ("Flyout", "8 px", true)])
    );
    // `Follow All popups` is the same gesture as `Reset to All popups`: one action.
    assert_eq!(
        labels(own),
        [
            "Use the value of All popups",
            "Make All popups use this value"
        ]
    );
    assert_eq!(own.actions[1].icon, ActionIcon::Up);
    assert_eq!(
        own.actions[1].consequence.as_deref(),
        Some("Flyout follows All popups again. Panel and Overlay, which follow it, change too.")
    );
    assert!(own.actions[0].consequence.is_none());
}

#[test]
fn popups_shadow_at_all_popups_is_kept_by_panel_and_changed() {
    let window = RowWindow::from_parts(RowParts {
        level_keepers: vec![LevelKeeper {
            label: "Panel".into(),
            value: "None".into(),
            reach: Reach::narrow("panel"),
            key: "surfaces.panel.shadow".into(),
            written: true,
        }],
        unsaved: Some(UnsavedFact {
            was: Some("Deep".into()),
            now: Some("Soft".into()),
            born_own: false,
        }),
        ..parts("Shadow", "All popups", "Soft")
    });
    assert_eq!(
        states(&window),
        [Some(RowState::Kept), Some(RowState::Unsaved)]
    );
    let kept = &window.blocks[0];
    assert_eq!(
        kept.values,
        table(&[("All popups", "Soft", true), ("Panel", "None", false)])
    );
    assert_eq!(labels(kept), ["Make Panel use this value", "Open in Panel"]);
    assert_eq!(
        kept.actions[0].act,
        BlockAct::MakeLevelUse {
            reach: Reach::narrow("panel"),
            keys: vec!["surfaces.panel.shadow".into()],
        }
    );
    assert_eq!(
        window.blocks[1].values,
        BlockValues::Change {
            was: "Deep".into(),
            now: "Soft".into()
        }
    );
    assert!(
        !window.plain().contains("instead"),
        "`Flyout instead` is not in a window"
    );
}

#[test]
fn effect_duration_resets_to_the_effect_and_a_launcher_row_to_what_gloof_ships() {
    let effect = effect_row_window(EffectRowParts {
        name: "Duration".into(),
        crumb: "Effects › Dock entrance".into(),
        description: Some("How long the entrance lasts.".into()),
        surface: Some("main_dock".into()),
        effect: "Dock entrance".into(),
        value: "240 ms".into(),
        parent_value: "180 ms".into(),
        explicit: true,
        unsaved: None,
        born_own: false,
    });
    assert_eq!(effect.sign(), Some(RowState::Own));
    assert_eq!(
        effect.blocks[0].values,
        table(&[
            ("Dock entrance", "180 ms", false),
            ("Only main_dock", "240 ms", true)
        ])
    );
    assert_eq!(labels(&effect.blocks[0]), ["Use the value of the Effect"]);
    // At the level of the Effect itself the row has nothing above it but gloof.
    let level = effect_row_window(EffectRowParts {
        surface: None,
        parent_value: "8".into(),
        value: "12".into(),
        unsaved: Some(("8".into(), "12".into())),
        born_own: true,
        ..EffectRowParts {
            name: "Results shown".into(),
            crumb: "Launcher".into(),
            description: None,
            surface: None,
            effect: String::new(),
            value: String::new(),
            parent_value: String::new(),
            explicit: true,
            unsaved: None,
            born_own: false,
        }
    });
    assert_eq!(
        states(&level),
        [Some(RowState::Own), Some(RowState::Unsaved)]
    );
    assert!(
        level.blocks[0].actions.is_empty(),
        "born of the change: no reset"
    );
    assert_eq!(labels(&level.blocks[1]), ["Undo"]);
    let saved = shipped_own_block("8", "12", BlockAct::Mark(MarkAct::UseParent), true);
    assert_eq!(
        saved.says.plain(),
        "You changed this from what gloof ships."
    );
    assert_eq!(labels(&saved), ["Reset to what gloof ships"]);
    assert_eq!(
        saved.values,
        table(&[("gloof ships", "8", false), ("You", "12", true)])
    );
}

// -- The rules ------------------------------------------------------------------------------------

#[test]
fn the_sign_is_the_strongest_state_and_the_blocks_come_in_that_order() {
    // Kept beats Own (the owner's order of 2 Dec), which `MarkKind` does not say: it is the window's.
    assert!(RowState::Kept < RowState::Own);
    assert!(RowState::Own < RowState::Unlinked);
    assert!(RowState::Unlinked < RowState::Linked);
    assert!(RowState::Linked < RowState::Unsaved);
    let window = RowWindow::from_parts(RowParts {
        inherit: mark(Some(("main_dock", "all docks", "1")), &[("side_dock", "3")]),
        link: Some(LinkFact {
            source: "Shared background".into(),
            value: None,
            place: None,
        }),
        unsaved: Some(UnsavedFact {
            was: None,
            now: None,
            born_own: false,
        }),
        ..parts("Row", "All docks", "2")
    });
    assert_eq!(
        states(&window),
        [
            Some(RowState::Kept),
            Some(RowState::Own),
            Some(RowState::Linked),
            Some(RowState::Unsaved)
        ]
    );
    assert_eq!(window.sign(), Some(RowState::Kept));
    assert_eq!(
        MarkKind::Own as usize,
        0,
        "the mark's own order is untouched"
    );
}

#[test]
fn a_row_with_nothing_to_signal_still_has_a_window_that_says_where_the_value_comes_from() {
    let window = RowWindow::from_parts(RowParts {
        description: Some("Windows stop at the edge of the Dock.".into()),
        origin: Some((
            loof_settings_model::row_window::Text::new()
                .text("Uses the value of ")
                .name("all docks")
                .text("."),
            vec![ValueRow {
                label: "All docks".into(),
                value: "On".into(),
                current: true,
            }],
        )),
        ..parts("Reserve screen space", "main_dock", "On")
    });
    assert_eq!(window.sign(), None);
    assert_eq!(window.blocks.len(), 1);
    assert_eq!(window.blocks[0].state, None);
    assert_eq!(
        window.blocks[0].says.plain(),
        "Uses the value of all docks."
    );
    // No parent and no answer of Why: no block at all.
    let bare = RowWindow::from_parts(parts("Screen", "main_dock", "Screen 1"));
    assert!(bare.blocks.is_empty());
}

#[test]
fn a_why_answer_with_an_action_survives_beside_a_change() {
    // A value written with no link to speak of offers `Use the default`: it must not be lost
    // because the row also changed.
    let why = Why {
        case: WhyCase::Set { by_you: true },
        answer: "You set this radius to 8px.".into(),
        chain: vec![WhyLine {
            label: "Set by Daylight copy".into(),
            value: "8 px".into(),
        }],
        actions: vec![WhyAction::UseDefault],
        keeps: Vec::new(),
    };
    let window = RowWindow::from_parts(RowParts {
        why: Some(WhyFact {
            why,
            parent_value: None,
            siblings: Vec::new(),
        }),
        unsaved: Some(UnsavedFact {
            was: Some("6 px".into()),
            now: Some("8 px".into()),
            born_own: false,
        }),
        ..parts("Radius", "Theme", "8 px")
    });
    assert_eq!(
        states(&window),
        [Some(RowState::Unsaved), None],
        "the block with no state comes last"
    );
    assert_eq!(
        labels(&window.blocks[1]),
        ["Use the value of gloof's default"]
    );
    // `Turn on for …` and `Edit …` land too.
    let off = Why {
        case: WhyCase::Off,
        answer: "Module chips are off in this Theme.".into(),
        chain: Vec::new(),
        actions: vec![WhyAction::TurnOn {
            toggle: "modules.bat.chip.enabled".into(),
            name: "Battery".into(),
        }],
        keeps: Vec::new(),
    };
    let window = RowWindow::from_parts(RowParts {
        why: Some(WhyFact {
            why: off,
            parent_value: None,
            siblings: Vec::new(),
        }),
        ..parts("Radius", "Theme", "8 px")
    });
    assert_eq!(
        window.blocks[0].says.plain(),
        "Module chips are off in this Theme."
    );
    assert_eq!(labels(&window.blocks[0]), ["Turn on for Battery"]);
    let layer = Why {
        case: WhyCase::Layer {
            name: "Frosted dock".into(),
        },
        answer: "Frosted dock sets this border, on top of the Theme.".into(),
        chain: vec![WhyLine {
            label: "Set by Frosted dock".into(),
            value: "#fff".into(),
        }],
        actions: vec![WhyAction::EditLayer {
            id: "frosted".into(),
            name: "Frosted dock".into(),
        }],
        keeps: Vec::new(),
    };
    let window = RowWindow::from_parts(RowParts {
        why: Some(WhyFact {
            why: layer,
            parent_value: None,
            siblings: Vec::new(),
        }),
        ..parts("Border color", "Theme", "#fff")
    });
    assert_eq!(labels(&window.blocks[0]), ["Edit Frosted dock"]);
    assert_eq!(window.blocks[0].actions[0].icon, ActionIcon::External);
}

#[test]
fn a_value_born_of_the_change_drops_every_action_of_its_own_block_even_the_one_of_why() {
    let window = RowWindow::from_parts(RowParts {
        why: Some(WhyFact {
            why: flyout_why(),
            parent_value: Some("12 px".into()),
            siblings: Vec::new(),
        }),
        unsaved: Some(UnsavedFact {
            was: Some("12 px".into()),
            now: Some("8 px".into()),
            born_own: true,
        }),
        ..parts("Corner radius", "Flyout", "8 px")
    });
    assert_eq!(
        states(&window),
        [Some(RowState::Own), Some(RowState::Unsaved)]
    );
    assert!(window.blocks[0].actions.is_empty());
    assert_eq!(labels(&window.blocks[1]), ["Undo"]);
}

#[test]
fn the_note_of_a_setting_with_no_live_preview_gives_no_sign() {
    assert_eq!(
        no_live_preview_note(Cost::Live, true).as_deref(),
        Some("No live preview: your Bars and Docks reload for a moment when you save.")
    );
    assert!(
        no_live_preview_note(Cost::Restart, false)
            .is_some_and(|note| note.starts_with("No live preview:"))
    );
    assert_eq!(no_live_preview_note(Cost::Live, false), None);
    let window = RowWindow::new(
        "Screen",
        "main_dock › Options",
        Some("The screen this Dock lives on.".into()),
        no_live_preview_note(Cost::Live, true),
        Vec::new(),
    );
    assert_eq!(window.sign(), None);
    assert!(window.note.is_some());
}

/// The sentence is read from the row, never from a list kept by hand nor from what a page
/// passes. A row the registry applies live says nothing, the edge of a Bar and of a Dock among them;
/// the name, the presence and the screen of a Bar or a Dock, which the host is relaunched for, say
/// the reload; a row that is not live says the restart.
#[test]
fn the_note_of_every_configuration_row_follows_what_applies_it() {
    use loof_settings_model::row_window::field_preview_note;
    let model = config_model();
    let bar = loof_settings_model::nav::ObjectKind::StatusBar;
    let mut seen = 0;
    for target in [
        Target::Instance(DOCK, "main_dock".into()),
        Target::TypeDefaults(DOCK),
        Target::TypeDefaults(bar),
    ] {
        let keepers = model.config_keepers(&target);
        for row in model.option_fields(&target) {
            let relaunched = loof_ipc::live_config::RELAUNCH_KEYS.contains(&row.key.as_str());
            let expected = match (row.live, relaunched) {
                (false, _) => {
                    Some("No live preview: the shell restarts to apply it once you save.")
                }
                (true, true) => {
                    Some("No live preview: your Bars and Docks reload for a moment when you save.")
                }
                (true, false) => None,
            };
            let window = model.config_row_window(&target, &row, &keepers, "page");
            assert_eq!(window.note.as_deref(), expected, "{target:?} {}", row.key);
            assert_eq!(field_preview_note(&row).as_deref(), expected);
            seen += 1;
        }
    }
    assert!(seen > 10, "{seen} rows read");
    for target in [Target::TypeDefaults(DOCK), Target::TypeDefaults(bar)] {
        let keepers = model.config_keepers(&target);
        let edge = field(&model, &target, "edge");
        let window = model.config_row_window(&target, &edge, &keepers, "page");
        assert_eq!(window.note, None, "the edge of {target:?} shows at once");
    }
    let dock = Target::Instance(DOCK, "main_dock".into());
    let screen = field(&model, &dock, "monitor");
    assert!(
        field_preview_note(&screen).is_some_and(|note| note.contains("reload")),
        "the screen of a Dock waits for the Save"
    );
}

#[test]
fn no_action_label_ends_with_an_ellipsis() {
    let kept = kept_note(holder("main_dock"), "main_dock", "1");
    let window = RowWindow::from_parts(RowParts {
        inherit: InheritMark::of(Some(own_note("a", "b", None)), vec![kept]),
        why: Some(WhyFact {
            why: border_why(),
            parent_value: None,
            siblings: Vec::new(),
        }),
        unsaved: Some(UnsavedFact {
            was: None,
            now: None,
            born_own: false,
        }),
        ..parts("Row", "All docks", "2")
    });
    for block in &window.blocks {
        for action in &block.actions {
            let label = action.label.plain();
            assert!(!label.ends_with('…') && !label.ends_with("..."), "{label}");
        }
    }
}

// -- The ladders, on a model ----------------------------------------------------------------------

fn config_model() -> SettingsModel {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/registry.json");
    let registry = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "sha256:config".to_owned(),
            config: json!({
                "defaults": { "dock": { "thickness": 96 } },
                "surface": [
                    { "type": "dock", "name": "main_dock", "edge": "bottom", "thickness": 120.0 },
                    { "type": "dock", "name": "side_dock", "edge": "left" }
                ]
            }),
            registry,
            appearance: json!({ "available": false }),
            effects: json!({ "available": false }),
        })
        .expect("valid snapshot");
    model
}

fn field(model: &SettingsModel, target: &Target, key: &str) -> loof_settings_model::objects::Field {
    loof_settings_model::options::field_in(
        model.registry(),
        model.config_schema(),
        model.config().draft(),
        target,
        key,
    )
    .expect("the row exists")
}

#[test]
fn a_configuration_row_has_its_window_and_undo_goes_back_to_the_saved_value() {
    let mut model = config_model();
    let target = Target::Instance(DOCK, "main_dock".into());
    let keepers = model.config_keepers(&target);
    let window = model.config_row_window(
        &target,
        &field(&model, &target, "thickness"),
        &keepers,
        "main_dock › Options",
    );
    assert_eq!(window.sign(), Some(RowState::Own));
    assert_eq!(window.blocks.len(), 1, "saved: no change block");
    assert_eq!(labels(&window.blocks[0]), ["Use the value of all docks"]);
    assert_eq!(window.note, None, "the thickness shows at once: no note");
    // The thickness is changed, not saved: the row also wears the change, and its `Undo` is the
    // saved value of this row.
    model.write_option(&target, "thickness", Some(json!(80.0)));
    let keepers = model.config_keepers(&target);
    let window = model.config_row_window(
        &target,
        &field(&model, &target, "thickness"),
        &keepers,
        "main_dock › Options",
    );
    assert_eq!(
        states(&window),
        [Some(RowState::Own), Some(RowState::Unsaved)]
    );
    assert_eq!(labels(&window.blocks[0]), ["Use the value of all docks"]);
    assert_eq!(labels(&window.blocks[1]), ["Undo"]);
    // Another row changes after it: `Undo` is still this row's, not the last gesture.
    model.restore_saved_option(&target, "thickness");
    assert_eq!(
        field(&model, &target, "thickness").explicit,
        Some(json!(120.0)),
        "the saved override is back"
    );
    // A Dock born of the change: the row followed All docks when it was saved.
    let side = Target::Instance(DOCK, "side_dock".into());
    model.write_option(&side, "thickness", Some(json!(70.0)));
    let keepers = model.config_keepers(&side);
    let window = model.config_row_window(
        &side,
        &field(&model, &side, "thickness"),
        &keepers,
        "side_dock › Options",
    );
    assert_eq!(
        states(&window),
        [Some(RowState::Own), Some(RowState::Unsaved)]
    );
    assert!(window.blocks[0].actions.is_empty());
    model.restore_saved_option(&side, "thickness");
    assert_eq!(field(&model, &side, "thickness").explicit, None);
}

#[test]
fn all_docks_has_one_kept_block_per_dock_that_differs_and_the_rest_follows() {
    let model = config_model();
    let target = Target::TypeDefaults(DOCK);
    let keepers = model.config_keepers(&target);
    let window = model.config_row_window(
        &target,
        &field(&model, &target, "thickness"),
        &keepers,
        "All docks › Options",
    );
    assert_eq!(states(&window), [Some(RowState::Kept)]);
    assert!(
        window.blocks[0]
            .says
            .plain()
            .ends_with(" has its own value for this setting. A change here does not reach it."),
        "{}",
        window.blocks[0].says.plain()
    );
    assert_eq!(labels(&window.blocks[0]).len(), 2);
    // A Dock that follows has no block of its own: nothing to make specific.
    let side = Target::Instance(DOCK, "side_dock".into());
    let keepers = model.config_keepers(&side);
    let window = model.config_row_window(
        &side,
        &field(&model, &side, "thickness"),
        &keepers,
        "side_dock › Options",
    );
    assert_eq!(window.sign(), None);
    assert_eq!(window.blocks.len(), 1);
    assert_eq!(
        window.blocks[0].says.plain(),
        "Uses the value of all docks."
    );
    assert_eq!(
        window.blocks[0].values,
        table(&[("All docks", "96 px", true)])
    );
}

fn theme_model() -> SettingsModel {
    theme_model_with(json!({ "dock.items.icon-size": "40px" }))
}

/// A Theme as the last save left it: `values` are what the document holds.
fn theme_model_with(values: serde_json::Value) -> SettingsModel {
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "r1".into(),
            config: json!({}),
            registry: loof_registry::Registry.to_json(),
            appearance: json!({
                "available": true,
                "library": {
                    "active_theme": "gloof",
                    "active_layers": [],
                    "themes": [
                        {
                            "id": "gloof", "name": "Gloof", "kind": "base",
                            "values": values
                        }
                    ],
                    "stack": []
                }
            }),
            effects: json!({ "available": false }),
        })
        .unwrap();
    model.open_document("gloof").unwrap();
    model
}

#[test]
fn a_theme_row_goes_back_to_its_saved_value_whichever_gesture_came_last() {
    const KEY: &str = "dock.items.icon-size";
    const OTHER: &str = "dock.items.gap";
    let mut model = theme_model();
    let selection = Selection::new(Object::Root);
    let keys = vec![KEY.to_owned()];
    model.set_param_value(KEY, "32px").unwrap();
    // The last gesture is on another row: `Undo` of the first would not reach it.
    model.set_param_value(OTHER, "9px").unwrap();
    let row = build_row(&model.look_input_at(&selection), KEY).expect("a row");
    let window = model.look_row_window(&selection, &row, &keys, "Theme › Docks");
    assert_eq!(window.sign(), Some(RowState::Unsaved));
    let change = window
        .blocks
        .iter()
        .find(|block| block.state == Some(RowState::Unsaved))
        .expect("the change");
    assert_eq!(labels(change), ["Undo"]);
    assert!(
        matches!(&change.values, BlockValues::Change { was, now } if was != now),
        "{:?}",
        change.values
    );
    assert!(model.restore_saved_look(&selection, &keys));
    assert_eq!(
        model.theme().values().get(KEY).map(String::as_str),
        Some("40px")
    );
    assert_eq!(
        model.theme().values().get(OTHER).map(String::as_str),
        Some("9px"),
        "the other row keeps its change"
    );
    // A key the last save did not hold goes away.
    assert!(model.restore_saved_look(&selection, &[OTHER.to_owned()]));
    assert!(model.theme().values().get(OTHER).is_none());
    assert!(!model.restore_saved_look(&selection, &[OTHER.to_owned()]));
}

#[test]
fn the_window_of_a_theme_row_with_nothing_to_signal_comes_from_why() {
    let model = theme_model();
    let selection = Selection::new(Object::Root);
    let row = build_row(&model.look_input_at(&selection), "palette.primary.500").expect("a row");
    let window = model.look_row_window(
        &selection,
        &row,
        &["palette.primary.500".to_owned()],
        "Theme",
    );
    assert_eq!(window.sign(), None);
    assert_eq!(window.blocks.len(), 1, "{:?}", window.blocks);
    assert_eq!(window.blocks[0].state, None);
}

#[test]
fn the_note_of_every_launcher_row_follows_the_registry() {
    // Every option of the Launcher is applied live today: no window says `No live preview`. The
    // note is read from the registry, so a parameter that stops being live says so.
    let model = config_model();
    for id in [
        "launcher.enabled",
        "launcher.shortcut",
        "launcher.presentation",
        "launcher.width",
        "launcher.fullscreen",
    ] {
        let window = model.launcher_row_window(id, "Launcher").expect("a window");
        assert_eq!(window.note, None, "{id}");
    }
}

#[test]
fn the_launcher_row_offers_to_reset_to_what_gloof_ships_and_to_undo() {
    let mut model = config_model();
    let id = "launcher.width";
    let shipped = model.launcher_row_window(id, "Launcher").expect("a window");
    assert!(shipped.blocks.is_empty(), "at its default: nothing to say");
    model.set_param_value(id, "640").unwrap();
    let window = model.launcher_row_window(id, "Launcher").expect("a window");
    assert_eq!(
        states(&window),
        [Some(RowState::Own), Some(RowState::Unsaved)]
    );
    assert_eq!(
        window.blocks[0].says.plain(),
        "You changed this from what gloof ships."
    );
    assert!(window.blocks[0].actions.is_empty(), "born of the change");
    assert_eq!(labels(&window.blocks[1]), ["Undo"]);
}

#[test]
fn popups_has_the_same_ladder_from_the_model_alone() {
    const PARENT: &str = "surfaces.common.frame.radius";
    const FLYOUT: &str = "surfaces.flyout.frame.radius";
    let mut model = theme_model();
    model.set_param_value(PARENT, "12px").unwrap();
    model.set_param_value(FLYOUT, "8px").unwrap();
    // At Flyout: it has its own radius, so it doesn't follow All popups.
    let mut at_flyout = Selection::new(Object::Popups);
    at_flyout.set_reach(Reach::narrow("flyout"));
    let row = build_row(&model.look_input_at(&at_flyout), FLYOUT).expect("a row");
    let window = model.look_row_window(&at_flyout, &row, &[FLYOUT.to_owned()], "Popups › Flyout");
    assert_eq!(window.sign(), Some(RowState::Own));
    let own = window
        .blocks
        .iter()
        .find(|block| block.state == Some(RowState::Own))
        .unwrap_or_else(|| panic!("an own block: {:?}", window.blocks));
    assert!(
        own.says.plain().starts_with("Flyout has its own"),
        "{}",
        own.says.plain()
    );
    // Born of the change in this session: no action, and `Undo` for the change.
    assert!(own.actions.is_empty());
    assert!(
        window
            .blocks
            .iter()
            .any(|block| block.state == Some(RowState::Unsaved))
    );
    assert!(!window.plain().contains("instead"));
    // At All popups: the Flyout keeps its own value, one block, never `Flyout instead`.
    let at_parent = Selection::new(Object::Popups);
    let row = build_row(&model.look_input_at(&at_parent), PARENT).expect("a row");
    let window = model.look_row_window(
        &at_parent,
        &row,
        &[PARENT.to_owned()],
        "Popups › All popups",
    );
    let kept: Vec<&Block> = window
        .blocks
        .iter()
        .filter(|block| block.state == Some(RowState::Kept))
        .collect();
    // The Flyout wrote its radius; the Overlay's registry default is a literal that no longer
    // follows All popups. Both differ, one block each, and a following popup would have none.
    assert_eq!(kept.len(), 2, "{:?}", window.blocks);
    assert!(kept[0].says.plain().starts_with("Flyout has its own value"));
    assert_eq!(
        labels(kept[0]),
        ["Make Flyout use this value", "Open in Flyout"]
    );
    assert_eq!(
        labels(kept[1]),
        ["Make Overlay use this value", "Open in Overlay"],
        "a default of its own is a level of its own: the link to the parent is what it writes"
    );
    assert!(
        window
            .blocks
            .iter()
            .all(|block| !block.says.plain().contains("Panel"))
    );
    assert_eq!(window.sign(), Some(RowState::Kept));
}

// -- The sign at rest -----------------------------------------------------------------------

#[test]
fn the_sign_of_a_configuration_row_is_the_sign_of_its_window() {
    let mut model = config_model();
    for target in [
        Target::Instance(DOCK, "main_dock".into()),
        Target::Instance(DOCK, "side_dock".into()),
        Target::TypeDefaults(DOCK),
    ] {
        for key in ["thickness", "edge"] {
            let keepers = model.config_keepers(&target);
            let row = field(&model, &target, key);
            let window = model.config_row_window(&target, &row, &keepers, "page");
            assert_eq!(
                model.config_row_sign(&target, &row, &keepers),
                window.sign(),
                "{target:?} {key}"
            );
        }
    }
    // A change not saved yet, and a value born of it.
    for (target, value) in [
        (Target::Instance(DOCK, "main_dock".into()), 80.0),
        (Target::Instance(DOCK, "side_dock".into()), 70.0),
    ] {
        model.write_option(&target, "thickness", Some(json!(value)));
        let keepers = model.config_keepers(&target);
        let row = field(&model, &target, "thickness");
        let window = model.config_row_window(&target, &row, &keepers, "page");
        assert_eq!(
            model.config_row_sign(&target, &row, &keepers),
            window.sign()
        );
        assert_eq!(window.sign(), Some(RowState::Own));
    }
    // The change alone has the sign `Unsaved`.
    let side = Target::Instance(DOCK, "side_dock".into());
    model.write_option(&side, "edge", Some(json!("right")));
    let keepers = model.config_keepers(&side);
    let row = field(&model, &side, "edge");
    let window = model.config_row_window(&side, &row, &keepers, "page");
    assert_eq!(model.config_row_sign(&side, &row, &keepers), window.sign());
}

#[test]
fn the_sign_of_a_theme_row_is_the_sign_of_its_window() {
    const PARENT: &str = "surfaces.common.frame.radius";
    const FLYOUT: &str = "surfaces.flyout.frame.radius";
    let mut model = theme_model();
    model.set_param_value(PARENT, "12px").unwrap();
    model.set_param_value(FLYOUT, "8px").unwrap();
    model
        .set_param_value("dock.items.icon-size", "32px")
        .unwrap();
    let mut at_flyout = Selection::new(Object::Popups);
    at_flyout.set_reach(Reach::narrow("flyout"));
    let cases = [
        (Selection::new(Object::Popups), PARENT),
        (at_flyout, FLYOUT),
        (Selection::new(Object::Root), "dock.items.icon-size"),
        (Selection::new(Object::Root), "dock.items.gap"),
        (Selection::new(Object::Root), "palette.primary.500"),
    ];
    for (selection, id) in cases {
        let row = build_row(&model.look_input_at(&selection), id).expect("a row");
        let keys = vec![id.to_owned()];
        let window = model.look_row_window(&selection, &row, &keys, "page");
        assert_eq!(
            model.look_row_sign(&selection, &row, &keys),
            window.sign(),
            "{id}"
        );
    }
}

// -- The second pass of the sign ---------------------------------------------------------------------

#[test]
fn a_chain_line_naming_another_setting_and_its_value_is_one_table_row() {
    let why = Why {
        case: WhyCase::Leaves {
            source: "Shared background".into(),
            by_you: false,
        },
        answer: "You set this to Thin.".into(),
        chain: vec![
            WhyLine {
                label: "Set by Daylight copy".into(),
                value: "Thin".into(),
            },
            WhyLine {
                label: "Default".into(),
                value: "Shared background".into(),
            },
            WhyLine {
                label: "which is".into(),
                value: "Windows Blur".into(),
            },
        ],
        actions: vec![WhyAction::FollowAgain {
            source: "Shared background".into(),
        }],
        keeps: Vec::new(),
    };
    let window = RowWindow::from_parts(RowParts {
        why: Some(WhyFact {
            why: why.clone(),
            parent_value: None,
            siblings: Vec::new(),
        }),
        ..parts("Material", "Theme", "Thin")
    });
    let block = &window.blocks[0];
    assert_eq!(
        block.values,
        table(&[
            ("Daylight copy", "Thin", true),
            ("Shared background", "Windows Blur", false)
        ])
    );
    assert_eq!(labels(block), ["Use the value of Shared background"]);
    // Left the link only because of the change not saved yet: `Undo` is the way back.
    let window = RowWindow::from_parts(RowParts {
        why: Some(WhyFact {
            why,
            parent_value: None,
            siblings: Vec::new(),
        }),
        unsaved: Some(UnsavedFact {
            was: Some("Windows Blur".into()),
            now: Some("Thin".into()),
            born_own: true,
        }),
        ..parts("Material", "Theme", "Thin")
    });
    assert_eq!(window.blocks[0].state, Some(RowState::Unlinked));
    assert!(window.blocks[0].actions.is_empty());
    assert_eq!(labels(&window.blocks[1]), ["Undo"]);
}

#[test]
fn the_values_of_a_kept_table_read_as_the_control_reads_them() {
    let mut model = theme_model();
    const KEY: &str = "dock.background.grain.opacity";
    model.set_param_value(KEY, "0.7").unwrap();
    let keys = vec!["shell.background.grain.opacity".to_owned()];
    let notes = model.theme_page_keepers(&keys);
    let note = notes.first().expect("All docks keeps its own value");
    match &note.facts {
        loof_settings_model::inherit_mark::NoteFacts::Kept { value, .. } => {
            assert!(!value.contains("0.7"), "raw value in a table: {value}");
            assert!(value.contains('%'), "{value}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_popup_level_with_a_default_of_its_own_says_the_same_on_both_pages() {
    const PARENT: &str = "surfaces.common.frame.radius";
    const OVERLAY: &str = "surfaces.overlay.frame.radius";
    let mut model = theme_model();
    model.set_param_value(PARENT, "12px").unwrap();
    // At the Overlay: nothing written, but its registry default is not its parent's.
    let mut at_overlay = Selection::new(Object::Popups);
    at_overlay.set_reach(Reach::narrow("overlay"));
    let row = build_row(&model.look_input_at(&at_overlay), OVERLAY).expect("a row");
    let keys = vec![OVERLAY.to_owned()];
    let window = model.look_row_window(&at_overlay, &row, &keys, "Popups › Overlay");
    assert_eq!(window.sign(), Some(RowState::Own), "{:?}", window.blocks);
    assert_eq!(
        model.look_row_sign(&at_overlay, &row, &keys),
        Some(RowState::Own)
    );
    let own = &window.blocks[0];
    assert!(own.says.plain().starts_with("Overlay has its own"));
    assert_eq!(labels(own), ["Use the value of All popups"]);
    assert_eq!(
        own.values,
        table(&[("All popups", "12 px", false), ("Overlay", "0 px", true)])
    );
    // Following the parent writes its link, and the level has nothing of its own then.
    let next = loof_settings_model::theme_editor::look::apply_why_action(
        &model.look_input_at(&at_overlay),
        OVERLAY,
        &loof_settings_model::theme_editor::look::WhyAction::FollowLevel {
            parent: "All popups".into(),
        },
    )
    .expect("a write");
    assert_eq!(
        next.get(OVERLAY).map(String::as_str),
        Some("{surfaces.common.frame.radius}")
    );
    // The Panel follows its parent by its default: it is not its own.
    const PANEL: &str = "surfaces.panel.frame.radius";
    let mut at_panel = Selection::new(Object::Popups);
    at_panel.set_reach(Reach::narrow("panel"));
    let row = build_row(&model.look_input_at(&at_panel), PANEL).expect("a row");
    let keys = vec![PANEL.to_owned()];
    assert_ne!(
        model.look_row_sign(&at_panel, &row, &keys),
        Some(RowState::Own)
    );
}

#[test]
fn a_launcher_row_back_at_its_saved_value_has_no_change_block_and_values_read_as_the_control() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/registry.json");
    let registry = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut model = SettingsModel::new();
    model
        .adopt_snapshot(&Snapshot {
            revision: "sha256:config".to_owned(),
            // What the last save holds is what gloof ships: the key is written all the same.
            config: json!({ "launcher": { "presentation": "flyout" } }),
            registry,
            appearance: json!({ "available": false }),
            effects: json!({ "available": false }),
        })
        .expect("valid snapshot");
    let id = "launcher.presentation";
    model.set_param_value(id, "fullscreen").unwrap();
    let window = model.launcher_row_window(id, "Launcher").expect("a window");
    assert_eq!(
        states(&window),
        [Some(RowState::Own), Some(RowState::Unsaved)]
    );
    assert_eq!(
        window.blocks[1].values,
        loof_settings_model::row_window::BlockValues::Change {
            was: "Flyout".into(),
            now: "Fullscreen".into()
        }
    );
    // `Reset to what gloof ships`: the key leaves the draft, which now reads as the saved value.
    model.reset_param_value(id).unwrap();
    let window = model.launcher_row_window(id, "Launcher").expect("a window");
    assert!(
        window
            .blocks
            .iter()
            .all(|block| block.state != Some(RowState::Unsaved)),
        "{:?}",
        window.blocks
    );
}

/// What the three places that say "own" say of a popup level, side by side.
#[derive(Debug, PartialEq)]
struct Probe {
    /// The sign of the row at the level, and its Own block's actions.
    sign: Option<RowState>,
    own_block: bool,
    reset_offered: bool,
    /// The parent's window keeps a block for the level, and the tab of the level wears its dot.
    kept_at_parent: bool,
    tab_dot: bool,
}

/// The row of the page, as the page lists it (a group of sides is one row under its first key).
fn page_row(
    model: &SettingsModel,
    at: &Selection,
    id: &str,
) -> loof_settings_model::theme_editor::look::RowModel {
    build_row(&model.look_input_at(at), id)
        .or_else(|| {
            model
                .funnel(at)
                .rows
                .iter()
                .find(|line| line.id == id || line.members().any(|member| member == id))
                .map(|line| line.row.clone())
        })
        .unwrap_or_else(|| {
            panic!(
                "no row {id}: {:?}",
                model
                    .funnel(at)
                    .rows
                    .iter()
                    .map(|r| (
                        r.id.clone(),
                        r.members().map(str::to_owned).collect::<Vec<_>>()
                    ))
                    .collect::<Vec<_>>()
            )
        })
}

/// The keys the row of `id` stands for (the four sides of a border are one row).
fn members_of(model: &SettingsModel, at: &Selection, id: &str) -> Vec<String> {
    model
        .funnel(at)
        .rows
        .iter()
        .find(|line| line.id == id)
        .map_or_else(
            || vec![id.to_owned()],
            |line| line.members().map(str::to_owned).collect(),
        )
}

fn probe(model: &SettingsModel, kind: &str, child: &str, parent: &str) -> Probe {
    let mut at_child = Selection::new(Object::Popups);
    at_child.descend_part(&format!("surfaces.{kind}.frame"));
    at_child.set_reach(Reach::narrow(kind));
    let row = page_row(model, &at_child, child);
    let keys = members_of(model, &at_child, child);
    let window = model.look_row_window(&at_child, &row, &keys, "Popups");
    let mut at_parent = Selection::new(Object::Popups);
    at_parent.descend_part(&format!("surfaces.{kind}.frame"));
    let parent_row = page_row(model, &at_parent, parent);
    let parent_keys = members_of(model, &at_parent, parent);
    let parent_window = model.look_row_window(&at_parent, &parent_row, &parent_keys, "Popups");
    assert_eq!(
        window.sign(),
        model.look_row_sign(&at_child, &row, &keys),
        "the window and the row agree on the sign"
    );
    Probe {
        sign: window.sign(),
        own_block: window
            .blocks
            .iter()
            .any(|block| block.state == Some(RowState::Own)),
        reset_offered: window
            .blocks
            .iter()
            .flat_map(labels)
            .any(|label| label == "Use the value of All popups"),
        kept_at_parent: parent_window
            .blocks
            .iter()
            .any(|block| block.state == Some(RowState::Kept)),
        tab_dot: model
            .funnel(&at_parent)
            .levels
            .segments
            .iter()
            .find(|segment| segment.key == kind)
            .is_some_and(|segment| segment.owned),
    }
}

/// Follows the parent, as the action of the window does it: the link is written.
fn follow(model: &mut SettingsModel, kind: &str, child: &str) {
    let mut at = Selection::new(Object::Popups);
    at.descend_part(&format!("surfaces.{kind}.frame"));
    at.set_reach(Reach::narrow(kind));
    for key in members_of(model, &at, child) {
        let next = loof_settings_model::theme_editor::look::apply_why_action(
            &model.look_input_at(&at),
            &key,
            &WhyAction::FollowLevel {
                parent: "All popups".into(),
            },
        )
        .expect("a write");
        let doc = model.look_page_doc(&at);
        model.set_look_draft(&doc, next);
    }
}

#[test]
fn following_the_parent_is_a_stable_state_for_a_level_with_a_default_of_its_own() {
    // The tab of a level wears its dot while any line of the page is its own: the page is followed
    // line by line, and the dot goes with the last one.
    let pairs = [
        (
            "surfaces.overlay.frame.radius",
            "surfaces.common.frame.radius",
        ),
        (
            "surfaces.overlay.frame.border.width.top",
            "surfaces.common.frame.border.width.top",
        ),
    ];
    let quiet = |probe: &Probe| {
        !probe.own_block
            && !probe.reset_offered
            && !probe.kept_at_parent
            && !matches!(
                probe.sign,
                Some(RowState::Own | RowState::Kept | RowState::Unlinked)
            )
    };
    let mut model = theme_model();
    // Two places say the same: the Overlay is its own from the start, and the parent keeps it.
    for (child, parent) in pairs {
        let start = probe(&model, "overlay", child, parent);
        assert_eq!(start.sign, Some(RowState::Own), "{child}: {start:?}");
        assert!(start.own_block && start.reset_offered, "{child}: {start:?}");
        assert!(start.kept_at_parent && start.tab_dot, "{child}: {start:?}");
    }
    // Reset, line by line: it follows, and nothing says it is own. Twice is the same state.
    for (child, parent) in pairs {
        follow(&mut model, "overlay", child);
        follow(&mut model, "overlay", child);
        let followed = probe(&model, "overlay", child, parent);
        assert!(quiet(&followed), "{child}: {followed:?}");
    }
    // The tab keeps its dot while another line of the page is its own (the highlight, the border
    // color), and loses it with the last one.
    assert!(probe(&model, "overlay", pairs[0].0, pairs[0].1).tab_dot);
    let mut at_overlay = Selection::new(Object::Popups);
    at_overlay.set_reach(Reach::narrow("overlay"));
    let own_keys: Vec<String> = model
        .registry()
        .params()
        .iter()
        .filter(|param| param.id.starts_with("surfaces.overlay."))
        .filter(|param| {
            loof_settings_model::theme_editor::look::builtin_own_parent(model.registry(), &param.id)
                .is_some()
        })
        .map(|param| param.id.clone())
        .collect();
    for key in &own_keys {
        let next = loof_settings_model::theme_editor::look::apply_why_action(
            &model.look_input_at(&at_overlay),
            key,
            &WhyAction::FollowLevel {
                parent: "All popups".into(),
            },
        )
        .expect("a write");
        let doc = model.look_page_doc(&at_overlay);
        model.set_look_draft(&doc, next);
    }
    assert!(
        !probe(&model, "overlay", pairs[0].0, pairs[0].1).tab_dot,
        "the dot goes with the last line"
    );
    // Saved and reloaded: still nothing, and nothing to save.
    let saved: serde_json::Map<String, serde_json::Value> = model
        .theme()
        .values()
        .iter()
        .filter(|(key, _)| key.starts_with("surfaces.overlay."))
        .map(|(key, value)| (key.clone(), json!(value)))
        .collect();
    assert!(saved.len() >= 5, "{saved:?}");
    let mut reloaded = theme_model_with(serde_json::Value::Object(saved));
    for (child, parent) in pairs {
        let after = probe(&reloaded, "overlay", child, parent);
        assert!(quiet(&after) && !after.tab_dot, "{child}: {after:?}");
        assert_eq!(after.sign, None, "{child}: nothing to save");
    }
    // Another value is its own again, and `Undo` gives the link back.
    let mut at = Selection::new(Object::Popups);
    at.descend_part("surfaces.overlay.frame");
    at.set_reach(Reach::narrow("overlay"));
    for (child, parent) in pairs {
        for key in members_of(&reloaded, &at, child) {
            reloaded.set_param_value(&key, "0px").unwrap();
        }
        let own = probe(&reloaded, "overlay", child, parent);
        assert_eq!(own.sign, Some(RowState::Own), "{child}: {own:?}");
        assert!(own.kept_at_parent && own.tab_dot, "{child}: {own:?}");
        assert!(reloaded.restore_saved_look(&at, &members_of(&reloaded, &at, child)));
        let back = probe(&reloaded, "overlay", child, parent);
        assert!(quiet(&back), "{child}: {back:?}");
    }
}

#[test]
fn a_value_that_follows_its_source_never_offers_to_follow_it_again() {
    const KEY: &str = "launcher.items.selected-background";
    let mut model = theme_model();
    // The accent, at another alpha than the default: it still points at the accent.
    model
        .set_param_value(
            KEY,
            "color-mix(in srgb, {palette.primary.500} 49%, transparent)",
        )
        .unwrap();
    let selection = Selection::new(Object::Root);
    let why = model.why_at(&selection, KEY).expect("a why");
    assert!(
        matches!(&why.case, WhyCase::Follows { source } if source == "the accent"),
        "{why:?}"
    );
    assert!(why.actions.is_empty(), "{:?}", why.actions);
    // And its window offers nothing to follow the accent again.
    let row = page_row(&model, &selection, KEY);
    let window = model.look_row_window(&selection, &row, &[KEY.to_owned()], "Launcher");
    let all: Vec<String> = window.blocks.iter().flat_map(labels).collect();
    assert!(!all.iter().any(|label| label.contains("again")), "{all:?}");
}

#[test]
fn the_all_settings_window_drops_a_first_block_the_stack_already_says() {
    use loof_settings_model::all_settings::{Source, StackLine, WhyStack};
    use loof_settings_model::row_window::with_stack;
    use loof_settings_model::updates::ReadableValue;
    let said = |text: &str| {
        Some(ReadableValue {
            text: text.to_owned(),
            swatch: None,
        })
    };
    let stack = WhyStack {
        id: "dock.frame.thickness".into(),
        setting: "Thickness".into(),
        place: "Bottom dock".into(),
        help: None,
        value: ReadableValue {
            text: "60 px".into(),
            swatch: None,
        },
        lines: vec![
            StackLine {
                source: Source::Theme,
                label: "All docks".into(),
                value: said("60 px"),
                used: true,
                off: false,
                reset: None,
            },
            StackLine {
                source: Source::Default,
                label: "gloof's default".into(),
                value: said("48 px"),
                used: false,
                off: false,
                reset: None,
            },
        ],
    };
    let origin = |label: &str, value: &str| {
        RowWindow::from_parts(RowParts {
            origin: Some((
                loof_settings_model::row_window::Text::new().text("Uses the value of all docks."),
                vec![ValueRow {
                    label: label.into(),
                    value: value.into(),
                    current: true,
                }],
            )),
            ..parts("Thickness", "Bottom dock", "60 px")
        })
    };
    // Said by the stack: one block, the stack.
    let window = with_stack(origin("All docks", "60 px"), &stack);
    assert_eq!(window.blocks.len(), 1);
    assert_eq!(window.blocks[0].says.plain(), "Why this value");
    // Something the stack does not say: both blocks stay.
    let window = with_stack(origin("main_dock", "60 px"), &stack);
    assert_eq!(window.blocks.len(), 2);
}
