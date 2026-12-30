//! The writes of the Look face: one property is one step of history, the
//! sentence that follows a gesture carries its Undo. Every Theme is written where it is, `gloof`
//! included.
//!
//! The functions of the first half take the model and [`LookUi`] and nothing else, so a test builds
//! them without a window; the `impl Shell` half adds what needs the window: the guards (library
//! unavailable, material this PC does not render), the toasts, the live preview (`Shell::changed`).
//!
//! # A gesture
//!
//! ```text
//! first write   →  GestureLog::begin(property)   the draft is written, the desktop follows
//! more writes   →  the same step                  (a drag, the keys of a field)
//! commit        →  GestureLog::finish + the sentence for the row   (release, Enter, blur, a click)
//! Esc           →  the draft as it was, no step
//! ```
//!
//! A discrete control (a switch, a choice, a tier card) is one write and commits at once; a slider,
//! a colour and a text field stay open until their control says the gesture ended
//! (`Slider::on_commit`, the picker's OK).

use std::rc::Rc;

use gpui::{ClipboardItem, Context, Window};
use loof_gpui_kit::toast::ToastKind;
use loof_settings_model::SettingsModel;
use loof_settings_model::carve::Reach;
use loof_settings_model::engine::{self, Values, WidgetSpec};
use loof_settings_model::layer_drafts::DocKey;
use loof_settings_model::registry::Registry;
use loof_settings_model::theme_editor::look::{
    DeadReason, LookInput, ModuleIcon, Place, RESET_TO_THE_THEME_DONE, RowModel, Sentence, Tier,
    Veil, WhyAction, accent_writes, affected_places, apply_move_to_parent, apply_why_action,
    build_row, dead_lever, density_writes, hex_of, icons_writes, level_key, module_icon_ops,
    only_phrase, palette_sentence, roundness_writes, status_match, status_writes,
};

use serde_json::json;

use super::{After, DecisionWrite, Gesture, LookUi, TierPreview};
use crate::app::Shell;
use crate::carve::Face;

/// What the Scratchpad is, said where it is offered.
pub(crate) const SCRATCHPAD_TIP: &str = "Open or close the Scratchpad, a movable surface pinned above applications that previews Flyout, Panel and Overlay settings live; it closes with Settings";

/// What Why did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum WhyOutcome {
    /// The draft changed, in one step.
    Written,
    /// `Edit <layer>`: the caller opens the layer on the same selection. Nothing was written.
    OpenLayer(String),
    /// The action writes nothing here.
    Nothing,
}

// ---------------------------------------------------------------------------------------------
// The model half
// ---------------------------------------------------------------------------------------------

/// A control ends its gesture by itself when it is discrete: one click is one gesture. A slider, a
/// colour and a text field say when theirs ends.
pub(crate) fn is_discrete(registry: &Registry, id: &str) -> bool {
    registry
        .param(id)
        .and_then(|param| engine::widget_for(param).ok())
        .is_none_or(|spec| {
            !matches!(
                spec,
                WidgetSpec::Slider { .. } | WidgetSpec::Color | WidgetSpec::Text
            )
        })
}

/// The sentence a gesture on `id` leaves in the row.
pub(crate) fn sentence_for(input: &LookInput<'_>, id: &str) -> Sentence {
    let registry = input.registry();
    // A layer: what it writes is its own, and it says so by its name.
    if let Some(facts) = input.layer()
        && input.in_layer()
        && input.writes_layer(id)
    {
        return Sentence::Said(facts.kind.this_only());
    }
    if input.is_layer() {
        return Sentence::OnlyIn(input.document_name().to_owned());
    }
    if let Some(reason @ DeadReason::Needs { .. }) = dead_lever(input, id) {
        return Sentence::OnlyWhen(reason);
    }
    let root = id.split('.').next().unwrap_or_default();
    match root {
        // The foundations are the Theme's: they speak for every object.
        "palette" | "shape" | "density" | "material" => Sentence::ThemeWide { hint: None },
        // What the shared setting reaches is read from the registry: its heirs and its readers.
        "shell" => match affected_places(registry, id) {
            places if places.is_empty() => Sentence::ThemeWide { hint: None },
            places => Sentence::Affects(places),
        },
        _ => Sentence::Only(only_phrase(registry, id)),
    }
}

/// Where the page being edited is: the object and the level a step is taken at.
fn place_of(ui: &LookUi) -> Place {
    Place {
        object: ui.at.object().clone(),
        reach: ui.at.reach().clone(),
    }
}

/// The keys a write on `id` reaches: `id` itself, then, when `id` is the head row of a block of sides
/// or corners, the other members. The modal of a block edits one member at a time, the first
/// included: there a write is the member's alone.
fn reach_of(ui: &LookUi, id: &str) -> Vec<String> {
    let members = if ui.sides.is_some() {
        Vec::new()
    } else {
        ui.blocks.get(id).cloned().unwrap_or_default()
    };
    std::iter::once(id.to_owned())
        .chain(members.into_iter().filter(|member| member != id))
        .collect()
}

/// A tier button previews on the desktop: the draft shows it, nothing is written. The draft before
/// the first preview is kept for [`end_preview`]. A head row of a block previews on all its members.
pub(crate) fn preview_tier(model: &mut SettingsModel, ui: &mut LookUi, id: &str, tier: Tier) {
    let doc = model.look_doc(&ui.at, id);
    let (snapshot, reading) = match ui.preview.take() {
        Some(previous) if previous.id == id && previous.doc == doc => {
            (previous.snapshot, previous.reading)
        }
        previous => {
            if let Some(previous) = previous {
                model.set_look_draft(&previous.doc, previous.snapshot);
            }
            let reading =
                build_row(&model.look_input_at(&ui.at), id).map(|row| (row.mark, row.meta));
            (model.look_draft(&doc).clone(), reading)
        }
    };
    ui.preview = Some(TierPreview {
        id: id.to_owned(),
        doc: doc.clone(),
        snapshot,
        reading,
    });
    // A refused value only leaves the draft as it is.
    let alias = tier.alias();
    for key in reach_of(ui, id) {
        let _ = model.write_look(&doc, &key, &alias);
    }
}

/// The preview ends (the pointer left the button, Esc, or a button was chosen): the draft is back as
/// it was. `true` if there was a preview.
pub(crate) fn end_preview(model: &mut SettingsModel, ui: &mut LookUi) -> bool {
    match ui.preview.take() {
        Some(preview) => {
            model.set_look_draft(&preview.doc, preview.snapshot);
            true
        }
        None => false,
    }
}

/// Starts the gesture on `id` unless it is the one in progress. A gesture still open on another
/// setting ends here.
fn begin(model: &SettingsModel, ui: &mut LookUi, id: &str) {
    ui.sync_document(model.theme().document_id());
    if ui.gesture_on() == Some(id) {
        return;
    }
    if ui.gesture.take().is_some() {
        ui.log.finish();
    }
    let doc = model.look_doc(&ui.at, id);
    let draft = model.look_draft(&doc);
    ui.log
        .begin_in(&doc, &place_of(ui), id, draft.get(id).map(String::as_str));
    ui.gesture = Some(Gesture {
        property: id.to_owned(),
        snapshot: draft.clone(),
        doc,
    });
    // The sentence of the last gesture ends with the next action.
    ui.after = None;
}

/// Writes `raw` into the draft of the page (the Theme, or the style of the instance at its own
/// level), as part of a gesture. A discrete control commits at once. The caller has checked the guards.
pub(crate) fn write_now(
    model: &mut SettingsModel,
    ui: &mut LookUi,
    id: &str,
    raw: &str,
) -> Result<(), String> {
    end_preview(model, ui);
    begin(model, ui, id);
    let doc = model.look_doc(&ui.at, id);
    model
        .write_look(&doc, id, raw)
        .map_err(|error| error.to_string())?;
    // A `compose` row stands for its four sides or corners: the others take the same value, in the
    // same step. The modal of a block edits one member at a time, the first included: its id is the
    // row's, and a write must not fan out from there.
    for member in reach_of(ui, id).into_iter().skip(1) {
        let before = model.look_draft(&doc).get(&member).cloned();
        ui.log.extend_in(&doc, &member, before.as_deref());
        model
            .write_look(&doc, &member, raw)
            .map_err(|error| error.to_string())?;
    }
    if is_discrete(model.registry(), id) {
        commit(model, ui, id);
    }
    Ok(())
}

/// `Make all sides equal` (`Make all corners equal`): every member of the block written with the text
/// [`equal_writes`](loof_settings_model::theme_editor::look::equal_writes) gives it, as one gesture on
/// the first member, which [`commit`] ends: one step, one `Undo`.
pub(crate) fn write_equal_now(
    model: &mut SettingsModel,
    ui: &mut LookUi,
    writes: &[(String, String)],
) -> Result<(), String> {
    let Some((first, _)) = writes.first() else {
        return Ok(());
    };
    end_preview(model, ui);
    begin(model, ui, first);
    let doc = model.look_doc(&ui.at, first);
    let snapshot = ui
        .gesture
        .as_ref()
        .map(|gesture| gesture.snapshot.clone())
        .unwrap_or_default();
    for (key, raw) in writes {
        if key != first {
            ui.log
                .extend_in(&doc, key, snapshot.get(key).map(String::as_str));
        }
        model
            .write_look(&doc, key, raw)
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// The line `Veil`: the colour, the strength and the depth the picker gives, written into
/// the draft of the page as one gesture on the line, whose id is the key of the colour. `None` leaves
/// a value as it is. A key that followed its source when the gesture began keeps following as long as
/// the choice leaves its value as it was: a new colour does not take the strength away from the
/// parent. The picker's OK ends the gesture ([`commit`]), Cancel gives the draft back ([`cancel`]).
pub(crate) fn write_veil_now(
    model: &mut SettingsModel,
    ui: &mut LookUi,
    veil: &Veil,
    color: &str,
    strength: Option<f64>,
    depth: Option<f64>,
) -> Result<(), String> {
    end_preview(model, ui);
    begin(model, ui, &veil.color);
    let doc = model.look_doc(&ui.at, &veil.color);
    let snapshot = ui
        .gesture
        .as_ref()
        .map(|gesture| gesture.snapshot.clone())
        .unwrap_or_default();
    let writes = veil.writes(
        color,
        strength.unwrap_or(veil.strength_value),
        depth.unwrap_or(veil.depth_value),
    );
    for (key, raw) in writes {
        if !snapshot.contains_key(&key) {
            // What the key reads without a value of its own: the gesture leaves it so when the
            // choice is that value.
            let mut draft = model.look_draft(&doc).clone();
            if draft.remove(&key).is_some() {
                model.set_look_draft(&doc, draft);
            }
            let follows = model.look_input_at(&ui.at).effective(&key);
            if follows.is_some_and(|value| same_value(&value, &raw)) {
                continue;
            }
        }
        if key != veil.color {
            ui.log
                .extend_in(&doc, &key, snapshot.get(&key).map(String::as_str));
        }
        model
            .write_look(&doc, &key, &raw)
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// Two texts are the same value: the same number, the same colour, or the same words.
fn same_value(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim(), b.trim());
    if let (Ok(a), Ok(b)) = (a.parse::<f64>(), b.parse::<f64>()) {
        return (a - b).abs() < 1e-6;
    }
    match (hex_of(a), hex_of(b)) {
        (Some(a), Some(b)) => a == b,
        _ => a.eq_ignore_ascii_case(b),
    }
}

/// Writes a decision of the recipe into the draft, as part of a gesture on the setting that stands
/// for it (`Accent color` is `palette.primary.500`): every key the write changes belongs to the same
/// step. `commit_now`: a card or a swatch is the whole gesture; a slider and a picker end theirs
/// with [`commit`]. A decision is the Theme's, whatever the page.
pub(crate) fn decide_now(
    model: &mut SettingsModel,
    ui: &mut LookUi,
    write: &DecisionWrite,
    commit_now: bool,
) -> Result<(), String> {
    let property = write.kind().param_id();
    end_preview(model, ui);
    begin(model, ui, property);
    let before = ui
        .gesture
        .as_ref()
        .map(|gesture| gesture.snapshot.clone())
        .unwrap_or_default();
    let registry = model.registry();
    let values = model.theme().values();
    let next = match write {
        DecisionWrite::Accent {
            anchor,
            with_status,
        } => accent_writes(registry, values, anchor, *with_status),
        DecisionWrite::Roundness(radius) => roundness_writes(registry, values, *radius),
        DecisionWrite::Density(preset) => density_writes(registry, values, preset),
        DecisionWrite::Icons(pack) => icons_writes(registry, values, pack),
    }
    .map_err(|error| error.to_string())?;
    changed_keys(&before, &next, property, ui);
    model.theme_mut().set_values(next);
    if commit_now {
        commit(model, ui, property);
    }
    Ok(())
}

/// The icon of a module: a choice of its modal written into the draft as one gesture, left
/// open (the desktop previews it, `commit` makes it a step). The gesture is on the module's free
/// icon key and covers its pack key too: a free icon removes the pack, a pack the free icon, and
/// following Foundations both. The keys and the document are the page's: see
/// [`icon_writes_now`].
pub(crate) fn module_icon_now(
    model: &mut SettingsModel,
    ui: &mut LookUi,
    kind: &str,
    choice: &ModuleIcon,
) -> Result<(), String> {
    icon_writes_now(
        model,
        ui,
        &format!("modules.{kind}.icon"),
        module_icon_ops(kind, choice),
    )
}

/// The choice `id` of the modal of `target` (`follow`, `pack:<pack>`, `icon:<pack>:<name>`, `default`)
/// written into the draft as one gesture, left open, as [`module_icon_now`] does for a module.
pub(crate) fn icon_choice_now(
    model: &mut SettingsModel,
    ui: &mut LookUi,
    target: super::module_icons::Target,
    id: &str,
) -> Result<(), String> {
    use super::module_icons::{Target, choice_of};
    use super::system_icons::{action_choice_of, start_choice_of};
    use loof_settings_model::theme_editor::look::system_icons as icons;
    match target {
        Target::Module(kind) => module_icon_now(model, ui, kind, &choice_of(id)),
        Target::SystemMenu => module_icon_now(model, ui, icons::SYSTEM_MENU, &choice_of(id)),
        Target::Action(action) => icon_writes_now(
            model,
            ui,
            &target.property(),
            icons::action_icon_ops(action, &action_choice_of(id)),
        ),
        Target::Start => icon_writes_now(
            model,
            ui,
            &target.property(),
            icons::start_icon_ops(&start_choice_of(id)),
        ),
    }
}

/// `Follow System menu again` on an action: its key leaves the draft, as one gesture.
pub(crate) fn action_follow_now(
    model: &mut SettingsModel,
    ui: &mut LookUi,
    action: &'static str,
) -> Result<(), String> {
    icon_choice_now(
        model,
        ui,
        super::module_icons::Target::Action(action),
        "follow",
    )
}

/// The writes of a line `Icons` as one gesture on `property` (the root key the modal is on), left
/// open. `ops` name root keys: they are written on the keys the page writes (the variation of the
/// object a module is placed in, [`SettingsModel::icons_writes`]), in the document the page writes
/// (the Theme at `All docks`, the own appearance of the object at `This dock only`), as a row would be.
/// The gesture is on the root key whatever the page, so that the modal commits and cancels it by the
/// one name; every key written is part of the step.
fn icon_writes_now(
    model: &mut SettingsModel,
    ui: &mut LookUi,
    property: &str,
    ops: Vec<loof_settings_model::theme_editor::look::KeyWrite>,
) -> Result<(), String> {
    end_preview(model, ui);
    begin(model, ui, property);
    let doc = model.look_doc(&ui.at, property);
    let snapshot = ui
        .gesture
        .as_ref()
        .map(|gesture| gesture.snapshot.clone())
        .unwrap_or_default();
    for (key, value) in model.icons_writes(&ui.at, ops) {
        ui.log
            .extend_in(&doc, &key, snapshot.get(&key).map(String::as_str));
        match value {
            Some(value) => model
                .write_look(&doc, &key, &value)
                .map_err(|error| error.to_string())?,
            None => {
                let mut draft = model.look_draft(&doc).clone();
                if draft.remove(&key).is_some() {
                    model.set_look_draft(&doc, draft);
                }
            }
        }
    }
    Ok(())
}

/// The gesture on `id` ends: its step stays on the history and the row says what it did. A gesture
/// that changed nothing leaves no step.
pub(crate) fn commit(model: &mut SettingsModel, ui: &mut LookUi, id: &str) {
    let Some(gesture) = ui.gesture.take_if(|gesture| gesture.property == id) else {
        return;
    };
    // In a layer, a value that went back to what it reads without its key is not written any more.
    // That is settled here and not during the gesture: the control keeps what it was
    // given while it moves.
    if let DocKey::Layer(name) = &gesture.doc {
        let changed: Vec<String> = model
            .look_draft(&gesture.doc)
            .iter()
            .filter(|(key, value)| gesture.snapshot.get(*key) != Some(*value))
            .map(|(key, _)| key.clone())
            .collect();
        model.drop_inherited(name, &changed);
    }
    if model.look_draft(&gesture.doc) == &gesture.snapshot {
        ui.log.cancel();
        return;
    }
    ui.log.finish();
    // A gesture that joined the step before (a toggle off, then on) may leave every key of the step
    // where it began: the step changes nothing, so there is nothing to undo and no sentence.
    // A Theme key absent before and written now counts as back when it reads what it read without
    // its key: the Theme as the step found it is rebuilt and both are resolved, so a key that
    // followed another one is compared with that one, not with the registry (a layer drops such a
    // key itself, above).
    let theme = model.theme().values();
    let mut found = theme.clone();
    for touch in ui.log.last_step().map_or(&[][..], |(_, touched)| touched) {
        if touch.doc == DocKey::Theme {
            match &touch.before {
                Some(before) => found.insert(touch.key.clone(), before.clone()),
                None => found.remove(&touch.key),
            };
        }
    }
    let registry = model.registry();
    let reads = |values, key: &str| LookInput::new(registry, values, values).effective(key);
    let back = ui.log.settle(|touch| {
        model
            .look_draft(&touch.doc)
            .get(&touch.key)
            .map(String::as_str)
            == touch.before.as_deref()
            || (touch.before.is_none()
                && touch.doc == DocKey::Theme
                && reads(theme, &touch.key) == reads(&found, &touch.key))
    });
    if back {
        ui.after = None;
        return;
    }
    let input = model.look_input_at(&ui.at);
    // A write of the palette may say what it took with it.
    let before = LookInput::new(model.registry(), &gesture.snapshot, &gesture.snapshot);
    let kind = palette_sentence(&before, &input, id)
        .map_or_else(|| sentence_for(&input, id), Sentence::Said);
    drop(input);
    let text = ui.log.sentence(kind);
    ui.after = Some(After {
        property: id.to_owned(),
        text,
    });
}

/// Esc: a gesture in progress or a preview on the desktop ends and the draft is back as it was,
/// with no step. `true` if there was something to cancel.
pub(crate) fn cancel(model: &mut SettingsModel, ui: &mut LookUi) -> bool {
    if end_preview(model, ui) {
        return true;
    }
    match ui.gesture.take() {
        Some(gesture) => {
            ui.log.cancel();
            model.set_look_draft(&gesture.doc, gesture.snapshot);
            true
        }
        None => false,
    }
}

/// Undo: the keys of the last step are back as they were, in the document each was written in, and
/// the page goes back to the level of the step (`ui.restored`). `true` if there was a step.
pub(crate) fn undo(model: &mut SettingsModel, ui: &mut LookUi) -> bool {
    ui.sync_document(model.theme().document_id());
    ui.gesture = None;
    ui.after = None;
    let Some(undo) = ui.log.undo() else {
        return false;
    };
    for doc in undo.docs() {
        let next = undo.applied_to(&doc, model.look_draft(&doc));
        model.set_look_draft(&doc, next);
    }
    ui.restored = Some(undo.place);
    true
}

/// `Match the accent`, turned on or off: the four status colors in one step of the Theme.
/// `false` when nothing changed.
pub(crate) fn match_accent_now(model: &mut SettingsModel, ui: &mut LookUi, on: bool) -> bool {
    const PROPERTY: &str = "palette.feedback.warn";
    end_preview(model, ui);
    // The Theme's draft, whatever the page: a decision is the Theme's.
    let Ok(next) = status_writes(&model.look_input(), on) else {
        return false;
    };
    ui.sync_document(model.theme().document_id());
    let doc = DocKey::Theme;
    let before = model.look_draft(&doc).clone();
    if next == before {
        return false;
    }
    ui.gesture = None;
    ui.log.seal();
    ui.log.begin_in(
        &doc,
        &place_of(ui),
        PROPERTY,
        before.get(PROPERTY).map(String::as_str),
    );
    changed_keys(&before, &next, PROPERTY, ui);
    model.set_look_draft(&doc, next);
    ui.log.finish();
    let text = ui.log.sentence(Sentence::Said(
        if on {
            "Status colors match the accent again"
        } else {
            "Status colors back to default"
        }
        .to_owned(),
    ));
    ui.after = Some(After {
        property: PROPERTY.to_owned(),
        text,
    });
    true
}

/// What the action of Why does to the draft, in one step.
pub(crate) fn why_action(
    model: &mut SettingsModel,
    ui: &mut LookUi,
    id: &str,
    action: &WhyAction,
) -> WhyOutcome {
    if let WhyAction::EditLayer { id: layer, .. } = action {
        return WhyOutcome::OpenLayer(layer.clone());
    }
    end_preview(model, ui);
    let input = model.look_input_at(&ui.at);
    let doc = model.look_doc(&ui.at, id);
    // `Move to All Status bars` is two documents: the value leaves the layer and is written in the
    // Theme.
    if let WhyAction::MoveToParent { place } = action {
        let Some((instance, theme)) = apply_move_to_parent(&input, id) else {
            return WhyOutcome::Nothing;
        };
        ui.sync_document(model.theme().document_id());
        let (instance_before, theme_before) = (
            model.look_draft(&doc).clone(),
            model.look_draft(&DocKey::Theme).clone(),
        );
        ui.gesture = None;
        ui.log.seal();
        ui.log.begin_in(
            &doc,
            &place_of(ui),
            id,
            instance_before.get(id).map(String::as_str),
        );
        ui.log
            .extend_in(&DocKey::Theme, id, theme_before.get(id).map(String::as_str));
        model.set_look_draft(&doc, instance);
        model.set_look_draft(&DocKey::Theme, theme);
        ui.log.finish();
        let text = ui.log.sentence(Sentence::MovedTo(place.clone()));
        ui.after = Some(After {
            property: id.to_owned(),
            text,
        });
        return WhyOutcome::Written;
    }
    let next = apply_why_action(&input, id, action);
    let Some(next) = next else {
        return WhyOutcome::Nothing;
    };
    drop(input);
    ui.sync_document(model.theme().document_id());
    let before = model.look_draft(&doc).clone();
    ui.gesture = None;
    // An action of its own: never joined to the gesture before it, even on the same setting.
    ui.log.seal();
    ui.log
        .begin_in(&doc, &place_of(ui), id, before.get(id).map(String::as_str));
    changed_keys(&before, &next, id, ui);
    model.set_look_draft(&doc, next);
    ui.log.finish();
    let kind = match action {
        WhyAction::FollowAccent => Sentence::FollowsAgain {
            source: "Accent".to_owned(),
            also: None,
        },
        WhyAction::FollowAgain { source } => Sentence::FollowsAgain {
            source: source.clone(),
            also: None,
        },
        // The zone above the rows says whose values it follows: the sentence has 148 px.
        WhyAction::FollowLevel { .. } => Sentence::FollowsHere,
        WhyAction::UseDefault => Sentence::BackToDefault,
        WhyAction::FollowAccentAgain { .. } => Sentence::FollowsAgain {
            source: "the accent".to_owned(),
            also: None,
        },
        WhyAction::MatchAccent => Sentence::Said("Status colors match the accent again".to_owned()),
        WhyAction::MoveTo { place, .. } => Sentence::MovedTo(place.clone()),
        WhyAction::ResetToTheme { .. } => Sentence::Said(RESET_TO_THE_THEME_DONE.to_owned()),
        _ => Sentence::Plain,
    };
    let text = ui.log.sentence(kind);
    ui.after = Some(After {
        property: id.to_owned(),
        text,
    });
    WhyOutcome::Written
}

/// `Follow All popups`: the keys a narrower level wrote are removed, in one step, and the level
/// follows its parent again. `false` when none of them is written. In a layer the keys are those of the
/// layer, and the object follows its Theme again.
pub(crate) fn follow_now(model: &mut SettingsModel, ui: &mut LookUi, keys: &[String]) -> bool {
    let Some(first) = keys.first() else {
        return false;
    };
    end_preview(model, ui);
    ui.sync_document(model.theme().document_id());
    let doc = model.look_page_doc(&ui.at);
    let before = model.look_draft(&doc).clone();
    let mut next = before.clone();
    for key in keys {
        match loof_settings_model::theme_editor::look::builtin_own_parent(model.registry(), key) {
            // A default of its own: following the parent is writing the link to it, whatever is
            // written there now (removing the key would give the default back).
            Some(parent) => {
                next.insert(key.clone(), format!("{{{parent}}}"));
            }
            None => {
                next.remove(key);
            }
        }
    }
    if next == before {
        return false;
    }
    ui.gesture = None;
    // An action of its own: never joined to the gesture before it.
    ui.log.seal();
    ui.log.begin_in(
        &doc,
        &place_of(ui),
        first,
        before.get(first).map(String::as_str),
    );
    changed_keys(&before, &next, first, ui);
    model.set_look_draft(&doc, next);
    ui.log.finish();
    // The zone above the rows says whose values it follows: the sentence has 148 px.
    let text = ui.log.sentence(Sentence::FollowsHere);
    ui.after = Some(After {
        property: first.clone(),
        text,
    });
    true
}

/// The open step also changes every key of `next` that differs from `before` (other than `id`,
/// which `begin` noted).
fn changed_keys(before: &Values, next: &Values, id: &str, ui: &mut LookUi) {
    let keys = before.keys().chain(next.keys());
    for key in keys {
        if key != id && before.get(key) != next.get(key) {
            ui.log.extend(key, before.get(key).map(String::as_str));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The window half
// ---------------------------------------------------------------------------------------------

impl Shell {
    /// Carve shows the Look face: the writes of a Theme control go through the Look face's.
    pub(crate) fn look_active(&self) -> bool {
        // The root and the list of the modules are pages with no tabs, whichever face an object
        // would open on.
        let selection = self.carve.selection();
        self.on_carve_page() && (selection.face() == Face::Look || selection.is_page())
    }

    /// Opens the Theme document Look edits, the active base. Refused (`false`) while another
    /// document has unsaved changes. No activation: it only opens the document.
    pub(crate) fn look_open_document(&mut self) -> bool {
        let Some(active) = self.settings.active_theme_id().map(str::to_owned) else {
            return false;
        };
        if self.settings.theme().document_id() == Some(active.as_str()) {
            return true;
        }
        self.settings.open_document(&active).is_ok()
    }

    /// A write of the Look face: `raw` into the setting `id`, as part of a gesture.
    pub(crate) fn look_write(&mut self, id: &str, raw: &str, cx: &mut Context<Self>) {
        self.look_at();
        self.look_write_now(id, raw, cx);
    }

    fn look_write_now(&mut self, id: &str, raw: &str, cx: &mut Context<Self>) -> bool {
        self.look_at();
        if !self.edit_allowed(id, raw, cx) {
            return false;
        }
        match write_now(&mut self.settings, &mut self.look, id, raw) {
            Ok(()) => {
                // Only a Theme colour changes what the pickers offer.
                if id.starts_with("palette.") {
                    self.look_refresh_colours();
                }
                self.changed(cx);
                true
            }
            Err(error) => {
                self.toast(ToastKind::Error, error, cx);
                false
            }
        }
    }

    /// `Make all sides equal` on the block of the modal: its members written together, as one step.
    pub(crate) fn look_write_equal(&mut self, writes: &[(String, String)], cx: &mut Context<Self>) {
        self.look_at();
        let Some((first, raw)) = writes.first() else {
            return;
        };
        if !self.edit_allowed(first, raw, cx) {
            return;
        }
        match write_equal_now(&mut self.settings, &mut self.look, writes) {
            Ok(()) => {
                if first.starts_with("palette.") {
                    self.look_refresh_colours();
                }
                self.changed(cx);
                self.look_commit(first, cx);
            }
            Err(error) => self.toast(ToastKind::Error, error, cx),
        }
    }

    /// The line `Veil`: the colour, the strength and the depth of the picker into the draft,
    /// as part of one gesture on the line. The picker's OK ends it ([`Shell::look_commit`] on the key
    /// of the colour).
    pub(crate) fn look_write_veil(
        &mut self,
        veil: &Veil,
        color: &str,
        strength: Option<f64>,
        depth: Option<f64>,
        cx: &mut Context<Self>,
    ) {
        self.look_at();
        if !self.edit_allowed(&veil.color, color, cx) {
            return;
        }
        match write_veil_now(
            &mut self.settings,
            &mut self.look,
            veil,
            color,
            strength,
            depth,
        ) {
            Ok(()) => self.changed(cx),
            Err(error) => self.toast(ToastKind::Error, error, cx),
        }
    }

    /// A decision of the recipe: `write` into the draft, as part of a gesture on the decision's
    /// setting. `commit_now`: a swatch or a card is the whole gesture.
    pub(crate) fn look_decide(
        &mut self,
        write: DecisionWrite,
        commit_now: bool,
        cx: &mut Context<Self>,
    ) {
        self.look_at();
        self.look_decide_now(&write, commit_now, cx);
    }

    fn look_decide_now(
        &mut self,
        write: &DecisionWrite,
        commit_now: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        self.look_at();
        if !self.edit_allowed(write.kind().param_id(), "", cx) {
            return false;
        }
        match decide_now(&mut self.settings, &mut self.look, write, commit_now) {
            Ok(()) => {
                if matches!(write, DecisionWrite::Accent { .. }) {
                    self.look_refresh_colours();
                }
                self.changed(cx);
                true
            }
            Err(error) => {
                self.toast(ToastKind::Error, error, cx);
                false
            }
        }
    }

    /// The gesture on `id` ends (release, Enter, blur, the picker's OK).
    pub(crate) fn look_commit(&mut self, id: &str, cx: &mut Context<Self>) {
        self.look_at();
        commit(&mut self.settings, &mut self.look, id);
        // The gesture that started the object's own appearance says what the object stops
        // following, with `Undo`.
        if self.look.started_own.as_deref() == Some(id) {
            self.look.started_own = None;
            let selection = self.carve.selection().clone();
            if let Some(host) = loof_settings_model::layer_mode::host_of(&selection) {
                let title =
                    self.carve_selection_title(&loof_settings_model::carve::Selection::new(
                        loof_settings_model::carve::Object::instance(
                            host.kind,
                            host.instance.clone(),
                        ),
                    ));
                let module = match selection.object() {
                    loof_settings_model::carve::Object::Module { module_type, .. } => {
                        Some(self.obj_module_label(module_type))
                    }
                    _ => None,
                };
                let text = super::layer_ui::stops_following(&title, host.kind, module.as_deref());
                if let Some(after) = self
                    .look
                    .after
                    .as_mut()
                    .filter(|after| after.property == id)
                {
                    after.text = text;
                }
            }
        }
        cx.notify();
    }

    /// Esc: ends a gesture or a preview and gives the draft back. `true` if Esc was used, so the
    /// caller does not also close the window.
    pub(crate) fn look_cancel_gesture(&mut self, cx: &mut Context<Self>) -> bool {
        self.look_at();
        if !cancel(&mut self.settings, &mut self.look) {
            return false;
        }
        self.look_refresh_colours();
        self.changed(cx);
        true
    }

    /// The `Undo` of the sentence after a gesture: the last step, whichever row it was on.
    pub(crate) fn look_undo(&mut self, cx: &mut Context<Self>) {
        self.look_at();
        self.look.restored = None;
        if undo(&mut self.settings, &mut self.look) {
            self.settings.note_undo("look");
            // The page goes back to the level of the step, when it is still on its object.
            if let Some(place) = self.look.restored.take()
                && *self.carve.selection().object() == place.object
            {
                self.carve.selection_mut().set_reach(place.reach);
            }
            self.look_refresh_colours();
            self.changed(cx);
        }
    }

    /// The page being edited is the selection of Carve: it says which document a key is written in.
    /// Set before every write, so the functions of the model half never need the window.
    pub(crate) fn look_at(&mut self) {
        // A rename in `Options` moved the style of an instance: the history follows its new name.
        for (from, to) in self.settings.take_instance_renames() {
            self.look.rename_instance(&from, &to);
        }
        if self.look.at != *self.carve.selection() {
            self.look.at = self.carve.selection().clone();
        }
    }

    /// `Applies to`: the page writes another level. Nothing is written and the object does not
    /// change; the sentence and the offer of the last gesture were about the level left.
    pub(crate) fn look_set_reach(&mut self, reach: Reach, cx: &mut Context<Self>) {
        if self.carve.selection_mut().set_reach(reach) {
            self.look.after = None;
            cx.notify();
        }
    }

    /// `Open in Flyout`: the page enters the level, on the row, whose window follows. `key` is the
    /// key the level holds the row at ([`level_key`]).
    pub(crate) fn look_open_level(&mut self, reach: Reach, key: &str, cx: &mut Context<Self>) {
        if self.carve.selection_mut().set_reach(reach) {
            self.look.after = None;
            // The row of the level signals itself as every arrival does.
            let object = self.carve.selection().object().clone();
            self.page_arrive(&object, None, key, cx);
            self.row_window_follow(crate::carve::row_window::real::look_row_id(key));
            cx.notify();
        }
    }

    /// `Follow All popups`: the level removes the values it wrote, in one step.
    pub(crate) fn look_follow_parent(&mut self, keys: &[String], cx: &mut Context<Self>) {
        self.look_at();
        if follow_now(&mut self.settings, &mut self.look, keys) {
            self.look_refresh_colours();
            self.changed(cx);
        }
    }

    /// The action of `Why this value` on `id`.
    pub(crate) fn look_why_action(
        &mut self,
        id: &str,
        action: &WhyAction,
        cx: &mut Context<Self>,
    ) -> WhyOutcome {
        self.look_at();
        let outcome = why_action(&mut self.settings, &mut self.look, id, action);
        if outcome == WhyOutcome::Written {
            // The value went up to the parent: the page writes the parent from now on.
            let up = match action {
                WhyAction::MoveTo { key, .. } => {
                    level_key(self.settings.registry(), &Reach::Parent, id) == *key
                }
                WhyAction::MoveToParent { .. } => true,
                _ => false,
            };
            if up {
                self.carve.selection_mut().set_reach(Reach::Parent);
            }
            self.look_refresh_colours();
            self.changed(cx);
        }
        outcome
    }

    /// `Match the accent` on the palette: on, the four status colors the accent gives;
    /// off, back to their default. One step.
    pub(crate) fn look_match_accent(&mut self, on: bool, cx: &mut Context<Self>) {
        self.look_at();
        if !self.edit_allowed("palette.feedback.warn", "", cx) {
            return;
        }
        if match_accent_now(&mut self.settings, &mut self.look, on) {
            self.look_refresh_colours();
            self.changed(cx);
        }
    }

    /// The status colors are what the accent gives: the next accent writes them too.
    pub(crate) fn look_status_match(&self) -> bool {
        status_match(&self.settings.look_input())
    }

    /// A step is chosen: the value follows it.
    pub(crate) fn look_choose_tier(&mut self, id: &str, tier: Tier, cx: &mut Context<Self>) {
        self.look_at();
        // The preview already showed it; the choice is the real write, from the real draft.
        if end_preview(&mut self.settings, &mut self.look) {
            self.changed(cx);
        }
        self.look_write(id, &tier.alias(), cx);
        // A segment is a discrete choice: the gesture ends with it.
        self.look_commit(id, cx);
    }

    /// `Custom` is chosen on a line that follows a step: the line keeps the length it has now, written
    /// as a literal, and the slider takes over.
    pub(crate) fn look_choose_custom(&mut self, row: &RowModel, cx: &mut Context<Self>) {
        self.look_at();
        let Some(raw) = super::tiers_view::custom_write(row) else {
            return;
        };
        self.look_write(&row.id, &raw, cx);
        self.look_commit(&row.id, cx);
    }

    /// Ends a tier preview nothing can end any more, so that it never stays on the desktop or goes
    /// into a Save. Runs with every frame of Carve, after it.
    pub(crate) fn settle_tier_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.look.preview.is_some()
            && super::tier_preview_is_stale(
                window.is_window_hovered(),
                self.look.preview_on.as_ref(),
                self.carve.selection(),
            )
        {
            cx.defer_in(window, |shell, _, cx| shell.end_tier_preview(cx));
        }
    }

    /// The tier preview ends, whatever it was: the window is going away.
    pub(crate) fn end_tier_preview(&mut self, cx: &mut Context<Self>) {
        if end_preview(&mut self.settings, &mut self.look) {
            self.changed(cx);
        }
    }

    /// The pointer is on a step (`Some`) or left it (`None`): the desktop previews it.
    pub(crate) fn look_tier_hover(&mut self, id: &str, tier: Option<Tier>, cx: &mut Context<Self>) {
        self.look_at();
        match tier {
            Some(tier) => {
                // The draft is restored when the pointer leaves.
                preview_tier(&mut self.settings, &mut self.look, id, tier);
                self.look.preview_on = Some(self.carve.selection().clone());
                self.changed(cx);
            }
            None => {
                if end_preview(&mut self.settings, &mut self.look) {
                    self.changed(cx);
                }
            }
        }
    }

    /// The Theme colours the colour pickers offer, read from the draft: a write may have changed
    /// them (Accent). The `palette.*` swatches are read on demand (`Shell::theme_palette`).
    pub(crate) fn look_refresh_colours(&mut self) {
        self.theme_ui.colors = Rc::new(self.theme_colors());
    }

    /// A jump to a Theme setting no page holds (`Search settings`, a line of `Your changes`, an old
    /// route to the whole Theme or the shared background): `All settings` on the place that lists it,
    /// the row selected with its `Why this value`. With no setting (an old route that names a
    /// node), the place of the node.
    pub(crate) fn look_open_every(
        &mut self,
        filter: &str,
        flash: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        match flash {
            Some(key) => self.all_open_key(key, cx),
            None => self.all_open(
                loof_settings_model::all_settings::Place::of_key(filter),
                None,
                cx,
            ),
        }
    }

    /// [`Shell::look_open_every`] for an old route, which names a Theme node and no label: the key
    /// itself when the node is one, else the place of the node.
    pub(crate) fn look_open_node(&mut self, node: &str, cx: &mut Context<Self>) {
        let registry = self.settings.registry();
        let key = registry.param(node).map(|_| node);
        self.look_open_every(node, key, cx);
    }

    /// Copies a key (a click on the id in `Why this value`). It also lands in the notes
    /// of the Scratchpad when that is open; the keyboard run sheet does not touch the clipboard.
    pub(crate) fn look_copy_key(&mut self, key: &str, cx: &mut Context<Self>) {
        if !crate::inert::is_on() {
            cx.write_to_clipboard(ClipboardItem::new_string(key.to_owned()));
            self.look_append_to_scratchpad(key);
        }
        self.toast(ToastKind::Success, format!("Copied {key}"), cx);
    }

    /// The Scratchpad: a movable surface that shows Flyout, Panel and Overlay live
    /// (`settings.scratchpad.toggle`), so the Popups are set with their result in sight. It closes
    /// with Settings. The core only relays the toggle, so `scratchpad` is what this window last asked.
    pub(crate) fn look_toggle_scratchpad(&mut self, cx: &mut Context<Self>) {
        // The host opens the window, but Settings has the foreground: without this grant, Windows
        // refuses to activate a window of another process, and the Scratchpad opens inactive.
        #[cfg(windows)]
        // SAFETY: no pointer; a refusal only leaves the foreground rules as they are.
        let _ = unsafe {
            windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(
                windows::Win32::UI::WindowsAndMessaging::ASFW_ANY,
            )
        };
        self.look.scratchpad = !self.look.scratchpad;
        let call = self
            .client
            .call(loof_ipc::settings::method::SCRATCHPAD_TOGGLE, json!({}));
        cx.spawn(async move |this, cx| {
            if let Err(error) = call.await {
                let _ = this.update(cx, |shell, cx| {
                    shell.look.scratchpad = !shell.look.scratchpad;
                    shell.toast(
                        ToastKind::Error,
                        format!("Couldn't open the Scratchpad: {error}"),
                        cx,
                    );
                });
            }
        })
        .detach();
        cx.notify();
    }

    /// A copied key also lands in the notes of the Scratchpad (`settings.scratchpad.append`).
    /// Best effort and silent: the core only relays, a closed Scratchpad ignores the line and
    /// nothing opens, and the copy itself already succeeded.
    pub(crate) fn look_append_to_scratchpad(&self, key: &str) {
        let call = self.client.call(
            loof_ipc::settings::method::SCRATCHPAD_APPEND,
            json!({ "text": key }),
        );
        // The answer is not awaited: the call is sent when it is made.
        drop(call);
    }
}

#[cfg(test)]
mod tests {
    use loof_settings_model::Snapshot;
    use loof_settings_model::carve::Selection;
    use loof_settings_model::theme_editor::look::why_of;

    use super::*;

    const OPACITY: &str = "dock.background.grain.opacity";

    fn model() -> SettingsModel {
        let mut model = SettingsModel::new();
        let demo = crate::offline::demo_snapshot();
        model
            .adopt_snapshot(&Snapshot {
                revision: demo.revision,
                config: demo.config,
                registry: demo.registry,
                appearance: demo.appearance,
                effects: demo.effects,
            })
            .expect("the demo snapshot is valid");
        model
    }

    fn value(model: &SettingsModel, id: &str) -> Option<String> {
        model.theme().values().get(id).cloned()
    }

    #[test]
    fn a_drag_writes_live_and_is_one_step_at_the_release() {
        let mut model = model();
        let mut ui = LookUi::default();
        for raw in ["0.9", "0.85", "0.82"] {
            write_now(&mut model, &mut ui, OPACITY, raw).expect("written");
            assert_eq!(value(&model, OPACITY).as_deref(), Some(raw), "live");
            assert_eq!(ui.gesture_on(), Some(OPACITY), "still one gesture");
            assert!(ui.after.is_none(), "no sentence while the pointer is down");
        }
        commit(&mut model, &mut ui, OPACITY);
        assert_eq!(ui.gesture_on(), None);
        assert_eq!(ui.log.len(), 1);
        assert_eq!(
            ui.sentence_of(OPACITY),
            Some("All Docks · Undo"),
            "the sentence replaces the meta line"
        );
    }

    #[test]
    fn undo_gives_the_value_back_and_the_sentence_goes() {
        let mut model = model();
        let mut ui = LookUi::default();
        write_now(&mut model, &mut ui, OPACITY, "0.82").unwrap();
        commit(&mut model, &mut ui, OPACITY);
        assert!(undo(&mut model, &mut ui));
        assert_eq!(value(&model, OPACITY), None, "the key was not there before");
        assert!(ui.after.is_none());
        assert!(!undo(&mut model, &mut ui), "nothing more to undo");
    }

    #[test]
    fn two_key_presses_on_one_setting_are_one_step() {
        let mut model = model();
        let mut ui = LookUi::default();
        for raw in ["6px", "5px"] {
            write_now(&mut model, &mut ui, "dock.modules.tray.gap", raw).unwrap();
            commit(&mut model, &mut ui, "dock.modules.tray.gap");
        }
        assert_eq!(ui.log.len(), 1);
        assert!(undo(&mut model, &mut ui));
        assert_eq!(value(&model, "dock.modules.tray.gap"), None);
    }

    #[test]
    fn esc_gives_the_draft_back_and_leaves_no_step() {
        let mut model = model();
        let mut ui = LookUi::default();
        write_now(&mut model, &mut ui, OPACITY, "0.5").unwrap();
        assert!(cancel(&mut model, &mut ui));
        assert_eq!(value(&model, OPACITY), None);
        assert_eq!(ui.log.len(), 0);
        assert!(ui.gesture.is_none() && ui.after.is_none());
        assert!(!cancel(&mut model, &mut ui), "nothing left to cancel");
    }

    #[test]
    fn a_gesture_that_changes_nothing_leaves_no_step() {
        let mut model = model();
        let mut ui = LookUi::default();
        let before = value(&model, OPACITY);
        // The slider is pressed and brought back to where it was.
        let default = inherited(&model, OPACITY);
        write_now(&mut model, &mut ui, OPACITY, "0.5").unwrap();
        write_now(&mut model, &mut ui, OPACITY, &default).unwrap();
        commit(&mut model, &mut ui, OPACITY);
        assert_eq!(value(&model, OPACITY), before, "the default is not written");
        assert_eq!(ui.log.len(), 0);
        assert!(ui.after.is_none());
    }

    #[test]
    fn a_discrete_control_commits_at_once() {
        let mut model = model();
        let mut ui = LookUi::default();
        // A choice (a material): the click is the whole gesture.
        write_now(&mut model, &mut ui, "dock.background.material", "mica").unwrap();
        assert_eq!(ui.gesture_on(), None);
        assert_eq!(ui.log.len(), 1);
        assert!(ui.after.is_some());
        let registry = model.registry();
        assert!(is_discrete(registry, "dock.background.material"));
        assert!(
            !is_discrete(registry, OPACITY),
            "a slider keeps the gesture open"
        );
        assert!(
            !is_discrete(registry, "dock.frame.border.color"),
            "so does a colour"
        );
    }

    #[test]
    fn another_setting_ends_the_gesture_in_progress() {
        let mut model = model();
        let mut ui = LookUi::default();
        write_now(&mut model, &mut ui, OPACITY, "0.8").unwrap();
        write_now(&mut model, &mut ui, "dock.modules.tray.gap", "5px").unwrap();
        commit(&mut model, &mut ui, "dock.modules.tray.gap");
        assert_eq!(ui.log.len(), 2);
        assert!(undo(&mut model, &mut ui));
        assert_eq!(value(&model, "dock.modules.tray.gap"), None);
        assert_eq!(value(&model, OPACITY).as_deref(), Some("0.8"));
    }

    #[test]
    fn a_value_brought_back_to_the_default_it_followed_is_no_longer_written() {
        // The default is `.08` (through an alias): a slider writes `0.08`, the same value.
        const GRAIN: &str = "dock.background.grain.opacity";
        let (mut model, mut ui) = (model(), LookUi::default());
        let before = model.theme().values().clone();
        for raw in ["0.09", "0.08"] {
            write_now(&mut model, &mut ui, GRAIN, raw).expect("written");
            commit(&mut model, &mut ui, GRAIN);
            ui.log.seal();
        }
        assert_eq!(value(&model, GRAIN), None, "the line follows again");
        assert_eq!(model.theme().values(), &before);
        let row = build_row(&model.look_input_at(&ui.at), GRAIN).expect("a row");
        assert_eq!(
            row.mark,
            loof_settings_model::theme_editor::look::RowMark::None
        );
        // Two steps walk back: `0.09` is not written either, then the line is where it began.
        assert!(undo(&mut model, &mut ui));
        assert!(undo(&mut model, &mut ui));
        assert_eq!(model.theme().values(), &before);
    }

    #[test]
    fn a_tier_preview_is_stale_once_the_pointer_left_or_the_selection_moved() {
        use loof_settings_model::carve::{Object, Selection};
        let popups = Selection::new(Object::Popups);
        let dock = Selection::default();
        assert!(!super::super::tier_preview_is_stale(
            true,
            Some(&popups),
            &popups
        ));
        assert!(super::super::tier_preview_is_stale(
            false,
            Some(&popups),
            &popups
        ));
        assert!(super::super::tier_preview_is_stale(
            true,
            Some(&popups),
            &dock
        ));
    }

    #[test]
    fn a_tier_previews_on_the_draft_and_goes_back_with_nothing_written() {
        let mut model = model();
        let mut ui = LookUi::default();
        let before = model.theme().values().clone();
        preview_tier(&mut model, &mut ui, "dock.items.radius", Tier::Pill);
        assert_eq!(
            value(&model, "dock.items.radius").as_deref(),
            Some("{shape.radius-pill}")
        );
        preview_tier(&mut model, &mut ui, "dock.items.radius", Tier::Large);
        assert!(end_preview(&mut model, &mut ui));
        assert_eq!(model.theme().values(), &before, "nothing is written");
        assert_eq!(ui.log.len(), 0);
        assert!(!end_preview(&mut model, &mut ui));
    }

    #[test]
    fn a_card_under_the_pointer_keeps_the_reading_of_the_line_across_the_cards() {
        const RADIUS: &str = "dock.items.radius";
        let (mut model, mut ui) = (model(), LookUi::default());
        let before = build_row(&model.look_input_at(&ui.at), RADIUS).expect("a row");
        preview_tier(&mut model, &mut ui, RADIUS, Tier::Small);
        preview_tier(&mut model, &mut ui, RADIUS, Tier::Large);
        let (mark, meta) = ui.preview_reading(RADIUS).expect("a reading");
        assert_eq!(mark, before.mark);
        assert_eq!(meta, &before.meta);
        assert!(ui.preview_reading("dock.frame.padding.top").is_none());
        assert!(end_preview(&mut model, &mut ui));
        assert!(ui.preview_reading(RADIUS).is_none());
    }

    #[test]
    fn a_step_previewed_by_a_block_head_shows_on_every_member_and_goes_back_with_nothing_written() {
        let (mut model, mut ui) = (model(), LookUi::default());
        let row = bar_block(&model, "Radius");
        let members = with_block(&mut ui, &row);
        let before = model.theme().values().clone();
        preview_tier(&mut model, &mut ui, &row.id, Tier::Pill);
        for member in &members {
            assert_eq!(
                value(&model, member).as_deref(),
                Some("{shape.radius-pill}"),
                "{member}"
            );
        }
        assert!(end_preview(&mut model, &mut ui));
        assert_eq!(model.theme().values(), &before, "nothing is written");
        assert_eq!(ui.log.len(), 0);
    }

    #[test]
    fn a_step_previewed_on_a_member_in_the_modal_shows_on_that_member_alone() {
        let (mut model, mut ui) = (model(), LookUi::default());
        let row = bar_block(&model, "Radius");
        let members = with_block(&mut ui, &row);
        ui.sides = Some(super::super::sides_modal::SidesModal {
            head: row.id.clone(),
            opener: None,
        });
        let before = model.theme().values().clone();
        preview_tier(&mut model, &mut ui, &members[0], Tier::Large);
        assert_eq!(
            value(&model, &members[0]).as_deref(),
            Some("{shape.radius-lg}")
        );
        for other in &members[1..] {
            assert_eq!(value(&model, other), before.get(other).cloned(), "{other}");
        }
        assert!(end_preview(&mut model, &mut ui));
        assert_eq!(model.theme().values(), &before);
    }

    #[test]
    fn a_write_ends_the_preview_first_so_the_step_is_taken_from_the_real_draft() {
        let (mut model, mut ui) = (model(), LookUi::default());
        let before = model.theme().values().clone();
        preview_tier(&mut model, &mut ui, "dock.items.radius", Tier::Pill);
        write_now(
            &mut model,
            &mut ui,
            "dock.items.radius",
            &Tier::Large.alias(),
        )
        .unwrap();
        assert!(ui.preview.is_none());
        assert_eq!(ui.log.len(), 1);
        assert!(undo(&mut model, &mut ui));
        assert_eq!(model.theme().values(), &before);
    }

    #[test]
    fn choosing_a_tier_is_one_step_whose_value_is_the_alias() {
        let mut model = model();
        let mut ui = LookUi::default();
        // What `Shell::look_choose_tier` does.
        write_now(
            &mut model,
            &mut ui,
            "dock.frame.radius.top-left",
            &Tier::Pill.alias(),
        )
        .unwrap();
        assert_eq!(ui.log.len(), 1);
        assert_eq!(
            value(&model, "dock.frame.radius.top-left").as_deref(),
            Some("{shape.radius-pill}")
        );
    }

    #[test]
    fn why_moves_a_value_up_in_one_step_and_undo_gives_both_keys_back() {
        let mut model = model();
        let mut ui = LookUi::default();
        write_now(&mut model, &mut ui, OPACITY, "0.82").unwrap();
        commit(&mut model, &mut ui, OPACITY);
        let why = why_of(&model.look_input(), OPACITY).expect("a why");
        let up = why
            .actions
            .iter()
            .find(|action| matches!(action, WhyAction::MoveTo { .. }))
            .cloned()
            .expect("a move to the shared background");
        assert_eq!(up.label(), "Move to Shared background");
        assert_eq!(
            why_action(&mut model, &mut ui, OPACITY, &up),
            WhyOutcome::Written
        );
        assert_eq!(value(&model, OPACITY), None, "removed from the Dock");
        assert_eq!(
            value(&model, "shell.background.grain.opacity").as_deref(),
            Some("0.82"),
            "written at the shared key"
        );
        assert_eq!(
            ui.sentence_of(OPACITY),
            Some("Moved to Shared background · Undo")
        );
        // One more step on the history, whose Undo restores both keys.
        assert_eq!(ui.log.len(), 2);
        assert!(undo(&mut model, &mut ui));
        assert_eq!(value(&model, OPACITY).as_deref(), Some("0.82"));
        assert_eq!(value(&model, "shell.background.grain.opacity"), None);
    }

    #[test]
    fn why_moves_a_flyout_value_to_all_popups_and_the_page_goes_there() {
        let mut model = model();
        let mut ui = LookUi::default();
        write_now(&mut model, &mut ui, FLYOUT, "0.4").unwrap();
        commit(&mut model, &mut ui, FLYOUT);
        let why = why_of(&model.look_input(), FLYOUT).expect("a why");
        assert_eq!(
            why.answer,
            "Flyout has its own glass grain, so it doesn't follow All popups."
        );
        let labels: Vec<String> = why.actions.iter().map(WhyAction::label).collect();
        assert_eq!(
            labels,
            ["Use the value of All popups", "Move to All popups"]
        );
        let up = why.actions[1].clone();
        assert_eq!(
            why_action(&mut model, &mut ui, FLYOUT, &up),
            WhyOutcome::Written
        );
        assert_eq!(value(&model, FLYOUT), None);
        assert_eq!(value(&model, PARENT).as_deref(), Some("0.4"));
        assert_eq!(ui.sentence_of(FLYOUT), Some("Moved to All popups · Undo"));
        assert!(undo(&mut model, &mut ui));
        assert_eq!(value(&model, FLYOUT).as_deref(), Some("0.4"));
        assert_ne!(value(&model, PARENT).as_deref(), Some("0.4"));
    }

    #[test]
    fn following_again_removes_the_key_in_one_step() {
        let mut model = model();
        let mut ui = LookUi::default();
        write_now(&mut model, &mut ui, "dock.frame.border.color", "#336699").unwrap();
        commit(&mut model, &mut ui, "dock.frame.border.color");
        let outcome = why_action(
            &mut model,
            &mut ui,
            "dock.frame.border.color",
            &WhyAction::FollowAccent,
        );
        assert_eq!(outcome, WhyOutcome::Written);
        assert_eq!(value(&model, "dock.frame.border.color"), None);
        assert_eq!(
            ui.sentence_of("dock.frame.border.color"),
            Some("Follows Accent again · Undo")
        );
        assert!(undo(&mut model, &mut ui));
        assert_eq!(
            value(&model, "dock.frame.border.color").as_deref(),
            Some("#336699")
        );
        // Editing a layer writes nothing here.
        let layer = WhyAction::EditLayer {
            id: "wide-dock".to_owned(),
            name: "Wide dock".to_owned(),
        };
        assert_eq!(
            why_action(&mut model, &mut ui, "dock.frame.border.color", &layer),
            WhyOutcome::OpenLayer("wide-dock".to_owned())
        );
    }

    #[test]
    fn the_sentence_names_the_reach_of_the_setting() {
        let model = model();
        let input = model.look_input();
        let text = |id: &str| LookUi::default().log.sentence(sentence_for(&input, id));
        assert_eq!(text(OPACITY), "All Docks · Undo");
        assert_eq!(text("palette.primary.500"), "Theme-wide · Undo");
        assert_eq!(
            text("shell.background.grain.opacity"),
            "Affects the Bar, the Dock and popups · Undo"
        );
        assert_eq!(text("bar.modules.tray.gap"), "All Bars · Undo");
    }

    #[test]
    fn a_decision_is_one_step_and_undo_gives_every_key_of_it_back() {
        let mut model = model();
        let mut ui = LookUi::default();
        let before = model.theme().values().clone();
        let accent = DecisionWrite::Accent {
            anchor: "#3366ff".to_owned(),
            with_status: true,
        };
        decide_now(&mut model, &mut ui, &accent, true).expect("written");
        assert_ne!(model.theme().values(), &before);
        assert_eq!(ui.log.len(), 1, "the whole scale is one step");
        assert_eq!(
            ui.sentence_of("palette.primary.500"),
            Some("Theme-wide \u{b7} Undo")
        );
        assert!(undo(&mut model, &mut ui));
        assert_eq!(model.theme().values(), &before);
    }

    #[test]
    fn the_accent_alone_leaves_the_status_colours() {
        let mut model = model();
        let mut ui = LookUi::default();
        let write = |with_status| DecisionWrite::Accent {
            anchor: "#3366ff".to_owned(),
            with_status,
        };
        decide_now(&mut model, &mut ui, &write(false), true).unwrap();
        let primary_only = model.theme().values().len();
        undo(&mut model, &mut ui);
        decide_now(&mut model, &mut ui, &write(true), true).unwrap();
        assert!(model.theme().values().len() > primary_only);
    }

    #[test]
    fn a_drag_on_roundness_and_a_density_card_are_one_step_each() {
        let mut model = model();
        let mut ui = LookUi::default();
        let before = model.theme().values().clone();
        for radius in [12., 16., 20.] {
            decide_now(
                &mut model,
                &mut ui,
                &DecisionWrite::Roundness(radius),
                false,
            )
            .unwrap();
            assert_eq!(ui.gesture_on(), Some("shape.radius"), "still one gesture");
        }
        commit(&mut model, &mut ui, "shape.radius");
        assert_eq!(ui.log.len(), 1);
        assert_eq!(value(&model, "shape.radius").as_deref(), Some("20px"));
        decide_now(
            &mut model,
            &mut ui,
            &DecisionWrite::Density("compact".to_owned()),
            true,
        )
        .unwrap();
        assert_eq!(ui.log.len(), 2);
        assert!(undo(&mut model, &mut ui));
        assert!(undo(&mut model, &mut ui));
        assert_eq!(model.theme().values(), &before);
    }

    #[test]
    fn esc_gives_back_every_key_of_a_decision_in_progress() {
        let mut model = model();
        let mut ui = LookUi::default();
        let before = model.theme().values().clone();
        decide_now(&mut model, &mut ui, &DecisionWrite::Roundness(30.), false).unwrap();
        assert_ne!(model.theme().values(), &before);
        assert!(cancel(&mut model, &mut ui));
        assert_eq!(model.theme().values(), &before);
        assert_eq!(ui.log.len(), 0);
    }

    #[test]
    fn the_icon_modal_previews_in_the_draft_then_ok_is_one_step_and_cancel_none() {
        let mut model = model();
        let mut ui = LookUi::default();
        let before = model.theme().values().clone();
        let pack = |model: &SettingsModel| value(model, "icons.pack");
        let start = pack(&model);
        // Choosing writes the draft (what the desktop previews), as one gesture left open.
        for choice in ["lucide", "phosphor"] {
            decide_now(
                &mut model,
                &mut ui,
                &DecisionWrite::Icons(choice.to_owned()),
                false,
            )
            .unwrap();
            assert_eq!(ui.gesture_on(), Some("icons.pack"), "still one gesture");
        }
        assert_eq!(pack(&model).as_deref(), Some("phosphor"));
        // Cancel, Escape, a click outside: the draft is as the modal found it.
        assert!(cancel(&mut model, &mut ui));
        assert_eq!(model.theme().values(), &before);
        assert_eq!(pack(&model), start);
        assert_eq!(ui.log.len(), 0);
        // OK: one step, and Undo takes it back.
        decide_now(
            &mut model,
            &mut ui,
            &DecisionWrite::Icons("fluent".to_owned()),
            false,
        )
        .unwrap();
        commit(&mut model, &mut ui, "icons.pack");
        assert_eq!(pack(&model).as_deref(), Some("fluent"));
        assert_eq!(ui.log.len(), 1);
        assert!(undo(&mut model, &mut ui));
        assert_eq!(model.theme().values(), &before);
    }

    #[test]
    fn the_module_icon_previews_ok_is_one_step_and_follow_again_removes_both_keys() {
        let mut model = model();
        let mut ui = LookUi::default();
        let before = model.theme().values().clone();
        let (icon, pack) = ("modules.net.icon", "modules.net.icon.pack");
        // Choosing writes the draft, as one gesture left open: a pack, then a free icon, which
        // takes the pack's place.
        module_icon_now(
            &mut model,
            &mut ui,
            "net",
            &ModuleIcon::Pack("fluent".into()),
        )
        .unwrap();
        assert_eq!(value(&model, pack).as_deref(), Some("fluent"));
        let free = ModuleIcon::Free("phosphor:wifi-high".into());
        module_icon_now(&mut model, &mut ui, "net", &free).unwrap();
        assert_eq!(value(&model, icon).as_deref(), Some("phosphor:wifi-high"));
        assert_eq!(value(&model, pack), None, "a free icon replaces the pack");
        assert_eq!(ui.gesture_on(), Some(icon), "still one gesture");
        // Cancel, Escape, a click outside: the draft is as the modal found it, with no step.
        assert!(cancel(&mut model, &mut ui));
        assert_eq!(model.theme().values(), &before);
        assert_eq!(ui.log.len(), 0);
        // OK: one step, and Undo takes it back.
        module_icon_now(&mut model, &mut ui, "net", &free).unwrap();
        commit(&mut model, &mut ui, icon);
        assert_eq!(ui.log.len(), 1);
        // Why, Follow Foundations again: both keys of the module leave in one step.
        module_icon_now(
            &mut model,
            &mut ui,
            "net",
            &ModuleIcon::Pack("phosphor".into()),
        )
        .unwrap();
        commit(&mut model, &mut ui, icon);
        assert_eq!(value(&model, pack).as_deref(), Some("phosphor"));
        module_icon_now(&mut model, &mut ui, "net", &ModuleIcon::Follow).unwrap();
        commit(&mut model, &mut ui, icon);
        assert_eq!(value(&model, icon), None);
        assert_eq!(value(&model, pack), None);
        assert_eq!(model.theme().values(), &before);
        // The three gestures were one step on the icon, and it is back where it began: nothing is
        // left to undo.
        assert_eq!(ui.log.len(), 0);
        assert!(!undo(&mut model, &mut ui));
    }

    /// The modal of a module placed in a Dock writes the variation of that Dock, in the
    /// Theme at `All docks` and in the own appearance of the Dock at `This dock only`, as a row does;
    /// Cancel gives each document back and OK is one step.
    #[test]
    fn the_icons_of_a_placed_module_follow_the_scope_of_the_page() {
        use loof_settings_model::carve::Object;
        use loof_settings_model::layer_mode::Host;
        use loof_settings_model::nav::ObjectKind;
        use loof_settings_model::objects::Zone;
        let mut model = model();
        let mut ui = LookUi::default();
        let layer = model.start_layer(&Host::new(ObjectKind::Dock, "main-dock"));
        let (root, icon, pack) = (
            "modules.vol.icon",
            "dock.modules.vol.icon",
            "dock.modules.vol.icon.pack",
        );
        let placed = Selection::new(Object::module(
            ObjectKind::Dock,
            "main-dock",
            Zone::Center,
            0,
            "vol",
        ));
        // `This dock only`: the own appearance of the Dock, the Theme untouched.
        ui.at = placed.clone().designated();
        let theme = model.theme().values().clone();
        let own = model.layer_values(&layer).clone();
        module_icon_now(
            &mut model,
            &mut ui,
            "vol",
            &ModuleIcon::Pack("fluent".into()),
        )
        .unwrap();
        assert_eq!(
            model.layer_values(&layer).get(pack).map(String::as_str),
            Some("fluent")
        );
        assert_eq!(model.theme().values(), &theme);
        let free = ModuleIcon::Free("phosphor:speaker-high".into());
        module_icon_now(&mut model, &mut ui, "vol", &free).unwrap();
        assert_eq!(
            model.layer_values(&layer).get(icon).map(String::as_str),
            Some("phosphor:speaker-high")
        );
        assert!(!model.layer_values(&layer).contains_key(pack));
        assert_eq!(ui.gesture_on(), Some(root), "one gesture, on the root key");
        // Cancel: the own appearance is as the modal found it, with no step.
        assert!(cancel(&mut model, &mut ui));
        assert_eq!(model.layer_values(&layer), &own);
        assert_eq!(ui.log.len(), 0);
        // OK: one step, and Undo takes it back from the own appearance.
        module_icon_now(&mut model, &mut ui, "vol", &free).unwrap();
        commit(&mut model, &mut ui, root);
        assert_eq!(ui.log.len(), 1);
        assert!(undo(&mut model, &mut ui));
        assert_eq!(model.layer_values(&layer), &own);
        // `All docks`: the Theme, the variation of the Dock.
        ui.at = placed.with_scope(loof_settings_model::options::Scope::All);
        module_icon_now(
            &mut model,
            &mut ui,
            "vol",
            &ModuleIcon::Pack("fluent".into()),
        )
        .unwrap();
        commit(&mut model, &mut ui, root);
        assert_eq!(value(&model, pack).as_deref(), Some("fluent"));
        assert_eq!(value(&model, "modules.vol.icon.pack"), None);
        assert_eq!(model.layer_values(&layer), &own);
        assert!(undo(&mut model, &mut ui));
        assert_eq!(model.theme().values(), &theme);
    }

    /// The choices of the System menu's modals write their own key, one gesture left open,
    /// and each follow removes it in one step.
    #[test]
    fn the_modals_of_the_system_menu_and_start_write_their_keys_as_a_gesture() {
        use super::super::module_icons::Target;
        let mut model = model();
        let mut ui = LookUi::default();
        let before = model.theme().values().clone();
        let lock = "modules.system-menu.action-icon.lock";
        // An action: a free icon, then back to the System menu; Cancel gives the draft back.
        icon_choice_now(
            &mut model,
            &mut ui,
            Target::Action("lock"),
            "icon:lucide:key",
        )
        .unwrap();
        assert_eq!(value(&model, lock).as_deref(), Some("lucide:key"));
        assert_eq!(ui.gesture_on(), Some(lock));
        assert!(cancel(&mut model, &mut ui));
        assert_eq!(model.theme().values(), &before);
        // OK is one step; Follow System menu again is another, and Undo takes it back.
        icon_choice_now(
            &mut model,
            &mut ui,
            Target::Action("lock"),
            "icon:lucide:key",
        )
        .unwrap();
        commit(&mut model, &mut ui, lock);
        assert_eq!(ui.log.len(), 1);
        action_follow_now(&mut model, &mut ui, "lock").unwrap();
        commit(&mut model, &mut ui, lock);
        assert_eq!(value(&model, lock), None);
        // The next choice on the same key joins the step, as two key presses on one setting do.
        icon_choice_now(
            &mut model,
            &mut ui,
            Target::Action("lock"),
            "icon:lucide:key",
        )
        .unwrap();
        commit(&mut model, &mut ui, lock);
        assert_eq!(value(&model, lock).as_deref(), Some("lucide:key"));
        // The button: a pack, then a free icon in its place; the actions' keys are not touched.
        let (icon, pack) = ("modules.system-menu.icon", "modules.system-menu.icon.pack");
        icon_choice_now(&mut model, &mut ui, Target::SystemMenu, "pack:fluent").unwrap();
        assert_eq!(value(&model, pack).as_deref(), Some("fluent"));
        icon_choice_now(&mut model, &mut ui, Target::SystemMenu, "icon:gloof:gloofy").unwrap();
        assert_eq!(value(&model, icon).as_deref(), Some("gloof:gloofy"));
        assert_eq!(value(&model, pack), None, "a free icon replaces the pack");
        assert_eq!(value(&model, lock).as_deref(), Some("lucide:key"));
        // Start: a free icon, and Default removes the key.
        icon_choice_now(&mut model, &mut ui, Target::Start, "icon:gloof:windows").unwrap();
        assert_eq!(
            value(&model, "modules.start.icon").as_deref(),
            Some("gloof:windows")
        );
        icon_choice_now(&mut model, &mut ui, Target::Start, "default").unwrap();
        assert_eq!(value(&model, "modules.start.icon"), None);
    }

    #[test]
    fn a_compose_row_writes_all_its_members_in_one_step() {
        let mut model = model();
        let mut ui = LookUi::default();
        ui.blocks.insert(
            "dock.frame.padding.top".to_owned(),
            vec![
                "dock.frame.padding.top".to_owned(),
                "dock.frame.padding.right".to_owned(),
            ],
        );
        write_now(&mut model, &mut ui, "dock.frame.padding.top", "9px").expect("written");
        commit(&mut model, &mut ui, "dock.frame.padding.top");
        assert_eq!(
            value(&model, "dock.frame.padding.top").as_deref(),
            Some("9px")
        );
        assert_eq!(
            value(&model, "dock.frame.padding.right").as_deref(),
            Some("9px")
        );
        assert_eq!(ui.log.len(), 1);
        assert!(undo(&mut model, &mut ui));
        assert_eq!(value(&model, "dock.frame.padding.right"), None);
    }

    // -- The block of sides or corners of a Bar ----------------------------------

    use loof_settings_model::theme_editor::look::{FunnelRow, equal_writes};

    /// The row of the Bar's `Frame` named `label`, built from the draft as it is now.
    fn bar_block(model: &SettingsModel, label: &str) -> FunnelRow {
        use loof_settings_model::carve::Object;
        use loof_settings_model::nav::ObjectKind;
        let name = model.instance_names_of(ObjectKind::StatusBar)[0].clone();
        let mut frame = Selection::new(Object::instance(ObjectKind::StatusBar, name));
        assert!(frame.descend_part("bar.frame"));
        model
            .funnel(&frame)
            .rows
            .into_iter()
            .find(|row| row.label == label)
            .unwrap_or_else(|| panic!("no row {label}"))
    }

    /// `ui` as the page leaves it for the block of `row`: the head row writes all its members.
    fn with_block(ui: &mut LookUi, row: &FunnelRow) -> Vec<String> {
        let members = row.block.as_ref().expect("a block").members.clone();
        ui.blocks.insert(row.id.clone(), members.clone());
        members
    }

    #[test]
    fn the_head_row_of_a_block_writes_every_member_in_one_step() {
        let (mut model, mut ui) = (model(), LookUi::default());
        let row = bar_block(&model, "Border width");
        let members = with_block(&mut ui, &row);
        assert_eq!(members.len(), 4);
        write_now(&mut model, &mut ui, &row.id, "7px").expect("written");
        commit(&mut model, &mut ui, &row.id);
        for member in &members {
            assert_eq!(value(&model, member).as_deref(), Some("7px"), "{member}");
        }
        assert_eq!(ui.log.len(), 1);
        assert!(undo(&mut model, &mut ui));
        for member in &members {
            assert_eq!(value(&model, member), None, "{member}");
        }
    }

    #[test]
    fn a_member_written_from_the_modal_writes_only_itself_the_first_one_too() {
        let (mut model, mut ui) = (model(), LookUi::default());
        let row = bar_block(&model, "Border width");
        let members = with_block(&mut ui, &row);
        // The id of the head row is the first member's: only the modal tells them apart.
        assert_eq!(members[0], row.id);
        ui.sides = Some(super::super::sides_modal::SidesModal {
            head: row.id.clone(),
            opener: None,
        });
        write_now(&mut model, &mut ui, &members[0], "3px").expect("written");
        commit(&mut model, &mut ui, &members[0]);
        assert_eq!(value(&model, &members[0]).as_deref(), Some("3px"));
        for other in &members[1..] {
            assert_eq!(value(&model, other), None, "{other} stays as it was");
        }
        // And the next member, a step of its own.
        write_now(&mut model, &mut ui, &members[2], "2px").expect("written");
        commit(&mut model, &mut ui, &members[2]);
        assert_eq!(value(&model, &members[1]), None);
        assert_eq!(value(&model, &members[3]), None);
        assert_eq!(ui.log.len(), 2);
    }

    #[test]
    fn make_all_sides_equal_is_one_step_and_one_undo_gives_the_four_values_back() {
        let (mut model, mut ui) = (model(), LookUi::default());
        let row = bar_block(&model, "Border width");
        let members = with_block(&mut ui, &row);
        ui.sides = Some(super::super::sides_modal::SidesModal {
            head: row.id.clone(),
            opener: None,
        });
        write_now(&mut model, &mut ui, &members[2], "2px").expect("written");
        commit(&mut model, &mut ui, &members[2]);
        let before: Vec<Option<String>> = members.iter().map(|id| value(&model, id)).collect();
        // The bottom side is thicker than the Theme's border: the block is split, and `Make all sides equal` is offered.
        let split = bar_block(&model, "Border width");
        assert!(split.block.as_ref().unwrap().split);
        let writes = equal_writes(split.block.as_ref().unwrap());
        assert_eq!(writes.len(), 4);
        let steps = ui.log.len();
        write_equal_now(&mut model, &mut ui, &writes).expect("written");
        commit(&mut model, &mut ui, &members[0]);
        for member in &members {
            assert_eq!(value(&model, member).as_deref(), Some("2px"), "{member}");
        }
        assert!(!bar_block(&model, "Border width").block.unwrap().split);
        assert_eq!(ui.log.len(), steps + 1, "one step for the four sides");
        assert!(undo(&mut model, &mut ui));
        let after: Vec<Option<String>> = members.iter().map(|id| value(&model, id)).collect();
        assert_eq!(after, before);
    }

    #[test]
    fn a_step_chosen_on_a_block_of_corners_is_written_to_the_four_and_custom_keeps_its_length() {
        use super::super::tiers_view::custom_write;
        let (mut model, mut ui) = (model(), LookUi::default());
        let row = bar_block(&model, "Radius");
        let members = with_block(&mut ui, &row);
        assert_eq!(members.len(), 4);
        assert_eq!(
            custom_write(&row),
            None,
            "a free length is already Custom: nothing to write"
        );
        write_now(&mut model, &mut ui, &row.id, &Tier::Large.alias()).expect("written");
        commit(&mut model, &mut ui, &row.id);
        for member in &members {
            assert_eq!(
                value(&model, member).as_deref(),
                Some("{shape.radius-lg}"),
                "{member}"
            );
        }
        assert_eq!(ui.log.len(), 1);
        let on_a_step = bar_block(&model, "Radius");
        let set = on_a_step.tiers.as_ref().expect("tiers");
        assert_eq!(set.current, Some(Tier::Large));
        // `Custom` writes the length it has now, so that the line stops following the step.
        let literal = custom_write(&on_a_step).expect("a literal");
        assert!(!literal.starts_with('{'), "{literal}");
        write_now(&mut model, &mut ui, &on_a_step.id, &literal).expect("written");
        commit(&mut model, &mut ui, &on_a_step.id);
        let custom = bar_block(&model, "Radius");
        assert_eq!(custom.tiers.as_ref().unwrap().current, None);
        assert_eq!(custom.value, on_a_step.value, "the length did not move");
        for member in &members {
            assert_eq!(value(&model, member).as_deref(), Some(literal.as_str()));
        }
    }

    const PARENT: &str = "surfaces.common.background.grain.opacity";
    const FLYOUT: &str = "surfaces.flyout.background.grain.opacity";

    // -- The veil ----------------------------------------------------------------------

    const VEIL: [&str; 3] = [
        "dock.background.veil.color",
        "dock.background.veil.strength",
        "dock.background.veil.depth",
    ];

    fn veil_of(model: &SettingsModel, ui: &LookUi, color: &str) -> Veil {
        loof_settings_model::theme_editor::look::build_veil_row(&model.look_input_at(&ui.at), color)
            .and_then(|row| row.veil)
            .expect("a veil")
    }

    #[test]
    fn the_veil_previews_its_three_keys_live_and_ok_makes_one_step() {
        let (mut model, mut ui) = (model(), LookUi::default());
        // The veil has an effect with Acrylic or Thin only: its sentence would say so otherwise.
        model
            .write_look(&DocKey::Theme, "shell.background.material", "acrylic")
            .unwrap();
        let before = model.theme().values().clone();
        let veil = veil_of(&model, &ui, VEIL[0]);
        for strength in [0.4, 0.5] {
            write_veil_now(
                &mut model,
                &mut ui,
                &veil,
                "#123456",
                Some(strength),
                Some(0.1),
            )
            .expect("written");
            assert_eq!(ui.gesture_on(), Some(VEIL[0]), "still one gesture");
        }
        commit(&mut model, &mut ui, VEIL[0]);
        let written: Vec<Option<String>> = VEIL.iter().map(|key| value(&model, key)).collect();
        assert_eq!(
            written,
            [
                Some("#123456".to_owned()),
                Some("0.5".to_owned()),
                Some("0.1".to_owned())
            ]
        );
        assert_eq!(ui.log.len(), 1);
        assert_eq!(ui.sentence_of(VEIL[0]), Some("All Docks · Undo"));
        assert!(undo(&mut model, &mut ui));
        assert_eq!(model.theme().values(), &before);
    }

    #[test]
    fn a_new_veil_colour_leaves_the_strength_and_the_depth_following() {
        let (mut model, mut ui) = (model(), LookUi::default());
        let veil = veil_of(&model, &ui, VEIL[0]);
        let (strength, depth) = (Some(veil.strength_value), Some(veil.depth_value));
        write_veil_now(&mut model, &mut ui, &veil, "#123456", strength, depth).unwrap();
        // A strength moved, then put back: it follows again.
        write_veil_now(&mut model, &mut ui, &veil, "#123456", Some(0.9), depth).unwrap();
        write_veil_now(&mut model, &mut ui, &veil, "#123456", strength, depth).unwrap();
        commit(&mut model, &mut ui, VEIL[0]);
        assert_eq!(value(&model, VEIL[0]).as_deref(), Some("#123456"));
        assert_eq!(value(&model, VEIL[1]), None, "the strength still follows");
        assert_eq!(value(&model, VEIL[2]), None, "the depth still follows");
    }

    #[test]
    fn cancel_gives_back_the_three_keys_of_the_veil() {
        let (mut model, mut ui) = (model(), LookUi::default());
        let before = model.theme().values().clone();
        let veil = veil_of(&model, &ui, VEIL[0]);
        write_veil_now(&mut model, &mut ui, &veil, "#123456", Some(0.6), Some(0.7)).unwrap();
        assert!(cancel(&mut model, &mut ui));
        assert_eq!(model.theme().values(), &before);
        assert_eq!(ui.log.len(), 0);
    }

    #[test]
    fn a_level_follows_its_parent_again_in_one_step() {
        let mut model = model();
        let mut ui = LookUi::default();
        write_now(&mut model, &mut ui, FLYOUT, "0.3").unwrap();
        commit(&mut model, &mut ui, FLYOUT);
        write_now(&mut model, &mut ui, "surfaces.flyout.frame.radius", "4px").unwrap();
        commit(&mut model, &mut ui, "surfaces.flyout.frame.radius");
        let keys = vec![FLYOUT.to_owned(), "surfaces.flyout.frame.radius".to_owned()];
        assert!(follow_now(&mut model, &mut ui, &keys));
        assert_eq!(value(&model, FLYOUT), None);
        assert_eq!(value(&model, "surfaces.flyout.frame.radius"), None);
        assert_eq!(ui.sentence_of(FLYOUT), Some("Follows again · Undo"));
        assert_eq!(ui.log.len(), 3, "the two gestures and the one step");
        assert!(undo(&mut model, &mut ui));
        assert_eq!(value(&model, FLYOUT).as_deref(), Some("0.3"));
        assert_eq!(
            value(&model, "surfaces.flyout.frame.radius").as_deref(),
            Some("4px")
        );
        // Nothing written, nothing to follow.
        assert!(!follow_now(
            &mut model,
            &mut ui,
            &["surfaces.panel.background.grain.opacity".to_owned()]
        ));
    }

    #[test]
    fn the_sentence_of_a_variation_is_its_level() {
        let model = model();
        let input = model.look_input();
        let text = |id: &str| LookUi::default().log.sentence(sentence_for(&input, id));
        assert_eq!(text("surfaces.common.frame.radius"), "All popups · Undo");
        assert_eq!(
            text("surfaces.flyout.frame.radius"),
            "Only the Flyout · Undo"
        );
        assert_eq!(text("modules.separator.width"), "Every Separator · Undo");
        assert_eq!(text("dock.modules.separator.width"), "In Docks · Undo");
        assert_eq!(text("bar.modules.separator.width"), "In Bars · Undo");
    }

    // -- The layer of an object ---------------------------------------------------------

    use loof_settings_model::layer_mode::Host;

    fn dock_name(model: &SettingsModel) -> String {
        use loof_settings_model::nav::ObjectKind;
        model.instance_names_of(ObjectKind::Dock)[0].clone()
    }

    fn host(name: &str) -> Host {
        Host::new(loof_settings_model::nav::ObjectKind::Dock, name)
    }

    /// The page of the Dock `name`, for this Dock only: in its layer when it has one.
    fn page(name: &str) -> Selection {
        use loof_settings_model::carve::Object;
        use loof_settings_model::nav::ObjectKind;
        Selection::new(Object::instance(ObjectKind::Dock, name)).designated()
    }

    /// The Dock opens in a layer it started: the page of an object that has one.
    fn in_layer(model: &mut SettingsModel, ui: &mut LookUi) -> (String, String) {
        let name = dock_name(model);
        let layer = model.start_layer(&host(&name));
        ui.at = page(&name);
        (name, layer)
    }

    #[test]
    fn a_gesture_in_the_layer_writes_the_layer_and_undo_brings_the_page_back() {
        let (mut model, mut ui) = (model(), LookUi::default());
        let (name, layer) = in_layer(&mut model, &mut ui);
        let theme = model.theme().values().clone();
        write_now(&mut model, &mut ui, OPACITY, "0.5").unwrap();
        commit(&mut model, &mut ui, OPACITY);
        assert_eq!(model.layer_values(&layer)[OPACITY], "0.5");
        assert_eq!(model.theme().values(), &theme, "the Theme is not written");
        assert_eq!(ui.log.len(), 1);
        assert_eq!(ui.sentence_of(OPACITY), Some("This dock only \u{b7} Undo"));
        // The user went to all the Docks meanwhile: Undo still undoes it, and says where it
        // was.
        ui.at = page(&name).with_scope(loof_settings_model::options::Scope::All);
        assert!(undo(&mut model, &mut ui));
        assert!(model.layer_values(&layer).is_empty());
        let place = ui.restored.clone().expect("where the step was taken");
        assert_eq!(place.object, *page(&name).object());
        assert!(!model.has_pending_changes());
    }

    #[test]
    fn a_layer_takes_any_key_so_the_page_never_writes_the_theme_in_it() {
        let (mut model, mut ui) = (model(), LookUi::default());
        let (_, layer) = in_layer(&mut model, &mut ui);
        write_now(&mut model, &mut ui, "palette.primary.500", "#112233").unwrap();
        commit(&mut model, &mut ui, "palette.primary.500");
        assert_eq!(model.layer_values(&layer)["palette.primary.500"], "#112233");
        assert_eq!(value(&model, "palette.primary.500"), None, "not the Theme");
        assert_eq!(
            ui.sentence_of("palette.primary.500").map(str::to_owned),
            Some("This dock only \u{b7} Undo".to_owned())
        );
        assert!(undo(&mut model, &mut ui));
        assert!(model.layer_values(&layer).is_empty());
    }

    #[test]
    fn following_the_type_empties_the_layer_and_undo_gives_it_back() {
        let (mut model, mut ui) = (model(), LookUi::default());
        let (_, layer) = in_layer(&mut model, &mut ui);
        write_now(&mut model, &mut ui, OPACITY, "0.4").unwrap();
        write_now(&mut model, &mut ui, "dock.frame.padding.top", "9px").unwrap();
        commit(&mut model, &mut ui, "dock.frame.padding.top");
        let keys: Vec<String> = model.layer_values(&layer).keys().cloned().collect();
        assert!(follow_now(&mut model, &mut ui, &keys));
        assert!(model.layer_values(&layer).is_empty());
        assert!(undo(&mut model, &mut ui));
        assert_eq!(model.layer_values(&layer).len(), 2);
    }

    #[test]
    fn handing_a_value_up_writes_the_theme_and_empties_the_key_of_the_layer_in_one_step() {
        let (mut model, mut ui) = (model(), LookUi::default());
        let (_, layer) = in_layer(&mut model, &mut ui);
        let theme = model.theme().values().clone();
        write_now(&mut model, &mut ui, OPACITY, "0.4").unwrap();
        let steps = ui.log.len();
        let up = WhyAction::MoveToParent {
            place: "All Docks".to_owned(),
        };
        assert_eq!(
            why_action(&mut model, &mut ui, OPACITY, &up),
            WhyOutcome::Written
        );
        assert!(model.layer_values(&layer).is_empty());
        assert_eq!(value(&model, OPACITY).as_deref(), Some("0.4"));
        assert_eq!(ui.log.len(), steps + 1);
        assert!(undo(&mut model, &mut ui));
        assert_eq!(model.layer_values(&layer)[OPACITY], "0.4");
        assert_eq!(model.theme().values(), &theme);
    }

    #[test]
    fn a_drag_in_the_layer_is_cancelled_in_the_layer_it_began_in() {
        let (mut model, mut ui) = (model(), LookUi::default());
        let (_, layer) = in_layer(&mut model, &mut ui);
        write_now(&mut model, &mut ui, OPACITY, "0.9").unwrap();
        commit(&mut model, &mut ui, OPACITY);
        write_now(&mut model, &mut ui, "dock.frame.padding.top", "20px").unwrap();
        assert!(cancel(&mut model, &mut ui));
        assert!(
            !model
                .layer_values(&layer)
                .contains_key("dock.frame.padding.top")
        );
        assert_eq!(model.layer_values(&layer)[OPACITY], "0.9");
    }

    fn inherited(model: &SettingsModel, key: &str) -> String {
        engine::resolve(model.registry(), model.look_input().stacked(), key)
            .expect("a value")
            .value
    }

    #[test]
    fn a_value_back_to_what_it_inherits_leaves_the_layer_when_the_gesture_ends() {
        let (mut model, mut ui) = (model(), LookUi::default());
        let (_, layer) = in_layer(&mut model, &mut ui);
        let back = inherited(&model, OPACITY);
        // Not during the gesture: the control keeps what it was given while it moves.
        write_now(&mut model, &mut ui, OPACITY, &back).unwrap();
        assert_eq!(model.layer_values(&layer).get(OPACITY), Some(&back));
        commit(&mut model, &mut ui, OPACITY);
        assert!(model.layer_values(&layer).is_empty());
        // The draft is the baseline again: no change, no step.
        assert!(!model.has_pending_changes());
        assert_eq!(ui.log.len(), 0);
        // A value of its own, then back: the second gesture is a step and Undo gives the value back.
        write_now(&mut model, &mut ui, OPACITY, "0.5").unwrap();
        commit(&mut model, &mut ui, OPACITY);
        assert_eq!(model.layer_values(&layer)[OPACITY], "0.5");
        ui.log.seal();
        write_now(&mut model, &mut ui, OPACITY, &back).unwrap();
        commit(&mut model, &mut ui, OPACITY);
        assert!(model.layer_values(&layer).is_empty());
        assert_eq!(ui.log.len(), 2);
        assert!(undo(&mut model, &mut ui));
        assert_eq!(model.layer_values(&layer)[OPACITY], "0.5");
    }

    #[test]
    fn a_value_different_from_what_it_inherits_stays_written() {
        let (mut model, mut ui) = (model(), LookUi::default());
        let (_, layer) = in_layer(&mut model, &mut ui);
        write_now(&mut model, &mut ui, OPACITY, "0.31").unwrap();
        commit(&mut model, &mut ui, OPACITY);
        assert_eq!(model.layer_values(&layer)[OPACITY], "0.31");
        assert_eq!(ui.log.len(), 1);
    }

    #[test]
    fn a_rename_in_options_takes_the_history_along_and_undo_still_reaches_the_layer() {
        use loof_settings_model::nav::ObjectKind;
        let (mut model, mut ui) = (model(), LookUi::default());
        let (name, layer) = in_layer(&mut model, &mut ui);
        write_now(&mut model, &mut ui, OPACITY, "0.5").unwrap();
        commit(&mut model, &mut ui, OPACITY);
        let renamed = model
            .rename_instance(ObjectKind::Dock, &name, "renamed")
            .expect("renamed");
        for (from, to) in model.take_instance_renames() {
            ui.rename_instance(&from, &to);
        }
        // The layer is known by its identifier: it follows the instance, and the page is still in it.
        assert_eq!(model.layer_values(&layer)[OPACITY], "0.5");
        assert_eq!(model.layer_targets(&layer), Some(vec![renamed.clone()]));
        assert!(undo(&mut model, &mut ui));
        assert!(model.layer_values(&layer).is_empty());
        let place = ui.restored.clone().expect("where the step was taken");
        assert_eq!(place.object, *page(&renamed).object());
        // And the undoing of the rename brings the old name back to the history.
        ui.at = page(&renamed);
        write_now(&mut model, &mut ui, OPACITY, "0.6").unwrap();
        commit(&mut model, &mut ui, OPACITY);
        model.discard_entry(loof_settings_model::cost::Entry::Docks);
        for (from, to) in model.take_instance_renames() {
            ui.rename_instance(&from, &to);
        }
        assert_eq!(model.layer_targets(&layer), Some(vec![name.clone()]));
    }
}
