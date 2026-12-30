//! The window of a row: one generic window that says everything a row has to say, made of
//! **blocks, one per subject**, each with its sentence, the values in play and the actions that
//! concern that subject and no other.
//!
//! ```text
//! Shadow                                        Popups › All popups
//! The shadow under a popup.
//! ─────────────────────────────────────────────────────────────────
//! [tree]  Panel has its own value for this setting. A change here does not reach it.
//!           All popups   Soft       ← the level the page writes, in full
//!           Panel        None
//!         ↶ Make Panel use this value
//!         ↗ Open in Panel
//! ─────────────────────────────────────────────────────────────────
//! [disk]  Changed since the last save.
//!           Deep → Soft
//!         ↶ Undo
//! ```
//!
//! This module is the words and the data, **additive** to the notes of
//! [`inherit_mark`](crate::inherit_mark) and to `Why this value`
//! ([`theme_editor::look::Why`](crate::theme_editor::look::Why)): it reuses their facts, their
//! actions and their wording, and decides nothing about the storage. The view draws a
//! [`RowWindow`] and carries out each [`BlockAct`]; the model only says which.
//!
//! # The rules (owner's decisions of 2 Dec 2026, mockup `row-window-723.html`)
//!
//! 1. A row wears **one sign**, the strongest of its states ([`RowState`]: kept, own, unlinked,
//!    linked, unsaved). The blocks are sorted by that strength, so the first one explains the sign;
//!    a block with no state comes last ([`RowWindow::sign`]).
//! 2. One block per subject; its actions sit under it, and an action appears once, under its cause.
//! 3. A value set here that exists only because of the change not saved yet (the row followed its
//!    parent when it was saved) keeps its `Own` block **with no action**; the `Unsaved` block carries
//!    `Undo` alone. There is no `Reset to …` anywhere beside it.
//! 4. `Undo` means "this row goes back to its saved value" ([`BlockAct::RestoreSaved`]): per row for
//!    a configuration row ([`SettingsModel::restore_saved_option`]) and for a Theme row
//!    ([`SettingsModel::restore_saved_look`]); the Effects have it already
//!    (`EffectsDraft::undo_parameter`).
//! 5. One `Kept` block per holder that keeps a different value; never an offer to make a following
//!    child specific.
//! 6. `Own`: `Reset to <parent>`, and where `Why` offered `Move to <place>`: `Make <place> use this
//!    value`, with what it changes besides.
//! 7. Popups has the same ladder as the rest. `Flyout instead` is not in a window.
//! 8. `Linked` and `Unlinked` name their source, with a way to open it or to follow it again.
//! 9. A row with nothing to signal has one block without a state that says where its value comes
//!    from, built from today's `Why`; no parent and no `Why` answer, no block.
//!
//! # Why case → block
//!
//! | `WhyCase`                       | Block                                                          |
//! | ------------------------------- | -------------------------------------------------------------- |
//! | `Level` (a level keeps its own) | `Own`: `Reset to <parent>`, `Make <place> use this value`      |
//! | `Follows`                       | `Linked` (the row's link), else a block with no state          |
//! | `Leaves`, `AccentLeaves`        | `Unlinked`: the chain, `Follow … again`, `Reset to what the Theme ships` |
//! | `Layer`                         | no state: the chain, `Edit <layer>`                             |
//! | `Set`                           | no state: the chain, `Use the default`                          |
//! | `Off`                           | no state: `Turn on for <part>`                                  |
//! | `AtDefault`, `AccentFollows`    | no state: where the value comes from                            |
//!
//! # Cost
//!
//! The pure builders are a few allocations. [`SettingsModel::config_row_window`] and
//! [`SettingsModel::look_row_window`] cost what the mark and `Why` cost together (one lookup per
//! holder, one provenance, one cascade): built when a window opens, never on the paint path.

use loof_style::popup_motion::PresentationKind;
use serde_json::Value;

use crate::all_settings::{self, Source, WhyStack};
use crate::carve::{Object, Reach, Selection};
use crate::cost::Cost;
use crate::inherit_mark::{
    ConfigKeepers, GLOOF_DEFAULT, InheritMark, MarkAct, MarkAction, MarkKind, MarkNote, NoteFacts,
    USE_VALUE_OF, use_value_of,
};
use crate::objects::{Field, loosely_equal, user_facing_help};
use crate::options::Target;
use crate::param_values::ParamError;
use crate::state::SettingsModel;
use crate::theme_editor::look::{
    MetaSource, Why, WhyAction, WhyCase, level_key, narrow_of, provenance, read_value,
};
use crate::theme_editor::look::{RowMark, RowModel};

/// What a row can say about itself, from the strongest to the weakest. The order is the owner's
/// (2 Dec 2026): a more precise one that keeps its own value is what a change here can miss, so it
/// comes first; a change not saved yet comes last, and has a sign of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RowState {
    /// A more precise one keeps its own value: a change here does not reach it.
    Kept,
    /// The value is set here: the row no longer follows its parent.
    Own,
    /// The value no longer follows the setting it would follow.
    Unlinked,
    /// The value follows another setting.
    Linked,
    /// The value changed since the last save.
    Unsaved,
}

impl RowState {
    /// What a screen reader says of the sign.
    pub fn label(self) -> &'static str {
        match self {
            Self::Kept => "Another one has its own value",
            Self::Own => "Has its own value",
            Self::Unlinked => "No longer follows another setting",
            Self::Linked => "Follows another setting",
            Self::Unsaved => "Changed since the last save",
        }
    }
}

/// A run of words. `strong` marks an **object name** (`main_dock`, `All popups`, `the Theme`): the
/// view draws it in bold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub strong: bool,
}

/// A sentence or an action label: spans, the object names marked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Text {
    pub spans: Vec<Span>,
}

impl Text {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds plain words.
    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.spans.push(Span {
            text: text.into(),
            strong: false,
        });
        self
    }

    /// Adds the name of an object, which the view draws in bold.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.spans.push(Span {
            text: name.into(),
            strong: true,
        });
        self
    }

    /// The text without its emphasis: for a screen reader and for the tests.
    pub fn plain(&self) -> String {
        self.spans.iter().map(|span| span.text.as_str()).collect()
    }
}

/// One line of a comparison between objects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValueRow {
    /// The object: `All docks`, `main_dock`.
    pub label: String,
    pub value: String,
    /// The value in effect at the level the page writes: the view draws that line in full.
    pub current: bool,
}

/// What a block shows of the values in play.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockValues {
    /// Nothing to compare.
    None,
    /// The objects side by side: a light table, the current level in full.
    Table(Vec<ValueRow>),
    /// A chronological change, one line: `was → now`.
    Change { was: String, now: String },
}

/// The icon of an action: what takes a value back, what leads elsewhere, what hands a value up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionIcon {
    Undo,
    External,
    Link,
    Up,
    /// `Turn on for Battery`: the one action that switches something on.
    On,
}

/// Where a setting lives, for an action that opens it: the page, the part of the page and the key.
/// What the view needs to bring the row to the screen and to put its window on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingPlace {
    /// The page: the Theme (`Root`), `Popups`, `All modules`.
    pub object: Object,
    /// The part of that page that holds the setting: its node (`shell.background`), when it has one.
    pub part: Option<String>,
    /// The registry key (`shell.background.tint`).
    pub key: String,
    /// The setting as the screen names it: `Shared background`.
    pub label: String,
}

/// What an action does. The view carries it out: the model only says which.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockAct {
    /// An action of the mark of the row ([`MarkAct`]). `UseParent` is `Reset to <parent>`; on an
    /// Effect or a Launcher row it is the reset the row already has.
    Mark(MarkAct),
    /// An action of `Why this value` ([`WhyAction`]).
    Why(WhyAction),
    /// `Undo`: this row goes back to its saved value, whichever gesture came last.
    RestoreSaved,
    /// `Open Shared background`: the page, the part and the row of the setting the value follows.
    OpenSetting(SettingPlace),
    /// `Make Panel use this value`: the popup removes the keys it writes and follows its parent.
    MakeLevelUse { reach: Reach, keys: Vec<String> },
    /// `Open in Panel`: the page enters that level, on the row.
    OpenLevel { reach: Reach, key: String },
    /// `Reset to 40 px` on a line of the stack of `All settings`: that source wins.
    ResetTo(Source),
}

/// A link of a block: a verb, with the object's name in bold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockAction {
    pub label: Text,
    pub icon: ActionIcon,
    pub act: BlockAct,
    /// What the action changes besides the row, in one sentence under it.
    pub consequence: Option<String>,
}

impl BlockAction {
    fn new(label: Text, icon: ActionIcon, act: BlockAct) -> Self {
        Self {
            label,
            icon,
            act,
            consequence: None,
        }
    }
}

/// One subject of the window: its sentence, its values, its actions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    /// The state this block explains; `None` for a block that only says where the value comes from.
    pub state: Option<RowState>,
    pub says: Text,
    pub values: BlockValues,
    pub actions: Vec<BlockAction>,
}

impl Block {
    /// The block as plain words, for a screen reader and for the tests.
    pub fn plain(&self) -> String {
        let mut text = self.says.plain();
        match &self.values {
            BlockValues::None => {}
            BlockValues::Table(rows) => {
                for row in rows {
                    text.push_str(&format!(" {}: {}.", row.label, row.value));
                }
            }
            BlockValues::Change { was, now } => text.push_str(&format!(" {was} → {now}.")),
        }
        text
    }
}

/// The window of a row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowWindow {
    /// `Visibility`.
    pub name: String,
    /// Where the row is: `main_dock › Options`.
    pub crumb: String,
    /// What the setting is, from the registry or the option's help.
    pub description: Option<String>,
    /// The sentence of a setting with no live preview: no sign for it.
    pub note: Option<String>,
    /// The blocks, the strongest state first, the blocks with no state last.
    pub blocks: Vec<Block>,
}

/// A number with its unit, written as the slider of the row writes it: the decimals of its step and
/// bounds, a space, then the unit (`8 %`, `1.60`, `2.0`). Anything else is left as it is.
fn as_control(registry: &crate::registry::Registry, id: &str, text: &str) -> String {
    let Some(param) = registry.param(id) else {
        return text.to_owned();
    };
    if !matches!(
        param.kind.as_str(),
        "length" | "number" | "integer" | "percent" | "duration"
    ) {
        return text.to_owned();
    }
    let split = text
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let Ok(value) = number.parse::<f64>() else {
        return text.to_owned();
    };
    let unit = unit.trim();
    // A fraction (an opacity) is shown as a percentage: its step and bounds scale with it.
    let scale = if unit == "%" && param.max.is_some_and(|max| max <= 1.) {
        100.
    } else {
        1.
    };
    let decimals = [
        param.step.unwrap_or(1.) * scale,
        param.min.unwrap_or(0.) * scale,
        value,
    ]
    .iter()
    .map(|value| {
        let text = format!("{value:.4}");
        text.trim_end_matches('0')
            .trim_end_matches('.')
            .split_once('.')
            .map_or(0, |(_, decimals)| decimals.len())
    })
    .max()
    .unwrap_or(0)
    .min(4);
    if unit.is_empty() {
        format!("{value:.decimals$}")
    } else {
        format!("{value:.decimals$} {unit}")
    }
}

impl RowWindow {
    /// Passes every value the blocks show (a table, a change) through `f`.
    pub fn map_values(&mut self, f: impl Fn(&str) -> String) {
        for block in &mut self.blocks {
            match &mut block.values {
                BlockValues::None => {}
                BlockValues::Table(rows) => {
                    for row in rows {
                        row.value = f(&row.value);
                    }
                }
                BlockValues::Change { was, now } => {
                    *was = f(was);
                    *now = f(now);
                }
            }
        }
    }

    /// The window, its blocks sorted by the strength of their state (stable: the blocks of one
    /// state keep their order).
    pub fn new(
        name: impl Into<String>,
        crumb: impl Into<String>,
        description: Option<String>,
        note: Option<String>,
        mut blocks: Vec<Block>,
    ) -> Self {
        blocks.sort_by_key(|block| block.state.map_or(usize::MAX, |state| state as usize));
        Self {
            name: name.into(),
            crumb: crumb.into(),
            description,
            note,
            blocks,
        }
    }

    /// The one sign the row wears: the state of the first block that has one.
    pub fn sign(&self) -> Option<RowState> {
        self.blocks.iter().find_map(|block| block.state)
    }

    /// What a screen reader says of the row: `Visibility: Has its own value`.
    pub fn label(&self) -> String {
        match self.sign() {
            Some(state) => format!("{}: {}", self.name, state.label()),
            None => self.name.clone(),
        }
    }

    /// The whole window as words, for the tests.
    pub fn plain(&self) -> String {
        self.blocks
            .iter()
            .map(Block::plain)
            .collect::<Vec<_>>()
            .join("\n")
    }
}

// -- The pieces -------------------------------------------------------------------------------

/// `all docks` → `All docks`, `the Theme` → `Theme`: how a parent is named in a table.
fn parent_label(parent: &str) -> String {
    let bare = parent.strip_prefix("the ").unwrap_or(parent);
    let mut chars = bare.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// `the accent` as a label of a table: its first letter in capital, as the other names are.
fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

fn row(label: impl Into<String>, value: impl Into<String>, current: bool) -> ValueRow {
    ValueRow {
        label: label.into(),
        value: value.into(),
        current,
    }
}

/// The layers of a setting at a place, as the last block of the window of `All settings`: a light
/// table, the line that wins in full, and under it what takes each source's value back. It is the
/// only block that says what the other blocks do not: every source and what it writes.
pub fn stack_block(stack: &WhyStack) -> Block {
    let mut actions = Vec::new();
    let rows = stack
        .lines
        .iter()
        .map(|line| {
            let mut value = line
                .value
                .as_ref()
                .map_or_else(|| all_settings::NOT_SET.to_owned(), |v| v.text.clone());
            if line.off {
                value = format!("{value} ({})", all_settings::OFF.to_lowercase());
            }
            if let Some(reset) = &line.reset {
                actions.push(BlockAction::new(
                    Text::new().text(reset.clone()),
                    ActionIcon::Undo,
                    BlockAct::ResetTo(line.source.clone()),
                ));
            }
            ValueRow {
                label: line.label.clone(),
                value,
                current: line.used,
            }
        })
        .collect();
    Block {
        state: None,
        says: Text::new().text(all_settings::WHY_TITLE),
        values: BlockValues::Table(rows),
        actions,
    }
}

/// The window of a setting that no row of a page stands for: its name, where it is read, its
/// description, and the stack.
pub fn stack_window(stack: &WhyStack) -> RowWindow {
    RowWindow::new(
        stack.setting.clone(),
        stack.place.clone(),
        stack.help.clone(),
        None,
        vec![stack_block(stack)],
    )
}

/// The window of a row in `All settings`: its own blocks, then the stack. A first block that says
/// nothing the stack does not (no action, and every line of its table is a line of the stack:
/// `Uses the value of all docks` over `All docks 60 px`) is dropped: the stack says it once.
pub fn with_stack(mut window: RowWindow, stack: &WhyStack) -> RowWindow {
    let said_by_the_stack = |block: &Block| {
        let BlockValues::Table(rows) = &block.values else {
            return false;
        };
        block.actions.is_empty()
            && block.state.is_none()
            && !rows.is_empty()
            && rows.iter().all(|row| {
                stack.lines.iter().any(|line| {
                    line.label == row.label
                        && line
                            .value
                            .as_ref()
                            .is_some_and(|value| value.text == row.value)
                })
            })
    };
    if window.blocks.first().is_some_and(said_by_the_stack) {
        window.blocks.remove(0);
    }
    window.blocks.push(stack_block(stack));
    window
}

/// `Use the value of <parent>`.
fn reset_action(parent: &str, act: BlockAct) -> BlockAction {
    let label = use_value_of(parent);
    let text = match label.strip_suffix(parent) {
        Some(head) => Text::new().text(head).name(parent),
        None => Text::new().text(label),
    };
    BlockAction::new(text, ActionIcon::Undo, act)
}

/// `Make <place> use this value`.
fn make_use_action(place: &str, icon: ActionIcon, act: BlockAct) -> BlockAction {
    BlockAction::new(
        Text::new()
            .text("Make ")
            .name(place)
            .text(" use this value"),
        icon,
        act,
    )
}

/// `Open in <holder>`.
fn open_in_action(holder: &str, act: BlockAct) -> BlockAction {
    BlockAction::new(
        Text::new().text("Open in ").name(holder),
        ActionIcon::External,
        act,
    )
}

/// `Undo`: this row goes back to its saved value.
fn undo_action() -> BlockAction {
    BlockAction::new(
        Text::new().text("Undo"),
        ActionIcon::Undo,
        BlockAct::RestoreSaved,
    )
}

/// The block of a change not saved yet: `Changed since the last save.`, `was → now`, `Undo`.
/// `was` and `now` are `None` for a row of several settings that has no single reading.
pub fn unsaved_block(was: Option<&str>, now: Option<&str>) -> Block {
    Block {
        state: Some(RowState::Unsaved),
        says: Text::new().text("Changed since the last save."),
        values: match (was, now) {
            (Some(was), Some(now)) => BlockValues::Change {
                was: was.to_owned(),
                now: now.to_owned(),
            },
            _ => BlockValues::None,
        },
        actions: vec![undo_action()],
    }
}

/// The block of a value set here: `<me> has its own value for this setting.` and the comparison
/// with the parent. `actions` is what it offers (`Reset to <parent>`, `Make <place> use this
/// value`): none for a value that exists only because of the change not saved yet (rule 3).
pub fn own_block(
    me: &str,
    parent: &str,
    parent_value: Option<&str>,
    my_value: Option<&str>,
    actions: Vec<BlockAction>,
) -> Block {
    own_block_saying(
        Text::new()
            .name(me)
            .text(" has its own value for this setting."),
        me,
        parent,
        parent_value,
        my_value,
        actions,
    )
}

fn own_block_saying(
    says: Text,
    me: &str,
    parent: &str,
    parent_value: Option<&str>,
    my_value: Option<&str>,
    actions: Vec<BlockAction>,
) -> Block {
    let values = match (parent_value, my_value) {
        (Some(parent_value), Some(my_value)) => BlockValues::Table(vec![
            row(parent_label(parent), parent_value, false),
            row(me, my_value, true),
        ]),
        _ => BlockValues::None,
    };
    Block {
        state: Some(RowState::Own),
        says,
        values,
        actions,
    }
}

/// The block of one holder that keeps a different value: `<holder> has its own value for this
/// setting. A change here does not reach it.`, the two values, `Make <holder> use this value` and
/// `Open in <holder>`. `make` is `None` when nothing is written there to take out.
pub fn kept_block(
    level: &str,
    level_value: Option<&str>,
    holder: &str,
    value: &str,
    make: Option<BlockAct>,
    open: BlockAct,
) -> Block {
    let values = match (level_value, value.is_empty()) {
        (Some(level_value), false) => BlockValues::Table(vec![
            row(level, level_value, true),
            row(holder, value, false),
        ]),
        _ => BlockValues::None,
    };
    let mut actions = Vec::new();
    if let Some(make) = make {
        actions.push(make_use_action(holder, ActionIcon::Undo, make));
    }
    actions.push(open_in_action(holder, open));
    Block {
        state: Some(RowState::Kept),
        says: Text::new()
            .name(holder)
            .text(" has its own value for this setting. A change here does not reach it."),
        values,
        actions,
    }
}

/// The block of a value that follows another setting: `Follows <source>.`, or `Partly follows
/// <source>.` for a row of several settings, some set here. `place` is the source's, for `Open
/// <source>`.
pub fn linked_block(
    source: &str,
    partly: bool,
    value: Option<&str>,
    place: Option<SettingPlace>,
) -> Block {
    let says = Text::new()
        .text(if partly {
            "Partly follows "
        } else {
            "Follows "
        })
        .name(source)
        .text(".");
    let values = match value.filter(|_| !partly) {
        Some(value) => BlockValues::Table(vec![row(source, value, true)]),
        None => BlockValues::None,
    };
    let actions = place
        .map(|place| {
            BlockAction::new(
                Text::new().text("Open ").name(source),
                ActionIcon::External,
                BlockAct::OpenSetting(place),
            )
        })
        .into_iter()
        .collect();
    Block {
        state: Some(RowState::Linked),
        says,
        values,
        actions,
    }
}

/// The block of a row of the Effects or the Launcher that you changed from what gloof ships: `You
/// changed this from what gloof ships.`, `Reset to what gloof ships`.
pub fn shipped_own_block(shipped: &str, value: &str, reset: BlockAct, with_reset: bool) -> Block {
    Block {
        state: Some(RowState::Own),
        says: Text::new().text("You changed this from what gloof ships."),
        values: BlockValues::Table(vec![
            row("gloof ships", shipped, false),
            row("You", value, true),
        ]),
        actions: with_reset
            .then(|| {
                BlockAction::new(
                    Text::new().text("Reset to what gloof ships"),
                    ActionIcon::Undo,
                    reset,
                )
            })
            .into_iter()
            .collect(),
    }
}

/// The block with no state that says where the value comes from.
fn origin_block(says: Text, rows: Vec<ValueRow>, actions: Vec<BlockAction>) -> Block {
    Block {
        state: None,
        says,
        values: if rows.is_empty() {
            BlockValues::None
        } else {
            BlockValues::Table(rows)
        },
        actions,
    }
}

/// The note of a setting with no live preview (rule 10), or `None`: no sign for it. `at_save` is
/// [`Field::applies_at_save`]: a live setting that waits for the Save all the same (the name, the
/// presence and the screen of a Bar or a Dock).
pub fn no_live_preview_note(cost: Cost, at_save: bool) -> Option<String> {
    match cost {
        Cost::Restart => {
            Some("No live preview: the shell restarts to apply it once you save.".to_owned())
        }
        Cost::Live if at_save => Some(
            "No live preview: your Bars and Docks reload for a moment when you save.".to_owned(),
        ),
        Cost::Live | Cost::Immediate => None,
    }
}

/// The note of the configuration row `field`, read from the row itself and from nothing a caller
/// holds: the registry says whether its parameter is applied live ([`Field::live`]), and
/// [`Field::applies_at_save`] whether a live one waits for the Save all the same.
pub fn field_preview_note(field: &Field) -> Option<String> {
    let cost = if field.live {
        Cost::Live
    } else {
        Cost::Restart
    };
    no_live_preview_note(cost, field.applies_at_save())
}

// -- The parts ----------------------------------------------------------------------------------

/// The setting a value follows, for the block `Follows <source>.`
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkFact {
    /// `Shared background`.
    pub source: String,
    /// The source's value, when the row is one setting that follows it whole.
    pub value: Option<String>,
    pub place: Option<SettingPlace>,
}

/// The change not saved yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnsavedFact {
    /// The value at the last save, `None` for a row with no single reading.
    pub was: Option<String>,
    pub now: Option<String>,
    /// The value set here exists only because of this change: the row followed its parent when it
    /// was saved. Its `Own` block then keeps no action (rule 3).
    pub born_own: bool,
}

/// A popup (or a level) under the one the page writes that keeps a different value (rule 7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LevelKeeper {
    /// `Panel`.
    pub label: String,
    pub value: String,
    pub reach: Reach,
    /// The key it holds at its level, when written: `Make Panel use this value` removes it.
    pub key: String,
    pub written: bool,
}

/// `Why this value` as the window reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WhyFact {
    pub why: Why,
    /// What the row would be worth following its parent again (a value kept by a level).
    pub parent_value: Option<String>,
    /// The popups that follow the parent and change with it when a level hands its value up.
    pub siblings: Vec<String>,
}

/// Everything a window is made of, before it is a window: what each ladder gathers
/// ([`SettingsModel::config_row_window`], [`SettingsModel::look_row_window`]) and what a caller
/// whose inputs live in the view builds by hand.
#[derive(Clone, Debug, Default)]
pub struct RowParts {
    pub name: String,
    pub crumb: String,
    pub description: Option<String>,
    pub note: Option<String>,
    /// The level the page writes, as a table names it: `All docks`, `main_dock`, `Theme`.
    pub level: String,
    /// The value in effect at that level, in words.
    pub value: Option<String>,
    /// The inheritance of the row: its own note and one note per holder that keeps its value.
    pub inherit: Option<InheritMark>,
    pub link: Option<LinkFact>,
    pub unsaved: Option<UnsavedFact>,
    pub why: Option<WhyFact>,
    /// Levels under this one that keep a different value (Popups).
    pub level_keepers: Vec<LevelKeeper>,
    /// Where the value comes from, for a row with nothing to signal and no `Why` (rule 9).
    pub origin: Option<(Text, Vec<ValueRow>)>,
}

impl RowWindow {
    /// The window of a row from its parts. See the module documentation for the rules.
    pub fn from_parts(parts: RowParts) -> Self {
        let RowParts {
            name,
            crumb,
            description,
            note,
            level,
            value,
            inherit,
            link,
            unsaved,
            why,
            level_keepers,
            origin,
        } = parts;
        let born_own = unsaved.as_ref().is_some_and(|unsaved| unsaved.born_own);
        let mut blocks: Vec<Block> = Vec::new();
        let notes = inherit.map(|mark| mark.notes).unwrap_or_default();
        for note in &notes {
            match &note.facts {
                NoteFacts::Own {
                    me,
                    parent,
                    parent_value,
                } => {
                    let actions = if born_own {
                        Vec::new()
                    } else {
                        note_actions(note, me, parent)
                    };
                    blocks.push(own_block(
                        me,
                        parent,
                        parent_value.as_deref(),
                        value.as_deref(),
                        actions,
                    ));
                }
                NoteFacts::Kept {
                    holder,
                    value: kept,
                } => {
                    let actions = note_actions(note, holder, "");
                    blocks.push(Block {
                        state: Some(RowState::Kept),
                        says: Text::new().name(holder.as_str()).text(
                            " has its own value for this setting. A change here does not reach it.",
                        ),
                        values: match (&value, kept.is_empty()) {
                            (Some(value), false) => BlockValues::Table(vec![
                                row(level.as_str(), value.as_str(), true),
                                row(holder.as_str(), kept.as_str(), false),
                            ]),
                            _ => BlockValues::None,
                        },
                        actions,
                    });
                }
                NoteFacts::None => {}
            }
        }
        let has_own = blocks
            .iter()
            .any(|block| block.state == Some(RowState::Own));
        // The popups that keep a different value, one block each.
        for keeper in &level_keepers {
            blocks.push(kept_block(
                &level,
                value.as_deref(),
                &keeper.label,
                &keeper.value,
                // Written there: the key goes. A default of its own: the link to the parent is
                // written.
                Some(BlockAct::MakeLevelUse {
                    reach: keeper.reach.clone(),
                    keys: vec![keeper.key.clone()],
                }),
                BlockAct::OpenLevel {
                    reach: keeper.reach.clone(),
                    key: keeper.key.clone(),
                },
            ));
        }
        if let Some(link) = &link {
            blocks.push(linked_block(
                &link.source,
                has_own,
                link.value.as_deref(),
                link.place.clone(),
            ));
        }
        let mut stateless: Option<Block> = None;
        if let Some(fact) = &why {
            merge_why(
                fact,
                &level,
                value.as_deref(),
                born_own,
                &mut blocks,
                &mut stateless,
            );
        }
        let stateful = blocks.iter().any(|block| block.state.is_some());
        if let Some(unsaved) = &unsaved {
            // What `Why` says without an action is the change itself when a change is the news.
            if stateless
                .as_ref()
                .is_some_and(|block| block.actions.is_empty())
            {
                stateless = None;
            }
            blocks.push(unsaved_block(
                unsaved.was.as_deref(),
                unsaved.now.as_deref(),
            ));
        }
        match stateless {
            Some(block) => blocks.push(block),
            None if !stateful && unsaved.is_none() => {
                if let Some((says, rows)) = origin {
                    blocks.push(origin_block(says, rows, Vec::new()));
                }
            }
            None => {}
        }
        Self::new(name, crumb, description, note, blocks)
    }
}

/// The strongest state the notes of a mark say.
fn mark_sign(mark: Option<&InheritMark>) -> Option<RowState> {
    mark?
        .notes
        .iter()
        .filter_map(|note| match note.facts {
            NoteFacts::Own { .. } => Some(RowState::Own),
            NoteFacts::Kept { .. } => Some(RowState::Kept),
            NoteFacts::None => None,
        })
        .min()
}

/// The actions of a note of the mark, as the block offers them. `holder` is the object the note is
/// about, named in bold in each label.
fn note_actions(note: &MarkNote, holder: &str, parent: &str) -> Vec<BlockAction> {
    note.actions
        .iter()
        .map(|action| mark_action(action, holder, parent))
        .collect()
}

fn mark_action(action: &MarkAction, holder: &str, parent: &str) -> BlockAction {
    let act = BlockAct::Mark(action.act.clone());
    match &action.act {
        MarkAct::UseParent => reset_action(parent, act),
        MarkAct::MakeUse(_)
        | MarkAct::MakeUseModule(_)
        | MarkAct::MakeUseLink(_)
        | MarkAct::MakePopupUse(_) => make_use_action(holder, ActionIcon::Undo, act),
        MarkAct::OpenIn(_)
        | MarkAct::OpenInModule(_)
        | MarkAct::OpenInLink(_)
        | MarkAct::OpenInAll(_)
        | MarkAct::OpenInPopup(_) => open_in_action(holder, act),
    }
}

/// What a `WhyAction` is in a window.
fn why_action(action: &WhyAction, own: Option<(&str, &[String])>) -> BlockAction {
    let act = BlockAct::Why(action.clone());
    match action {
        // One wording for every return to what is inherited.
        WhyAction::FollowAccent | WhyAction::FollowAccentAgain { .. } => BlockAction::new(
            Text::new().text(USE_VALUE_OF).name("the accent"),
            ActionIcon::Link,
            act,
        ),
        WhyAction::FollowAgain { source } => BlockAction::new(
            Text::new().text(USE_VALUE_OF).name(source),
            ActionIcon::Link,
            act,
        ),
        WhyAction::MatchAccent => BlockAction::new(
            Text::new().text("Match ").name("the accent").text(" again"),
            ActionIcon::Link,
            act,
        ),
        WhyAction::UseDefault => BlockAction::new(
            Text::new().text(USE_VALUE_OF).name(GLOOF_DEFAULT),
            ActionIcon::Undo,
            act,
        ),
        WhyAction::EditLayer { name, .. } => BlockAction::new(
            Text::new().text("Edit ").name(name),
            ActionIcon::External,
            act,
        ),
        WhyAction::TurnOn { name, .. } => BlockAction::new(
            Text::new().text("Turn on for ").name(name),
            ActionIcon::On,
            act,
        ),
        WhyAction::FollowLevel { parent } => reset_action(parent, act),
        WhyAction::MoveTo { place, .. } | WhyAction::MoveToParent { place } => {
            let mut action = make_use_action(place, ActionIcon::Up, act);
            action.consequence = own.map(|(me, siblings)| hands_up(me, place, siblings));
            action
        }
        WhyAction::ResetToTheme { .. } => BlockAction::new(
            Text::new().text(crate::theme_editor::look::RESET_TO_THE_THEME),
            ActionIcon::Undo,
            act,
        ),
    }
}

/// What handing a value up to `place` changes besides the row: `Flyout follows All popups again.
/// Panel and Overlay, which follow it, change too.` The siblings are named when the model knows
/// them.
fn hands_up(me: &str, place: &str, siblings: &[String]) -> String {
    let head = format!("{me} follows {place} again.");
    match siblings {
        [] => format!("{head} Everything else that follows {place} changes too."),
        [one] => format!("{head} {one}, which follows it, changes too."),
        [head_names @ .., last] => format!(
            "{head} {} and {last}, which follow it, change too.",
            head_names.join(", ")
        ),
    }
}

/// The lines of the chain of `Why` as a comparison: the first is the value in effect, and a value
/// the copy wrote is `You`. A line whose value is the name of another setting, followed by a
/// `which is` line, is one row: `[that setting, its value]`.
fn chain_rows(why: &Why, by_you: bool) -> Vec<ValueRow> {
    let mut rows: Vec<ValueRow> = Vec::new();
    for (at, line) in why.chain.iter().enumerate() {
        if line.label == "which is"
            && let Some(last) = rows.last_mut()
            && at > 0
            && last.label == "Default"
        {
            last.label = std::mem::take(&mut last.value);
            last.value = line.value.clone();
            continue;
        }
        let label = match line.label.strip_prefix("Set by ") {
            Some(_) if by_you => "You".to_owned(),
            Some(name) => name.to_owned(),
            None => line.label.clone(),
        };
        rows.push(row(label, line.value.as_str(), at == 0));
    }
    rows
}

/// The sentence of an answer of `Why` that begins with an object's name: the name is strong.
fn answer_text(answer: &str, name: &str) -> Text {
    match answer.strip_prefix(name) {
        Some(rest) => Text::new().name(name).text(rest),
        None => Text::new().text(answer),
    }
}

/// Lets the answer of `Why` land in the blocks the marks gave, or in a block of its own.
fn merge_why(
    fact: &WhyFact,
    level: &str,
    value: Option<&str>,
    born_own: bool,
    blocks: &mut Vec<Block>,
    stateless: &mut Option<Block>,
) {
    let why = &fact.why;
    let own_exists = blocks
        .iter()
        .any(|block| block.state == Some(RowState::Own));
    let (me, parent) = match &why.case {
        WhyCase::Level { name, parent } => (Some(name.as_str()), Some(parent.as_str())),
        _ => (None, None),
    };
    let own_ctx = |me: &str| (me.to_owned(), fact.siblings.clone());
    // The actions of `Why`, each with the sentence of what it changes where it hands a value up.
    let actions_of = |skip: &dyn Fn(&WhyAction) -> bool, me: Option<&str>| -> Vec<BlockAction> {
        let ctx = me.map(own_ctx);
        why.actions
            .iter()
            .filter(|action| !skip(action))
            .map(|action| {
                why_action(
                    action,
                    ctx.as_ref()
                        .map(|(me, siblings)| (me.as_str(), siblings.as_slice())),
                )
            })
            .collect()
    };
    match &why.case {
        WhyCase::Level { .. } => {
            let me = me.unwrap_or(level);
            let parent = parent.unwrap_or_default();
            // `Reset to <parent>` is already the mark's when the mark gave the block.
            let skip = |action: &WhyAction| {
                (own_exists && matches!(action, WhyAction::FollowLevel { .. })) || born_own
            };
            let actions = actions_of(&skip, Some(me));
            if let Some(block) = blocks
                .iter_mut()
                .find(|block| block.state == Some(RowState::Own))
            {
                block.actions.extend(actions);
            } else {
                blocks.push(own_block_saying(
                    answer_text(&why.answer, me),
                    me,
                    parent,
                    fact.parent_value.as_deref(),
                    value,
                    actions,
                ));
            }
        }
        WhyCase::Leaves { source, by_you } if !own_exists => {
            let _ = source;
            blocks.push(Block {
                state: Some(RowState::Unlinked),
                says: why_unlinked_text(why, source),
                values: BlockValues::Table(chain_rows(why, *by_you)),
                // Left its link only because of the change: `Undo` of the Unsaved block is the
                // way back (rule 3).
                actions: actions_of(&|_| born_own, None),
            });
        }
        WhyCase::AccentLeaves if !own_exists => {
            blocks.push(Block {
                state: Some(RowState::Unlinked),
                says: Text::new().text(why.answer.clone()),
                values: BlockValues::Table(chain_rows(why, true)),
                actions: actions_of(&|_| born_own, None),
            });
        }
        WhyCase::Leaves { .. } | WhyCase::AccentLeaves => {
            // The value is set here: the block of the dot names what it would follow.
            let actions = actions_of(&|_| born_own, None);
            if let Some(block) = blocks
                .iter_mut()
                .find(|block| block.state == Some(RowState::Own))
            {
                block.actions.extend(actions);
            }
        }
        WhyCase::Follows { source } => {
            let actions = actions_of(&|_| false, None);
            if let Some(block) = blocks
                .iter_mut()
                .find(|block| block.state == Some(RowState::Linked))
            {
                block.actions.extend(actions);
            } else {
                *stateless = Some(origin_block(
                    Text::new().text(why.answer.clone()),
                    value
                        .map(|value| vec![row(capitalized(source), value, true)])
                        .unwrap_or_default(),
                    actions,
                ));
            }
        }
        WhyCase::AtDefault => {
            *stateless = Some(origin_block(
                Text::new().text(why.answer.clone()),
                value
                    .map(|value| vec![row("Default", value, true)])
                    .unwrap_or_default(),
                actions_of(&|_| false, None),
            ));
        }
        WhyCase::Layer { .. } | WhyCase::AccentFollows => {
            *stateless = Some(origin_block(
                Text::new().text(why.answer.clone()),
                chain_rows(why, false),
                actions_of(&|_| false, None),
            ));
        }
        WhyCase::Set { by_you } => {
            *stateless = Some(origin_block(
                Text::new().text(why.answer.clone()),
                chain_rows(why, *by_you),
                actions_of(&|_| false, None),
            ));
        }
        WhyCase::Off => {
            *stateless = Some(origin_block(
                Text::new().text(why.answer.clone()),
                Vec::new(),
                actions_of(&|_| false, None),
            ));
        }
    }
}

/// `Doesn't follow Accent.`, the source's name in bold.
fn why_unlinked_text(_why: &Why, source: &str) -> Text {
    Text::new().text("Doesn't follow ").name(source).text(".")
}

// -- The Effects and the Launcher ----------------------------------------------------------------

/// A row of an Effect (`Duration` of a Dock entrance), whose inputs live in the view.
#[derive(Clone, Debug)]
pub struct EffectRowParts {
    pub name: String,
    pub crumb: String,
    pub description: Option<String>,
    /// The surface that holds its own value (`main_dock`); `None` for the level of the Effect itself.
    pub surface: Option<String>,
    /// The Effect as the screen names it (`Dock entrance`).
    pub effect: String,
    /// The value in effect, in words.
    pub value: String,
    /// What the row is worth without a value of its own: the Effect's for a surface, what gloof
    /// ships for the Effect itself.
    pub parent_value: String,
    /// The surface (or the Effect) holds a value that differs from its parent's.
    pub explicit: bool,
    /// `(was, now)` when the value changed since the last save.
    pub unsaved: Option<(String, String)>,
    /// The value set here exists only because of the change not saved yet (rule 3).
    pub born_own: bool,
}

/// The window of a row of an Effect: `Reset to the Effect` at a surface, `Reset to what gloof
/// ships` at the Effect itself, `Undo` for a change not saved yet.
pub fn effect_row_window(parts: EffectRowParts) -> RowWindow {
    let mut blocks = Vec::new();
    if parts.explicit {
        let act = BlockAct::Mark(MarkAct::UseParent);
        match &parts.surface {
            Some(surface) => blocks.push(own_block(
                surface,
                "the Effect",
                Some(&parts.parent_value),
                Some(&parts.value),
                if parts.born_own {
                    Vec::new()
                } else {
                    vec![reset_action("the Effect", act)]
                },
            )),
            None => {
                blocks.push(shipped_own_block(
                    &parts.parent_value,
                    &parts.value,
                    act,
                    !parts.born_own,
                ));
            }
        }
        // The table of a surface names the Effect, not "The Effect", and the level of the page, as
        // its fixed line says it: `Only main-dock`.
        if let (Some(Block { values, .. }), Some(surface)) = (blocks.last_mut(), &parts.surface)
            && let BlockValues::Table(rows) = values
        {
            if let Some(first) = rows.first_mut() {
                first.label = parts.effect.clone();
            }
            if let Some(last) = rows.last_mut() {
                last.label = format!("Only {surface}");
            }
        }
    }
    if let Some((was, now)) = &parts.unsaved {
        blocks.push(unsaved_block(Some(was), Some(now)));
    }
    RowWindow::new(parts.name, parts.crumb, parts.description, None, blocks)
}

/// The facts of the line of an Effect on the page of an object (the section `Effects` of a Dock, a
/// Bar or the popups): what an instance keeps of its own for the Effect.
#[derive(Clone, Debug)]
pub struct EffectLineParts {
    /// The Effect as the screen names it (`Dock app response`).
    pub name: String,
    /// The page: `main-dock › Effects`.
    pub crumb: String,
    pub description: Option<String>,
    /// On the page of an instance that keeps settings of its own for the Effect: the instance and
    /// the level it no longer follows (`all docks`).
    pub own: Option<(String, String)>,
    /// On the page of all of a kind or of the popups: the instances that keep settings of their own.
    pub keepers: Vec<crate::inherit_mark::Holder>,
    /// On the page of a kind of popup set apart from the others: the kind, and whether the Effect
    /// plays there.
    pub popup_own: Option<(PresentationKind, bool)>,
    /// On the page of all the popups: the kinds set apart from the others, and whether the Effect
    /// plays there.
    pub popup_keepers: Vec<(PresentationKind, bool)>,
}

/// `Flyouts`, `Panels`, `Overlays`.
fn popups_word(kind: PresentationKind) -> String {
    let name = kind.name();
    let mut chars = name.chars();
    let first: String = chars
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default();
    format!("{first}{}s", chars.as_str())
}

/// `off` or `on`, for the sentence of a kind of popup set apart.
fn plays_word(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// The window of the line of an Effect: the line is a row like the others. An
/// instance that keeps settings of its own says so with `Reset to <level>`; a page of all of them
/// lists each instance that does, with `Make <it> use these settings` and `Open in <it>`.
pub fn effect_line_window(parts: EffectLineParts) -> RowWindow {
    let mut blocks = Vec::new();
    if let Some((me, level)) = &parts.own {
        blocks.push(Block {
            state: Some(RowState::Own),
            says: Text::new()
                .name(me.as_str())
                .text(" has its own settings for this Effect."),
            values: BlockValues::None,
            actions: vec![reset_action(level, BlockAct::Mark(MarkAct::UseParent))],
        });
    }
    for holder in &parts.keepers {
        blocks.push(Block {
            state: Some(RowState::Kept),
            says: Text::new()
                .name(holder.name.as_str())
                .text(" has its own settings for this Effect. A change here does not reach it."),
            values: BlockValues::None,
            actions: vec![
                BlockAction::new(
                    Text::new()
                        .text("Make ")
                        .name(holder.name.as_str())
                        .text(" use these settings"),
                    ActionIcon::Undo,
                    BlockAct::Mark(MarkAct::MakeUse(holder.clone())),
                ),
                open_in_action(
                    &holder.name,
                    BlockAct::Mark(MarkAct::OpenIn(holder.clone())),
                ),
            ],
        });
    }
    if let Some((kind, on)) = parts.popup_own {
        blocks.push(Block {
            state: Some(RowState::Own),
            says: Text::new().name(popups_word(kind).as_str()).text(format!(
                " do not follow the other popups: this Effect is {} here.",
                plays_word(on)
            )),
            values: BlockValues::None,
            actions: vec![reset_action(
                "all popups",
                BlockAct::Mark(MarkAct::UseParent),
            )],
        });
    }
    for (kind, on) in &parts.popup_keepers {
        let word = popups_word(*kind);
        blocks.push(Block {
            state: Some(RowState::Kept),
            says: Text::new().name(word.as_str()).text(format!(
                " do not follow the other popups: this Effect is {} there.",
                plays_word(*on)
            )),
            values: BlockValues::None,
            actions: vec![
                BlockAction::new(
                    Text::new()
                        .text("Make ")
                        .name(word.as_str())
                        .text(" follow the other popups"),
                    ActionIcon::Undo,
                    BlockAct::Mark(MarkAct::MakePopupUse(*kind)),
                ),
                open_in_action(&word, BlockAct::Mark(MarkAct::OpenInPopup(*kind))),
            ],
        });
    }
    RowWindow::new(parts.name, parts.crumb, parts.description, None, blocks)
}

// -- The ladders ----------------------------------------------------------------------------------

/// The value at the saved state and the one set now, in words, for a row of the configuration.
fn config_display(field: &Field, value: Option<&Value>) -> Option<String> {
    value.map(|value| field.display(value))
}

impl SettingsModel {
    /// The window of the configuration row `field` at the place `target` (a Bar or a Dock, all of a
    /// kind, a module): the mark of its inheritance, its change not saved yet, and where its value
    /// comes from. One call per row; `keepers` is read once per page ([`Self::config_keepers`]).
    /// `crumb` is the page's (`main_dock › Options`) and `cost` the row's ([`crate::options::PlanField`]).
    ///
    /// `Undo` here is [`Self::restore_saved_option`].
    pub fn config_row_window(
        &self,
        target: &Target,
        field: &Field,
        keepers: &ConfigKeepers,
        crumb: impl Into<String>,
    ) -> RowWindow {
        let level = self.config_level_name(target);
        let value = config_display(field, field.effective());
        let saved = self.saved_option(target, &field.key);
        let inherit = self.config_mark(target, field, keepers);
        let own = inherit
            .as_ref()
            .is_some_and(|mark| mark.kind == MarkKind::Own);
        let unsaved = match (&field.explicit, &saved) {
            (Some(now), Some(then)) if loosely_equal(now, then) => None,
            (None, None) => None,
            _ => Some(UnsavedFact {
                was: config_display(field, saved.as_ref().or(field.inherited.as_ref())),
                now: value.clone(),
                born_own: own && saved.is_none(),
            }),
        }
        // Back to the saved value by another road (the key gone, the saved value written as it
        // follows): nothing is left to save, and nothing to say.
        .filter(|fact| fact.was != fact.now);
        let parent = match target {
            Target::Instance(kind, _) | Target::Occurrence { kind, .. } => {
                Some(kind.all_words().to_lowercase())
            }
            _ => None,
        };
        let origin = field.inherits.then_some(()).and(parent).map(|parent| {
            let says = Text::new()
                .text("Uses the value of ")
                .name(parent.as_str())
                .text(".");
            let rows = value
                .as_deref()
                .map(|value| vec![row(parent_label(&parent), value, true)])
                .unwrap_or_default();
            (says, rows)
        });
        RowWindow::from_parts(RowParts {
            name: crate::object_page::page_label(&field.label),
            crumb: crumb.into(),
            description: field.description.clone(),
            note: field_preview_note(field),
            level,
            value,
            inherit,
            link: None,
            unsaved,
            why: None,
            level_keepers: Vec::new(),
            origin,
        })
    }

    /// The name of the place a configuration page writes, as a comparison names it.
    pub fn config_level_name(&self, target: &Target) -> String {
        match target {
            Target::Instance(kind, name) => self.object_title(*kind, name),
            Target::Occurrence { kind, name, .. } => {
                format!("This module in {}", self.object_title(*kind, name))
            }
            Target::TypeDefaults(kind) | Target::KindModuleDefaults { kind, .. } => {
                kind.all_words()
            }
            Target::ModuleDefaults(module_type) => self.every_module(module_type),
        }
    }

    /// Writes the saved value of the configuration row `key` at `target` back into the draft:
    /// `Undo` of the row, whichever gesture came last (rule 4). The saved value is the override the
    /// last save holds, or none: the row then follows its parent again.
    pub fn restore_saved_option(&mut self, target: &Target, key: &str) {
        let saved = self.saved_option(target, key);
        self.write_option(target, key, saved);
    }

    /// Writes the saved value of the Theme keys `keys` back into the draft the page of `selection`
    /// writes (the Theme, or the layer of the object): `Undo` of a Theme row, whichever gesture
    /// came last (rule 4). A key the last save did not hold is removed. `true` when something
    /// changed.
    pub fn restore_saved_look(&mut self, selection: &Selection, keys: &[String]) -> bool {
        let doc = self.look_page_doc(selection);
        let saved = match &doc {
            crate::theme_editor::look::DocKey::Theme => self.theme().baseline_values().clone(),
            crate::theme_editor::look::DocKey::Layer(id) => self.layer_saved_values(id).clone(),
        };
        let mut next = self.look_draft(&doc).clone();
        let mut changed = false;
        for key in keys {
            let was = saved.get(key);
            if next.get(key) == was {
                continue;
            }
            match was {
                Some(was) => next.insert(key.clone(), was.clone()),
                None => next.remove(key),
            };
            changed = true;
        }
        if changed {
            self.set_look_draft(&doc, next);
        }
        changed
    }

    /// The last save of the page of `selection` (the Theme, or the layer of the object) holds one
    /// of the Theme keys `keys`: a value of its own that a change did not just create.
    pub fn look_keys_saved(&self, selection: &Selection, keys: &[String]) -> bool {
        let saved = match self.look_page_doc(selection) {
            crate::theme_editor::look::DocKey::Theme => self.theme().baseline_values(),
            crate::theme_editor::look::DocKey::Layer(id) => self.layer_saved_values(&id),
        };
        keys.iter().any(|key| saved.contains_key(key))
    }

    /// The window of the Launcher row `id` (`launcher.max-results`): `Reset to what gloof ships`
    /// when it differs, `Undo` for its change not saved yet. `Undo` is the row's saved value
    /// ([`Self::config_param_saved`]); the reset is `MarkAct::UseParent`.
    pub fn launcher_row_window(
        &self,
        id: &str,
        crumb: impl Into<String>,
    ) -> Result<RowWindow, ParamError> {
        let state = self.config_param_state(id)?;
        let param = self
            .registry()
            .param(id)
            .ok_or_else(|| ParamError::Unknown(id.to_owned()))?;
        let saved = self.config_param_saved(id)?;
        let description = param
            .description
            .as_deref()
            .map(user_facing_help)
            .filter(|text| !text.is_empty());
        // The values as the control shows them: `Flyout`, `640 px`.
        let words = |raw: &str| -> String {
            match param
                .value_labels
                .as_deref()
                .and_then(|labels| labels.iter().find(|(key, _)| key == raw))
            {
                Some((_, label)) => label.clone(),
                None => match (&param.unit, raw.parse::<f64>().is_ok()) {
                    (Some(unit), true) => format!("{raw} {unit}"),
                    _ => raw.to_owned(),
                },
            }
        };
        let shipped = words(&state.default);
        let now = words(&state.value);
        let was = saved.as_deref().map_or_else(|| shipped.clone(), &words);
        let mut blocks = Vec::new();
        if !state.is_default {
            blocks.push(shipped_own_block(
                &shipped,
                &now,
                BlockAct::Mark(MarkAct::UseParent),
                saved.is_some(),
            ));
        }
        // A change not saved is a value that differs from the saved one: a draft that goes back to
        // it, by whichever way, has none.
        if state.modified && was != now {
            blocks.push(unsaved_block(Some(&was), Some(&now)));
        }
        // Read from the registry, as a configuration row reads it: a parameter it does not
        // declare `live` asks for a restart, and the window says so.
        let cost = if param.live == Some(true) {
            Cost::Live
        } else {
            Cost::Restart
        };
        Ok(RowWindow::new(
            param.label.clone(),
            crumb,
            description,
            no_live_preview_note(cost, false),
            blocks,
        ))
    }

    /// The window of the Theme row `row` (its keys `keys`: [`crate::inherit_mark::row_keys`], or the
    /// members of a composed row) on the page of `selection`: the Theme, a Bar or a Dock, all of a
    /// kind, a placed module, or Popups. The mark of its inheritance, the link of its value, its
    /// change not saved yet and what `Why this value` says, in one call.
    ///
    /// `Undo` is [`Self::restore_saved_look`]. On Popups the levels under the one the page writes
    /// that keep another value are `Kept` blocks, and `Flyout instead` is not offered.
    pub fn look_row_window(
        &self,
        selection: &Selection,
        row: &RowModel,
        keys: &[String],
        crumb: impl Into<String>,
    ) -> RowWindow {
        let input = self.look_input_at(selection);
        let registry = self.registry();
        let inherit = self.theme_mark(selection, row, keys);
        let why = self.why_at(selection, &row.id).map(|why| WhyFact {
            parent_value: row
                .broken
                .as_ref()
                .filter(|link| link.level.is_some())
                .map(|link| link.gives.clone()),
            siblings: self.following_levels(&input, selection, &row.id),
            why,
        });
        // The value is set here: the dot says it, or `Why` does where the page has no dot (Popups).
        let own = inherit
            .as_ref()
            .is_some_and(|mark| mark.kind == MarkKind::Own)
            || why
                .as_ref()
                .is_some_and(|fact| matches!(fact.why.case, WhyCase::Level { .. }));
        let value = Some(row.reading.text.clone()).filter(|text| !text.is_empty());
        let single = keys.len() <= 1 && row.veil.is_none();
        let own_keys: Vec<&String> = if keys.is_empty() {
            vec![&row.key]
        } else {
            keys.iter().collect()
        };
        let changed: Vec<&&String> = own_keys
            .iter()
            .filter(|key| input.values().get(key.as_str()) != input.saved().get(key.as_str()))
            .collect();
        let unsaved = (row.mark == RowMark::Unsaved || !changed.is_empty())
            .then(|| {
                let was = single
                    .then(|| {
                        let raw = input
                            .saved()
                            .get(&row.key)
                            .map(String::as_str)
                            .or_else(|| input.raw_below(&row.key))?;
                        Some(read_value(registry, input.stacked(), &row.key, raw).text)
                    })
                    .flatten();
                UnsavedFact {
                    was,
                    now: single.then(|| row.reading.text.clone()),
                    born_own: (own || row.broken.is_some())
                        && changed
                            .iter()
                            .all(|key| !input.saved().contains_key(key.as_str())),
                }
            })
            // The draft went back to what was saved by another road: nothing to save.
            .filter(|fact| fact.was.is_none() || fact.was != fact.now);
        let link = match &row.meta.source {
            Some(MetaSource::Follows(source)) => Some(LinkFact {
                source: source.clone(),
                value: single.then(|| row.reading.text.clone()),
                place: row
                    .provenance
                    .alias_source
                    .as_ref()
                    .map(|alias| setting_place(registry, &alias.id, &alias.label)),
            }),
            _ => None,
        };
        let level_keepers = self.level_keepers_of(&input, selection, row, value.as_deref());
        let description = registry
            .param(&row.key)
            .and_then(|param| param.description.as_deref())
            .map(user_facing_help)
            .filter(|text| !text.is_empty());
        let mut window = RowWindow::from_parts(RowParts {
            name: row.label.clone(),
            crumb: crumb.into(),
            description,
            note: None,
            level: self.look_level_name(selection),
            value,
            inherit,
            link,
            unsaved,
            why,
            level_keepers,
            origin: None,
        });
        // The numbers read as the control of the row shows them (`8 %`, `1.60`, `2.0`).
        window.map_values(|text| as_control(registry, &row.id, text));
        window
    }

    /// The levels under the one a Popups page writes that keep a value that differs from `value`.
    fn level_keepers_of(
        &self,
        input: &crate::theme_editor::look::LookInput<'_>,
        selection: &Selection,
        row: &RowModel,
        value: Option<&str>,
    ) -> Vec<LevelKeeper> {
        if !(matches!(selection.object(), Object::Popups) && *selection.reach() == Reach::Parent) {
            return Vec::new();
        }
        let registry = self.registry();
        row.keepers
            .iter()
            .filter(|keeper| !keeper.object)
            .filter_map(|keeper| {
                let key = level_key(registry, &keeper.reach, &row.id);
                if key == row.id {
                    return None;
                }
                let raw = input.raw(&key)?;
                let kept = read_value(registry, input.stacked(), &key, raw).text;
                // Only the ones that differ: a level that keeps the same value loses nothing.
                (value != Some(kept.as_str())).then(|| LevelKeeper {
                    label: keeper.label.clone(),
                    value: kept,
                    reach: keeper.reach.clone(),
                    key,
                    written: keeper.written,
                })
            })
            .collect()
    }

    /// The one sign of the Theme row `row`, without building its window: the strongest of
    /// what the mark of its inheritance, its change not saved yet, the link of its value and the
    /// levels that keep another value say. It reads what the mark reads and what the row already
    /// holds, never `Why` (a cascade and a provenance per row), so a page can ask it for every
    /// row it draws. It agrees with [`RowWindow::sign`] of [`Self::look_row_window`].
    ///
    /// # Cost
    ///
    /// The mark's (one lookup in the own appearance of each object of the kind), plus one
    /// [`LookInput`](crate::theme_editor::look::LookInput) and one comparison of the saved values
    /// of the keys of the row.
    pub fn look_row_sign(
        &self,
        selection: &Selection,
        row: &RowModel,
        keys: &[String],
    ) -> Option<RowState> {
        let input = self.look_input_at(selection);
        let mut sign = mark_sign(self.theme_mark(selection, row, keys).as_ref());
        let mut consider = |state: RowState| sign = Some(sign.map_or(state, |now| now.min(state)));
        let own_keys: Vec<&String> = if keys.is_empty() {
            vec![&row.key]
        } else {
            keys.iter().collect()
        };
        if row.mark == RowMark::Unsaved
            || own_keys
                .iter()
                .any(|key| input.values().get(key.as_str()) != input.saved().get(key.as_str()))
        {
            consider(RowState::Unsaved);
        }
        if matches!(row.meta.source, Some(MetaSource::Follows(_))) {
            consider(RowState::Linked);
        }
        if let Some(link) = &row.broken {
            // A value written where a level would give it (Popups) is its own; elsewhere it left
            // the setting it would follow.
            consider(if link.level.is_some() {
                RowState::Own
            } else {
                RowState::Unlinked
            });
        }
        if !self
            .level_keepers_of(&input, selection, row, Some(row.reading.text.as_str()))
            .is_empty()
        {
            consider(RowState::Kept);
        }
        sign
    }

    /// The one sign of the configuration row `field` at `target`, without building its window:
    /// what [`Self::config_row_window`] would sign, from the mark and the saved value alone.
    pub fn config_row_sign(
        &self,
        target: &Target,
        field: &Field,
        keepers: &ConfigKeepers,
    ) -> Option<RowState> {
        let mut sign = mark_sign(self.config_mark(target, field, keepers).as_ref());
        let saved = self.saved_option(target, &field.key);
        let changed = !matches!(
            (&field.explicit, &saved),
            (Some(now), Some(then)) if loosely_equal(now, then)
        ) && !matches!((&field.explicit, &saved), (None, None));
        if changed {
            sign = Some(sign.map_or(RowState::Unsaved, |now| now.min(RowState::Unsaved)));
        }
        sign
    }

    /// The level the page of `selection` writes, as a comparison names it: `Theme`, `All docks`,
    /// `main_dock`, `All popups`, `Flyout`.
    pub fn look_level_name(&self, selection: &Selection) -> String {
        let registry = self.registry();
        match selection.object() {
            Object::Popups => match selection.reach() {
                Reach::Parent => {
                    crate::theme_editor::hierarchy::label_of(registry, "surfaces.common")
                }
                Reach::Narrow(kind) => {
                    crate::theme_editor::hierarchy::label_of(registry, &format!("surfaces.{kind}"))
                }
            },
            Object::Type { kind } => kind.all_words(),
            Object::Instance { kind, name }
            | Object::Module {
                kind,
                instance: name,
                ..
            } => {
                // `This dock only`: the page writes the object alone, in its own appearance, which
                // the first gesture starts when the object has none yet.
                if self.layer_mode(selection).is_some() || self.needs_own_layer(selection) {
                    self.object_title(*kind, name)
                } else {
                    kind.all_words()
                }
            }
            Object::AllModules => "All modules".to_owned(),
            Object::ModuleType { module_type } => self.every_module(module_type),
            _ => "Theme".to_owned(),
        }
    }

    /// `Every Network`: the page of a module type by the name its title gives it, never by the id
    /// of the type (`net`).
    fn every_module(&self, module_type: &str) -> String {
        format!(
            "Every {}",
            crate::carve::module_noun(&self.module_label_of(module_type))
        )
    }

    /// The popups that follow the parent of the row `id` and change with it when a level hands its
    /// value up, by name. Empty off Popups or when nothing follows.
    fn following_levels(
        &self,
        input: &crate::theme_editor::look::LookInput<'_>,
        selection: &Selection,
        id: &str,
    ) -> Vec<String> {
        if !matches!(selection.object(), Object::Popups) {
            return Vec::new();
        }
        let registry = self.registry();
        ["flyout", "overlay", "panel"]
            .iter()
            .filter_map(|kind| {
                let key = level_key(registry, &Reach::narrow(*kind), id);
                if key == id || registry.param(&key).is_none() || provenance(input, &key).written {
                    return None;
                }
                narrow_of(registry, &key).map(|level| level.name)
            })
            .collect()
    }
}

/// Where the setting `key` lives, for `Open <source>`.
fn setting_place(registry: &crate::registry::Registry, key: &str, label: &str) -> SettingPlace {
    let object = if key.starts_with("surfaces.") {
        Object::Popups
    } else if key.starts_with("modules.common.") {
        Object::AllModules
    } else {
        Object::Root
    };
    let part = key
        .rsplit_once('.')
        .map(|(node, _)| node.to_owned())
        .filter(|node| registry.node(node).is_some());
    SettingPlace {
        object,
        part,
        key: key.to_owned(),
        label: label.to_owned(),
    }
}
