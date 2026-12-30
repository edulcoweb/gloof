//! The `Theme` page, the root of the editor, one page with no tabs: the recipe
//! under the words of the redesign, then, in the compact form, the objects.
//!
//! ```text
//! Changes apply everywhere: every bar, dock and popup.
//! [card] Gloof   [Edit] [Duplicate] [Share]       [Change Theme]   the showcase
//!                                                    All settings     the Theme's own keys
//!  ●  ◯  Colors                               ▮ #ca90d3   ›     one open at a time
//!        (o)(o)(o)   [⌖ Picker]   [▮ Custom… ⌄]             the accent, then the palette
//!        Accent scale · Status colors · Planes · Text       (Text is the color of the text)
//!     ▧  Background                           Windows Blur   ›     the material, its transparency
//!     ◜  Corners                                     10 px   ›
//!     ▦  Density                                    Normal   ›
//! Text size                                                       one setting of the Theme
//!        Text size                                   13 px
//!     ⬡  Icons                                       Lucide  ›     a modal
//! Appearance                                                      links only: the `Appearance`
//!     Docks ›   Bars ›   Popups ›   Launcher ›                     of each kind of surface
//! Layers                                     Manage layers       the layers no object owns
//!        Frosted                                       [on]
//! Bars ›                                            [+ Add]     compact form only: the column's
//!     Top bar ›                                                    objects; the head opens `All
//! Docks ›                                           [+ Add]     bars`, `Add` the sheet
//!     Bottom dock ›
//! On desktop
//!     Modules ›   Popups ›   Launcher ›
//! ───────────────────────────────────────────────────────────────
//! [            Library            ]                         fixed above the footer
//! ```
//!
//! A decision is set by the writers of the model ([`DecisionWrite`]): the palette generator for the
//! accent (each other color of `Palette` is one setting, written as a row's), the `scale` macro for the roundness, the `preset` macro for the density; Material is the
//! material of the shared background, one setting, with the material grid and its availability. Each
//! write is one step of the history (the setting that stands for the decision is the property of the
//! step). Unfolded, a decision lists its exceptions: a setting written in the document that no
//! longer follows it. A click on one opens its place with `Why this value` already open.
//!
//! A decision and the lines under it wear the mark of inheritance: the ring when a Bar or a
//! Dock, or all of them, keeps another value of the setting instead of following it, with its bubble
//! and its actions. The page of the Theme is the top of every ladder: no line wears the dot, and no
//! line opens `Why` from its name.

use gpui::{
    AnyElement, Context, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::*, px,
};
use loof_gpui_kit::color_picker::ColorPicker;
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::focus::{activatable_row, focus_ring};
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::interaction::event_is_activation;
use loof_gpui_kit::slider::Slider;
use loof_gpui_kit::switch::Switch;
use loof_gpui_kit::tokens::{Tokens, format_hex, parse_hex, tokens};
use loof_gpui_kit::tooltip::tooltip_text;
use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::nav::{self, ObjectKind};
use loof_settings_model::object_page::Section;
use loof_settings_model::theme_editor::look::{
    ACCENT, Decision, DecisionKind, Exception, FRAME_BORDER_PARAMS, GlassGroup, Lever, PLANES,
    Reading, Recipe, RowModel, STATUS, STEPS, TEXTS, THEME_LEVERS, build_row, contrast_alert,
    glass_groups, glass_rows, hex_of, link_of, row_label, status_match, step_number,
};

use super::cache::Stamp;
use super::inspector::{
    action, action_with_icon, group_head, group_title, muted_line, press, scope_switch_line,
};
use super::row_view::layout;
use super::{Body, DecisionWrite};
use crate::app::Shell;
use crate::carve::arrival::{arrived_row, section_arrival_key};
use crate::kinds::split_number;
use crate::theme::{Control, decimals_for};

/// The width of the thumb column of a recipe line (the drawing of the decision).
const THUMB: (f32, f32) = (28., 24.);

/// What the group `Layers` of the Theme says when no layer is on (the layers have their
/// page under Theme, no longer the Library).
const ADDONS_NONE: &str = "Small styles on top of the Theme.";

/// The color a reading is painted with, when it is one.
pub(super) fn swatch_color(reading: &Reading) -> Option<Hsla> {
    let hex = reading.swatch.as_deref().and_then(hex_of).or_else(|| {
        reading
            .detail
            .as_deref()?
            .split_whitespace()
            .find(|word| word.starts_with('#'))
            .map(str::to_owned)
    })?;
    Some(parse_hex(&hex)?.into())
}

/// A small square of color, with the checker of a translucent one left to the surface under it.
pub(super) fn swatch_chip(color: Hsla, t: &Tokens) -> AnyElement {
    div()
        .flex_none()
        .size(px(14.))
        .rounded(px(4.))
        .border_1()
        .border_color(t.colors.border)
        .bg(color)
        .into_any_element()
}

/// Two `#rrggbb` are the same color to the eye: each channel within two steps (the palette
/// round-trips through OKLCH).
fn same_color(a: &str, b: &str) -> bool {
    match (parse_hex(a), parse_hex(b)) {
        (Some(a), Some(b)) => {
            let near = |x: f32, y: f32| (x - y).abs() * 255. <= 2.;
            near(a.r, b.r) && near(a.g, b.g) && near(a.b, b.b)
        }
        _ => false,
    }
}

/// The name a status color goes by in Carve.
fn status_label(id: &str) -> &'static str {
    match id {
        "palette.feedback.ok" => "OK",
        "palette.feedback.warn" => "Warning",
        "palette.feedback.danger" => "Error",
        _ => "Info",
    }
}

/// The name under a tile of Planes or Text: the registry's, without `text` under the head `Text`.
fn tile_label(id: &str) -> &'static str {
    match id {
        "palette.plane.bg" => "Background",
        "palette.plane.surface" => "Surface",
        "palette.plane.raised" => "Raised",
        "palette.text.strong" => "Strong",
        "palette.text.default" => "Body",
        _ => "Muted",
    }
}

/// `#rrggbb`, or `#rrggbbaa` for a translucent color (Daylight's planes).
fn format_rgba(color: gpui::Rgba) -> String {
    let hex = format_hex(color);
    if color.a >= 0.999 {
        hex
    } else {
        format!("{hex}{:02x}", (color.a.clamp(0., 1.) * 255.).round() as u8)
    }
}

/// The head of a group of the palette: `Accent scale`, `Planes`.
fn group_head_text(text: &'static str, t: &Tokens) -> AnyElement {
    div()
        .text_size(px(t.typography.small))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.colors.text_muted)
        .child(text)
        .into_any_element()
}

/// The name under a color of the palette. `unlinked`: the step no longer follows the accent, and
/// carries the `Unlink` glyph before its number. A swatch has no window of
/// its own: it is not a row of a page.
fn palette_name(id: &'static str, name: &str, unlinked: bool, t: &Tokens) -> AnyElement {
    let c = t.colors;
    div()
        .id(SharedString::from(format!("look-palette-name-{id}")))
        .flex()
        .items_center()
        .gap(px(3.))
        .px(px(2.))
        .text_size(px(t.typography.caption))
        .text_color(c.text_muted)
        .children(unlinked.then(|| icon(Icon::Unlink, px(11.)).text_color(c.control_border_rest)))
        .child(SharedString::from(name.to_owned()))
        .into_any_element()
}

/// A swatch of the accent: one click writes it as the accent (a whole gesture), whichever group it
/// is in. The chosen swatch has a ring around it, apart from its own edge. `tip` is its tooltip: the
/// code of the color of the wallpaper.
fn accent_dot(
    group: &str,
    hex: String,
    tip: String,
    pressed: bool,
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let c = t.colors;
    let color: Hsla = parse_hex(&hex).map(Into::into).unwrap_or(c.primary_500);
    let id = SharedString::from(format!("{group}-{hex}"));
    div()
        .id(id)
        .p(px(2.))
        .rounded_full()
        .border_2()
        .border_color(if pressed {
            c.primary_400
        } else {
            loof_gpui_kit::tokens::transparent()
        })
        .cursor_pointer()
        .tooltip(loof_gpui_kit::tooltip::tooltip_text(tip))
        .on_click(cx.listener(move |shell, _, _, cx| {
            let with_status = shell.look_status_match();
            shell.look_decide(
                DecisionWrite::Accent {
                    anchor: hex.clone(),
                    with_status,
                },
                true,
                cx,
            );
        }))
        .child(
            div()
                .size(px(20.))
                .rounded_full()
                .border_1()
                .border_color(c.border)
                .bg(color)
                .hover(move |style| style.border_color(c.text_muted)),
        )
}

/// The radius a reading such as `10 px` says, for the drawing of a corner.
fn radius_of(reading: &str) -> f32 {
    reading
        .split_whitespace()
        .next()
        .and_then(|number| number.parse::<f32>().ok())
        .unwrap_or(if reading == "Pill" { THUMB.1 } else { 0. })
}

/// The steps of the radius other than the default, which the slider of Frame sets.
const ROUNDNESS_STEPS: [&str; 3] = ["shape.radius-sm", "shape.radius-lg", "shape.radius-pill"];

/// The chevron of a decision.
const CHEVRON: f32 = 14.;

/// What the chevron of a decision takes before its drawing, the border of its line included: a line
/// without one that stands under the decisions starts there, so that their icons share a column.
const CHEVRON_COLUMN: f32 = 1. + CHEVRON + layout::GAP;

/// What a line of `Objects` shows.
struct PlaceRow {
    id: SharedString,
    /// How far the line stands in: [`CHEVRON_COLUMN`] among the decisions, nothing in the tree.
    inset: f32,
    /// The icon; a line under a heading of the tree has none, and sits under the heading's name.
    place: Option<Icon>,
    label: String,
    /// An object in standby: its name is dimmed, like a module in standby on the band.
    standby: bool,
    /// A word after the name: `Off` for the Launcher while it is off.
    state: Option<&'static str>,
    /// The Status bar or the Dock the line stands for: a Tab stop, whose right click, Menu key
    /// or `Shift+F10` opens the entries of its `⋯`, the root having none.
    menu: Option<Object>,
}

impl Shell {
    /// The icon of an object of the root page.
    fn look_object_icon(object: &Object) -> Icon {
        match object {
            Object::Launcher => Icon::NavLauncher,
            Object::Popups => Icon::NavPopups,
            Object::Modules | Object::AllModules => Icon::NavPackage,
            Object::Composition => Icon::Layers,
            _ => match object.kind() {
                Some(ObjectKind::StatusBar) => Icon::NavStatusBars,
                _ => Icon::NavDocks,
            },
        }
    }

    /// The selection an entry of `Objects` leads to. A Status bar or a Dock opens on its first
    /// instance (the Theme styles the type, the instance is what `+ Add module` adds to), the
    /// popups, the Launcher and the list of the modules on their own.
    pub(crate) fn look_object_selection(&self, node: &str) -> Selection {
        let first = |kind: ObjectKind| {
            nav::object_instances(self.settings.config().draft(), kind)
                .into_iter()
                .next()
                .map_or(Object::Type { kind }, |name| Object::instance(kind, name))
        };
        let object = match node {
            "bar" => first(ObjectKind::StatusBar),
            "dock" => first(ObjectKind::Dock),
            "surfaces" => Object::Popups,
            "launcher" => Object::Launcher,
            _ => Object::Modules,
        };
        Selection::new(object)
    }

    /// The place of a setting in the funnel (`dock.frame.border.color` is the Dock › Frame), or
    /// `None` for a setting no object owns (the palette).
    pub(crate) fn look_place_of(&self, id: &str) -> Option<Selection> {
        let mut segments = id.split('.');
        let (head, second) = (segments.next()?, segments.next());
        let object = match head {
            "bar" => self.look_object_selection("bar").object().clone(),
            "dock" => self.look_object_selection("dock").object().clone(),
            "surfaces" => Object::Popups,
            "launcher" => Object::Launcher,
            "modules" => match second {
                Some("common") | None => Object::AllModules,
                Some(module) => Object::module_type(module),
            },
            _ => return None,
        };
        let mut selection = Selection::new(object);
        selection.descend_part(id);
        Some(selection)
    }

    /// A click on an exception: its place opens, with the window of its row already open on it.
    pub(crate) fn look_open_exception(&mut self, id: &str, cx: &mut Context<Self>) {
        let place = self.look_place_of(id);
        if let Some(place) = place {
            self.carve.select(place);
        }
        self.row_window_follow(crate::carve::row_window::real::look_row_id(id));
        self.look.every.open = None;
        cx.notify();
    }

    /// `More exceptions`: the table, on the exceptions of the decision alone.
    pub(crate) fn look_more_exceptions(&mut self, kind: DecisionKind, cx: &mut Context<Self>) {
        let selection = self.carve.selection().clone();
        self.look.every.open = Some(selection);
        self.look.every.only = Some(kind);
        cx.notify();
    }

    fn look_toggle_decision(&mut self, kind: DecisionKind, cx: &mut Context<Self>) {
        self.look.open = if self.look.open == Some(kind) {
            None
        } else {
            Some(kind)
        };
        cx.notify();
    }

    /// The thumb of a decision, 28 by 24: what the decision looks like.
    fn look_decision_thumb(&self, decision: &Decision, t: &Tokens) -> AnyElement {
        let c = t.colors;
        let frame = div()
            .flex_none()
            .relative()
            .w(px(THUMB.0))
            .h(px(THUMB.1))
            .flex()
            .items_center()
            .justify_center();
        match decision.kind {
            DecisionKind::Accent => {
                let color = swatch_color(&decision.reading).unwrap_or(c.primary_500);
                frame
                    .child(div().size(px(18.)).rounded_full().bg(color))
                    .into_any_element()
            }
            DecisionKind::Frame => {
                let radius = radius_of(&decision.reading.text).min(THUMB.1 - 6.);
                frame
                    .child(
                        div()
                            .size(px(18.))
                            .border_t_2()
                            .border_l_2()
                            .border_color(c.text_strong)
                            .rounded_tl(px(radius)),
                    )
                    .into_any_element()
            }
            DecisionKind::Density => {
                let squares = (0..3).map(|_| div().size(px(6.)).rounded(px(2.)).bg(c.primary_500));
                frame
                    .child(div().flex().items_end().gap(px(2.)).children(squares))
                    .into_any_element()
            }
            DecisionKind::Material => frame
                .child(
                    div()
                        .relative()
                        .size_full()
                        .rounded(px(5.))
                        .border_1()
                        .border_color(c.border)
                        .bg(c.surface)
                        .child(
                            div()
                                .absolute()
                                .left(px(3.))
                                .right(px(3.))
                                .bottom(px(3.))
                                .h(px(9.))
                                .rounded(px(3.))
                                .border_1()
                                .border_color(c.text_muted)
                                .bg(c.control_bg_hover),
                        ),
                )
                .into_any_element(),
            DecisionKind::Icons => frame
                .child(icon(Icon::Shapes, px(16.)).text_color(c.text_muted))
                .into_any_element(),
        }
    }

    /// The line of a decision.
    fn look_decision_row(
        &mut self,
        t: &Tokens,
        decision: &Decision,
        open: bool,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = t.colors;
        let kind = decision.kind;
        let param = kind.param_id();
        // The title of a decision is a reminder (owner's review of 25 Nov): the mark of its setting
        // is on the line of the setting, in its panel, and nothing here says a change is not saved,
        // which the review of `Save` lists.
        let mark = div().flex_none().w(px(layout::MARK)).into_any_element();
        let value = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(t.typography.small))
            .text_color(c.text)
            .whitespace_nowrap()
            .children(
                (kind == DecisionKind::Accent)
                    .then(|| swatch_color(&decision.reading))
                    .flatten()
                    .map(|color| swatch_chip(color, t)),
            )
            .children(self.look_icons_glyphs(decision, t, scale))
            .child(SharedString::from(decision.summary.clone()));
        // The whole line is one Tab stop: a chevron at its start, the reading at its right end.
        // The ring takes the border of the line, so the rule under it is the wrapper's.
        let (entity, hover) = (cx.entity(), c.control_bg_hover);
        let line = div()
            .id(SharedString::from(format!("look-decision-{param}")))
            .flex()
            .items_center()
            .gap(px(layout::GAP))
            .min_h(px(40.))
            .py(px(2.))
            .border_1()
            .border_color(gpui::transparent_black())
            .rounded(px(t.radii.sm))
            .hover(move |style| style.bg(hover))
            .relative()
            .children((kind == DecisionKind::Icons).then(|| {
                let bounds = self.look.icons_trigger.clone();
                gpui::canvas(move |area, _, _| bounds.set(area), |_, _, _, _| {})
                    .absolute()
                    .size_full()
            }))
            // `Icons` opens a window: no chevron, which says "unfolds in place", but its place.
            .child(if kind == DecisionKind::Icons {
                div().flex_none().w(px(CHEVRON)).into_any_element()
            } else {
                icon(
                    if open {
                        Icon::ChevronDown
                    } else {
                        Icon::ChevronRight
                    },
                    px(CHEVRON),
                )
                .flex_none()
                .text_color(c.text_muted)
                .into_any_element()
            })
            .child(mark)
            .child(self.look_decision_thumb(decision, t))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .ellipsis()
                    .text_size(px(t.typography.label))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.text_strong)
                    // The words of the `Theme` page: `Colors`, `Frame`, `Background`.
                    .child(kind.theme_label()),
            )
            .child(value);
        let line = activatable_row(line, t, move |_, cx| {
            entity.update(cx, |shell, cx| {
                // `Icons` chooses in a modal, the others unfold under their row.
                if kind == DecisionKind::Icons {
                    shell.look_icons_open(cx);
                } else {
                    shell.look_toggle_decision(kind, cx);
                }
            });
        });
        div()
            .border_b_1()
            .border_color(c.border_subtle)
            .child(line)
            .into_any_element()
    }

    /// The three glyphs of the pack, before its name on the `Icons` row; nothing on another row.
    fn look_icons_glyphs(&self, decision: &Decision, t: &Tokens, scale: f32) -> Option<AnyElement> {
        if decision.kind != DecisionKind::Icons {
            return None;
        }
        let pack =
            loof_style::IconPack::parse(&self.settings.param_value(decision.kind.param_id()).ok()?)
                .unwrap_or_default();
        let glyphs = super::icons_modal::decision_glyphs(pack, t.colors.text);
        Some(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(3.))
                .children(glyphs.into_iter().map(|art| {
                    gpui::img(loof_gpui_kit::svg_image::svg_image(
                        &art.body,
                        &art.view_box,
                        14.,
                        14.,
                        scale,
                    ))
                    .flex_none()
                    .size(px(14.))
                }))
                .into_any_element(),
        )
    }

    /// The illustrated cards of a choice: a drawing, the name; the chosen one is lit.
    fn look_card(
        &self,
        id: SharedString,
        chosen: bool,
        drawing: AnyElement,
        name: &str,
        t: &Tokens,
    ) -> gpui::Stateful<gpui::Div> {
        let c = t.colors;
        div()
            .id(id)
            .tab_index(0)
            .flex_none()
            .w(px(88.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .p(px(5.))
            .border_1()
            .rounded(px(t.radii.md))
            .cursor_pointer()
            .when(chosen, |card| {
                card.border_color(c.control_border_selected)
                    .bg(c.control_bg_selected)
            })
            .when(!chosen, |card| {
                card.border_color(c.control_border_rest)
                    .bg(c.control_bg_rest)
                    .hover(move |style| {
                        style
                            .bg(c.control_bg_hover)
                            .border_color(c.control_border_hover)
                    })
            })
            .child(
                div()
                    .relative()
                    .h(px(40.))
                    .w_full()
                    .overflow_hidden()
                    .rounded(px(t.radii.sm))
                    .bg(c.bg)
                    .child(drawing),
            )
            .child(
                div()
                    .ellipsis()
                    .text_size(px(t.typography.small))
                    .text_color(if chosen { c.text_strong } else { c.text })
                    .child(SharedString::from(name.to_owned())),
            )
    }

    /// The setting lines an open decision draws under its control: the exact steps of the radius,
    /// the settings of the shared background under Material, with the switches of its groups and the
    /// lines of those that are unfolded.
    fn look_decision_lines(&self, kind: DecisionKind) -> Vec<RowModel> {
        let input = self.settings.look_input();
        match kind {
            DecisionKind::Frame => ROUNDNESS_STEPS
                .iter()
                .chain(&FRAME_BORDER_PARAMS)
                .filter_map(|id| build_row(&input, id))
                .collect(),
            DecisionKind::Material => {
                let mut rows = glass_rows(&input);
                for group in glass_groups(&input) {
                    // A stage's lines are there while its switch is on: its rows say it already.
                    let open = self.glass_group_open(&group);
                    rows.extend(group.switch);
                    if open {
                        rows.extend(group.rows);
                    }
                }
                rows
            }
            DecisionKind::Accent | DecisionKind::Density | DecisionKind::Icons => Vec::new(),
        }
    }

    /// The control of an open decision.
    fn look_decision_panel(
        &mut self,
        t: &Tokens,
        decision: &Decision,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let kind = decision.kind;
        let control = match kind {
            DecisionKind::Accent => self.look_accent_control(t, decision, cx),
            DecisionKind::Frame => self.look_frame_panel(t, window, cx),
            DecisionKind::Density => self.look_density_control(t, cx),
            DecisionKind::Material => self.look_glass_control(window, cx),
            // Chosen in a modal: the row never unfolds.
            DecisionKind::Icons => div().into_any_element(),
        };
        let setting = self.look_decision_setting(t, decision, cx);
        // Material, unfolded, carries the settings of the shared background: the plain
        // lines, then the groups.
        let glass_rows = (kind == DecisionKind::Material).then(|| {
            let input = self.settings.look_input();
            let (rows, groups) = (glass_rows(&input), glass_groups(&input));
            let mut lines = rows
                .iter()
                .map(|row| self.look_row(row, window, cx))
                .collect::<Vec<_>>();
            for group in &groups {
                lines.push(self.look_glass_group(t, group, window, cx));
            }
            lines
        });
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .pl(px(layout::MARK + layout::GAP + THUMB.0 + layout::GAP))
            .pt(px(8.))
            .pb(px(8.))
            .children(setting)
            .child(control)
            .children(glass_rows.into_iter().flatten())
            .into_any_element()
    }

    /// The line of the setting a decision stands for, at the head of its panel: a line like the
    /// others, its name (`Material`) the target of its window. `None` when nobody keeps
    /// another value and it has nothing to signal: the title already names the decision.
    fn look_decision_setting(
        &mut self,
        t: &Tokens,
        decision: &Decision,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let param = decision.kind.param_id();
        let keys = vec![param.to_owned()];
        self.settings
            .keys_mark(&self.carve.selection().clone(), &keys, None)?;
        let label = self
            .settings
            .registry()
            .param(param)
            .map(|param| param.label.clone())
            .unwrap_or_default();
        let name = self.look_target_of_id(t, param, Some(label), cx);
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(layout::GAP))
                .text_size(px(t.typography.label))
                .text_color(t.colors.text)
                .child(name)
                .into_any_element(),
        )
    }

    /// Whether a group of Material shows its settings. A stage (`Neon contours`, `Chromatic motion`)
    /// is unfolded while its switch is on, unless a click on its title folded it: `glass_open` then
    /// holds the stages folded by hand. `Lens` and `Grain` are folded by default: it holds those
    /// unfolded by hand.
    fn glass_group_open(&self, group: &GlassGroup) -> bool {
        let toggled = self.look.glass_open.contains(group.node);
        match group.switch {
            Some(_) => group.is_on() && !toggled,
            None => toggled,
        }
    }

    /// A group of Material, in the one grammar of what unfolds: a chevron at the start
    /// of the title line, and the whole line unfolds in place. A stage of Custom Glass (`Neon
    /// contours`, `Chromatic motion`) carries its switch at the right end of the line, outside the
    /// title: off, it is folded and does not unfold; on, it unfolds (by default) and folds by its
    /// title. `Lens` and `Grain` fold under their title, folded by default; the title says when a
    /// setting inside it is not saved.
    fn look_glass_group(
        &mut self,
        t: &Tokens,
        group: &GlassGroup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = t.colors;
        let node = group.node;
        let on = group.is_on();
        let open = self.glass_group_open(group);
        let title = div()
            .id(SharedString::from(format!("look-glass-group-{node}")))
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .min_h(px(36.))
            .border_1()
            .border_color(gpui::transparent_black())
            .rounded(px(t.radii.sm))
            .text_size(px(t.typography.label))
            .text_color(if on { c.text } else { c.text_faint })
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
                .text_color(if on { c.text_muted } else { c.text_faint }),
            )
            .child(div().min_w_0().ellipsis().child(group.title));
        // A stage that is off has nothing to set: its title does not unfold.
        let title = if on {
            let entity = cx.entity();
            let hover = c.text_strong;
            activatable_row(
                title.hover(move |style| style.text_color(hover)),
                t,
                move |_, cx| {
                    entity.update(cx, |shell, cx| {
                        if !shell.look.glass_open.remove(node) {
                            shell.look.glass_open.insert(node);
                        }
                        cx.notify();
                    });
                },
            )
            .into_any_element()
        } else {
            title.into_any_element()
        };
        let head = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(title);
        let head = match &group.switch {
            Some(switch) => {
                let sign = self.look_target_of_id(t, &switch.id, Some(String::new()), cx);
                let control = self.look_control(switch, None, window, cx);
                let head = head.child(sign).child(control);
                head.into_any_element()
            }
            None => head.into_any_element(),
        };
        let head = div()
            .border_b_1()
            .border_color(c.border_subtle)
            .child(head)
            .into_any_element();
        let rows = open.then(|| {
            group
                .rows
                .iter()
                .map(|row| self.look_row(row, window, cx))
                .collect::<Vec<_>>()
        });
        div()
            .flex()
            .flex_col()
            .child(head)
            .children(rows.filter(|rows| !rows.is_empty()).map(|rows| {
                // The settings of the group hang under its head, a step in, along a rule.
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .ml(px(layout::MARK / 2.))
                    .pl(px(layout::GAP + layout::MARK / 2.))
                    .pt(px(8.))
                    .pb(px(4.))
                    .border_l_1()
                    .border_color(c.border_subtle)
                    .children(rows)
            }))
            .into_any_element()
    }

    /// `Picker`: a button the height of the fields beside it, which starts the eyedropper over the
    /// desktop. It looks and answers like the buttons of the footer (focus ring, Enter and Space); it
    /// is not `Button` because that one is 34 px high and the `Custom` field next to it 36.
    fn look_picker_button(&mut self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let c = t.colors;
        let busy = self.look.eyedropper;
        let run = |shell: &mut Self, cx: &mut Context<Self>| shell.look_pick_from_desktop(cx);
        let button = div()
            .id("look-accent-pick")
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(7.))
            .px(px(12.))
            .h(px(t.spacing.field_height))
            .border_1()
            .rounded(px(t.radii.control))
            .bg(c.control_bg_rest)
            .border_color(c.control_border_rest)
            .text_size(px(t.typography.small))
            .font_weight(FontWeight::SEMIBOLD)
            .whitespace_nowrap()
            .text_color(c.text)
            .tooltip(loof_gpui_kit::tooltip::tooltip_text(
                "Pick a color from the desktop",
            ))
            .child(icon(Icon::Locate, px(16.)).text_color(c.text_muted))
            .child("Picker");
        if busy {
            return button.opacity(0.5).cursor_not_allowed().into_any_element();
        }
        let button = button
            .tab_index(0)
            .cursor_pointer()
            .hover(move |style| {
                style
                    .bg(c.control_bg_hover)
                    .border_color(c.control_border_hover)
                    .text_color(c.text_strong)
            })
            .on_click(cx.listener(move |shell, _, _, cx| run(shell, cx)))
            .on_key_down(
                cx.listener(move |shell, event: &gpui::KeyDownEvent, _, cx| {
                    if event_is_activation(event) {
                        cx.stop_propagation();
                        run(shell, cx);
                    }
                }),
            );
        focus_ring(button, t).into_any_element()
    }

    /// `Palette`, open: one line to choose a new accent, then what the palette is
    /// made of, each color set where it is shown.
    ///
    /// The line: the colors of the wallpaper (none when it has none), `Picker`, `Custom`. A rule
    /// under it. Under the rule, four groups: `Accent scale` (six tiles, the 500 ringed: it is the
    /// accent), `Status colors` with `Match the accent`, `Planes` and `Text`. A tile opens the color
    /// picker; the name under it opens Why. A step that no longer follows the accent carries the
    /// `Unlink` glyph before its number. A text under 4.5:1 on Surface or Raised is said once.
    fn look_accent_control(
        &mut self,
        t: &Tokens,
        decision: &Decision,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = t.colors;
        let current = swatch_color(&decision.reading);
        let current_hex = current
            .map(|color| format_hex(color.into()))
            .unwrap_or_default();
        // The main colors of the wallpaper file: there once the task has found some, and not before,
        // so a solid color or an unreadable file leaves no trace. No title; the code is the tooltip.
        let wallpaper = {
            let colors = self.look.wallpaper.colors().to_vec();
            let mut dots = div().flex().flex_none().items_center().gap(px(4.));
            for hex in colors.iter().cloned() {
                let pressed = same_color(&hex, &current_hex);
                dots = dots.child(accent_dot(
                    "look-accent-wallpaper",
                    hex.clone(),
                    hex,
                    pressed,
                    t,
                    cx,
                ));
            }
            (!colors.is_empty()).then_some(dots)
        };
        let pick = self.look_picker_button(t, cx);
        let rgba = parse_hex(&current_hex).unwrap_or_default();
        let custom = self
            .look_accent_picker(ColorPicker::new("look-accent-custom", rgba), cx)
            .width(layout::CONTROL)
            .label("Custom");
        let input = self.settings.look_input();
        let value_of = |id: &str| {
            input
                .effective(id)
                .and_then(|value| hex_of(&value))
                .and_then(|hex| parse_hex(&hex))
                .unwrap_or_default()
        };
        let registry = input.registry();
        // The scale: six tiles in a strip, the accent ringed.
        let mut cells = Vec::new();
        for &id in &STEPS {
            let color = value_of(id);
            let picker = ColorPicker::new(SharedString::from(format!("look-palette-{id}")), color)
                .alpha(false)
                .chip(24.)
                .chip_radius(2.);
            let picker = if id == ACCENT {
                self.look_accent_picker(picker, cx)
            } else {
                self.look_palette_picker(picker, id, cx)
            };
            let label = row_label(registry, id);
            let link = link_of(&input, id);
            // Every tile has the ring's room, so that the numbers stay on one line.
            let tile = div()
                .id(SharedString::from(format!("look-palette-tile-{id}")))
                .w_full()
                .p(px(1.))
                .border_1()
                .rounded(px(4.))
                .border_color(if id == ACCENT {
                    c.text_strong
                } else {
                    loof_gpui_kit::tokens::transparent()
                })
                .tooltip(tooltip_text(format!(
                    "{label} \u{b7} {}",
                    format_hex(color)
                )))
                .child(picker);
            cells.push(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(3.))
                    .child(tile)
                    .child(palette_name(id, step_number(id), link.is_some(), t)),
            );
        }
        let scale = div().flex().gap(px(2.)).children(cells).into_any_element();
        // The statuses: a dot that opens the picker, a name that opens Why.
        let matching = status_match(&input);
        let toggle = {
            let entity = cx.entity();
            Switch::new("look-accent-status", matching)
                .label("Match the accent")
                .on_toggle(move |on, _, cx| {
                    entity.update(cx, |shell, cx| shell.look_match_accent(on, cx));
                })
        };
        let mut dots = Vec::new();
        for &id in &STATUS {
            let color = value_of(id);
            let picker = self.look_palette_picker(
                ColorPicker::new(SharedString::from(format!("look-palette-{id}")), color)
                    .alpha(false)
                    .chip(10.)
                    .chip_radius(5.),
                id,
                cx,
            );
            let name = status_label(id);
            dots.push(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(5.))
                    .child(
                        div()
                            .id(SharedString::from(format!("look-palette-dot-{id}")))
                            .size(px(10.))
                            .tooltip(tooltip_text(format!("{name} \u{b7} {}", format_hex(color))))
                            .child(picker),
                    )
                    .child(palette_name(id, name, false, t)),
            );
        }
        let dots = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(14.))
            .gap_y(px(4.))
            .children(dots)
            .into_any_element();
        let (body, surface) = (
            value_of("palette.text.default"),
            value_of("palette.plane.surface"),
        );
        let planes = self.look_palette_tiles(&PLANES, &value_of, body, surface, true, t, cx);
        let texts = self.look_palette_tiles(&TEXTS, &value_of, body, surface, false, t, cx);
        let alert = contrast_alert(&input).map(|text| {
            div()
                .text_size(px(t.typography.caption))
                .text_color(c.warn)
                .child(SharedString::from(text))
        });
        drop(input);
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            // One line to choose, which never wraps.
            .child(
                div()
                    .flex()
                    .flex_nowrap()
                    .items_center()
                    .gap(px(8.))
                    .children(wallpaper)
                    .child(pick)
                    .child(div().flex_none().child(custom)),
            )
            .child(div().h(px(1.)).w_full().bg(c.border_subtle))
            .child(group_head_text("Accent scale", t))
            .child(scale)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(div().flex_1().child(group_head_text("Status colors", t)))
                    .child(toggle),
            )
            .child(dots)
            .child(group_head_text("Planes", t))
            .child(planes)
            .child(group_head_text("Text", t))
            .child(texts)
            .children(alert)
            .into_any_element()
    }

    /// A picker of the accent: each change regenerates the scale (and the statuses when they match),
    /// OK makes it one step, Cancel gives the draft back.
    fn look_accent_picker(&self, picker: ColorPicker, cx: &mut Context<Self>) -> ColorPicker {
        let (preview, accept, revert) = (cx.entity(), cx.entity(), cx.entity());
        picker
            .alpha(false)
            .on_preview(move |choice, _, cx| {
                let anchor = format_hex(choice.color());
                preview.update(cx, |shell, cx| {
                    let with_status = shell.look_status_match();
                    shell.look_decide(
                        DecisionWrite::Accent {
                            anchor,
                            with_status,
                        },
                        false,
                        cx,
                    );
                });
            })
            .on_accept(move |choice, _, cx| {
                let anchor = format_hex(choice.color());
                accept.update(cx, |shell, cx| {
                    let with_status = shell.look_status_match();
                    shell.look_decide(
                        DecisionWrite::Accent {
                            anchor,
                            with_status,
                        },
                        false,
                        cx,
                    );
                    shell.look_commit(DecisionKind::Accent.param_id(), cx);
                });
            })
            .on_revert(move |_, cx| {
                revert.update(cx, |shell, cx| {
                    shell.look_cancel_gesture(cx);
                });
            })
    }

    /// A picker of one color of the palette `id`: each change is written live, OK makes it one step,
    /// Cancel gives the draft back.
    fn look_palette_picker(
        &self,
        picker: ColorPicker,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> ColorPicker {
        let (preview, accept, revert) = (cx.entity(), cx.entity(), cx.entity());
        picker
            .on_preview(move |choice, _, cx| {
                let raw = format_rgba(choice.color());
                preview.update(cx, |shell, cx| shell.look_write(id, &raw, cx));
            })
            .on_accept(move |choice, _, cx| {
                let raw = format_rgba(choice.color());
                accept.update(cx, |shell, cx| {
                    shell.look_write(id, &raw, cx);
                    shell.look_commit(id, cx);
                });
            })
            .on_revert(move |_, cx| {
                revert.update(cx, |shell, cx| {
                    shell.look_cancel_gesture(cx);
                });
            })
    }

    /// `Planes` (each tile the plane, `Aa` in the body text on it) or `Text` (each tile Surface, `Aa`
    /// in the text): a tile opens the picker, the name under it opens Why.
    #[allow(
        clippy::too_many_arguments,
        reason = "the colors are read once by the panel"
    )]
    fn look_palette_tiles(
        &self,
        ids: &'static [&'static str],
        value_of: &dyn Fn(&str) -> gpui::Rgba,
        body: gpui::Rgba,
        surface: gpui::Rgba,
        planes: bool,
        t: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = t.colors;
        let registry = self.settings.registry();
        let mut tiles = Vec::new();
        for &id in ids {
            let color = value_of(id);
            let picker = ColorPicker::new(SharedString::from(format!("look-palette-{id}")), color)
                .chip(38.)
                .chip_radius(t.radii.sm);
            let picker = if planes {
                picker.chip_text("Aa", body)
            } else {
                picker.chip_ink(surface, "Aa")
            };
            let picker = self.look_palette_picker(picker, id, cx);
            let name = tile_label(id);
            tiles.push(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .id(SharedString::from(format!("look-palette-tile-{id}")))
                            .w_full()
                            .overflow_hidden()
                            .rounded(px(t.radii.sm))
                            .border_1()
                            .border_color(c.border_subtle)
                            .tooltip(tooltip_text(format!(
                                "{} \u{b7} {}",
                                row_label(registry, id),
                                format_hex(color)
                            )))
                            .child(picker),
                    )
                    .child(palette_name(id, name, false, t)),
            );
        }
        div().flex().gap(px(8.)).children(tiles).into_any_element()
    }

    fn look_roundness_control(&mut self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let _ = t;
        let driver = DecisionKind::Frame.param_id();
        let value = self.settings.param_value(driver).unwrap_or_default();
        let Some((number, _)) = split_number(&value) else {
            return div().into_any_element();
        };
        let param = self.settings.registry().param(driver);
        let (min, max, step) = param.map_or((0., 32., 1.), |param| {
            (
                param.min.unwrap_or(0.),
                param.max.unwrap_or(32.),
                param.step.unwrap_or(1.),
            )
        });
        let (change, commit) = (cx.entity(), cx.entity());
        Slider::new("look-roundness", number)
            .range(min, max.max(number))
            .step(step)
            .decimals(decimals_for(&[step, min, number]))
            .unit("px")
            .on_change(move |next, _, cx| {
                change.update(cx, |shell, cx| {
                    shell.look_decide(DecisionWrite::Roundness(next), false, cx);
                });
            })
            .on_commit(move |_, _, cx| {
                commit.update(cx, |shell, cx| shell.look_commit(driver, cx));
            })
            .into_any_element()
    }

    /// Frame: the corners, then the border of the surfaces. The corners are the default radius,
    /// which scales the others, then the exact value of each step, the lengths the cards of every
    /// `Radius` line offer. A Bar has corners of its own.
    fn look_frame_panel(
        &mut self,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let slider = self.look_roundness_control(t, cx);
        let rows = self.look_decision_lines(DecisionKind::Frame);
        let (border, steps): (Vec<_>, Vec<_>) = rows
            .iter()
            .partition(|row| FRAME_BORDER_PARAMS.contains(&row.id.as_str()));
        let mut lines = |rows: Vec<&RowModel>| -> Vec<AnyElement> {
            rows.into_iter()
                .map(|row| self.look_row(row, window, cx))
                .collect()
        };
        let (steps, border) = (lines(steps), lines(border));
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(group_head_text("Corners", t))
            .child(slider)
            .child(muted_line("Exact values", t))
            .child(div().flex().flex_col().children(steps))
            .child(group_head_text("Border", t))
            .child(muted_line(
                "Bars, Docks and popups follow it, unless they set their own.",
                t,
            ))
            .child(div().flex().flex_col().children(border))
            .into_any_element()
    }

    fn look_density_control(&mut self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let c = t.colors;
        let Some(density) = self.settings.registry().macro_by_id("foundations.density") else {
            return div().into_any_element();
        };
        let current = self
            .settings
            .param_value(DecisionKind::Density.param_id())
            .unwrap_or_default();
        let mut cards = div().flex().flex_wrap().gap(px(8.));
        let presets: Vec<(String, String, f32)> = density
            .presets
            .iter()
            .map(|preset| {
                let size = preset
                    .writes
                    .iter()
                    .find(|(target, _)| target == "dock.items.icon-size")
                    .and_then(|(_, size)| size.trim_end_matches("px").parse::<f32>().ok())
                    .unwrap_or(24.);
                (preset.value.clone(), preset.label.clone(), size)
            })
            .collect();
        for (value, label, size) in presets {
            // The drawing: a dock whose icons, gaps and padding follow the preset's icon size.
            let drawing =
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(6.))
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .p(px(size / 10.))
                            .gap(px(size / 12.))
                            .rounded(px(6.))
                            .bg(c.control_bg_hover)
                            .children((0..3).map(|_| {
                                div().size(px(size / 3.)).rounded(px(3.)).bg(c.primary_500)
                            })),
                    )
                    .into_any_element();
            let chosen = value == current;
            let key = value.clone();
            cards = cards.child(
                self.look_card(
                    SharedString::from(format!("look-density-{value}")),
                    chosen,
                    drawing,
                    &label,
                    t,
                )
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.look_decide(DecisionWrite::Density(key.clone()), true, cx);
                })),
            );
        }
        cards.into_any_element()
    }

    /// Material: the material grid of the shared background, with the availability of this PC.
    fn look_glass_control(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let id = DecisionKind::Material.param_id();
        let Some(param) = self.settings.registry().param(id) else {
            return div().into_any_element();
        };
        let Ok(widget) = loof_settings_model::engine::widget_for(param) else {
            return div().into_any_element();
        };
        let value = self.settings.param_value(id).unwrap_or_default();
        self.param_control(
            &Control {
                id,
                widget: &widget,
                value: &value,
                locked: !self.settings.appearance_available(),
                inherited: false,
                scope: super::glue::LOOK_SCOPE,
            },
            window,
            cx,
        )
    }

    /// `Dock · Border color    Raised at 23%  [Custom]  [▤ Frosted dock]  ›`.
    fn look_exception_line(
        &mut self,
        t: &Tokens,
        exception: &Exception,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = t.colors;
        let id = exception.id.clone();
        let tag = |text: &str| {
            div()
                .flex_none()
                .px(px(5.))
                .rounded_full()
                .border_1()
                .border_color(c.border)
                .text_size(px(t.typography.caption))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.text_muted)
                .child(SharedString::from(text.to_owned()))
        };
        let value = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(c.text_strong)
            .whitespace_nowrap()
            .children(swatch_color(&exception.reading).map(|color| swatch_chip(color, t)))
            .child(SharedString::from(exception.reading.text.clone()))
            .children(exception.custom.then(|| tag("Custom")))
            .children(
                exception
                    .layer
                    .as_ref()
                    .map(|layer| tag(&format!("\u{25a4} {layer}"))),
            );
        let line = div()
            .id(SharedString::from(format!("look-exception-{id}")))
            .flex()
            .items_center()
            .gap(px(layout::GAP))
            .min_h(px(32.))
            .pl(px(layout::MARK + layout::GAP + THUMB.0 + layout::GAP))
            .border_b_1()
            .border_color(c.border_subtle)
            .text_size(px(t.typography.small))
            .hover(move |style| style.bg(c.control_bg_hover))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .ellipsis()
                    .text_color(c.text_muted)
                    .child(
                        div()
                            .flex()
                            .child(
                                div()
                                    .text_color(c.text)
                                    .child(SharedString::from(exception.place.clone())),
                            )
                            .child(SharedString::from(format!(" \u{b7} {}", exception.setting))),
                    ),
            )
            .child(value)
            .child(
                icon(Icon::ChevronRight, px(14.))
                    .flex_none()
                    .text_color(c.text_muted),
            );
        // A Tab stop, like the marks: `Enter` opens the page of the exception.
        press(line, t, cx, move |shell, _, cx| {
            shell.look_open_exception(&id, cx)
        })
        .into_any_element()
    }

    /// A line of `Objects`: its icon, its name, a chevron. No mark of an unsaved change: `Save` lists
    /// them (owner's reviews of 25 and 26 Nov).
    fn look_place_row(
        &mut self,
        t: &Tokens,
        row: PlaceRow,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = t.colors;
        let on_click = std::rc::Rc::new(on_click);
        let line = div()
            .id(row.id)
            .flex()
            .items_center()
            .gap(px(layout::GAP))
            .min_h(px(40.))
            .pl(px(row.inset))
            .border_b_1()
            .border_color(c.border_subtle)
            .cursor_pointer()
            .hover(move |style| style.bg(c.control_bg_hover))
            .on_click({
                let on_click = on_click.clone();
                // The keyboard's Enter is the row's own key: GPUI's click on its release would come
                // a second time, or after a menu gave the focus back to the row.
                cx.listener(move |shell, event: &gpui::ClickEvent, window, cx| {
                    if !event.is_keyboard() {
                        on_click(shell, window, cx);
                    }
                })
            })
            .child(
                div()
                    .flex_none()
                    .w(px(layout::MARK))
                    .flex()
                    .justify_center(),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(THUMB.0))
                    .flex()
                    .justify_center()
                    .children(
                        row.place
                            .map(|place| icon(place, px(18.)).text_color(c.text_muted)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .ellipsis()
                    .text_size(px(t.typography.label))
                    // Under a heading of the tree, a line reads lighter than the heading.
                    .font_weight(if row.place.is_some() {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if row.place.is_some() {
                        c.text_strong
                    } else {
                        c.text
                    })
                    .when(row.standby, |label| {
                        label.opacity(crate::carve::options::STANDBY_OPACITY)
                    })
                    .child(SharedString::from(row.label)),
            )
            .children(row.state.map(|state| {
                div()
                    .flex_none()
                    .text_size(px(t.typography.small))
                    .text_color(c.text_muted)
                    .child(state)
            }))
            .child(
                icon(Icon::ChevronRight, px(14.))
                    .flex_none()
                    .text_color(c.text_muted),
            );
        let Some(object) = row.menu else {
            // No menu: a Tab stop all the same, that Enter opens.
            return focus_ring(line, t)
                .tab_index(0)
                .on_key_down(
                    cx.listener(move |shell, event: &gpui::KeyDownEvent, window, cx| {
                        if event_is_activation(event) {
                            on_click(shell, window, cx);
                            cx.stop_propagation();
                        }
                    }),
                )
                .into_any_element();
        };
        // An object's line: a Tab stop that Enter opens, whose menu is that of its `⋯`.
        let handle = self.opt_row_focus(&object, cx);
        let menu = self.opt_row_menu(t, &object, cx);
        focus_ring(line, t)
            .track_focus(&handle)
            .on_mouse_down(gpui::MouseButton::Right, {
                let object = object.clone();
                cx.listener(move |shell, event: &gpui::MouseDownEvent, window, cx| {
                    shell.opt_open_row_menu(object.clone(), Some(event.position), window, cx);
                    cx.stop_propagation();
                })
            })
            .on_key_down(
                cx.listener(move |shell, event: &gpui::KeyDownEvent, window, cx| {
                    // Only the row's own keys: those of its menu are the menu's.
                    if !handle.is_focused(window) {
                        return;
                    }
                    let keys = &event.keystroke;
                    if keys.key == "menu" || (keys.key == "f10" && keys.modifiers.shift) {
                        shell.opt_open_row_menu(object.clone(), None, window, cx);
                        cx.stop_propagation();
                    } else if event_is_activation(event) {
                        on_click(shell, window, cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .children(menu)
            .into_any_element()
    }

    /// The objects of the compact form's Theme page: what the column of the full window lists,
    /// for a form that has no column. `Bars` and `Docks`, each a head that opens the page of all of
    /// its kind as the column's heading does (`All bars`, `All docks`) with its `Add` (the
    /// sheet `Add a new bar` / `Add a new dock`), and their instances, then the Modules, the Popups
    /// and the Launcher. An object opens on its page.
    pub(crate) fn look_root_list(&mut self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        // What the column opens for the same entry.
        let go = |object: Object| {
            move |shell: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                shell.look_goto(loof_settings_model::column::opening(object.clone()), cx);
            }
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut index = 0;
        let lines = self.column_lines();
        for kind in [ObjectKind::StatusBar, ObjectKind::Dock] {
            rows.push(self.look_kind_head(t, kind, cx));
            for line in lines.iter() {
                let loof_settings_model::column::Line::Object(entry) = line else {
                    continue;
                };
                if entry.kind != kind {
                    continue;
                }
                let object = Object::instance(kind, entry.name.clone());
                rows.push(self.look_place_row(
                    t,
                    PlaceRow {
                        id: SharedString::from(format!("look-object-{index}")),
                        inset: 0.,
                        place: None,
                        label: entry.title.clone(),
                        standby: entry.off,
                        state: entry.off.then_some("Off"),
                        menu: Some(object.clone()),
                    },
                    go(object),
                    cx,
                ));
                index += 1;
            }
        }
        rows.push(group_title("On desktop", t));
        for object in [Object::Modules, Object::Popups, Object::Launcher] {
            rows.push(self.look_component_row(
                t,
                ("look-object", 0.),
                object.clone(),
                go(object),
                cx,
            ));
        }
        div().flex().flex_col().children(rows).into_any_element()
    }

    /// `Appearance`: from the Theme to what each kind of surface changes of it, for who would
    /// not look for it in the column. Links only, no setting; in both forms of the window.
    fn look_appearance_links(&mut self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let mut rows = vec![group_title(Section::Appearance.title(), t)];
        for object in appearance_links() {
            let target = object.clone();
            rows.push(self.look_component_row(
                t,
                ("look-appearance", CHEVRON_COLUMN),
                object,
                move |shell, _, cx| shell.look_open_appearance(target.clone(), cx),
                cx,
            ));
        }
        div().flex().flex_col().children(rows).into_any_element()
    }

    /// The page the column opens for `object`, on its `Appearance`: the section unfolds, comes into
    /// view and signals itself, as the arrival of every link. The page of the Popups is
    /// their appearance as a whole: it opens at its top, with no section to signal.
    pub(crate) fn look_open_appearance(&mut self, object: Object, cx: &mut Context<Self>) {
        if object != Object::Popups {
            let foldable = object.has_object_page().then_some(&Section::Appearance);
            let key = section_arrival_key(&Section::Appearance);
            self.page_arrive(&object, foldable, &key, cx);
        }
        self.look_goto(loof_settings_model::column::opening(object), cx);
    }

    /// `Bars` or `Docks` in the compact form's Theme page: the words open the page of all of
    /// the kind, what the column's heading opens in the full window ([`compact_head_opens`]); `Add`
    /// is the labelled button of every other head, at the end of the line.
    fn look_kind_head(
        &mut self,
        t: &Tokens,
        kind: ObjectKind,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = t.colors;
        let (id, add_id) = match kind {
            ObjectKind::Dock => ("look-kind-dock", "look-add-dock"),
            _ => ("look-kind-bar", "look-add-bar"),
        };
        let entity = cx.entity();
        let add =
            crate::carve::options::add::plus(add_id, loof_settings_model::column::add_label(kind))
                .on_click({
                    let entity = entity.clone();
                    move |_, cx| entity.update(cx, |shell, cx| shell.open_add_object(kind, cx))
                });
        let head = div()
            .id(id)
            .group(id)
            .flex()
            .items_center()
            .gap(px(t.spacing.xxs))
            .px(px(t.spacing.xs))
            .ml(px(-t.spacing.xs))
            .min_h(px(t.spacing.control_height_sm))
            // The border is there for the focus ring only.
            .border_1()
            .border_color(gpui::transparent_black())
            .rounded(px(t.radii.sm))
            .text_size(px(t.typography.small))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(c.text_muted)
            .hover(move |style| style.bg(c.control_bg_hover).text_color(c.text_strong))
            .child(SharedString::from(kind.plural()))
            // An svg does not inherit the colour of the words: it has none of its own, it is not drawn.
            .child(
                icon(Icon::ChevronRight, px(12.))
                    .text_color(c.text_muted)
                    .group_hover(id, move |style| style.text_color(c.text_strong)),
            );
        let head = activatable_row(head, t, move |_, cx| {
            entity.update(cx, |shell, cx| {
                shell.look_goto(compact_head_opens(kind), cx)
            });
        });
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(t.spacing.md))
            .pt(px(t.spacing.md))
            .pb(px(2.))
            .child(head)
            .child(div().flex_none().child(add))
            .into_any_element()
    }

    /// A line of the root that stands for one object by itself, with its icon: the Modules (the list
    /// page), the Launcher, the Popups, all the Docks or all the Bars. `list` tells
    /// apart the lists that name the same object, `inset` is how far its lines stand in.
    fn look_component_row(
        &mut self,
        t: &Tokens,
        (list, inset): (&str, f32),
        object: Object,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let place = Self::look_object_icon(&object);
        let label = object.label(&|_| None);
        let off = object == Object::Launcher
            && loof_settings_model::options::launcher_is_off(self.settings.config().draft());
        self.look_place_row(
            t,
            PlaceRow {
                id: SharedString::from(format!("{list}-{label}")),
                inset,
                place: Some(place),
                label,
                standby: false,
                state: off.then_some("Off"),
                // None of them has an action of its own.
                menu: None,
            },
            on_click,
            cx,
        )
    }

    /// The row of the compact form's Theme page above the footer: `Library`, the panel (the mockup
    /// of the root, `A-Carve-Root`: a rule on top, `10 14` of padding, a 32 px button). It stays put
    /// while the list above it scrolls. The composition has no button any more: its layers
    /// are on the page, its management a link of their section.
    pub(crate) fn look_library_row(&mut self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let library = self.look_footer_button(
            t,
            "look-library",
            Icon::NavLibrary,
            "Library",
            |shell, cx| shell.carve_open_library(cx),
            cx,
        );
        div()
            .flex_none()
            .flex()
            .gap(px(t.spacing.sm))
            .px(px(t.spacing.page_padding))
            .py(px(10.))
            .border_t_1()
            .border_color(t.colors.border_subtle)
            .child(div().flex_1().min_w_0().child(library))
            .into_any_element()
    }

    /// One button of the row above the footer: the width of its half, the look and the keyboard of a
    /// control (focus ring, Enter and Space).
    fn look_footer_button(
        &mut self,
        t: &Tokens,
        id: &'static str,
        glyph: Icon,
        label: &'static str,
        run: impl Fn(&mut Self, &mut Context<Self>) + Copy + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = t.colors;
        let button = div()
            .id(id)
            .tab_index(0)
            .flex()
            .items_center()
            .justify_center()
            .gap(px(7.))
            .w_full()
            .h(px(t.spacing.control_height))
            .border_1()
            .rounded(px(t.radii.control))
            .bg(c.control_bg_rest)
            .border_color(c.control_border_rest)
            .cursor_pointer()
            .text_size(px(t.typography.small))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(c.text)
            .hover(move |style| {
                style
                    .bg(c.control_bg_hover)
                    .border_color(c.control_border_hover)
                    .text_color(c.text_strong)
            })
            .on_click(cx.listener(move |shell, _, _, cx| run(shell, cx)))
            .on_key_down(
                cx.listener(move |shell, event: &gpui::KeyDownEvent, _, cx| {
                    if event_is_activation(event) {
                        cx.stop_propagation();
                        run(shell, cx);
                    }
                }),
            )
            .child(icon(glyph, px(16.)).text_color(c.text_muted))
            .child(label);
        focus_ring(button, t).into_any_element()
    }

    /// The `Theme` page, the root of the editor: the showcase of the Theme it edits, then the
    /// global levers as sections (`Colors`, `Background`, `Frame`, `Density`, `Text size`,
    /// `Icons`, [`THEME_LEVERS`]), the links to the `Appearance` of each kind of surface, the
    /// `Layers`; in the compact form, which has no column, the
    /// objects under them.
    pub(super) fn look_recipe(
        &mut self,
        recipe: &Recipe,
        stamp: &Stamp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Body {
        let t = tokens(cx);
        let bands = self.look_bands(&t, stamp, cx);
        // `Search settings` is in the header, in both forms; in the full window the objects
        // and the `Library` are in the column.
        let extended = self.is_extended();
        let mut list: Vec<AnyElement> = vec![muted_line(
            "Changes apply everywhere: every bar, dock and popup.",
            &t,
        )];
        // The room the page gives its content, as every page measures it (`home.rs`): the full
        // window's page less the sidebar, the whole window in the compact form.
        let page = if extended {
            self.header_width().min(crate::layout::PAGE_MAX_WIDTH)
        } else {
            f32::from(window.viewport_size().width)
        };
        let room = crate::layout::content_room(page, &t);
        list.push(self.look_theme_showcase(room, &t, cx));
        // `All settings`, as on every other page: the table of the Theme's own keys.
        let switch = self.look_scope_switch(cx);
        list.push(scope_switch_line(switch).into_any_element());
        for (section, lever) in THEME_LEVERS {
            let decision = match lever {
                Lever::Decision(kind) => recipe.decision(kind),
                Lever::Setting(id) => {
                    list.push(group_title(section, &t));
                    let input = self.settings.look_input();
                    if let Some(row) = build_row(&input, id) {
                        list.push(self.look_row(&row, window, cx));
                    }
                    continue;
                }
            };
            let open = self.look.open == Some(decision.kind);
            list.push(self.look_decision_row(&t, decision, open, window.scale_factor(), cx));
            if !open {
                continue;
            }
            list.push(self.look_decision_panel(&t, decision, window, cx));
            for exception in &decision.exceptions {
                list.push(self.look_exception_line(&t, exception, cx));
            }
            if decision.more > 0 {
                let kind = decision.kind;
                list.push(
                    div()
                        .flex()
                        .items_center()
                        .min_h(px(28.))
                        .pl(px(layout::MARK + layout::GAP + THUMB.0 + layout::GAP))
                        .border_b_1()
                        .border_color(t.colors.border_subtle)
                        .child(press(
                            action("look-more-exceptions", "More exceptions", &t),
                            &t,
                            cx,
                            move |shell, _, cx| shell.look_more_exceptions(kind, cx),
                        ))
                        .into_any_element(),
                );
            }
        }
        list.push(self.look_appearance_links(&t, cx));
        list.push(self.look_addons(&t, cx));
        if !extended {
            list.push(self.look_root_list(&t, cx));
        }
        let content = div()
            .id("look-recipe")
            .w_full()
            .flex()
            .flex_col()
            .gap(px(4.))
            .children(bands)
            .child(div().flex().flex_col().children(list));
        Body::Scroll {
            content: content.into_any_element(),
            pinned: (!extended).then(|| self.look_library_row(&t, cx)),
        }
    }

    /// The showcase of the Theme the page edits: its card, its
    /// name, what the Library says of it, `Rename`, `Duplicate` and `Share`, and apart at the right
    /// of the name `Change Theme` (the modal, `theme_modal.rs`). It says `Preview` while the Theme
    /// is only previewed. `Rename` and `Duplicate` open the dialog the Library shares
    /// (`library::theme_info`): the page stays. Where `room`, the width of the page's content, does
    /// not hold the card and the words side by side ([`showcase_has_card`]), the card is left out:
    /// the name stays the title of the words, with `Change Theme` beside it.
    fn look_theme_showcase(&mut self, room: f32, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        use super::theme_modal::{preview_of, theme_cards};
        use loof_gpui_kit::button::Button;
        use loof_settings_model::catalog::{self, Offer};
        use loof_settings_model::route::LibraryTab;
        let c = t.colors;
        let chosen = self.settings.active_theme_id().map(str::to_owned);
        let saved = self.settings.composition().active().base.clone();
        let cards = theme_cards(self);
        let Some(card) = cards
            .iter()
            .find(|card| chosen.as_deref() == Some(card.id.as_str()))
            .or_else(|| cards.first())
        else {
            return muted_line("No Theme is installed.", t);
        };
        let id = card.id.clone();
        let tag = theme_tag(&id, chosen.as_deref(), saved.as_deref());
        let picture = preview_of(card)
            .filter(|_| showcase_has_card(room, t.spacing.md + 1., t.spacing.lg))
            .map(|preview| {
                crate::library::theme_card::theme_card(preview, &card.name, SHOWCASE, None)
            });
        let mut byline: Vec<String> = card.byline.iter().cloned().collect();
        byline.extend(card.traits.iter().cloned());
        let description = self.theme_description(&id);
        let lifecycle =
            catalog::sheet(&self.settings, LibraryTab::Themes, &id).map(|sheet| sheet.lifecycle);
        let busy = self.library.is_busy();
        let entity = cx.entity();
        // `Duplicate` and `Share` as the Library offers them: hidden where they do not apply, grey
        // with the reason where they are refused.
        let offered = |offer: Option<&Offer>, button: Button| -> Option<AnyElement> {
            match offer? {
                Offer::Hidden => None,
                Offer::Enabled => Some(button.disabled(busy).into_any_element()),
                Offer::Blocked(reason) => Some(
                    button
                        .disabled(true)
                        .tooltip(reason.clone())
                        .into_any_element(),
                ),
            }
        };
        let change = {
            let entity = entity.clone();
            Button::new("look-theme-change", "Change Theme")
                .primary()
                .small()
                .disabled(busy)
                .on_click(move |_, cx| {
                    entity.update(cx, |shell, cx| shell.look_theme_modal_open(None, cx));
                })
        };
        // `Rename` (owner's choice of 17 Dec): its name and its description, in a dialog over the page.
        let rename = {
            let (entity, id) = (entity.clone(), id.clone());
            Button::new("look-theme-rename", "Rename")
                .small()
                .disabled(busy)
                .on_click(move |_, cx| {
                    let id = id.clone();
                    entity.update(cx, |shell, cx| shell.theme_info_rename(&id, cx));
                })
        };
        let duplicate = {
            let (entity, id) = (entity.clone(), id.clone());
            offered(
                lifecycle.as_ref().map(|lifecycle| &lifecycle.duplicate),
                Button::new("look-theme-duplicate", "Duplicate")
                    .small()
                    .on_click(move |_, cx| {
                        let id = id.clone();
                        entity.update(cx, |shell, cx| shell.theme_info_duplicate(&id, true, cx));
                    }),
            )
        };
        let share = {
            let (entity, id) = (entity.clone(), id.clone());
            offered(
                lifecycle.as_ref().map(|lifecycle| &lifecycle.export),
                Button::new("look-theme-share", "Share")
                    .small()
                    .tooltip("Save the Theme as a file to give it to someone.")
                    .on_click(move |_, cx| {
                        let id = id.clone();
                        entity.update(cx, |shell, cx| {
                            shell.library_export(
                                LibraryTab::Themes,
                                &id,
                                crate::library::actions::ExportTarget::Prompt,
                                cx,
                            )
                        });
                    }),
            )
        };
        let words = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(t.spacing.xs))
            // `Preview` while another Theme is only previewed; the Theme in use says nothing (owner's
            // review of 17 Dec).
            .children(
                tag.filter(|tag| *tag == ThemeTag::Preview)
                    .map(|tag| theme_tag_element(tag, t)),
            )
            // The name, and `Change Theme` at its height, away from the panel's corner whatever the
            // Theme's radius (owner's review of 17 Dec).
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(t.spacing.md))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .ellipsis()
                            .text_size(px(t.typography.title))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.text_strong)
                            .child(SharedString::from(card.name.clone())),
                    )
                    .child(self.tour_marked(
                        crate::tour::Mark::ChangeTheme,
                        div().flex_none().child(change).into_any_element(),
                    )),
            )
            .when(!byline.is_empty(), |words| {
                words.child(
                    div()
                        .text_size(px(t.typography.small))
                        .text_color(c.text_muted)
                        .child(SharedString::from(byline.join(" · "))),
                )
            })
            .children(description.map(|description| {
                // Two lines at most (owner's rule for descriptions).
                div()
                    .max_h(px(2. * 1.4 * t.typography.body))
                    .overflow_hidden()
                    .text_size(px(t.typography.body))
                    .line_height(px(1.4 * t.typography.body))
                    .text_color(c.text)
                    .child(SharedString::from(description))
            }))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(t.spacing.xs))
                    .pt(px(t.spacing.xs))
                    .child(rename)
                    .children(duplicate)
                    .children(share),
            );
        // `Open in Theme` of the Library leads here: the showcase signals itself.
        let arrived = self.page_arrival_of(&[theme_arrival_key(&id)], true);
        arrived_row(
            div()
                .id("look-theme-showcase")
                .relative()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(t.spacing.lg))
                .p(px(t.spacing.md))
                .my(px(t.spacing.sm))
                .rounded(px(t.radii.lg))
                .border_1()
                .border_color(c.border_subtle)
                .bg(c.raised)
                .children(picture)
                .child(words),
            arrived,
            t,
        )
    }

    /// `Layers`: the layers of the composition no object owns, each with its switch. Their
    /// order and their removal are on the page `Layers` of the sidebar, a link away.
    fn look_addons(&mut self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        let manage = press(
            action_with_icon("look-addons-manage", Icon::Layers, "Manage layers", t),
            t,
            cx,
            |shell, _, cx| shell.all_open_layers_page(cx),
        );
        let addons = self.settings.addons();
        let mut rows: Vec<AnyElement> = vec![group_head("Layers", manage, t)];
        if addons.is_empty() {
            rows.push(muted_line(ADDONS_NONE, t));
        }
        for addon in addons {
            let entity = entity.clone();
            let id = addon.id.clone();
            // `Open in Theme` of the Library leads here: the layer's row signals itself.
            let arrived = self.page_arrival_of(&[theme_arrival_key(&addon.id)], true);
            rows.push(arrived_row(
                div()
                    .id(SharedString::from(format!("look-addon-{}", addon.id)))
                    .flex()
                    .items_center()
                    .gap(px(layout::GAP))
                    .min_h(px(40.))
                    .border_b_1()
                    .border_color(t.colors.border_subtle)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .ellipsis()
                            .text_size(px(t.typography.label))
                            .text_color(t.colors.text)
                            .child(SharedString::from(addon.name.clone())),
                    )
                    .child(
                        Switch::new(
                            SharedString::from(format!("look-addon-switch-{}", addon.id)),
                            addon.enabled,
                        )
                        .on_toggle(move |on, _, cx| {
                            entity.update(cx, |shell, cx| shell.theme_layer_enabled(&id, on, cx));
                        }),
                    ),
                arrived,
                t,
            ));
        }
        div().flex().flex_col().children(rows).into_any_element()
    }
}

/// The width of the Theme's card in the showcase of the page `Theme`.
const SHOWCASE: f32 = 300.;

/// The least width the words of the showcase need beside the card: the name over some 100 px with
/// `Change Theme` (a small button, some 115 px) at its end, and `Rename`, `Duplicate` and `Share`
/// on one line (some 210 px).
const SHOWCASE_WORDS: f32 = 240.;

/// Does the showcase draw the Theme's card? Only where the content of the page, `room` wide, holds
/// the card ([`SHOWCASE`]) and the words ([`SHOWCASE_WORDS`]) side by side, within the `inset` of
/// the panel (its padding and its border, on each side) and the `gap` between the two: the rule of
/// every preview beside its words ([`crate::layout::Beside`]). Under that the words alone take the
/// line: the column beside the desktop, a narrow full window.
pub(super) fn showcase_has_card(room: f32, inset: f32, gap: f32) -> bool {
    crate::layout::Beside {
        preview: SHOWCASE,
        words: SHOWCASE_WORDS,
        gap,
    }
    .fits(room - 2. * inset)
}

/// What the head `Bars` or `Docks` of the compact form's Theme page opens: the page of all
/// of its kind, the place the column's heading opens in the full window
/// (`Line::Section::target`, `Shell::column_open`).
pub(crate) fn compact_head_opens(kind: ObjectKind) -> Selection {
    loof_settings_model::column::opening(Object::Type { kind })
}

/// The surfaces whose `Appearance` the page `Theme` leads to, in the order it lists them.
pub(crate) fn appearance_links() -> [Object; 4] {
    [
        Object::Type {
            kind: ObjectKind::Dock,
        },
        Object::Type {
            kind: ObjectKind::StatusBar,
        },
        Object::Popups,
        Object::Launcher,
    ]
}

/// The key an arrival on the card of the Theme, or on the row of the layer, `id` carries on the page
/// `Theme`: where `Open in Theme` of the Library leads (owner's decision of 6 Dec).
pub(crate) fn theme_arrival_key(id: &str) -> String {
    format!("theme:{id}")
}

/// The tag of a Theme's card, on the page `Theme` and in `Change Theme`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ThemeTag {
    /// The saved Theme.
    InUse,
    /// Chosen in the unsaved changes, not saved yet: the desktop previews it.
    Preview,
}

/// The tag of the card `id`, the draft having `chosen` and the saved composition `saved`: the saved
/// one is `In use`, the chosen one that is not saved is `Preview`, the others say nothing.
pub(super) fn theme_tag(id: &str, chosen: Option<&str>, saved: Option<&str>) -> Option<ThemeTag> {
    if saved == Some(id) {
        Some(ThemeTag::InUse)
    } else if chosen == Some(id) {
        Some(ThemeTag::Preview)
    } else {
        None
    }
}

/// The tag, drawn as the Library draws the state of a row.
pub(super) fn theme_tag_element(tag: ThemeTag, t: &Tokens) -> AnyElement {
    use crate::library::view::{TagTone, state_tag};
    div()
        .flex()
        .child(match tag {
            ThemeTag::InUse => state_tag(t, "In use", TagTone::Active),
            ThemeTag::Preview => state_tag(t, "Preview", TagTone::Previewing),
        })
        .into_any_element()
}

/// The order of the Theme cards, as indexes into `ids`: the saved Theme first, the others in the
/// Library's order. A preview does not move a card, so the grid stays still under the click.
pub(super) fn theme_order<'a>(
    ids: impl Iterator<Item = &'a str>,
    saved: Option<&str>,
) -> Vec<usize> {
    let ids: Vec<&str> = ids.collect();
    let first = ids.iter().position(|id| Some(*id) == saved);
    first
        .into_iter()
        .chain((0..ids.len()).filter(|index| Some(*index) != first))
        .collect()
}

/// The recipe of the edited document: the root of the Look face.
pub(super) fn render(
    shell: &mut Shell,
    stamp: &Stamp,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> Body {
    let recipe = shell.look.cache.recipe(&shell.settings, stamp);
    shell.look_recipe(&recipe, stamp, window, cx)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The showcase leaves its card out where the words would be squeezed beside it (owner's ask of
    /// 18 Dec): the column beside the desktop (a 486 px window, 430 px of content), the full window
    /// at its least (520 px of page); the full window as it opens keeps the card.
    #[test]
    fn the_showcase_leaves_its_card_out_where_the_words_would_be_squeezed() {
        // The panel's padding and border, the gap between the card and the words (the tokens).
        let (inset, gap) = (8. + 1., 12.);
        let pad = 28.;
        assert!(!showcase_has_card(486. - 2. * pad, inset, gap));
        assert!(!showcase_has_card(
            crate::layout::MIN_PAGE_SIZE.0 - 2. * pad,
            inset,
            gap
        ));
        assert!(showcase_has_card(crate::layout::LIBRARY_LINE, inset, gap));
        assert!(showcase_has_card(
            crate::layout::PAGE_MAX_WIDTH - 2. * pad,
            inset,
            gap
        ));
        // The threshold itself: the card, the words, the gap and the panel's two insets.
        let least = 2. * inset + SHOWCASE + gap + SHOWCASE_WORDS;
        assert_eq!(least, 570.);
        assert!(showcase_has_card(least, inset, gap));
        assert!(!showcase_has_card(least - 1., inset, gap));
    }

    /// The head of the compact list opens what the column's heading opens.
    #[test]
    fn a_head_of_the_compact_list_opens_the_page_of_all_of_its_kind() {
        use loof_settings_model::column::{Line, Target, opening};
        for kind in [ObjectKind::StatusBar, ObjectKind::Dock] {
            let Some(Target::Editor(object)) = (Line::Section { kind }).target() else {
                panic!("the heading of a section opens the editor");
            };
            assert_eq!(object, Object::Type { kind });
            assert_eq!(compact_head_opens(kind), opening(object));
        }
    }

    /// The links of `Appearance` open what the column opens for the same entries.
    #[test]
    fn the_appearance_links_are_entries_of_the_column() {
        use loof_settings_model::column::{Target, column};
        let entries: Vec<Target> = column(Vec::new(), false)
            .iter()
            .filter_map(|line| line.target())
            .collect();
        let links = appearance_links();
        for object in &links {
            assert!(
                entries.contains(&Target::Editor(object.clone())),
                "{object:?}"
            );
        }
        assert_eq!(
            links.map(|object| object.label(&|_| None)),
            ["Docks", "Bars", "Popups", "Launcher"]
        );
    }

    #[test]
    fn the_saved_theme_comes_first_and_says_in_use() {
        let ids = ["gloof", "nord", "daylight"];
        assert_eq!(theme_order(ids.into_iter(), Some("daylight")), [2, 0, 1]);
        assert_eq!(theme_order(ids.into_iter(), Some("gloof")), [0, 1, 2]);
        // No saved base, or one the Library does not hold: its order.
        assert_eq!(theme_order(ids.into_iter(), None), [0, 1, 2]);
        assert_eq!(theme_order(ids.into_iter(), Some("gone")), [0, 1, 2]);
        // Saved and chosen: `In use`. Another one chosen: it says `Preview`, the saved one still
        // `In use`, the rest nothing.
        let (chosen, saved) = (Some("nord"), Some("gloof"));
        assert_eq!(theme_tag("gloof", saved, saved), Some(ThemeTag::InUse));
        assert_eq!(theme_tag("nord", chosen, saved), Some(ThemeTag::Preview));
        assert_eq!(theme_tag("gloof", chosen, saved), Some(ThemeTag::InUse));
        assert_eq!(theme_tag("daylight", chosen, saved), None);
    }

    #[test]
    fn each_color_of_the_palette_has_its_name_and_its_notation() {
        let names: Vec<&str> = STATUS.iter().map(|id| status_label(id)).collect();
        assert_eq!(names, ["OK", "Warning", "Error", "Info"]);
        let tiles: Vec<&str> = PLANES
            .iter()
            .chain(&TEXTS)
            .map(|id| tile_label(id))
            .collect();
        assert_eq!(
            tiles,
            ["Background", "Surface", "Raised", "Strong", "Body", "Muted"]
        );
        let opaque = gpui::Rgba {
            r: 1.,
            g: 0.,
            b: 0.,
            a: 1.,
        };
        assert_eq!(format_rgba(opaque), "#ff0000");
        assert_eq!(format_rgba(gpui::Rgba { a: 0.16, ..opaque }), "#ff000029");
    }

    #[test]
    fn a_corner_is_drawn_with_the_radius_a_reading_says() {
        assert_eq!(radius_of("10 px"), 10.);
        assert_eq!(radius_of("Pill"), THUMB.1);
        assert_eq!(radius_of("Custom length"), 0.);
    }
}
