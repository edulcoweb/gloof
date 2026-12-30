//! The inspector: what the Look face shows for an object, a part or a state, from
//! the top of the window to the bottom.
//!
//! ```text
//! Frosted dock writes part of this · Open                        the band of a layer (only if one writes)
//! (in the `Appearance` of an object it is at the right end of the title line)
//! In a Dock                                                      the phrase of the state (a dead
//! lever, a scope), never who wrote what
//! States   [Rest] [Attention]                                    the states of a part
//!   eight rows at most, each a Look row (`look_row`)
//! > Background  •                                                the parts, folded: no row, and
//!                                                                the dot of a row that has a mark
//! v Items                                                        a part unfolded: every row it holds,
//!                                           Set per state ↗     then the way to its page, for its states
//! > Icon treatment                                     [ o]      the switch of a part is in its title;
//!                                                                off, the part does not unfold
//! v Indicators  In a Dock                                        a part of a module: the word of its object,
//!     > Open window                                    [o ]      its rows, then its own parts, the same way
//! v Module slots                                                 a Status bar's part for all the modules:
//!   Writes All modules.                                          where it writes, then the lines of that page
//!     > Chip                                           [ o]      and its `Chip`, its switch in its title too
//! v Flyout                                                       the popup of a placed module: where it writes
//!   The same on every Dock and Bar.                              (the Theme), then its lines
//! On a Dock, a module wears the tile of Items. Open Items        what all the modules share says of a Dock
//! Animations · 2 active                                           ⌃    a band glued at the bottom of the window
//! ```
//!
//! The shell's body scrolls; the Effects band is handed back separately ([`Body::Scroll::pinned`])
//! so that it stays at the bottom of the window whatever the length of the list. What the funnel
//! says (the rows, the chips, the phrase) is the model's: this file only paints
//! [`FunnelView`](loof_settings_model::theme_editor::look::FunnelView).
//!
//! Everything a part of this view needs to style is a token of the kit (`Tokens`), and the window
//! sizes the view: nothing here holds a surface dimension.

use std::collections::HashSet;
use std::rc::Rc;

use gpui::{
    AnyElement, Context, Div, ElementId, FontWeight, InteractiveElement, IntoElement,
    ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div,
    prelude::*, px, relative,
};
use loof_gpui_kit::choice_cards::Choice;
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::focus::{activatable_row, focus_ring};
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::interaction::event_is_activation;
use loof_gpui_kit::segmented::Segmented;
use loof_gpui_kit::switch::Switch;
use loof_gpui_kit::tokens::{Tokens, tokens};
use loof_gpui_kit::tooltip::tooltip_text;
use loof_settings_model::carve::Object as CarveObject;
use loof_settings_model::carve::{Face, Object, Reach, Selection};
use loof_settings_model::inherit_mark::MarkAct;
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::object_page::PageRow;
use loof_settings_model::objects::{self, EffectHere, InstanceEffect};
use loof_settings_model::theme_editor::look::icon_treatment;
use loof_settings_model::theme_editor::look::{
    Chips, DIFFERENT_ON_SOME, EffectLine, FunnelRow, FunnelView, HiddenNote, LayerBand, Lead,
    PartChip, RowMark, counter_style_without,
};
use loof_style::popup_motion::PresentationKind;

use super::Body;

/// The row waits for another setting to be editable: a page does not list it meanwhile.
fn waits_for_a_parent(row: &FunnelRow) -> bool {
    row.row
        .dead
        .as_ref()
        .is_some_and(|reason| reason.waits_for_a_parent())
}
use super::actions::SCRATCHPAD_TIP;
use super::cache::{Bands, Stamp};
use crate::app::Shell;
use crate::carve::options::effect::effect_page_arrival_key;

/// How many rows a part shows once unfolded in its object; what is set here always shows.
/// The link at the foot of an unfolded part that has states: its page, where each state is set.
const SET_PER_STATE: &str = "Set per state";
/// The link at the foot of `Module slots`: the page it writes.
const OPEN_ALL_MODULES: &str = "Open All modules";

// ---------------------------------------------------------------------------------------------
// Parts every screen of the face is made of
// ---------------------------------------------------------------------------------------------

/// A chip: `Parts`, `States`, `Changed`, `Custom`. Pressed = chosen.
pub(super) fn chip(
    id: impl Into<ElementId>,
    label: &str,
    pressed: bool,
    t: &Tokens,
) -> Stateful<Div> {
    let c = t.colors;
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .h(px(t.spacing.control_height_sm))
        .px(px(10.))
        .border_1()
        .rounded(px(t.radii.control))
        .cursor_pointer()
        .text_size(px(t.typography.small))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .when(pressed, |chip| {
            chip.bg(c.control_bg_selected)
                .border_color(c.control_border_selected)
                .text_color(c.text_strong)
        })
        .when(!pressed, |chip| {
            chip.bg(c.control_bg_rest)
                .border_color(c.control_border_rest)
                .text_color(c.text)
                .hover(move |style| {
                    style
                        .bg(c.control_bg_hover)
                        .border_color(c.control_border_hover)
                        .text_color(c.text_strong)
                })
        })
        .child(SharedString::from(label.to_owned()))
}

/// A word that acts: `Open`, `Edit ›`, `Custom`.
pub(crate) fn action(id: impl Into<ElementId>, label: &str, t: &Tokens) -> Stateful<Div> {
    let link = loof_gpui_kit::link::colors(t);
    div()
        .id(id)
        .flex_none()
        .cursor_pointer()
        .px(px(2.))
        .rounded(px(t.radii.sm))
        .text_size(px(t.typography.small))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(link.rest)
        .whitespace_nowrap()
        .hover(move |style| style.text_color(link.hover))
        .child(SharedString::from(label.to_owned()))
}

/// A word that leaves the page: its icon, then its verb (one action, one icon).
pub(crate) fn action_with_icon(
    id: impl Into<ElementId>,
    glyph: Icon,
    label: &str,
    t: &Tokens,
) -> Stateful<Div> {
    let link = loof_gpui_kit::link::colors(t);
    action(id, "", t)
        .flex()
        .items_center()
        .gap(px(4.))
        .child(icon(glyph, px(12.)).flex_none().text_color(link.rest))
        .child(SharedString::from(label.to_owned()))
}

/// The row is the switch that turns `part` on: `<node>.enabled`, or the `enabled` of the node the
/// part stands for in this object, which wears the name of the part.
fn is_part_switch(row: &FunnelRow, part: &PartChip) -> bool {
    row.row.id == format!("{}.enabled", part.node)
        || (row.row.id.ends_with(".enabled") && row.row.label == part.label)
}

/// A word that acts, reachable by keyboard: a Tab stop with the ring of the focus, pressed by a
/// click, `Enter` or `Space`. The words of a row (`Follow`, `Open`, `Reset`, `Undo`, `More ›`)
/// answer the keyboard like a button does.
pub(crate) fn press(
    element: Stateful<Div>,
    t: &Tokens,
    cx: &mut Context<Shell>,
    run: impl Fn(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
) -> Stateful<Div> {
    let run = Rc::new(run);
    let on_key = run.clone();
    // The ring is a border and a halo: the border is there, transparent, at rest, and the padding
    // gives up the pixel it takes, so the word does not move when it takes the focus.
    focus_ring(element, t)
        .border_1()
        .border_color(gpui::transparent_black())
        .px(px(1.))
        .tab_index(0)
        .cursor_pointer()
        .on_click(cx.listener(move |shell, _, window, cx| run(shell, window, cx)))
        .on_key_down(
            cx.listener(move |shell, event: &gpui::KeyDownEvent, window, cx| {
                if event_is_activation(event) {
                    cx.stop_propagation();
                    on_key(shell, window, cx);
                }
            }),
        )
}

/// The title of a group (`Decisions`, `Objects`, `Parts`): 13 px, a rule under it.
pub(super) fn group_title(label: &str, t: &Tokens) -> AnyElement {
    div()
        .flex()
        .items_baseline()
        .pt(px(t.spacing.md))
        .pb(px(2.))
        .text_size(px(t.typography.small))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.colors.text_muted)
        .child(SharedString::from(label.to_owned()))
        .into_any_element()
}

/// A group title with its action at the end of the line (`Objects` and its `+`).
pub(super) fn group_head(label: &str, action: impl IntoElement, t: &Tokens) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .pt(px(t.spacing.md))
        .pb(px(2.))
        .child(
            div()
                .text_size(px(t.typography.small))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.text_muted)
                .child(SharedString::from(label.to_owned())),
        )
        .child(action)
        .into_any_element()
}

/// A muted line of 11 px, one line, cut with an ellipsis.
pub(super) fn muted_line(text: &str, t: &Tokens) -> AnyElement {
    div()
        .min_w_0()
        .ellipsis()
        .text_size(px(t.typography.small))
        .text_color(t.colors.text_muted)
        .child(SharedString::from(text.to_owned()))
        .into_any_element()
}

/// A band: one line on the surface plane, with its action.
pub(super) fn band(
    id: &'static str,
    text: &str,
    action: Option<AnyElement>,
    t: &Tokens,
) -> AnyElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(10.))
        .py(px(6.))
        .rounded(px(t.radii.md))
        .border_1()
        .border_color(t.colors.border_subtle)
        .bg(t.colors.surface)
        .text_size(px(t.typography.small))
        .text_color(t.colors.text)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .ellipsis()
                .child(SharedString::from(text.to_owned())),
        )
        .children(action)
        .into_any_element()
}

/// What a page says above its rows about the documents behind it: the layer being edited, who keeps
/// their own look while a Theme changes, the layer that writes part of the page. One sentence and one
/// action each. On the pages that have an `Appearance` section they are drawn in its title line
/// ([`Shell::look_title_notices`]) so that they never push a row down; elsewhere, as bands
/// over the rows ([`Shell::look_bands`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Notice {
    /// The element of the band (`look-band-writes`).
    pub id: &'static str,
    /// The element of its action (`look-layer-open`).
    pub action_id: &'static str,
    pub text: String,
    pub action: String,
    pub run: NoticeRun,
}

/// What the action of a [`Notice`] does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NoticeRun {
    /// Opens the Theme document `id` for editing.
    OpenBase(String),
    /// `Review`: `All settings › Layers`, on the layer of the object.
    Review(Selection),
}

/// The notices of a page, in the order they are drawn. `writes` is the band of the layer that writes
/// part of the page, when one does and the page says it. A change of Theme does not reach what an
/// instance keeps of its own: not said on the page of a Bar, a Dock or a placed module, where the ring
/// of each row says it and nothing sends to `All settings` (owner's review of 24 Nov
/// 2026).
pub(crate) fn notices_of(bands: &Bands, writes: Option<&LayerBand>, page: &Object) -> Vec<Notice> {
    let on_object = super::row_view::on_object_page(page);
    let mut out = Vec::new();
    if let Some(layer) = &bands.layer {
        out.push(Notice {
            id: "look-band-layer",
            action_id: "look-band-back",
            text: layer.text.clone(),
            action: layer.back.clone(),
            run: NoticeRun::OpenBase(layer.base.clone()),
        });
    }
    // Only the instances whose layer reaches what the page sets, and what they keep.
    let note = bands
        .instances
        .as_ref()
        .filter(|_| !on_object)
        .and_then(|note| note.on_page(page));
    if let Some(note) = note {
        out.push(Notice {
            id: "look-band-instances",
            action_id: "look-band-review",
            text: note.text.clone(),
            action: note.action.to_owned(),
            run: NoticeRun::Review(note.review.clone()),
        });
    }
    if let Some(layer) = writes {
        out.push(Notice {
            id: "look-band-writes",
            action_id: "look-layer-open",
            text: layer.text.clone(),
            action: layer.action.to_owned(),
            run: NoticeRun::OpenBase(layer.layer_id.clone()),
        });
    }
    out
}

/// The Effects of an instance, as the Effects draft has them.
struct InstanceEffects {
    kind: ObjectKind,
    name: String,
    known: bool,
    list: Vec<InstanceEffect>,
}

impl InstanceEffects {
    fn state_of(&self, effect_id: &str) -> Option<EffectHere> {
        self.list
            .iter()
            .find(|effect| effect.id == effect_id)
            .map(|effect| effect.state)
    }
}

/// The word a part carries beside its title (`In a Dock`, `Status bar only`): a small neutral pill.
fn word_pill(word: &str, t: &Tokens) -> AnyElement {
    div()
        .flex_none()
        .px(px(6.))
        .border_1()
        .border_color(t.colors.border_subtle)
        .rounded(px(t.radii.sm))
        .text_size(px(t.typography.caption))
        .font_weight(FontWeight::NORMAL)
        .text_color(t.colors.text_faint)
        .whitespace_nowrap()
        .child(SharedString::from(word.to_owned()))
        .into_any_element()
}

/// The parts of the part `node` the funnel of its page lists (`Indicators`: `Open window`, `Focus`,
/// `Counter`): the chips of that page that hang below it.
fn sub_parts_of(view: &FunnelView, node: &str) -> Vec<PartChip> {
    let Chips::Parts { parts, add_module } = &view.chips else {
        return Vec::new();
    };
    let prefix = format!("{node}.");
    parts
        .iter()
        .filter(|part| !add_module && !part.selected && part.node.starts_with(&prefix))
        .cloned()
        .collect()
}

/// The key of the part of the Effects among the unfolded parts of a page.
const EFFECTS_PART: &str = "effects";

/// What a row of the list says beside the name. With a switch the state is the switch's and the
/// words keep only what it does not say (on all the popups, `On in Flyouts and Panels`); without one
/// they are the state (`Off`, `On here`, `Not applied to the Dock`).
pub(super) fn effect_detail(text: &str, has_switch: bool) -> Option<&str> {
    if !has_switch || text.starts_with("On in ") {
        return Some(text);
    }
    let rest = text.strip_prefix("On here")?;
    let rest = rest.trim_start_matches([' ', '\u{b7}']);
    (!rest.is_empty()).then_some(rest)
}

/// The word that opens `All settings` on the page shown: always the way in, since the screen
/// has its own way back (`‹ Back to …`).
pub(super) fn scope_switch_text() -> &'static str {
    loof_settings_model::all_settings::OPEN
}

/// The line that holds the scope switch on the root and on its table: right-aligned, the same height
/// in both, so the word that opens the table and the one that closes it stand in the same place.
pub(crate) fn scope_switch_line(switch: AnyElement) -> Div {
    div()
        .flex()
        .justify_end()
        .items_center()
        .min_h(px(30.))
        .child(switch)
}

impl Shell {
    /// The selection moves to `target` (a crumb, a chip, a row of the recipe): what belonged to the
    /// place left closes.
    pub(crate) fn look_goto(&mut self, target: Selection, cx: &mut Context<Self>) {
        self.look.crumb_menu = false;
        self.look.level_prompt = false;
        self.look.layer_popup = None;
        self.carve.select(target);
        cx.notify();
    }

    /// `All settings ›`: one quiet word in the fixed line, since it is little used. It opens the
    /// screen on the place the page writes.
    pub(crate) fn look_scope_switch(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = tokens(cx);
        let c = t.colors;
        div()
            .id("carve-look-scope")
            .flex_none()
            .px(px(2.))
            .rounded(px(t.radii.sm))
            .cursor_pointer()
            .tab_index(0)
            .whitespace_nowrap()
            .text_size(px(t.typography.small))
            .text_color(c.text_muted)
            .hover(move |style| style.text_color(c.text_strong))
            .on_click(cx.listener(move |shell, _, _, cx| shell.look_set_all(true, cx)))
            .on_key_down(
                cx.listener(move |shell, event: &gpui::KeyDownEvent, _, cx| {
                    if loof_gpui_kit::interaction::event_is_activation(event) {
                        shell.look_set_all(true, cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .child(scope_switch_text())
            .into_any_element()
    }

    /// `All settings ›` opens the screen; `false` closes the table of a decision's
    /// exceptions.
    pub(crate) fn look_set_all(&mut self, all: bool, cx: &mut Context<Self>) {
        if all {
            self.all_open_here(cx);
            return;
        }
        self.look.every.open = None;
        self.look.every.only = None;
        cx.notify();
    }

    /// The table opens on `selection`, or closes.
    pub(crate) fn look_toggle_every(&mut self, selection: &Selection, cx: &mut Context<Self>) {
        let every = &mut self.look.every;
        if every.open.as_ref() == Some(selection) {
            every.open = None;
            every.only = None;
        } else {
            every.open = Some(selection.clone());
            every.only = None;
        }
        cx.notify();
    }

    /// The bands of the top of the window: the layer being edited, the instances that keep their own
    /// look. Cached by the draft.
    pub(super) fn look_bands(
        &mut self,
        t: &Tokens,
        stamp: &Stamp,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let bands: Rc<Bands> = self.look.cache.bands(&self.settings, stamp);
        let selection = self.carve.selection().clone();
        notices_of(&bands, None, selection.object())
            .iter()
            .map(|notice| self.look_notice_band(notice, t, cx))
            .collect()
    }

    /// What the page says above its rows, in the order they are drawn: [`notices_of`] for the
    /// selection (the layer being edited, who keeps their own look while a Theme changes, the layer
    /// that writes part of the page).
    fn look_notices(
        &mut self,
        writes: Option<&LayerBand>,
        selection: &Selection,
        stamp: &Stamp,
    ) -> Vec<Notice> {
        let bands: Rc<Bands> = self.look.cache.bands(&self.settings, stamp);
        let on_object = super::row_view::on_object_page(selection.object());
        // `dock-right writes part of this · Open` is the ring of its rows on the page of a Bar or a
        // Dock: only a layer of the Library keeps its band there.
        let writes = writes.filter(|layer| {
            !(on_object
                && matches!(
                    self.settings.layer_kind(&layer.layer_id),
                    loof_settings_model::all_settings::LayerKind::Object(_)
                ))
        });
        // The kinds of popup set apart for an Effect are said by the ring of its line and its
        // bubble, not by a band.
        notices_of(&bands, writes, selection.object())
    }

    /// A notice as a band over the rows: the page that has no title line of its own for it.
    fn look_notice_band(
        &mut self,
        notice: &Notice,
        t: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let act = self.look_notice_action(notice, t, cx);
        band(notice.id, &notice.text, Some(act), t)
    }

    /// The action word of a notice: `Open`, `Review`, `Back to …`.
    fn look_notice_action(
        &mut self,
        notice: &Notice,
        t: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let run = notice.run.clone();
        // A verb and its icon: `Back to …` goes back, `Open` and `Review` open elsewhere.
        let glyph = match notice.run {
            NoticeRun::OpenBase(_) if notice.action_id == "look-band-back" => Icon::Back,
            _ => Icon::External,
        };
        press(
            action_with_icon(notice.action_id, glyph, &notice.action, t),
            t,
            cx,
            move |shell, _, cx| match &run {
                NoticeRun::OpenBase(id) => shell.look_open_base(id, cx),
                NoticeRun::Review(selection) => shell.look_review_instance(selection.clone(), cx),
            },
        )
        .into_any_element()
    }

    /// The notices of the page of `selection` as the right end of the title line of `Appearance`:
    /// one line, cut with an ellipsis (the whole sentence in its tooltip) when the room is
    /// short, and no height of its own, so that nothing under it moves when it comes. `None` when
    /// there is nothing to say, or when the page has no `Appearance` of its own.
    pub(crate) fn look_title_notices(
        &mut self,
        selection: &Selection,
        t: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.settings.appearance_available()
            || selection.object().theme_node().is_none()
            // The table of `Every value` draws its own bands.
            || self.look.every.open.is_some()
        {
            return None;
        }
        let view = self.look_view_of(selection);
        let stamp = Stamp::of(&self.settings);
        let notices = self.look_notices(view.band.as_ref(), selection, &stamp);
        if notices.is_empty() {
            return None;
        }
        let lines: Vec<AnyElement> = notices
            .iter()
            .map(|notice| {
                let act = self.look_notice_action(notice, t, cx);
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .min_w_0()
                    .text_size(px(t.typography.small))
                    .text_color(t.colors.text_muted)
                    .child(
                        div()
                            .id(SharedString::from(format!("{}-title", notice.id)))
                            .min_w_0()
                            .ellipsis()
                            .tooltip(tooltip_text(notice.text.clone()))
                            .child(SharedString::from(notice.text.clone())),
                    )
                    .child(act)
                    .into_any_element()
            })
            .collect();
        Some(
            div()
                .id("look-title-notices")
                .flex()
                .items_center()
                .justify_end()
                .gap(px(t.spacing.sm))
                .min_w_0()
                .max_w(relative(0.62))
                .pr(px(t.spacing.xs))
                .children(lines)
                .into_any_element(),
        )
    }

    /// `Review`: what the instance keeps of its own look, line by line: `All settings › Layers`, its
    /// own unfolded.
    pub(crate) fn look_review_instance(&mut self, selection: Selection, cx: &mut Context<Self>) {
        let layer = loof_settings_model::layer_mode::host_of(&selection)
            .and_then(|host| self.settings.object_layer(&host));
        // `Back` comes back to the page `Review` was pressed on, not to the instance it opens
        // (the history).
        let back = (!self.all_is_open()).then(|| {
            let back = self.carve.selection().clone();
            let title = if back.is_root() {
                "Theme".to_owned()
            } else {
                self.carve_selection_title(&back)
            };
            (back, title)
        });
        self.carve.select(selection);
        self.look.after = None;
        self.all_open_layers(layer, cx);
        if let (Some((back, title)), Some(open)) = (back, &mut self.look.all.open) {
            open.back = back;
            open.back_title = title;
        }
    }

    /// Opens the Theme document `id` for editing (`Open` of a layer's band, `Back` from a layer).
    /// Refused while the current document has unsaved changes.
    pub(crate) fn look_open_base(&mut self, id: &str, cx: &mut Context<Self>) {
        match self.settings.open_document(id) {
            Ok(()) => {
                cx.notify();
            }
            Err(_) => self.toast(
                loof_gpui_kit::toast::ToastKind::Warning,
                "Save or discard your changes before opening another document.",
                cx,
            ),
        }
    }

    /// The Effects of the object of `selection`, in the flow of the page (the `Animations` section of
    /// a Dock, the end of `Appearance` elsewhere): the same lines as the list of the band.
    /// `None` when the object has none.
    pub(crate) fn look_effects_inline(
        &mut self,
        t: &Tokens,
        selection: &Selection,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let view = self.look_view_of(selection);
        if view.effects.is_empty() {
            return None;
        }
        let lines = self.look_effect_lines(t, &view.effects, selection, cx);
        Some(
            div()
                .id("look-effects-inline")
                .flex()
                .flex_col()
                .w_full()
                .text_size(px(t.typography.small))
                .children(lines)
                .into_any_element(),
        )
    }

    /// The lines of the Effects, rows like the others of the page:
    /// the name is the target of the row's window (its sign, its pane, its bubble), then what the
    /// switch does not say, then `Edit`, which opens the page of the Effect, and the switch last. On an
    /// instance (a given Dock, a given Status bar) the switch is the Effect's for this one only; on
    /// all of a kind or the popups, the Theme's. The state is said once: by the switch where there
    /// is one, in words where there is none.
    fn look_effect_lines(
        &mut self,
        t: &Tokens,
        lines: &[EffectLine],
        selection: &Selection,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let here = self.look_instance_effects(selection);
        let mut out = Vec::new();
        for line in lines {
            let id = line.effect_id.clone();
            let instance_state = here
                .as_ref()
                .and_then(|here| here.state_of(&line.effect_id));
            let common = here
                .is_none()
                .then(|| self.look_effect_common_switch(&line.effect_id, selection, cx))
                .flatten();
            let switch = instance_state.zip(here.as_ref()).and_then(|(state, here)| {
                let (kind, name) = (here.kind, here.name.clone());
                // Always a switch, in both ways: an Effect the Theme keeps off is
                // turned on for this object alone.
                state.is_switchable().then(|| {
                    let (entity, effect_id) = (cx.entity(), line.effect_id.clone());
                    Switch::new(
                        SharedString::from(format!("look-effect-switch-{effect_id}")),
                        state.is_on(),
                    )
                    .compact()
                    .disabled(!here.known)
                    .on_toggle(move |on, _, cx| {
                        let (effect_id, name) = (effect_id.clone(), name.clone());
                        entity.update(cx, |shell, cx| {
                            shell.look_set_effect_here(kind, &name, &effect_id, on, cx);
                        });
                    })
                })
            });
            let switch = switch.map(IntoElement::into_any_element).or(common);
            // With a switch the state is the switch's: only what it does not say remains.
            let detail = effect_detail(&line.text, switch.is_some()).map(str::to_owned);
            let edit = press(
                action_with_icon(
                    SharedString::from(format!("look-effect-{id}")),
                    Icon::Edit,
                    "Edit",
                    t,
                ),
                t,
                cx,
                move |shell, _, cx| shell.look_edit_effect(&id, cx),
            );
            // What the switch does not say reads at the right, before `Edit`, as a value does.
            let detail = detail.map(|detail| {
                div()
                    .min_w_0()
                    .ellipsis()
                    .text_size(px(t.typography.small))
                    .text_color(t.colors.text_muted)
                    .child(SharedString::from(detail))
            });
            let control = div()
                .flex()
                .items_center()
                .gap(px(t.spacing.sm))
                .children(detail)
                .child(edit)
                .children(switch)
                .into_any_element();
            let mut row = crate::carve::options::rows::Row::new(
                format!("look-effect-row-{}", line.effect_id),
                line.name.clone(),
                control,
            )
            .inline(true);
            row.name = self.look_effect_target(t, &line.effect_id, selection, cx);
            // `Review` and `Open in Flyouts` arrive on the line: two amber pulses, then its rule.
            row.arrived = self.page_arrival_of(&[effect_arrival_key(&line.effect_id)], false);
            out.push(row.render(t));
        }
        out
    }

    /// The target of the window of an Effect's line: its name and its one sign, the
    /// dot where this instance keeps settings of its own for it, the ring on a page of all of them
    /// where an instance does. Its pane or its bubble says which, with the way back.
    fn look_effect_target(
        &mut self,
        t: &Tokens,
        effect_id: &str,
        selection: &Selection,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let object = selection.object().clone();
        let window = self.settings.effect_line_window(effect_id, selection)?;
        let id = SharedString::from(format!("rw-effect-line-{effect_id}"));
        let effect = effect_id.to_owned();
        let kind_here = loof_settings_model::theme_editor::look::funnel::popup_kind(selection);
        let run: crate::carve::row_window::real::MarkRun =
            Rc::new(move |shell: &mut Self, act: &MarkAct, cx| match act {
                MarkAct::UseParent => match (&object, kind_here) {
                    (Object::Instance { name, .. }, _) => {
                        let name = name.clone();
                        shell.edit_effects(cx, |edit| {
                            edit.set_override(&effect, &name, false);
                        });
                    }
                    // A kind of popup set apart takes the state the other kinds agree on.
                    (Object::Popups, Some(kind)) => shell.look_popup_follow(&effect, kind, cx),
                    _ => {}
                },
                MarkAct::MakePopupUse(kind) => shell.look_popup_follow(&effect, *kind, cx),
                MarkAct::OpenInPopup(kind) => {
                    shell.look_open_popup(*kind, &effect, cx);
                }
                MarkAct::MakeUse(holder) => {
                    let name = holder.name.clone();
                    shell.edit_effects(cx, |edit| {
                        edit.set_override(&effect, &name, false);
                    });
                }
                MarkAct::OpenIn(holder) => {
                    let to = Selection::new(Object::instance(holder.kind, holder.name.clone()))
                        .designated();
                    shell.look.open_parts.insert(EFFECTS_PART.to_owned());
                    shell.page_arrive(to.object(), None, &effect_arrival_key(&effect), cx);
                    shell.look_goto(to, cx);
                }
                _ => {}
            });
        Some(self.marked_row_target(t, id, window, run, cx))
    }

    /// A kind of popup set apart for an Effect follows the other popups again: it takes
    /// the state they agree on (on the page of all of them, the state most kinds have).
    fn look_popup_follow(
        &mut self,
        effect_id: &str,
        kind: loof_style::popup_motion::PresentationKind,
        cx: &mut Context<Self>,
    ) {
        use loof_settings_model::theme_effects::SwitchPlace;
        let catalog = self.settings.effects_catalog();
        let Some(effect) = catalog.effect(effect_id) else {
            return;
        };
        let assignment = self.settings.effect_assignment(effect);
        // The kind set apart is never the majority: following the others is the other state.
        let on = !assignment.applies_to_presentation(kind);
        self.edit_effects(cx, |edit| {
            edit.switch_here(effect_id, SwitchPlace::Popups(Some(kind)), on);
        });
    }

    /// The Effects of a page that has no section of its own for them (the popups): a part like the
    /// others of the page, after them, which unfolds in place on its title line; what is unfolded
    /// is remembered with the parts.
    fn look_effects_part(
        &mut self,
        t: &Tokens,
        lines: &[EffectLine],
        selection: &Selection,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let c = t.colors;
        let open = self.look.open_parts.contains(EFFECTS_PART);
        let title = div()
            .id("look-part-fold-effects")
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .min_h(px(32.))
            .border_1()
            .border_color(gpui::transparent_black())
            .rounded(px(t.radii.sm))
            .text_size(px(t.typography.small))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(c.text_muted)
            .child(
                icon(
                    if open {
                        Icon::ChevronDown
                    } else {
                        Icon::ChevronRight
                    },
                    px(14.),
                )
                .flex_none()
                .text_color(c.text_muted),
            )
            .child(div().flex_none().whitespace_nowrap().child("Effects"));
        let toggle = |shell: &mut Self, cx: &mut Context<Self>| {
            shell.look_toggle_part(EFFECTS_PART);
            cx.notify();
        };
        let entity = cx.entity();
        let title = activatable_row(
            title.hover(move |style| style.text_color(c.text_strong)),
            t,
            move |_, cx| entity.update(cx, |shell, cx| toggle(shell, cx)),
        );
        let rest = div()
            .id("look-part-rest-effects")
            .flex_1()
            .min_h(px(32.))
            .cursor_pointer()
            .on_click(cx.listener(move |shell, _, _, cx| toggle(shell, cx)));
        let mut out = vec![
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(6.))
                .min_h(px(34.))
                .border_b_1()
                .border_color(c.border_subtle)
                .child(title)
                .child(rest)
                .into_any_element(),
        ];
        if open {
            let kids = self.look_effect_lines(t, lines, selection, cx);
            out.push(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .pl(px(crate::carve::options::page::SECTION_BODY_INDENT))
                    .children(kids)
                    .into_any_element(),
            );
        }
        out
    }

    /// What the Effects draft says of the instance `selection` is on: its Effects and whether the
    /// core knows it yet. `None` on anything that is not an instance (the type, the popups).
    fn look_instance_effects(&self, selection: &Selection) -> Option<InstanceEffects> {
        let Object::Instance { kind, name } = selection.object() else {
            return None;
        };
        if !self.settings.effects().is_available() {
            return None;
        }
        // The Effects the Theme carries are read from it and from the layers.
        let (draft, baseline) = (
            self.settings.effects_view(false),
            self.settings.effects_view(true),
        );
        Some(InstanceEffects {
            kind: *kind,
            name: name.clone(),
            // The instance a rename or an addition has just created does not exist yet for the core:
            // its Effects are set after saving.
            known: objects::instance_known_to_effects(&draft, name),
            list: objects::instance_effects(&draft, &baseline, *kind, name),
        })
    }

    /// The switch of an Effect on an instance, in both ways: the state the others have
    /// follows them, the other one is kept for this instance alone (`overrides.<instance>.enabled`).
    /// A draft of the Effects, previewed live and covered by the one Save.
    pub(crate) fn look_set_effect_here(
        &mut self,
        kind: ObjectKind,
        name: &str,
        effect_id: &str,
        on: bool,
        cx: &mut Context<Self>,
    ) {
        // An Effect of the Theme: in the layer of this instance.
        if self.settings.theme_effect_node(effect_id).is_some() {
            self.edit_effects(cx, |edit| {
                edit.set_instance_effect(effect_id, kind, name, on);
            });
            return;
        }
        self.settings.effects_mut().edit(|content| {
            objects::set_instance_effect(content, effect_id, kind, name, on);
        });
        self.changed(cx);
    }

    /// The switch of an Effect the Theme carries on the page of all the Docks, all the Bars or the
    /// popups: the Theme's. On the Docks or the Bars of an Effect that reaches both, the
    /// switch of that kind. `None` for an Effect the Theme does not carry.
    fn look_effect_common_switch(
        &mut self,
        effect_id: &str,
        selection: &Selection,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        use loof_settings_model::theme_effects::SwitchPlace;
        self.settings.theme_effect_node(effect_id)?;
        let catalog = self.settings.effects_catalog();
        let assignment = self.settings.effect_assignment(catalog.effect(effect_id)?);
        // Where the switch stands, and whether the Effect plays there: on a page of popups, the
        // popups of that kind or any of them, the Docks and the Bars aside.
        let (place, on) = match selection.object() {
            Object::Type { kind } => {
                let (target, word) = match kind {
                    ObjectKind::Dock => (loof_settings_model::effects::Target::Dock, "dock"),
                    ObjectKind::StatusBar => (loof_settings_model::effects::Target::Bar, "bar"),
                };
                // The switch of the kind exists only for an Effect that reaches the Docks and the
                // Bars; any other one is switched as a whole.
                match self.settings.theme_effect_switch(effect_id, word) {
                    Some(by_kind) => (
                        Some(SwitchPlace::Kind(target)),
                        assignment.enabled && by_kind,
                    ),
                    None => (None, assignment.enabled),
                }
            }
            Object::Popups => {
                let kind = loof_settings_model::theme_editor::look::funnel::popup_kind(selection);
                let on = loof_style::popup_motion::PresentationKind::ALL
                    .into_iter()
                    .filter(|candidate| kind.is_none_or(|kind| kind == *candidate))
                    .any(|candidate| assignment.applies_to_presentation(candidate));
                (Some(SwitchPlace::Popups(kind)), on)
            }
            _ => return None,
        };
        let (entity, id) = (cx.entity(), effect_id.to_owned());
        Some(
            Switch::new(SharedString::from(format!("look-effect-switch-{id}")), on)
                .compact()
                .on_toggle(move |on, _, cx| {
                    let id = id.clone();
                    entity.update(cx, |shell, cx| {
                        shell.edit_effects(cx, |edit| match place {
                            Some(place) => {
                                edit.switch_here(&id, place, on);
                            }
                            None => {
                                edit.set_effect_enabled(&id, on);
                            }
                        });
                    });
                })
                .into_any_element(),
        )
    }

    /// The page of the kind of popup `kind`, a line of the sidebar, its Effects open and the line of
    /// `effect` arriving there.
    pub(crate) fn look_open_popup(
        &mut self,
        kind: PresentationKind,
        effect: &str,
        cx: &mut Context<Self>,
    ) {
        let to = Selection::new(Object::Popups).with_reach(Reach::narrow(kind.name()));
        self.look.open_parts.insert(EFFECTS_PART.to_owned());
        self.page_arrive(&Object::Popups, None, &effect_arrival_key(effect), cx);
        self.look_goto(to, cx);
    }

    /// `Edit` on an Effect: its page, the way `Open in…` leads to a row (owner's decision of
    /// 6 Dec: no modal). `Previous` and `‹` lead back to the page it was pressed on, and the
    /// row of the Effect that concerns that page signals itself.
    pub(crate) fn look_edit_effect(&mut self, effect_id: &str, cx: &mut Context<Self>) {
        let key = effect_page_arrival_key(effect_id, self.carve.selection());
        self.page_arrive(&Object::effect(effect_id), None, &key, cx);
        self.carve_open_effect(effect_id, cx);
    }

    /// The configuration rows that the part `node` hosts, drawn as the rows of the page are
    /// (same mark, same `Undo`, same write): `(is the switch of its title, the row)`, the switch first.
    /// `title` is what the switch reads in the part's own line; `None` keeps the option's label.
    /// Nothing when the page of this object does not host any.
    fn look_hosted_rows(
        &mut self,
        t: &Tokens,
        selection: &Selection,
        node: &str,
        title: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Vec<(bool, String, AnyElement)> {
        let hosted: Vec<_> = match &self.carve.page.hosted {
            Some((object, rows)) if object == selection.object() => rows
                .iter()
                .filter(|(own, _)| own.part == node)
                // An option that waits for another one is not on the page meanwhile.
                .filter(|(own, row)| own.title_switch || row.row.field.inactive.is_none())
                .cloned()
                .collect(),
            _ => return Vec::new(),
        };
        hosted
            .into_iter()
            .map(|(own, row)| {
                let mut plan = row.row.clone();
                match (own.title_switch, title, own.label) {
                    (true, Some(title), _) => plan.field.label = title.to_owned(),
                    (false, _, Some(label)) => plan.field.label = label.to_owned(),
                    _ => {}
                }
                let ctx = crate::objects::fields::RowCtx {
                    id: crate::carve::options::target_slug(&row.target),
                    target: row.target.clone(),
                    compact: true,
                };
                (
                    own.title_switch,
                    plan.field.label.to_lowercase(),
                    self.opt_field_row(t, &ctx, &plan, cx),
                )
            })
            .collect()
    }

    /// The Theme setting `key` is not drawn with the style of the window counter on this page: the
    /// page does not list it meanwhile, like a setting that waits for another one.
    fn look_counter_leaves_out(&self, selection: &Selection, key: &str) -> bool {
        let Some(style) = counter_style_without(key) else {
            return false;
        };
        let Some((object, rows)) = &self.carve.page.hosted else {
            return false;
        };
        object == selection.object()
            && rows.iter().any(|(own, row)| {
                own.key == "window_counter"
                    && row.row.field.effective().and_then(|value| value.as_str()) == Some(style)
            })
    }

    /// The switch of the title of the part `node`, when an option of the page turns the part on
    ///: the mark of its inheritance, its control, and whether it is on.
    fn look_hosted_switch(
        &mut self,
        t: &Tokens,
        selection: &Selection,
        node: &str,
        cx: &mut Context<Self>,
    ) -> Option<(Option<AnyElement>, AnyElement, bool)> {
        let (_, row) = match &self.carve.page.hosted {
            Some((object, rows)) if object == selection.object() => rows
                .iter()
                .find(|(own, _)| own.part == node && own.title_switch)
                .cloned()?,
            _ => return None,
        };
        let ctx = crate::objects::fields::RowCtx {
            id: crate::carve::options::target_slug(&row.target),
            target: row.target.clone(),
            compact: true,
        };
        Some(self.opt_title_switch(t, &ctx, &row.row, cx))
    }

    /// The part, or a part of it, holds the row `key`: `Open in…` unfolds what holds its row.
    fn look_part_holds(
        &mut self,
        selection: &Selection,
        part: &PartChip,
        stamp: &Stamp,
        key: &str,
    ) -> bool {
        let hosted = matches!(
            &self.carve.page.hosted,
            Some((object, rows)) if object == selection.object()
                && rows.iter().any(|(own, _)| {
                    own.key == key && own.part.starts_with(part.node.as_str())
                })
        );
        if hosted {
            return true;
        }
        let view = self.look.cache.funnel(&self.settings, stamp, &part.target);
        if view
            .rows
            .iter()
            .chain(&view.slots)
            .any(|row| row.row.id == key)
        {
            return true;
        }
        sub_parts_of(&view, &part.node)
            .iter()
            .any(|sub| self.look_part_holds(selection, sub, stamp, key))
    }

    /// A row of the part, or of a part of it, wears a mark (a value set here, a change not saved):
    /// folded, the part shows none of its rows and its title wears the dot.
    fn look_part_marked(&mut self, selection: &Selection, part: &PartChip, stamp: &Stamp) -> bool {
        use loof_settings_model::inherit_mark::MarkKind;
        let hosted: Vec<PageRow> = match &self.carve.page.hosted {
            Some((object, rows)) if object == selection.object() => rows
                .iter()
                .filter(|(own, _)| {
                    own.part.starts_with(part.node.as_str())
                        && !(own.title_switch && own.part == part.node)
                })
                .map(|(_, row)| row.clone())
                .collect(),
            _ => Vec::new(),
        };
        if hosted.iter().any(|row| {
            self.opt_field_mark(&row.target, &row.row.field)
                .is_some_and(|mark| mark.kind == MarkKind::Own)
        }) {
            return true;
        }
        let view = self.look.cache.funnel(&self.settings, stamp, &part.target);
        let page = self.carve.selection().clone();
        let own = view
            .rows
            .iter()
            .chain(&view.slots)
            .filter(|row| !is_part_switch(row, part))
            .filter(|row| !self.look_counter_leaves_out(selection, &row.row.id))
            .any(|row| {
                if row.row.mark != RowMark::None {
                    return true;
                }
                let keys = self.look_row_keys(&row.row);
                self.settings
                    .theme_mark(&page, &row.row, &keys)
                    .is_some_and(|mark| mark.kind == MarkKind::Own)
            });
        if own {
            return true;
        }
        sub_parts_of(&view, &part.node)
            .iter()
            .any(|sub| self.look_part_marked(selection, sub, stamp))
    }

    /// A part and what it holds, the same at every depth:
    ///
    /// ```text
    /// > Icon treatment                    [ o]     off: folded, and it does not unfold
    /// v Indicators  In a Dock                      the whole title line unfolds in place
    ///     Shared edge line                [ o]     every row of the part, no `More`
    ///     > Counter  •                             folded: no row, the dot of a row comes up
    ///                           Set per state ↗    the page of the part, when it has states
    /// ```
    ///
    /// The switch that turns a part on is in its title line: a value of the Theme (`….enabled`) or
    /// the option of the page the part hosts. A part that holds nothing but its switch is that row.
    /// The rows `lines`, drawn as `drawn`, in the order a page lists them: by name, a row
    /// that depends on another one of the list right under it, stood in by its depth. Each comes
    /// with its depth and its name in lower case.
    fn look_by_family(
        &self,
        lines: &[FunnelRow],
        drawn: Vec<AnyElement>,
    ) -> Vec<(usize, (String, AnyElement))> {
        let registry = self.settings.registry();
        let rows: Vec<(String, Option<String>, String, AnyElement)> = lines
            .iter()
            .zip(drawn)
            .map(|(row, drawn)| {
                (
                    row.row.id.clone(),
                    loof_settings_model::theme_editor::look::parent_of(registry, &row.row.id),
                    row.row.label.to_lowercase(),
                    drawn,
                )
            })
            .collect();
        loof_settings_model::object_page::family_order(
            rows,
            |row| row.0.clone(),
            |row| row.1.clone(),
            |row| row.2.clone(),
        )
        .into_iter()
        .map(|(depth, (_, _, label, row))| {
            let row = if depth == 0 {
                row
            } else {
                div()
                    .pl(px(crate::carve::options::page::CHILD_INDENT * depth as f32))
                    .child(row)
                    .into_any_element()
            };
            (depth, (label, row))
        })
        .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn look_part_tree(
        &mut self,
        t: &Tokens,
        selection: &Selection,
        part: &PartChip,
        depth: usize,
        stamp: &Stamp,
        seen: &mut HashSet<String>,
        arriving: Option<&str>,
        shown: &mut Vec<FunnelRow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (bool, Vec<AnyElement>) {
        let c = t.colors;
        let part_view = self.look.cache.funnel(&self.settings, stamp, &part.target);
        // The lines of the part are those of the funnel of its own target. `Module slots` takes
        // the ones its page keeps for a Status bar.
        let listed = if part_view.slots.is_empty() {
            &part_view.rows
        } else {
            &part_view.slots
        };
        // The parts of a part (`Indicators`: `Open window`, `Focus`, `Counter`), by name.
        // `Module slots` has the `Chip` of the page it shows, its switch in its title like any
        // other part's.
        let mut subs = sub_parts_of(&part_view, &part.node);
        subs.sort_by_key(|sub| sub.label.to_lowercase());
        // A row of a part of this part is listed there, even when the funnel of this one lists it
        // too (a value just set): a row does not move when it is changed.
        let mut below: HashSet<String> = HashSet::new();
        for sub in &subs {
            self.look_part_row_ids(sub, stamp, &mut below);
        }
        let mut lines: Vec<FunnelRow> = listed
            .iter()
            .filter(|row| !below.contains(&row.row.id) && seen.insert(row.row.id.clone()))
            .cloned()
            .collect();
        // A setting that waits for another one is not on the page meanwhile: a veil while
        // the material has none, the colour of a border of no width. A part left with nothing is
        // not drawn.
        lines.retain(|row| {
            !waits_for_a_parent(row) && !self.look_counter_leaves_out(selection, &row.row.id)
        });
        let theme_switch = lines
            .iter()
            .position(|row| is_part_switch(row, part))
            .map(|at| lines.remove(at));
        let hosted: Vec<(String, AnyElement)> = self
            .look_hosted_rows(t, selection, &part.node, None, cx)
            .into_iter()
            .filter(|(is_switch, ..)| !is_switch)
            .map(|(_, label, row)| (label, row))
            .collect();
        let empty = lines.is_empty() && subs.is_empty() && hosted.is_empty();
        let theme_switch = match theme_switch {
            // Nothing to unfold: the switch is a row like any other.
            Some(row) if empty => {
                let out = self.look_rows(std::slice::from_ref(&row), window, cx);
                shown.push(row);
                return (true, out);
            }
            other => other,
        };
        // The switch of the title wears its own mark: the title then says it once.
        let mut switch_marked = false;
        let head = match theme_switch {
            Some(row) => {
                let on = matches!(row.row.value.as_str(), "1" | "true");
                let page = self.carve.selection().clone();
                let keys = self.look_row_keys(&row.row);
                switch_marked = self.settings.theme_mark(&page, &row.row, &keys).is_some();
                let mark = self.look_target_of_id(t, &row.row.id, Some(String::new()), cx);
                let control = self.look_control(&row.row, None, window, cx);
                shown.push(row);
                Some((Some(mark), control, on))
            }
            None => self.look_hosted_switch(t, selection, &part.node, cx),
        };
        if empty && head.is_none() {
            return (false, Vec::new());
        }
        let on = !matches!(head, Some((_, _, false)));
        if let Some(key) = arriving
            && on
            && !self.look.open_parts.contains(&part.node)
            && self.look_part_holds(selection, part, stamp, key)
        {
            self.look_toggle_part(&part.node);
        }
        let open = on && self.look.open_parts.contains(&part.node);
        let marked = !open && self.look_part_marked(selection, part, stamp);
        let title = div()
            .id(SharedString::from(format!("look-part-fold-{}", part.node)))
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .min_h(px(32.))
            .border_1()
            .border_color(gpui::transparent_black())
            .rounded(px(t.radii.sm))
            .text_size(px(t.typography.small))
            .font_weight(if depth == 0 {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            })
            .text_color(if depth == 0 || !on {
                c.text_muted
            } else {
                c.text
            })
            // Off, nothing unfolds: no chevron, its place kept, and a dimmed name.
            .child(if on {
                icon(
                    if open {
                        Icon::ChevronDown
                    } else {
                        Icon::ChevronRight
                    },
                    px(14.),
                )
                .flex_none()
                .text_color(c.text_muted)
                .into_any_element()
            } else {
                div().flex_none().w(px(14.)).into_any_element()
            })
            .child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .when(!on, |label| label.opacity(0.55))
                    .child(SharedString::from(part.label.clone())),
            )
            // What the part is for: the chip of a module, which a Dock never draws, or what
            // a Dock or a Status bar keeps for it. A part of a part is for what its part is for.
            .children(
                part.word
                    .filter(|_| depth == 0)
                    .map(|word| word_pill(word, t)),
            )
            .when(marked && !switch_marked, |title| {
                title.child(loof_gpui_kit::row_window::RowSign::Own.render(t))
            });
        // A part that is off has nothing to set: its title does not unfold.
        let title = if on {
            let (entity, node) = (cx.entity(), part.node.clone());
            activatable_row(
                title.hover(move |style| style.text_color(c.text_strong)),
                t,
                move |_, cx| {
                    let node = node.clone();
                    entity.update(cx, |shell, cx| {
                        shell.look_toggle_part(&node);
                        cx.notify();
                    });
                },
            )
            .into_any_element()
        } else {
            title.into_any_element()
        };
        let (mark, switch) = match head {
            Some((mark, switch, _)) => (mark, Some(switch)),
            None => (None, None),
        };
        // The mark of the switch stands right after the title, as the dot of any section does, and
        // the rest of the line still unfolds the part.
        let rest = div()
            .id(SharedString::from(format!("look-part-rest-{}", part.node)))
            .flex_1()
            .min_h(px(32.))
            .when(on, |rest| {
                let (entity, node) = (cx.entity(), part.node.clone());
                rest.cursor_pointer().on_click(move |_, _, cx| {
                    let node = node.clone();
                    entity.update(cx, |shell, cx| {
                        shell.look_toggle_part(&node);
                        cx.notify();
                    });
                })
            });
        let mut out = vec![
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(6.))
                .min_h(px(34.))
                .border_b_1()
                .border_color(c.border_subtle)
                .child(title)
                .children(mark)
                .child(rest)
                .children(switch.map(|switch| div().flex_none().child(switch)))
                .into_any_element(),
        ];
        if !open {
            return (false, out);
        }
        let mut kids: Vec<AnyElement> = Vec::new();
        // Where an unfolded part writes.
        if let Some(writes) = part.writes {
            kids.push(muted_line(writes, t));
        }
        // Its rows first, by name, then its parts, by name (owner's review of 25 Nov).
        // A row that depends on another one of the part comes under it, as its child.
        let drawn = self.look_rows(&lines, window, cx);
        let mut blocks: Vec<(String, Vec<AnyElement>)> = hosted
            .into_iter()
            .map(|(label, row)| (label.to_lowercase(), vec![row]))
            .collect();
        for (depth, (label, row)) in self.look_by_family(&lines, drawn) {
            match blocks.last_mut() {
                Some(block) if depth > 0 => block.1.push(row),
                _ => blocks.push((label, vec![row])),
            }
        }
        blocks.sort_by(|a, b| a.0.cmp(&b.0));
        kids.extend(blocks.into_iter().flat_map(|(_, rows)| rows));
        shown.extend(lines);
        for sub in &subs {
            kids.extend(
                self.look_part_tree(
                    t,
                    selection,
                    sub,
                    depth + 1,
                    stamp,
                    seen,
                    arriving,
                    shown,
                    window,
                    cx,
                )
                .1,
            );
        }
        // The one way to the page of the part: for its states, or for the page it writes.
        let foot =
            if matches!(part.target.object(), CarveObject::AllModules) && part.writes.is_some() {
                Some((Icon::External, OPEN_ALL_MODULES))
            } else if matches!(&part_view.chips, Chips::States(states) if states.len() > 1) {
                Some((Icon::Vary, SET_PER_STATE))
            } else {
                None
            };
        if let Some((glyph, label)) = foot {
            let target = part.target.clone();
            kids.push(
                div()
                    .w_full()
                    .flex()
                    .justify_end()
                    .py(px(4.))
                    .child(press(
                        action_with_icon(
                            SharedString::from(format!("look-part-{}", part.node)),
                            glyph,
                            label,
                            t,
                        ),
                        t,
                        cx,
                        move |shell, _, cx| {
                            shell.look_goto(target.clone(), cx);
                        },
                    ))
                    .into_any_element(),
            );
        }
        out.push(
            div()
                .w_full()
                .flex()
                .flex_col()
                .pl(px(crate::carve::options::page::SECTION_BODY_INDENT))
                .children(kids)
                .into_any_element(),
        );
        (false, out)
    }

    /// The rows of the part and of its parts, by their key: a block by the key of each of its
    /// members, so that a member the page writes stays in its part.
    fn look_part_row_ids(&mut self, part: &PartChip, stamp: &Stamp, into: &mut HashSet<String>) {
        let view = self.look.cache.funnel(&self.settings, stamp, &part.target);
        into.extend(
            view.rows
                .iter()
                .chain(&view.slots)
                .flat_map(|row| row.members().map(str::to_owned).collect::<Vec<_>>()),
        );
        for sub in sub_parts_of(&view, &part.node) {
            self.look_part_row_ids(&sub, stamp, into);
        }
    }

    /// A sentence and the word that leads from it: `On a Dock, a module wears the tile of Items.` and
    /// `Open Items`. The word opens the selection it names, as a chip does.
    fn look_lead(
        &mut self,
        t: &Tokens,
        id: impl Into<ElementId>,
        lead: &Lead,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let target = lead.target.clone();
        div()
            .flex()
            .items_center()
            .gap(px(t.spacing.xs))
            .min_h(px(t.spacing.control_height_sm))
            .text_size(px(t.typography.small))
            .text_color(t.colors.text_muted)
            .child(
                div()
                    .min_w_0()
                    .ellipsis()
                    .child(SharedString::from(lead.text)),
            )
            .child(press(
                action(id, lead.action, t),
                t,
                cx,
                move |shell, _, cx| {
                    shell.look_goto(target.clone(), cx);
                },
            ))
            .into_any_element()
    }

    /// `Hidden: Open window is off in Options.` and `Turn on`: the option is written in the
    /// draft like a row of `Options` (one step of the history).
    fn look_hidden(&mut self, t: &Tokens, note: HiddenNote, cx: &mut Context<Self>) -> AnyElement {
        let (target, key, write) = (note.target, note.key, note.write);
        let turn_on = press(
            action("look-hidden-turn-on", note.action, t),
            t,
            cx,
            move |shell, _, cx| {
                shell.obj_write_field(&target, &key, write.clone(), cx);
            },
        )
        .into_any_element();
        band("look-band-hidden", &note.text, Some(turn_on), t)
    }

    /// The states of a part: `Rest`, `Attention`.
    fn look_chips(
        &mut self,
        t: &Tokens,
        chips: &Chips,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let Chips::States(states) = chips else {
            return None;
        };
        let mut row = div().flex().flex_wrap().items_center().gap(px(6.)).child(
            div()
                .w_full()
                .text_size(px(t.typography.small))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.text_muted)
                .child("States"),
        );
        for state in states {
            let target = state.target.clone();
            row = row.child(
                chip(
                    SharedString::from(format!("look-state-{}", state.key)),
                    &state.label,
                    state.selected,
                    t,
                )
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.look_goto(target.clone(), cx);
                })),
            );
        }
        Some(
            row.py(px(10.))
                .border_b_1()
                .border_color(t.colors.border_subtle)
                .into_any_element(),
        )
    }

    /// The funnel of `selection`, seen from the Look face whatever the face it is on.
    pub(crate) fn look_view_of(&mut self, selection: &Selection) -> Rc<FunnelView> {
        let stamp = Stamp::of(&self.settings);
        let look = selection.clone().with_face(Face::Look);
        self.look.cache.funnel(&self.settings, &stamp, &look)
    }

    /// What the `Look` tab says the rows reach: the current level, or the type's. Nothing when the
    /// segment of the fixed line already says it.
    pub(crate) fn look_reach_label(&mut self, selection: &Selection) -> Option<String> {
        // The object writes its layer: the tab says which.
        if let Some(loof_settings_model::layer_mode::ObjectLayer::Writing { layer, .. }) =
            self.settings.object_layer_view(selection)
        {
            return Some(layer.name);
        }
        let view = self.look_view_of(selection);
        let levels = &view.levels;
        match levels.segments.len() {
            0 => selection
                .object()
                .look_reach(&|module_type| self.obj_module_label(module_type)),
            2 => levels
                .segments
                .iter()
                .find(|segment| segment.selected)
                .map(|segment| segment.label.clone()),
            _ => None,
        }
    }

    /// Unfolds a part of an object, or folds it; the others stay as they are. The choice is
    /// kept for the next visit, in the Settings preferences.
    fn look_toggle_part(&mut self, node: &str) {
        if !self.look.open_parts.remove(node) {
            self.look.open_parts.insert(node.to_owned());
        }
        super::store_open_parts(&self.look.open_parts);
    }

    /// The fixed line of `Look`. Two levels: the way to the narrower one, or back, beside `Essential
    /// · All`. More: their segment on its own line (`[All popups][Flyout][Overlay][Panel]`). The
    /// segment changes the level and never navigates.
    pub(crate) fn look_fixed_line(
        &mut self,
        t: &Tokens,
        selection: &Selection,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let view = self.look_view_of(selection);
        let levels = &view.levels;
        let two = levels.segments.len() == 2;
        // In the full window each kind of popup is a line of the sidebar: the segment is the
        // column's alone, which has no sidebar.
        let tool = (levels.segments.len() > 2 && !self.is_extended()).then(|| {
            let entity = cx.entity();
            let targets: Vec<(String, Reach)> = levels
                .segments
                .iter()
                .map(|segment| (segment.key.clone(), segment.reach.clone()))
                .collect();
            let selected = levels
                .segments
                .iter()
                .find(|segment| segment.selected)
                .map(|segment| segment.key.clone())
                .unwrap_or_default();
            Segmented::new("look-levels")
                .fill()
                .accent()
                .choices(levels.segments.iter().map(|segment| {
                    // A narrower level that keeps values of its own carries the disc.
                    let label = if segment.owned {
                        format!("{} ●", segment.label)
                    } else {
                        segment.label.clone()
                    };
                    Choice::new(segment.key.clone(), label)
                }))
                .selected(selected)
                .on_select(move |key, _, cx| {
                    let reach = targets
                        .iter()
                        .find(|(own, _)| own == key)
                        .map(|(_, reach)| reach.clone());
                    if let Some(reach) = reach {
                        entity.update(cx, |shell, cx| shell.look_set_reach(reach, cx));
                    }
                })
        });
        let _ = two;
        let switch = self.look_scope_switch(cx);
        // The Popups are set with their result in sight: the Scratchpad shows them live.
        let pad = (selection.object() == &Object::Popups).then(|| self.look_scratchpad_word(t, cx));
        Some(
            div()
                .relative()
                .flex()
                .flex_none()
                .flex_col()
                .gap(px(t.spacing.xs))
                .px(px(t.spacing.page_padding))
                .pb(px(t.spacing.sm))
                .border_b_1()
                .border_color(t.colors.border_subtle)
                .children(tool)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(t.spacing.sm))
                        .child(div().min_w_0().children(pad))
                        .child(switch),
                )
                .into_any_element(),
        )
    }

    /// `Open scratchpad`, or `Close scratchpad` once it is: a word of the fixed line of the Popups.
    fn look_scratchpad_word(&mut self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        press(
            action_with_icon(
                "look-scratchpad",
                Icon::Scratchpad,
                if self.look.scratchpad {
                    "Close scratchpad"
                } else {
                    "Open scratchpad"
                },
                t,
            )
            .tooltip(tooltip_text(SCRATCHPAD_TIP)),
            t,
            cx,
            |shell, _, cx| shell.look_toggle_scratchpad(cx),
        )
        .into_any_element()
    }

    /// The question of a level: what it costs, `Cancel`, and the level. It hangs under its line.
    pub(crate) fn look_prompt_panel(
        &mut self,
        t: &Tokens,
        text: String,
        confirm: String,
        on_confirm: impl Fn(&mut Shell, &mut Context<Shell>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = t.colors;
        let confirm = {
            let entity = cx.entity();
            loof_gpui_kit::button::Button::new("look-level-confirm", SharedString::from(confirm))
                .small()
                .on_click(move |_, cx| {
                    entity.update(cx, |shell, cx| {
                        shell.look.level_prompt = false;
                        on_confirm(shell, cx);
                    });
                })
        };
        let cancel = {
            let entity = cx.entity();
            loof_gpui_kit::button::Button::new("look-level-cancel", "Cancel")
                .small()
                .ghost()
                .on_click(move |_, cx| {
                    entity.update(cx, |shell, cx| {
                        shell.look.level_prompt = false;
                        cx.notify();
                    });
                })
        };
        gpui::deferred(
            div()
                .absolute()
                .top_full()
                .left(px(t.spacing.page_padding))
                .right(px(t.spacing.page_padding))
                .child(
                    div()
                        .id("look-level-prompt")
                        .occlude()
                        .flex()
                        .flex_col()
                        .gap(px(t.spacing.sm))
                        .p(px(10.))
                        .border_1()
                        .border_color(c.border)
                        .rounded(px(t.radii.md))
                        .bg(c.overlay)
                        .shadow(vec![t.shadows.overlay.clone()])
                        .text_size(px(t.typography.small))
                        .text_color(c.text)
                        .on_mouse_down_out(cx.listener(|shell, _, _, cx| {
                            shell.look.level_prompt = false;
                            cx.notify();
                        }))
                        .child(SharedString::from(text))
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap(px(t.spacing.xs))
                                .child(cancel)
                                .child(confirm),
                        ),
                ),
        )
        .with_priority(4)
        .into_any_element()
    }

    /// What the page has to say of its level, over the settings: the sentence of a page with no
    /// choice and no tab to say it. Nothing about inheritance: the row window says it.
    pub(crate) fn look_level_notes(
        &mut self,
        t: &Tokens,
        selection: &Selection,
    ) -> Option<AnyElement> {
        let view = self.look_view_of(selection);
        let levels = &view.levels;
        let mut notes: Vec<AnyElement> = Vec::new();
        if levels.segments.is_empty() && selection.faces().len() < 2 && !levels.says.is_empty() {
            notes.push(muted_line(&levels.says, t));
        }
        (!notes.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(px(t.spacing.xxs))
                .children(notes)
                .into_any_element()
        })
    }

    /// The rows of the funnel.
    fn look_rows(
        &mut self,
        rows: &[FunnelRow],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        for row in rows {
            if let Some(block) = &row.block {
                self.look
                    .blocks
                    .insert(row.id.clone(), block.members.clone());
                self.look.block_rows.insert(row.id.clone(), row.clone());
            }
        }
        rows.iter()
            .map(|row| self.look_row(&row.row, window, cx))
            .collect()
    }

    /// The inspector of `view`, as the body of the window.
    pub(super) fn look_inspector(
        &mut self,
        view: &FunnelView,
        selection: &Selection,
        stamp: &Stamp,
        notices: Notices,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Body {
        let t = tokens(cx);
        // Inside the `Appearance` section the notices are in its title line, not here.
        let notices: Vec<AnyElement> = match notices {
            Notices::InTitle => Vec::new(),
            Notices::InBody => self
                .look_notices(view.band.as_ref(), selection, stamp)
                .iter()
                .map(|notice| self.look_notice_band(notice, &t, cx))
                .collect(),
        };
        let phrase = (!view.phrase.is_empty()).then(|| {
            div()
                .pb(px(6.))
                .child(muted_line(&view.phrase, &t))
                .into_any_element()
        });
        // What the page sets is not drawn while an option of the module is off (asked of the draft of
        // the configuration each frame: the cached funnel does not follow it).
        let hidden = self
            .settings
            .hidden_note(selection)
            .map(|note| self.look_hidden(&t, note, cx));
        // What a Dock wears in place of this page's chip, with the way to it.
        let lead = view
            .lead
            .as_ref()
            .filter(|_| !matches!(selection.object(), CarveObject::AllModules))
            .map(|lead| self.look_lead(&t, "look-lead-open-items", lead, cx));
        let chips = self.look_chips(&t, &view.chips, cx);
        self.look.blocks.clear();
        self.look.block_rows.clear();
        if !std::mem::replace(&mut self.look.parts_loaded, true) {
            self.look.open_parts = super::load_open_parts();
        }
        // An icon treatment is shown in its part, never above the parts, even when the layer of the
        // page writes it.
        let mut page_rows: Vec<FunnelRow> = if selection.part().is_none() {
            // A row that a part holds is in its part and nowhere else (owner's review of 25 Nov:
            // `Material` is found under `Background`): the object lists what no part holds. A row
            // then does not move when it is set either.
            let mut held: HashSet<String> = HashSet::new();
            if let Chips::Parts { parts, .. } = &view.chips {
                for part in parts {
                    self.look_part_row_ids(part, stamp, &mut held);
                }
            }
            view.rows
                .iter()
                .filter(|row| !icon_treatment::is_treatment_key(&row.row.id))
                .filter(|row| !row.members().any(|member| held.contains(member)))
                .cloned()
                .collect()
        } else {
            view.rows.clone()
        };
        // By name, as everywhere on the page; a setting that waits for another one is not listed, and
        // one that depends on another row comes under it.
        page_rows.retain(|row| {
            !waits_for_a_parent(row) && !self.look_counter_leaves_out(selection, &row.row.id)
        });
        let mut shown: Vec<FunnelRow> = page_rows.clone();
        let drawn = self.look_rows(&page_rows, window, cx);
        let mut rows: Vec<AnyElement> = self
            .look_by_family(&page_rows, drawn)
            .into_iter()
            .map(|(_, (_, row))| row)
            .collect();
        // What all the modules share: its lines, then its `Chip`, a part like any
        // other with its switch in its title, then what a Dock wears instead and where a
        // difference is made.
        let shared =
            matches!(selection.object(), CarveObject::AllModules) && selection.part().is_none();
        // An object's parts follow its rows. Each unfolds in place on its title line, several at a
        // time, and shows all it holds; what is unfolded is remembered.
        if selection.part().is_none()
            && let Chips::Parts { parts, .. } = &view.chips
        {
            // `Open in…` led to a row of a part: what holds it unfolds, once (the row then signals
            // itself).
            let arriving = self.page_arrival_unfold();
            let mut seen: HashSet<String> =
                page_rows.iter().map(|row| row.row.id.clone()).collect();
            // What holds one row only (a switch) first, then the parts; each by name (owner's
            // review of 25 Nov).
            let mut trees: Vec<(bool, String, Vec<AnyElement>)> = Vec::new();
            for part in parts {
                let (simple, tree) = self.look_part_tree(
                    &t,
                    selection,
                    part,
                    0,
                    stamp,
                    &mut seen,
                    arriving.as_deref(),
                    &mut shown,
                    window,
                    cx,
                );
                trees.push((simple, part.label.to_lowercase(), tree));
            }
            trees.sort_by(|a, b| (!a.0, &a.1).cmp(&(!b.0, &b.1)));
            rows.extend(trees.into_iter().flat_map(|(_, _, tree)| tree));
        }
        if shared {
            if let Some(lead) = view.lead.as_ref() {
                rows.push(self.look_lead(&t, "look-lead-open-items", lead, cx));
            }
            rows.push(muted_line(DIFFERENT_ON_SOME, &t));
        }
        // The page of a part of a module that has parts of its own lists them before its settings.
        if let Some(part) = selection
            .part()
            .filter(|_| selection.object().module_type_key().is_some())
        {
            let own = sub_parts_of(view, part);
            let mut seen = HashSet::new();
            let mut lines: Vec<AnyElement> = Vec::new();
            for sub in &own {
                lines.extend(
                    self.look_part_tree(
                        &t, selection, sub, 1, stamp, &mut seen, None, &mut shown, window, cx,
                    )
                    .1,
                );
            }
            // The page of a part that hosts configuration rows opens on them.
            lines.extend(
                self.look_hosted_rows(&t, selection, part, None, cx)
                    .into_iter()
                    .map(|(_, _, row)| row),
            );
            lines.append(&mut rows);
            rows = lines;
        }
        // A module whose glyph a pack or a free icon draws opens its page on the `Icons` line:
        // one line that opens the icon modal, not the keys it writes.
        if selection.part().is_none()
            && !shared
            && let Some(kind) = selection.object().module_type_key().and_then(|kind| {
                use loof_settings_model::theme_editor::look::{ICON_MODULES, ICON_ONLY};
                ICON_MODULES
                    .iter()
                    .chain(&ICON_ONLY)
                    .find(|own| **own == kind)
            })
            // In a Dock, the modal shows the module on its tile.
            && let dock = selection.object().kind()
                == Some(loof_settings_model::nav::ObjectKind::Dock)
            && let Some(line) =
                self.look_module_icons_row(&t, kind, dock, window.scale_factor(), cx)
        {
            rows.insert(0, line);
        }
        // The System menu: its button's `Icons` line with the icons of its actions right
        // under it, as its children (owner's acceptance of 16 Dec); Start: its `Icons` line, which no
        // pack draws.
        if selection.part().is_none() && !shared {
            let scale = window.scale_factor();
            match selection.object().module_type_key() {
                Some("system_menu") => {
                    let button = loof_settings_model::theme_editor::look::system_icons::SYSTEM_MENU;
                    let dock = selection.object().kind()
                        == Some(loof_settings_model::nav::ObjectKind::Dock);
                    let mut at = 0;
                    if let Some(line) = self.look_module_icons_row(&t, button, dock, scale, cx) {
                        rows.insert(0, line);
                        at = 1;
                    }
                    let children = self
                        .look_system_actions(&t, selection, scale, cx)
                        .into_iter()
                        .map(|line| {
                            div()
                                .pl(px(crate::carve::options::page::CHILD_INDENT))
                                .child(line)
                                .into_any_element()
                        });
                    rows.splice(at..at, children);
                }
                Some("start") => {
                    let line = self.look_start_row(&t, scale, cx);
                    rows.insert(0, line);
                }
                _ => {}
            }
        }
        // The Effects of a page with no section of its own for them: a part like the others.
        if !view.effects.is_empty() && !super::row_view::on_object_page(selection.object()) {
            let part = self.look_effects_part(&t, &view.effects, selection, cx);
            rows.extend(part);
        }
        if rows.is_empty() {
            rows.push(muted_line("Nothing to set here yet.", &t));
        }
        let content = div()
            .id("look-inspector")
            .w_full()
            .flex()
            .flex_col()
            .gap(px(4.))
            .children(notices)
            .children(phrase)
            .children(lead)
            .children(hidden)
            .children(chips)
            .child(div().flex().flex_col().children(rows));
        Body::Scroll {
            content: content.into_any_element(),
            pinned: None,
        }
    }
}

/// The inspector of the selection: the funnel of the model, painted.
pub(super) fn render(
    shell: &mut Shell,
    selection: &Selection,
    stamp: &Stamp,
    notices: Notices,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> Body {
    let view = shell.look.cache.funnel(&shell.settings, stamp, selection);
    shell.look_inspector(&view, selection, stamp, notices, window, cx)
}

/// Where the inspector says what the documents behind the page say ([`Notice`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Notices {
    /// Bands over the rows: the page has no title line to carry them.
    InBody,
    /// The page is the `Appearance` section of an object: its title line carries them, and the body
    /// has none, so that a notice coming or going moves nothing.
    InTitle,
}

#[cfg(test)]
mod effects_band_tests {
    use super::*;

    /// The state is said once, by the switch or by the words.
    #[test]
    fn a_row_with_a_switch_does_not_say_its_state_in_words_too() {
        assert_eq!(effect_detail("On here", true), None);
        assert_eq!(
            effect_detail("On in Flyouts, Panels and Overlays", true),
            Some("On in Flyouts, Panels and Overlays")
        );
        assert_eq!(effect_detail("Off for this Dock", true), None);
        assert_eq!(effect_detail("Off", false), Some("Off"));
        assert_eq!(effect_detail("On here", false), Some("On here"));
    }
}

#[cfg(test)]
mod notice_tests {
    use super::*;
    use crate::carve::look::cache::LayerNote;
    use loof_settings_model::theme_editor::look::{InstanceNote, NoteKeeper};

    fn bands() -> Bands {
        Bands {
            layer: Some(LayerNote {
                text: "Editing the layer Frosted".to_owned(),
                back: "Back to Daylight".to_owned(),
                base: "daylight".to_owned(),
            }),
            instances: Some(InstanceNote {
                text: "main keeps its own setting for Liquid".to_owned(),
                action: "Review",
                names: vec!["main".to_owned()],
                review: Selection::new(CarveObject::instance(ObjectKind::Dock, "main"))
                    .designated(),
                keepers: vec![NoteKeeper {
                    kind: ObjectKind::Dock,
                    name: "main".to_owned(),
                    labels: vec!["Liquid".to_owned()],
                }],
            }),
        }
    }

    fn writes() -> LayerBand {
        LayerBand {
            layer_id: "wide".to_owned(),
            layer_name: "Wide dock".to_owned(),
            text: "Wide dock writes part of this".to_owned(),
            action: "Open",
        }
    }

    /// What the documents behind a page say is a list of one-line notices, in the order they
    /// were drawn as bands, each with its action, for the title line of `Appearance` to carry.
    #[test]
    fn the_notices_of_a_page_are_one_line_each_with_their_action() {
        let notices = notices_of(&bands(), Some(&writes()), &CarveObject::Root);
        let said: Vec<(&str, &str)> = notices
            .iter()
            .map(|notice| (notice.text.as_str(), notice.action.as_str()))
            .collect();
        assert_eq!(
            said,
            [
                ("Editing the layer Frosted", "Back to Daylight"),
                ("main keeps its own setting for Liquid", "Review"),
                ("Wide dock writes part of this", "Open"),
            ]
        );
        assert!(notices.iter().all(|notice| !notice.text.contains('\n')));
        assert_eq!(notices[2].run, NoticeRun::OpenBase("wide".to_owned()));
        assert!(matches!(notices[1].run, NoticeRun::Review(_)));
        // No two notices share an element.
        let mut ids: Vec<&str> = notices.iter().map(|notice| notice.id).collect();
        ids.dedup();
        assert_eq!(ids.len(), 3);
    }

    /// On the page of a Bar, a Dock or a placed module the ring of each row says who keeps their
    /// own look: nothing sends to `Review`.
    #[test]
    fn an_object_page_does_not_say_who_keeps_their_own_look() {
        let dock = CarveObject::instance(ObjectKind::Dock, "main");
        let notices = notices_of(&bands(), None, &dock);
        assert_eq!(notices.len(), 1);
        assert!(notices.iter().all(|notice| notice.action != "Review"));
        assert!(notices_of(&Bands::default(), None, &dock).is_empty());
    }

    /// The note is said only where what the instances keep is set: the page of the popups,
    /// which no instance's layer reaches, says nothing of a Dock; the Theme's own page does.
    #[test]
    fn the_note_of_who_keeps_their_own_look_is_said_only_where_it_applies() {
        let review = |page: &CarveObject| {
            notices_of(&bands(), None, page)
                .iter()
                .any(|notice| notice.action == "Review")
        };
        assert!(!review(&CarveObject::Popups));
        assert!(!review(&CarveObject::Launcher));
        assert!(review(&CarveObject::Root));
        let note = bands().instances.expect("the note");
        assert!(
            note.on_page(&CarveObject::Type {
                kind: ObjectKind::StatusBar
            })
            .is_none(),
            "the Bars say nothing of a Dock"
        );
    }

    /// The notice is in the title line of `Appearance`, never over its rows: the section asks
    /// the face for its body with the notices left out.
    #[test]
    fn the_body_of_appearance_is_asked_for_with_no_notice() {
        let page = include_str!("../options/page.rs");
        assert!(page.contains("look::inspector::Notices::InTitle"));
        assert!(page.contains("self.look_title_notices(selection, t, cx)"));
        // The plain `render`, with bands over the rows, is the other pages'.
        assert!(!page.contains("look::render(self"));
    }

    #[test]
    fn the_title_line_notice_is_cut_with_an_ellipsis_and_says_it_all_in_a_tooltip() {
        let source = include_str!("inspector.rs");
        let at = source
            .find("fn look_title_notices")
            .expect("the title line notice");
        let body = &source[at..];
        let body = &body[..body.find("\n    }").expect("end of the function")];
        assert!(body.contains(".ellipsis()"));
        assert!(body.contains(".tooltip(tooltip_text("));
    }
}

#[cfg(test)]
mod scope_switch_tests {
    use super::scope_switch_text;

    #[test]
    fn the_way_back_reads_as_a_way_back() {
        assert_eq!(scope_switch_text(), "All settings \u{203a}");
    }
}

/// The key an arrival on the line of the Effect `id` carries.
fn effect_arrival_key(id: &str) -> String {
    format!("effect:{id}")
}
