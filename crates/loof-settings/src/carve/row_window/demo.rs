//! The window of a row on fixture rows, for the in-process captures (`LOOF_SETTINGS_GPUI_SHELL_DEMO=
//! row-window…`, with `LOOF_SETTINGS_GPUI_OFFLINE=1`, `LOOF_SETTINGS_GPUI_OFFSCREEN=1` and
//! `LOOF_SETTINGS_GPUI_CAPTURE=<png>`), never active without them. The rows are the cases of the
//! reviewed mockup, one page of rows per section
//! the mockup gathers, whose model [`RowWindow`] is written by hand here: the pages build them from the
//! registry.
//!
//! | `LOOF_SETTINGS_GPUI_SHELL_DEMO=` | What the page shows |
//! | --- | --- |
//! | `row-window` | the rows at rest, each with its one sign; nothing open |
//! | `row-window-open:<row>` | the window of that row pinned, in the form the file says (the pane in the extended window, a floating window in the compact one) |
//! | `row-window-open:<row>:float` | the same as a floating window, pinned (the extended window) |
//! | `row-window-preview:<row>` | the same as a floating window, only previewed: no header buttons |
//!
//! `<row>` is the name of a row in lower case with dashes: `shadow`, `icon-size`, `veil`,
//! `corner-radius`… The extended window is `LOOF_SETTINGS_GPUI_EXTENDED=1`; without it the page is
//! drawn in the compact window.
//!
//! The actions do nothing but say what the model asked ([`RowRun`]).

use std::rc::Rc;

use gpui::{
    AnyElement, Context, FontWeight, IntoElement, SharedString, Window, div, prelude::*, px,
};
use loof_gpui_kit::focus::{self, Cancel};
use loof_gpui_kit::row_window::WindowForm;
use loof_gpui_kit::scroll_area::ScrollArea;
use loof_gpui_kit::tokens::{Tokens, tokens};
use loof_settings_model::carve::{Object, Reach};
use loof_settings_model::inherit_mark::MarkAct;
use loof_settings_model::row_window::{
    ActionIcon, Block, BlockAct, BlockAction, BlockValues, RowState, RowWindow, SettingPlace, Text,
    ValueRow,
};

use super::{Open, RowRun, RowSpec};
use crate::app::Shell;
use crate::frame::Mode;

/// One row of the page: its window, and the value its control shows.
pub(crate) struct DemoRow {
    pub id: SharedString,
    pub value: &'static str,
    pub window: RowWindow,
}

/// A section: the page it comes from and the part of that page.
pub(crate) struct DemoSection {
    pub page: &'static str,
    pub part: &'static str,
    pub rows: Vec<DemoRow>,
}

/// The demonstration the shell shows instead of its pages.
pub(crate) struct Demo {
    sections: Rc<Vec<DemoSection>>,
}

// -- The words of the fixtures ----------------------------------------------------------------

fn act(label: Text, icon: ActionIcon, act: BlockAct) -> BlockAction {
    BlockAction {
        label,
        icon,
        act,
        consequence: None,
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

fn place(label: &str, key: &str) -> BlockAct {
    BlockAct::OpenSetting(SettingPlace {
        object: Object::Root,
        part: None,
        key: key.to_owned(),
        label: label.to_owned(),
    })
}

/// `Changed since the last save.`, then `was → now` and `Undo`.
fn changed(was: &str, now: &str) -> Block {
    Block {
        state: Some(RowState::Unsaved),
        says: Text::new().text("Changed since the last save."),
        values: BlockValues::Change {
            was: was.to_owned(),
            now: now.to_owned(),
        },
        actions: vec![act(
            Text::new().text("Undo"),
            ActionIcon::Undo,
            BlockAct::RestoreSaved,
        )],
    }
}

/// A more precise one keeps its own value: the table of the two, `Make … use this value`, `Open in …`.
fn keeps(me: &str, mine: &str, who: &str, theirs: &str) -> Block {
    Block {
        state: Some(RowState::Kept),
        says: Text::new()
            .name(who)
            .text(" has its own value for this setting. A change here does not reach it."),
        values: table(&[(me, mine, true), (who, theirs, false)]),
        actions: vec![
            act(
                Text::new().text("Make ").name(who).text(" use this value"),
                ActionIcon::Undo,
                BlockAct::MakeLevelUse {
                    reach: Reach::narrow(who.to_lowercase()),
                    keys: vec!["demo.key".to_owned()],
                },
            ),
            act(
                Text::new().text("Open in ").name(who),
                ActionIcon::External,
                BlockAct::OpenLevel {
                    reach: Reach::narrow(who.to_lowercase()),
                    key: "demo.key".to_owned(),
                },
            ),
        ],
    }
}

/// The value is set here: the table of the parent's and its own, and what takes it back.
fn own(says: Text, rows: &[(&str, &str, bool)], actions: Vec<BlockAction>) -> Block {
    Block {
        state: Some(RowState::Own),
        says,
        values: table(rows),
        actions,
    }
}

fn open_shared(what: &str) -> BlockAction {
    act(
        Text::new().text("Open ").name("Shared background"),
        ActionIcon::External,
        place("Shared background", what),
    )
}

fn row(
    name: &str,
    value: &'static str,
    page: &str,
    part: &str,
    description: &str,
    note: Option<&str>,
    blocks: Vec<Block>,
) -> DemoRow {
    DemoRow {
        id: slug(name).into(),
        value,
        window: RowWindow::new(
            name,
            format!("{page} \u{203a} {part}"),
            Some(description.to_owned()),
            note.map(str::to_owned),
            blocks,
        ),
    }
}

/// `Icon size` → `icon-size`.
pub(crate) fn slug(name: &str) -> String {
    name.to_lowercase().replace(' ', "-")
}

/// The rows of the mockup, by section.
pub(crate) fn sections() -> Vec<DemoSection> {
    let reset = |parent: &str| {
        act(
            Text::new().text("Use the value of ").name(parent),
            ActionIcon::Undo,
            BlockAct::Mark(MarkAct::UseParent),
        )
    };
    vec![
        DemoSection {
            page: "main_dock",
            part: "Options",
            rows: vec![
                row(
                    "Visibility",
                    "Auto-hide",
                    "main_dock",
                    "Options",
                    "Keeps the Dock above every window, or lets it hide until the pointer reaches the edge.",
                    None,
                    vec![
                        changed("Always on top", "Auto-hide"),
                        own(
                            Text::new()
                                .name("main_dock")
                                .text(" has its own value for this setting."),
                            &[
                                ("All docks", "Always on top", false),
                                ("main_dock", "Auto-hide", true),
                            ],
                            Vec::new(),
                        ),
                    ],
                ),
                row(
                    "Reserve screen space",
                    "On",
                    "main_dock",
                    "Options",
                    "Windows stop at the edge of the Dock instead of going under it.",
                    None,
                    vec![Block {
                        state: None,
                        says: Text::new().text("Uses the value of all docks."),
                        values: table(&[("All docks", "On", true)]),
                        actions: Vec::new(),
                    }],
                ),
                row(
                    "Screen",
                    "Screen 1",
                    "main_dock",
                    "Options",
                    "The screen this Dock lives on.",
                    Some("No live preview: your Bars and Docks reload for a moment when you save."),
                    Vec::new(),
                ),
            ],
        },
        DemoSection {
            page: "All docks",
            part: "Appearance",
            rows: vec![
                row(
                    "Tint color",
                    "Shared tint",
                    "All docks",
                    "Appearance",
                    "The colour laid over the material.",
                    None,
                    vec![Block {
                        state: Some(RowState::Linked),
                        says: Text::new()
                            .text("Follows ")
                            .name("Shared background")
                            .text("."),
                        values: table(&[("Shared background", "#14161c", true)]),
                        actions: vec![open_shared("shell.background.tint")],
                    }],
                ),
                row(
                    "Veil",
                    "40 %",
                    "All docks",
                    "Appearance",
                    "How much the tint covers what is behind the Dock.",
                    None,
                    vec![
                        changed("25 %", "40 %"),
                        own(
                            Text::new()
                                .name("All docks")
                                .text(" has its own value for this setting."),
                            &[("Theme", "15 %", false), ("All docks", "40 %", true)],
                            vec![reset("the Theme")],
                        ),
                        Block {
                            state: Some(RowState::Linked),
                            says: Text::new()
                                .text("Partly follows ")
                                .name("Shared background")
                                .text("."),
                            values: BlockValues::None,
                            actions: vec![open_shared("shell.background.tint")],
                        },
                    ],
                ),
                row(
                    "Glass grain",
                    "0.3",
                    "All docks",
                    "Appearance",
                    "The fine noise that keeps the glass from looking flat.",
                    None,
                    vec![
                        keeps("All docks", "0.3", "main_dock", "0.7"),
                        Block {
                            state: Some(RowState::Linked),
                            says: Text::new()
                                .text("Follows ")
                                .name("Shared background")
                                .text("."),
                            values: table(&[("Shared background", "0.3", true)]),
                            actions: vec![open_shared("shell.background.grain")],
                        },
                    ],
                ),
                row(
                    "Icon size",
                    "48 px",
                    "All docks",
                    "Appearance",
                    "The size of an icon on the Dock.",
                    None,
                    vec![
                        keeps("All docks", "48 px", "main_dock", "56 px"),
                        keeps("All docks", "48 px", "dock-right", "40 px"),
                    ],
                ),
                row(
                    "Opacity",
                    "90 %",
                    "All docks",
                    "Appearance",
                    "How opaque the whole background is.",
                    None,
                    vec![changed("80 %", "90 %")],
                ),
            ],
        },
        DemoSection {
            page: "Theme",
            part: "Frame",
            rows: vec![row(
                "Border color",
                "#3a3d49",
                "Theme",
                "Frame",
                "The line around every surface.",
                None,
                vec![Block {
                    state: Some(RowState::Unlinked),
                    says: Text::new().text("Doesn't follow ").name("Accent").text("."),
                    values: table(&[
                        ("You", "#3a3d49", true),
                        ("The accent gives", "#b853ca", false),
                        ("As it ships", "#b853ca", false),
                    ]),
                    actions: vec![
                        act(
                            Text::new().text("Use the value of ").name("Accent"),
                            ActionIcon::Link,
                            BlockAct::Mark(MarkAct::UseParent),
                        ),
                        act(
                            Text::new().text("Reset to what the Theme ships"),
                            ActionIcon::Undo,
                            BlockAct::Mark(MarkAct::UseParent),
                        ),
                    ],
                }],
            )],
        },
        DemoSection {
            page: "Popups",
            part: "Flyout",
            rows: vec![row(
                "Corner radius",
                "8 px",
                "Popups",
                "Flyout",
                "How round the corners of a popup are.",
                None,
                vec![own(
                    Text::new()
                        .name("Flyout")
                        .text(" has its own radius, so it doesn't follow All popups."),
                    &[("All popups", "12 px", false), ("Flyout", "8 px", true)],
                    vec![reset("All popups"), {
                        let mut up = act(
                            Text::new()
                                .text("Make ")
                                .name("All popups")
                                .text(" use this value"),
                            ActionIcon::Up,
                            BlockAct::MakeLevelUse {
                                reach: Reach::Parent,
                                keys: vec!["demo.radius".to_owned()],
                            },
                        );
                        up.consequence = Some(
                            "Flyout follows All popups again. Panel and Overlay, which follow it, change too."
                                .to_owned(),
                        );
                        up
                    }],
                )],
            )],
        },
        DemoSection {
            page: "Popups",
            part: "All popups",
            rows: vec![row(
                "Shadow",
                "Soft",
                "Popups",
                "All popups",
                "The shadow under a popup.",
                None,
                vec![
                    changed("Deep", "Soft"),
                    keeps("All popups", "Soft", "Panel", "None"),
                ],
            )],
        },
    ]
}

// -- The scenarios -----------------------------------------------------------------------------

/// What `LOOF_SETTINGS_GPUI_SHELL_DEMO` asks: `row-window`, `row-window-open:<row>[:float]` or
/// `row-window-preview:<row>`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Scenario {
    pub row: Option<String>,
    pub pinned: bool,
    pub floating: bool,
}

pub(crate) fn parse(name: &str) -> Option<Scenario> {
    if name == "row-window" {
        return Some(Scenario {
            row: None,
            pinned: false,
            floating: false,
        });
    }
    let (pinned, rest) = match (
        name.strip_prefix("row-window-open:"),
        name.strip_prefix("row-window-preview:"),
    ) {
        (Some(rest), _) => (true, rest),
        (_, Some(rest)) => (false, rest),
        _ => return None,
    };
    let (row, floating) = match rest.strip_suffix(":float") {
        Some(row) => (row, true),
        None => (rest, !pinned),
    };
    Some(Scenario {
        row: Some(row.to_owned()),
        pinned,
        floating,
    })
}

/// Puts the shell on the scenario `name`. `true` if `name` is one of the window of a row.
pub fn apply(shell: &mut Shell, name: &str, cx: &mut Context<Shell>) -> bool {
    let Some(scenario) = parse(name) else {
        return false;
    };
    // The compact window is the column; the extended one is the whole window, with room for the pane.
    if super::super::demo::extended_requested() {
        shell.set_mode(Mode::Full);
        shell.show_carve_page();
    } else {
        shell.set_mode(Mode::Compact);
    }
    super::super::options::demo::tall_if_requested(shell, cx);
    let sections = Rc::new(sections());
    shell.row_window.demo = Some(Demo {
        sections: sections.clone(),
    });
    shell.row_window.form = Some(if scenario.floating {
        WindowForm::Floating
    } else {
        WindowForm::Pane
    });
    if let Some(row) = scenario.row {
        let id = SharedString::from(row);
        shell.row_window.machine.open = Some(Open {
            id,
            pinned: scenario.pinned,
        });
    }
    cx.notify();
    true
}

// -- The page --------------------------------------------------------------------------------

/// The control a row shows at its right: a frame with the value, in the look of Settings' fields.
fn control(t: &Tokens, value: &'static str) -> impl IntoElement {
    div()
        .flex_none()
        .min_w(px(132.))
        .h(px(t.spacing.control_height_sm + 4.))
        .px(px(t.spacing.lg))
        .flex()
        .items_center()
        .border_1()
        .border_color(t.colors.border_subtle)
        .rounded(px(t.radii.control))
        .bg(t.colors.field_bg)
        .text_size(px(t.typography.body))
        .text_color(t.colors.text)
        .child(value)
}

impl Shell {
    /// `true` while a demonstration of the windows of the rows is on.
    pub(crate) fn row_window_demo_on(&self) -> bool {
        self.row_window.demo.is_some()
    }

    /// The page of the demonstration: the sections and their rows, and the pane at the right.
    pub(crate) fn render_row_window_demo(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = tokens(cx);
        let c = t.colors;
        let Some(sections) = self
            .row_window
            .demo
            .as_ref()
            .map(|demo| demo.sections.clone())
        else {
            return div().into_any_element();
        };
        let gutter = if self.is_extended() {
            40.
        } else {
            t.spacing.xl + 4.
        };
        // An action says what the model asked, and closes the floating window as a page would.
        let run: RowRun = Rc::new(|shell, act, window, cx| {
            eprintln!("[loof-settings] row window demo: {act:?}");
            shell.row_window_close(window, cx);
        });
        let mut page = div().flex().flex_col();
        for (section_at, section) in sections.iter().enumerate() {
            page = page.child(
                div()
                    .pt(px(t.spacing.xl))
                    .pb(px(t.spacing.sm))
                    .flex()
                    .items_baseline()
                    .gap(px(t.spacing.lg))
                    .text_size(px(t.typography.label))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.text_strong)
                    .child(section.page)
                    .child(
                        div()
                            .text_size(px(t.typography.body))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(c.text_muted)
                            .child(section.part),
                    ),
            );
            for (at, one) in section.rows.iter().enumerate() {
                let sign = one.window.sign();
                // The window is only copied when it is shown.
                let rows = sections.clone();
                let (si, ri) = (section_at, at);
                let target = self.row_target(
                    &t,
                    RowSpec {
                        id: one.id.clone(),
                        name: SharedString::from(one.window.name.clone()),
                        sign,
                    },
                    move |_| rows[si].rows[ri].window.clone(),
                    run.clone(),
                    cx,
                );
                page = page.child(
                    div()
                        .min_h(px(45.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(t.spacing.lg))
                        .when(at > 0, |line| {
                            line.border_t_1().border_color(c.border_subtle)
                        })
                        // The target's own padding puts the name back on the column of the page.
                        .child(div().ml(px(-t.spacing.md)).child(target))
                        .child(control(&t, one.value)),
                );
            }
        }
        let rows = sections.clone();
        let pane = self.row_window_pane(
            &t,
            move |_, id| {
                rows.iter()
                    .flat_map(|section| section.rows.iter())
                    .find(|one| one.id == id)
                    .map(|one| one.window.clone())
            },
            run,
            cx,
        );
        focus::tab_navigation(div().id("row-window-demo"))
            .track_focus(&self.root_focus)
            .on_action(cx.listener(|shell, _: &Cancel, window, cx| {
                if !shell.row_window_close(window, cx) {
                    cx.propagate();
                }
            }))
            .relative()
            .size_full()
            .flex()
            .bg(c.bg)
            .text_color(c.text)
            .font_family(t.typography.font.clone())
            .text_size(px(t.typography.base))
            .child(
                ScrollArea::new("row-window-demo-rows")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(div().px(px(gutter)).pb(px(t.spacing.xxl)).child(page)),
            )
            .children(pane)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scenarios_are_read_from_their_names() {
        assert_eq!(
            parse("row-window"),
            Some(Scenario {
                row: None,
                pinned: false,
                floating: false
            })
        );
        assert_eq!(
            parse("row-window-open:shadow"),
            Some(Scenario {
                row: Some("shadow".into()),
                pinned: true,
                floating: false
            })
        );
        assert_eq!(
            parse("row-window-open:veil:float"),
            Some(Scenario {
                row: Some("veil".into()),
                pinned: true,
                floating: true
            })
        );
        assert_eq!(
            parse("row-window-preview:veil"),
            Some(Scenario {
                row: Some("veil".into()),
                pinned: false,
                floating: true
            })
        );
        assert_eq!(parse("carve"), None);
    }

    #[test]
    fn the_rows_are_those_of_the_mockup_with_the_sign_it_gives_them() {
        let sections = sections();
        let sign = |name: &str| {
            sections
                .iter()
                .flat_map(|section| &section.rows)
                .find(|row| row.id == slug(name))
                .unwrap_or_else(|| panic!("no row {name}"))
                .window
                .sign()
        };
        assert_eq!(sign("Shadow"), Some(RowState::Kept));
        assert_eq!(sign("Icon size"), Some(RowState::Kept));
        assert_eq!(sign("Glass grain"), Some(RowState::Kept));
        assert_eq!(sign("Visibility"), Some(RowState::Own));
        assert_eq!(sign("Veil"), Some(RowState::Own));
        assert_eq!(sign("Corner radius"), Some(RowState::Own));
        assert_eq!(sign("Border color"), Some(RowState::Unlinked));
        assert_eq!(sign("Tint color"), Some(RowState::Linked));
        assert_eq!(sign("Opacity"), Some(RowState::Unsaved));
        assert_eq!(sign("Reserve screen space"), None);
        assert_eq!(sign("Screen"), None);
        // Two children keep their value: a block each, a sentence that names each.
        let icon_size = sections
            .iter()
            .flat_map(|section| &section.rows)
            .find(|row| row.id == "icon-size")
            .unwrap();
        assert_eq!(icon_size.window.blocks.len(), 2);
    }

    #[test]
    fn no_action_ends_with_an_ellipsis_and_the_names_are_marked() {
        for section in sections() {
            for row in section.rows {
                for block in &row.window.blocks {
                    for action in &block.actions {
                        let label = action.label.plain();
                        assert!(
                            !label.ends_with('\u{2026}') && !label.ends_with("..."),
                            "{label}"
                        );
                    }
                }
            }
        }
    }
}
