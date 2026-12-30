//! The page of an object: one page per Bar, Dock and placed module, and per « all of the
//! kind » page, in place of the two faces `Look` and `Options`. The same code draws it in the
//! compact column and in the full window.
//!
//! ```text
//! Changes apply to all docks.   [All docks|This dock only]   the scope row, fixed (`scope.rs`)
//! v Position            This dock only                       the rows of the object itself
//!     Bottom edge · Screen 2               [Move…]          where it is, and the gesture that moves it
//! v Placement                                                 the same for a placed module
//!     Top bar · Center · 2 of 3       [‹][›][Move…]
//! v Visibility                                               configuration rows (`rows.rs`)
//! > Size
//! > Modules                                                   the band of the modules (`module.rs`)
//! > Appearance                                                the Look funnel (`look::inspector`)
//!     …                                       All settings ›  the screen of every setting
//! > Animations                                                the Effects of the Dock
//! ```
//!
//! What a section holds and where its rows write is the model's
//! ([`loof_settings_model::object_page`]); this file only composes the existing pieces: the rows of
//! the `Options` face, the band of the modules, the inspector of the `Look` face, the lines of the
//! Effects. Which sections are unfolded is remembered per kind of object for the session; the first
//! two are open by default. A row reached from `Search settings` unfolds its section and brings it
//! into view ([`Shell::page_reveal`]).

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Context, FocusHandle, FontWeight, IntoElement, MouseButton, ParentElement,
    SharedString, Styled, Window, canvas, div, point, prelude::*, px,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::tokens::Tokens;
use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::carve_pick::{DropRequest, Fate};
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::object_page::{Hosted, ObjectPage, PageRow, PageSection, Section};
use loof_settings_model::objects::Zone;

use super::actions::{CANCEL_MOVE, MOVE};
use super::rows::Row;
use super::{muted_note, target_slug};
use crate::app::Shell;
use crate::carve::arrival::arrived_row;
use crate::carve::look;
use crate::objects::fields::RowCtx;

/// What the page keeps between two frames.
#[derive(Clone, Debug, Default)]
pub(crate) struct PageUi {
    /// The sections unfolded, per kind of object (`dock`, `bar`, `module:datetime`), for the session.
    /// A kind not yet seen opens its first two.
    open: HashMap<String, HashSet<String>>,
    /// A section to bring into view at the next paint (`Search settings`), by its key.
    reveal: Option<String>,
    /// Where the user works on the page of a Dock, for its reserved strip.
    pub(crate) strip: StripUi,
    /// The Bars or the Docks that keep their own value of a configuration row, for the place the
    /// page writes: read once per frame, for the ring of its rows.
    pub(crate) keepers: Option<(
        loof_settings_model::options::Target,
        loof_settings_model::inherit_mark::ConfigKeepers,
    )>,
    /// The configuration rows that a part of the Theme hosts, for the object of the page: the
    /// inspector draws each in its part, with the same row as the rest of the page.
    pub(crate) hosted: Option<(Object, Vec<(Hosted, PageRow)>)>,
    /// The row the last `Open in…` led to, which signals itself until the pointer or the keyboard
    /// goes elsewhere ([`crate::carve::arrival`]).
    pub(crate) arrived: Option<crate::carve::arrival::Arrival>,
    /// How many arrivals there were: each one starts its pulses afresh.
    pub(crate) arrivals: u64,
}

/// How long the reserved strip stays after the last change of a row of `Position` or `Visibility`,
/// so that a value typed and left is seen on the desktop.
pub(crate) const STRIP_GRACE: Duration = Duration::from_millis(1_500);

/// Where the user works on the page of a Dock or of a Bar (owner's review of 23 Nov; a Bar too):
/// the desktop washes the strip the object reserves only while its `Position` or its
/// `Visibility` is being worked on, never while another section has the pointer. Kept between frames, told to the desktop only
/// when what it decides changes (`pick::wanted_focus`).
#[derive(Clone, Debug, Default)]
pub(crate) struct StripUi {
    /// The object the rest is about: another page starts afresh.
    object: Option<Object>,
    /// The pointer is over `Position`, over `Visibility`.
    hovered: [bool; 2],
    /// A press began in one of them and is not released yet: a control of theirs is dragged.
    pressed: bool,
    /// The keyboard focus is on a control inside one of them.
    focused: bool,
    /// The focus of each of the two sections, to know whether the keyboard is inside it.
    focus: Option<[FocusHandle; 2]>,
    /// The values of their rows, as last seen: a change opens the grace.
    values: Option<Vec<Option<serde_json::Value>>>,
    /// The strip stays until then after the last change of one of their rows.
    grace_until: Option<Instant>,
}

impl StripUi {
    /// The user works in `Position` or `Visibility` of the page of `object` now: the pointer is over
    /// one of them, a control of theirs is dragged or has the keyboard, or one of their rows changed
    /// less than [`STRIP_GRACE`] ago.
    pub(crate) fn working_on(&self, object: &Object, now: Instant) -> bool {
        self.object.as_ref() == Some(object)
            && (self.hovered.iter().any(|on| *on)
                || self.pressed
                || self.focused
                || self.grace_until.is_some_and(|until| now < until))
    }
}

/// Which of the two sections that move the reserved strip `section` is, if one.
fn strip_section(section: &Section) -> Option<usize> {
    match section {
        Section::Position => Some(0),
        Section::Visibility => Some(1),
        _ => None,
    }
}

/// The page shows one Dock or one Bar: the pages whose reserved strip the desktop washes.
pub(crate) fn is_strip_page(object: &Object) -> bool {
    matches!(
        object,
        Object::Instance {
            kind: ObjectKind::Dock | ObjectKind::StatusBar,
            ..
        }
    )
}

/// Whether the desktop washes the strip the object of the page reserves (owner's review of 23 Nov):
/// the page of a Dock or of a Bar only, while the user works in its `Position` or `Visibility`
/// (`working`), never while it is being moved (`Move`: the Place layer shows the places then).
pub(crate) fn strip_wanted(strip_page: bool, moving: bool, working: bool) -> bool {
    strip_page && !moving && working
}

/// The kind of object a page is for, as the folded sections are remembered.
fn kind_key(object: &Object) -> String {
    match object {
        Object::Type { kind } | Object::Instance { kind, .. } => kind.type_key().to_owned(),
        Object::Module { module_type, .. } => format!("module:{module_type}"),
        // Its sections are not those of a placed module: `Defaults` and `On desktop`.
        Object::ModuleType { module_type } => format!("module-type:{module_type}"),
        _ => String::new(),
    }
}

/// The sections a kind unfolds the first time: its first two. A module type opens its two sections
/// of the first level and the first of its groups.
fn first_open(page: &ObjectPage) -> HashSet<String> {
    if page.section(&Section::Defaults).is_some() {
        return [Section::Defaults, Section::OnDesktop]
            .iter()
            .map(Section::key)
            .chain(page.defaults_parts().first().map(|own| own.section.key()))
            .collect();
    }
    page.sections
        .iter()
        .take(2)
        .map(|own| own.section.key())
        .collect()
}

/// What `Defaults` says under its title (the mockup): what the module starts with, and who
/// keeps their own. `applies_to` is the registry's `bar,dock` of the module.
pub(crate) fn defaults_legend(label: &str, applies_to: Option<&str>) -> String {
    let (bar, dock) = match applies_to {
        Some(kinds) => (
            kinds.split(',').any(|kind| kind == "bar"),
            kinds.split(',').any(|kind| kind == "dock"),
        ),
        None => (true, true),
    };
    let who = match (bar, dock) {
        (true, false) => "A bar",
        (false, true) => "A dock",
        _ => "A bar or a dock",
    };
    format!(
        "What {label} starts with, wherever it is placed. {who} that has its own value keeps it."
    )
}

impl PageUi {
    /// Whether `section` is unfolded on the pages of `kind`.
    #[cfg(test)]
    fn is_open(&self, kind: &str, section: &str) -> Option<bool> {
        self.open.get(kind).map(|open| open.contains(section))
    }
}

/// How far a row that depends on another one stands in from it, per level.
pub(crate) const CHILD_INDENT: f32 = 16.;

/// How far what a section unfolds stands in from the section: the chevron and its gap, so that a
/// row never starts left of the title it belongs to.
pub(crate) const SECTION_BODY_INDENT: f32 = 20.;

impl Shell {
    /// The sections unfolded on the page of `object`, the first two the first time.
    fn page_open_sections(&mut self, object: &Object, page: &ObjectPage) -> HashSet<String> {
        let kind = kind_key(object);
        // `LOOF_SETTINGS_GPUI_CARVE_OPTIONS_UNFOLD_ALL`: the captures of the alignment pass show
        // every section open.
        // Read once: this runs at every frame of the page.
        static UNFOLD_ALL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *UNFOLD_ALL.get_or_init(|| {
            std::env::var_os("LOOF_SETTINGS_GPUI_CARVE_OPTIONS_UNFOLD_ALL").is_some()
        }) {
            return page.sections.iter().map(|own| own.section.key()).collect();
        }
        self.carve
            .page
            .open
            .entry(kind)
            .or_insert_with(|| first_open(page))
            .clone()
    }

    /// Folds or unfolds `section` on the pages of the kind of `object`.
    fn page_toggle(&mut self, object: &Object, section: &str, cx: &mut Context<Self>) {
        let kind = kind_key(object);
        let open = self.carve.page.open.entry(kind).or_default();
        if !open.remove(section) {
            open.insert(section.to_owned());
        }
        cx.notify();
    }

    /// Unfolds the section `section` of the page of `object` and brings it into view at the next
    /// paint: where `Search settings` lands on a row of the page.
    pub(crate) fn page_reveal(&mut self, object: &Object, section: &Section) {
        self.page_open_section(object, section);
        self.carve.page.reveal = Some(section.key());
    }

    /// Unfolds the section `section` of the page of `object`, without moving the view: where `Open
    /// in…` goes, the row bringing itself into view ([`crate::carve::arrival`]). On the page of a
    /// module type, the sub-sections are in `Defaults`, which opens with them.
    pub(crate) fn page_open_section(&mut self, object: &Object, section: &Section) {
        let kind = kind_key(object);
        let fresh = !self.carve.page.open.contains_key(&kind);
        let open = self.carve.page.open.entry(kind).or_default();
        if matches!(object, Object::ModuleType { .. }) {
            if fresh {
                open.insert(Section::Defaults.key());
                open.insert(Section::OnDesktop.key());
            }
            if !matches!(section, Section::Defaults | Section::OnDesktop) {
                open.insert(Section::Defaults.key());
            }
        }
        open.insert(section.key());
    }

    /// Unfolds and brings into view the section that holds the configuration row `id` (a registry
    /// id, `dock.auto-hide-delay`) on the page of the selection. Nothing when the page does not show
    /// it.
    pub(crate) fn page_reveal_param(&mut self, id: &str) {
        let selection = self.carve.selection().clone();
        let Some(page) = self.settings.object_page(&selection) else {
            return;
        };
        let section = page.section_of_param(self.settings.registry(), id).cloned();
        if let Some(section) = section {
            self.page_reveal(selection.object(), &section);
        }
    }

    /// The page of the object of `selection`, as the content of the scroll area of the window.
    pub(crate) fn opt_object_page(
        &mut self,
        t: &Tokens,
        selection: &Selection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.settings.registry().params().is_empty() {
            return muted_note(t, "Connect to the running core to edit the settings.");
        }
        let object = selection.object().clone();
        let Some(page) = self.settings.object_page(selection) else {
            return div().into_any_element();
        };
        if self.opt_is_gone(&object) {
            self.opt_band_hidden();
            return self.opt_gone_note(t, &object, cx);
        }
        self.page_arrival_observe(window, cx);
        let open = self.page_open_sections(&object, &page);
        self.carve.page.keepers = page
            .plan
            .target
            .clone()
            .map(|target| (target.clone(), self.settings.config_keepers(&target)));
        let hosted: Vec<(Hosted, PageRow)> = page
            .hosted
            .iter()
            .flat_map(|own| {
                page.hosted_rows(own.part)
                    .into_iter()
                    .filter(|(found, _)| found.key == own.key)
                    .map(|(found, row)| (*found, row.clone()))
            })
            .collect();
        self.carve.page.hosted = Some((object.clone(), hosted));
        self.page_strip_observe(&object, &page, window, cx);
        let mut top: Vec<AnyElement> = Vec::new();
        // One `All settings` for the page, at its head, a quiet word without an icon: the advanced
        // editor gets no showcase before its own redesign.
        // The list of the places of a module type has no setting of its own.
        if !matches!(object, Object::ModuleType { .. }) {
            let open = self.look_scope_switch(cx);
            top.push(crate::carve::look::inspector::scope_switch_line(open).into_any_element());
        }
        top.extend(self.opt_standby_banner(t, &object, cx));
        top.extend(self.opt_new_note(t, &object));
        top.extend(self.opt_restore_row(t, &page.plan, cx));
        top.extend(self.opt_weather_place(t, &page.plan, cx));
        let reveal = self.carve.page.reveal.take();
        let mut band_drawn = false;
        let mut sections: Vec<AnyElement> = Vec::new();
        // The sub-sections of `Defaults` are drawn inside it, not in the list.
        let nested: Vec<Section> = page
            .defaults_parts()
            .iter()
            .map(|own| own.section.clone())
            .collect();
        for own in page
            .sections
            .iter()
            .filter(|own| !nested.contains(&own.section))
        {
            sections.extend(self.page_section_of(
                t,
                selection,
                &page,
                own,
                &open,
                reveal.as_deref(),
                false,
                &mut band_drawn,
                window,
                cx,
            ));
        }
        if !band_drawn {
            self.opt_band_hidden();
        }
        div()
            .id("page")
            .w_full()
            .flex()
            .flex_col()
            .gap(px(t.spacing.sm))
            // The signal of `Open in…` goes when the pointer leaves its row, or presses elsewhere.
            .on_mouse_move(cx.listener(|shell, event: &gpui::MouseMoveEvent, _, cx| {
                shell.page_arrival_pointer(event.position, cx);
            }))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|shell, event: &gpui::MouseDownEvent, _, cx| {
                    shell.page_arrival_press(event.position, cx);
                }),
            )
            .children(top)
            .child(div().w_full().flex().flex_col().children(sections))
            .into_any_element()
    }

    /// What the page of `object` says of the work in `Position` and `Visibility` (the reserved strip of
    /// a Dock): another page starts afresh; a change of one of their rows opens the grace (and the
    /// frame that ends it is asked for); the keyboard inside one of them is read. Cheap, and asks for a
    /// frame only when something changed.
    fn page_strip_observe(
        &mut self,
        object: &Object,
        page: &ObjectPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let strip = &mut self.carve.page.strip;
        if strip.object.as_ref() != Some(object) {
            let focus = strip.focus.take();
            *strip = StripUi {
                object: Some(object.clone()),
                focus,
                ..StripUi::default()
            };
        }
        if !is_strip_page(object) {
            return;
        }
        let focus = strip
            .focus
            .get_or_insert_with(|| [cx.focus_handle(), cx.focus_handle()])
            .clone();
        // A control inside the section has the keyboard; the section itself, focused by a click on
        // its blank part, is not a control.
        let focused = focus
            .iter()
            .any(|handle| handle.contains_focused(window, cx) && !handle.is_focused(window));
        let values: Vec<Option<serde_json::Value>> = page
            .sections
            .iter()
            .filter(|own| strip_section(&own.section).is_some())
            .flat_map(|own| own.rows.iter().map(|row| row.row.field.explicit.clone()))
            .collect();
        let strip = &mut self.carve.page.strip;
        let changed = strip
            .values
            .as_ref()
            .is_some_and(|before| *before != values);
        strip.values = Some(values);
        if changed {
            strip.grace_until = Some(Instant::now() + STRIP_GRACE);
            // The frame that lets the strip go once the grace is over.
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(STRIP_GRACE + Duration::from_millis(50))
                    .await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
        if strip.focused != focused {
            strip.focused = focused;
            cx.notify();
        }
    }

    /// The listeners of `Position` and `Visibility` on the page of a Dock: the pointer over the
    /// section, a press in it until it is released (wherever), the keyboard inside it.
    fn page_strip_section(
        &mut self,
        section: gpui::Stateful<gpui::Div>,
        index: usize,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let Some(focus) = self
            .carve
            .page
            .strip
            .focus
            .as_ref()
            .map(|focus| focus[index].clone())
        else {
            return section;
        };
        section
            .track_focus(&focus)
            .on_hover(cx.listener(move |shell, hovered: &bool, _, cx| {
                let strip = &mut shell.carve.page.strip;
                if strip.hovered[index] != *hovered {
                    strip.hovered[index] = *hovered;
                    cx.notify();
                }
            }))
            .capture_any_mouse_down(cx.listener(|shell, _, _, cx| {
                if !shell.carve.page.strip.pressed {
                    shell.carve.page.strip.pressed = true;
                    cx.notify();
                }
            }))
            .capture_any_mouse_up(cx.listener(|shell, _, _, cx| shell.page_strip_released(cx)))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|shell, _, _, cx| shell.page_strip_released(cx)),
            )
    }

    fn page_strip_released(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.carve.page.strip.pressed) {
            cx.notify();
        }
    }

    /// A section of the page, or nothing when it has nothing to show (folded or not). `nested`: it is
    /// a sub-section of `Defaults` (the page of a module type), drawn as a part.
    #[allow(clippy::too_many_arguments)]
    fn page_section_of(
        &mut self,
        t: &Tokens,
        selection: &Selection,
        page: &ObjectPage,
        own: &PageSection,
        open: &HashSet<String>,
        reveal: Option<&str>,
        nested: bool,
        band_drawn: &mut bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let object = selection.object().clone();
        let key = own.section.key();
        let unfolded = open.contains(&key);
        let body = if unfolded {
            self.page_section_body(
                t, selection, page, own, open, reveal, band_drawn, window, cx,
            )
        } else {
            Vec::new()
        };
        // A section with nothing to show is left out, folded or not.
        if unfolded && body.is_empty() {
            return None;
        }
        if !unfolded && !self.page_section_has_content(selection, page, own) {
            return None;
        }
        // The mark of a row comes up to the title of its section: it holds a value
        // set here precisely. Only a folded section carries it: unfolded, its rows say it.
        let unsaved = !unfolded && self.page_section_own(selection, own);
        // What the documents behind the page say (`<layer> writes part of this · Open`, who keeps
        // their own look · `Review`) stands at the right end of the title line of `Appearance`, so
        // that it adds no height and moves no row when it comes. Asked after the body: the
        // face opens its document while it is drawn.
        let notice = if own.section == Section::Appearance {
            self.look_title_notices(selection, t, cx)
        } else {
            None
        };
        Some(self.page_section(
            t,
            &object,
            own,
            unsaved,
            notice,
            unfolded,
            nested,
            body,
            reveal == Some(key.as_str()),
            cx,
        ))
    }

    /// Whether a folded section would show something once unfolded: its rows, or what the view adds
    /// to it (the name, the band, the Theme, the Effects, the placement).
    fn page_section_has_content(
        &mut self,
        selection: &Selection,
        page: &ObjectPage,
        own: &PageSection,
    ) -> bool {
        if !own.rows.is_empty() {
            return true;
        }
        let object = selection.object();
        match own.section {
            Section::Position => matches!(object, Object::Instance { .. }),
            Section::Contents => {
                super::strip::shows_on(selection)
                    || matches!(object, Object::Type { kind } if !self.settings.kind_modules(*kind).is_empty())
            }
            Section::Appearance => {
                self.settings.appearance_available() && object.theme_node().is_some()
            }
            Section::Animations => {
                self.settings.appearance_available()
                    && !self.look_view_of(selection).effects.is_empty()
            }
            // The place of a module is its place in one object: none on its page for all of them.
            Section::Placement => page.plan.placement.is_some() && selection.in_all_of().is_none(),
            // The two sections of the first level of a module type always have something to say.
            Section::Defaults | Section::OnDesktop => true,
            Section::Visibility | Section::Size | Section::Group(_) => false,
        }
    }

    /// Whether a section holds a value set here precisely: one of its configuration rows wears the
    /// full dot, or a row of the appearance of the object does.
    fn page_section_own(&mut self, selection: &Selection, own: &PageSection) -> bool {
        use loof_settings_model::inherit_mark::MarkKind;
        let rows = own.rows.iter().any(|row| {
            self.opt_field_mark(&row.target, &row.row.field)
                .is_some_and(|mark| mark.kind == MarkKind::Own)
        });
        if rows {
            return true;
        }
        if own.section != Section::Appearance
            || !self.settings.appearance_available()
            || selection.object().theme_node().is_none()
        {
            return false;
        }
        let view = self.look_view_of(selection);
        view.rows.iter().any(|row| {
            let keys = self.look_row_keys(row);
            self.settings
                .theme_mark(selection, row, &keys)
                .is_some_and(|mark| mark.kind == MarkKind::Own)
        })
    }

    /// A section: its head (the chevron, the title, the dot of a value set here) and, unfolded, its
    /// body.
    #[allow(clippy::too_many_arguments)]
    fn page_section(
        &mut self,
        t: &Tokens,
        object: &Object,
        own: &PageSection,
        unsaved: bool,
        notice: Option<AnyElement>,
        unfolded: bool,
        nested: bool,
        body: Vec<AnyElement>,
        reveal: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = t.colors;
        let key = own.section.key();
        let title = own.section.title().to_owned();
        let toggle = {
            let (object, key) = (object.clone(), key.clone());
            loof_gpui_kit::focus::activatable_row(
                div()
                    .id(SharedString::from(format!("page-section-{key}")))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .min_h(px(t.spacing.control_height))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .rounded(px(t.radii.control))
                    // A sub-section of `Defaults` is a part: lighter, as the parts of the Theme.
                    .text_size(px(if nested {
                        t.typography.small
                    } else {
                        t.typography.label
                    }))
                    .font_weight(if nested {
                        FontWeight::NORMAL
                    } else {
                        FontWeight::SEMIBOLD
                    })
                    .text_color(if nested { c.text } else { c.text_strong })
                    .hover(move |style| style.bg(c.control_bg_hover))
                    .child(
                        icon(
                            if unfolded {
                                Icon::ChevronDown
                            } else {
                                Icon::ChevronRight
                            },
                            px(14.),
                        )
                        .flex_none()
                        .text_color(c.text_muted),
                    )
                    .child(SharedString::from(title))
                    // The section holds a value set here precisely: the dot of its rows, come up.
                    .when(unsaved, |head| {
                        head.child(loof_gpui_kit::row_window::RowSign::Own.render(t))
                    }),
                t,
                {
                    let entity = cx.entity();
                    move |_, cx| {
                        let (object, key) = (object.clone(), key.clone());
                        entity.update(cx, |shell, cx| shell.page_toggle(&object, &key, cx));
                    }
                },
            )
        };
        // The title line: the section's own toggle, and at its right end the notice, when there is
        // one, outside the toggle so that a click on it does not fold the section.
        let head = match notice {
            Some(notice) => div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(t.spacing.sm))
                .child(toggle.flex_1().min_w_0())
                .child(notice)
                .into_any_element(),
            None => toggle.into_any_element(),
        };
        // A link led to the section itself: its head signals it.
        let head = match self.page_arrival_of_section(&own.section) {
            Some(arrived) => arrived_row(
                div()
                    .id(SharedString::from(format!("page-arrival-{key}")))
                    .child(head),
                Some(arrived),
                t,
            ),
            None => head,
        };
        // A section asked for by `Search settings` comes to the top of the view at its first paint:
        // the offset is read and set at paint, where the scroll area knows where it stands.
        let anchor = reveal.then(|| {
            let handle = self.scroll_handle("carve-scroll");
            canvas(
                move |bounds, window, _| {
                    let viewport = handle.bounds();
                    let offset = handle.offset();
                    let max = handle.max_offset();
                    let wanted = (offset.y - (bounds.origin.y - viewport.origin.y))
                        .min(px(0.))
                        .max(-max.height);
                    handle.set_offset(point(offset.x, wanted));
                    window.refresh();
                },
                |_, _, _, _| {},
            )
            .w_full()
            .h(px(0.))
        });
        let section = div().id(SharedString::from(format!("page-{}", own.section.key())));
        // `Position` and `Visibility` of a Dock or of a Bar say when the user works in them: the
        // desktop washes the strip the object reserves meanwhile.
        let section = match strip_section(&own.section).filter(|_| is_strip_page(object)) {
            Some(index) => self.page_strip_section(section, index, cx),
            None => section,
        };
        section
            .w_full()
            .flex()
            .flex_col()
            .pt(px(t.spacing.xs))
            .when(!nested, |section| section.border_b_1())
            .when(nested, |section| section.border_t_1().pl(px(10.)))
            .border_color(c.border_subtle)
            .children(anchor)
            .child(head)
            .when(unfolded, |section| {
                section.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(t.spacing.xxs))
                        .pl(px(SECTION_BODY_INDENT))
                        .pb(px(t.spacing.sm))
                        .children(body),
                )
            })
            .into_any_element()
    }

    /// What an unfolded section shows: its configuration rows, then what the view adds to it.
    #[allow(clippy::too_many_arguments)]
    fn page_section_body(
        &mut self,
        t: &Tokens,
        selection: &Selection,
        page: &ObjectPage,
        own: &PageSection,
        open: &HashSet<String>,
        reveal: Option<&str>,
        band_drawn: &mut bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let object = selection.object().clone();
        let mut body: Vec<AnyElement> = Vec::new();
        // A Bar or a Dock says where it is and moves on the desktop (owner's review of 20 Nov): its
        // screen and its edge are no rows of their own any more, its name is the title's `Rename`.
        let placed = own.section == Section::Position && matches!(object, Object::Instance { .. });
        if placed && let Object::Instance { kind, name } = &object {
            body.push(self.page_where_row(t, *kind, name, cx));
        }
        if own.section == Section::Placement && selection.in_all_of().is_none() {
            body.extend(self.page_placement(t, selection, page, cx));
        }
        // The rows of a section go by name, as everywhere on the page (owner's review of 25 Nov), and
        // a row that depends on another one comes right under it, as its child: `Collapsed hint`
        // under `Visibility`, `Handle width` under it.
        let by_family = loof_settings_model::object_page::family_order(
            own.rows.iter().collect::<Vec<_>>(),
            |row| row.row.field.key.clone(),
            |row| row.row.field.parent.clone(),
            |row| loof_settings_model::object_page::page_label(&row.row.field.label),
        );
        for (depth, row) in by_family {
            // A row that cannot be edited now is not on the page: it comes with the value of its
            // parent that makes it apply.
            if row.row.field.inactive.is_some() {
                continue;
            }
            if super::weather::is_hidden(&page.plan.object, &row.row.field.key) {
                continue;
            }
            // A row a part of the Theme hosts is drawn in its part, by the inspector below.
            if own.section == Section::Appearance
                && page
                    .hosted
                    .iter()
                    .any(|hosted| hosted.key == row.row.field.key)
            {
                continue;
            }
            if placed
                && loof_settings_model::object_page::PER_OBJECT_KEYS
                    .contains(&row.row.field.key.as_str())
            {
                continue;
            }
            let ctx = RowCtx {
                id: target_slug(&row.target),
                target: row.target.clone(),
                compact: true,
            };
            let line = self.opt_field_row(t, &ctx, &row.row, cx);
            body.push(if depth == 0 {
                line
            } else {
                div()
                    .pl(px(CHILD_INDENT * depth as f32))
                    .child(line)
                    .into_any_element()
            });
        }
        match &own.section {
            Section::Contents => {
                if let Some(band) = self.opt_band(t, selection, window, cx) {
                    *band_drawn = true;
                    body.push(band);
                }
                // The page of the Docks lists the modules placed in at least one of them.
                if let Object::Type { kind } = &object {
                    body.extend(self.page_kind_modules(t, *kind, cx));
                }
            }
            Section::Appearance => body.extend(self.page_appearance(t, selection, window, cx)),
            Section::Animations => body.extend(self.look_effects_inline(t, selection, cx)),
            // What the module starts with: its legend, then its groups and its appearance as parts.
            Section::Defaults => {
                body.push(self.page_defaults_legend(t, &object));
                for part in page.defaults_parts() {
                    body.extend(self.page_section_of(
                        t, selection, page, part, open, reveal, true, band_drawn, window, cx,
                    ));
                }
            }
            // Where the module is placed and what each place keeps of its own.
            Section::OnDesktop => {
                if let Object::ModuleType { module_type } = &object {
                    body.extend(self.page_on_desktop(t, module_type, cx));
                }
            }
            _ => {}
        }
        body
    }

    /// `Position` of a Bar or a Dock: where it stands, `Bottom edge · Screen 2`, and `Move`, which
    /// starts the gesture of the desktop (the editor folds, the free edges light on every screen, a
    /// click puts it there as an unsaved change). An object that is off says `Off`, its banner has
    /// the way back.
    fn page_where_row(
        &mut self,
        t: &Tokens,
        kind: ObjectKind,
        name: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let map = self.settings.screen_map(&self.objects.info);
        let place = loof_settings_model::object_page::place_line(&map, kind, name);
        let control = match &place {
            Some(_) => {
                let (entity, name) = (cx.entity(), name.to_owned());
                // While it moves, the button is the way out.
                let moving = self.is_moving_object(kind, &name);
                Button::new("page-move", if moving { CANCEL_MOVE } else { MOVE })
                    .small()
                    .disabled(self.locked_by_try_on())
                    .on_click(move |window, cx| {
                        entity.update(cx, |shell, cx| {
                            if shell.is_moving_object(kind, &name) {
                                shell.end_placing(cx);
                            } else {
                                shell.begin_move_object(kind, &name, window, cx);
                            }
                        });
                    })
                    .into_any_element()
            }
            None => div().into_any_element(),
        };
        let label = place.unwrap_or_else(|| "Off".to_owned());
        let crumb = format!("{} › Position", self.object_title(kind, name));
        let mut row = Row::new("page-where", label.clone(), control).inline(true);
        // The name of the line is the target of its window: no `?` stands by a name.
        row.name = Some(self.plain_row_target(
            t,
            SharedString::from("rw-page-where"),
            label,
            crumb,
            "Where it stands on the desktop. Move lights the free edges of every screen: click \
             one to put it there. The arrows and Enter choose one too. Cancel or Esc leaves it \
             where it is.",
            cx,
        ));
        row.render(t)
    }

    /// `Placement` of a placed module (owner's third review of 20 Nov), as the `Position` of a Bar or
    /// a Dock: one line that says where it stands, `Top bar · Center · 2 of 3`, and `Move`, which
    /// carries it on the desktop ([`Shell::begin_move_module`]). The carry walks the zones by the
    /// keyboard, not the ranks in a zone: `Earlier` and `Later`, two small icon buttons before
    /// `Move`, keep that step, each a gesture of the module with its toast and `Undo`.
    fn page_placement(
        &mut self,
        t: &Tokens,
        selection: &Selection,
        page: &ObjectPage,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let object = selection.object().clone();
        let (
            Object::Module {
                instance,
                zone,
                index,
                module_type,
                kind,
            },
            Some(placement),
        ) = (object.clone(), page.plan.placement)
        else {
            return Vec::new();
        };
        let name = self.carve_selection_title(&Selection::new(Object::instance(kind, &instance)));
        let label = loof_settings_model::object_page::module_place_line(
            self.settings.config().draft(),
            kind,
            &instance,
            &name,
            zone,
            index,
        );
        let request = move |to: (Zone, usize)| DropRequest {
            surface: instance.clone(),
            module_type: module_type.clone(),
            from: (zone, index),
            to: Some(to),
            to_surface: None,
            fate: Fate::Zone,
        };
        let step =
            |id: &'static str, glyph: Icon, words: &'static str, to: Option<(Zone, usize)>| {
                let entity = cx.entity();
                let request = request.clone();
                Button::icon_button(id, glyph)
                    .small()
                    .tooltip(words)
                    .disabled(to.is_none())
                    .on_click(move |_, cx| {
                        if let Some(to) = to {
                            let request = request(to);
                            entity.update(cx, |shell, cx| {
                                shell.module_gesture(
                                    |settings| settings.apply_drop(&request).map(Into::into),
                                    cx,
                                );
                            });
                        }
                    })
            };
        // The position is read before the move: one step later is two places further.
        let earlier = placement
            .can_move_earlier()
            .then(|| (zone, index.saturating_sub(1)));
        let later = placement.can_move_later().then(|| (zone, index + 2));
        let move_button = {
            let entity = cx.entity();
            // While it moves, the button is the way out.
            let moving = self.is_moving_module();
            Button::new("page-module-move", if moving { CANCEL_MOVE } else { MOVE })
                .small()
                .disabled(self.locked_by_try_on())
                .on_click(move |window, cx| {
                    entity.update(cx, |shell, cx| {
                        if shell.is_moving_module() {
                            shell.end_placing(cx);
                        } else {
                            shell.begin_move_module(&object, window, cx);
                        }
                    });
                })
        };
        let control = div()
            .flex()
            .items_center()
            .gap(px(t.spacing.xs))
            .child(step(
                "page-move-earlier",
                Icon::ChevronLeft,
                "Earlier",
                earlier,
            ))
            .child(step("page-move-later", Icon::ChevronRight, "Later", later))
            .child(move_button)
            .into_any_element();
        let mut row = Row::new("page-placement", label.clone(), control).inline(true);
        row.name = Some(self.plain_row_target(
            t,
            SharedString::from("rw-page-placement"),
            label,
            format!("{name} › Placement"),
            "Where the module stands. Move lights the zones of every bar and dock that takes it: \
             click one to put it there. The arrows and Enter choose a zone too. Cancel or Esc \
             leaves it where it is. Earlier and Later move it one place in its zone.",
            cx,
        ));
        vec![row.render(t)]
    }

    /// `Appearance`: the short list of the object's look, its parts, what the page says of its level,
    /// then the Effects of an object that is not a Dock. `All settings ›` follows, as under every
    /// section.
    fn page_appearance(
        &mut self,
        t: &Tokens,
        selection: &Selection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if !self.settings.appearance_available() || selection.object().theme_node().is_none() {
            return Vec::new();
        }
        let mut body: Vec<AnyElement> = Vec::new();
        body.extend(self.look_level_notes(t, selection));
        // The notices of the documents behind the page are in the title line of the section.
        match look::render_with(
            self,
            selection,
            look::inspector::Notices::InTitle,
            window,
            cx,
        ) {
            look::Body::Scroll { content, .. } | look::Body::Fill(content) => body.push(content),
        }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use loof_settings_model::object_page::sections_of;
    use loof_settings_model::options::Scope;

    /// Owner's review of 23 Nov: the reserved strip is a Dock's or a Bar's, and only while its
    /// `Position` or `Visibility` is worked on (pointer, drag, keyboard, a short grace after a change), never
    /// during `Move`, never on another page.
    #[test]
    fn the_strip_is_wanted_while_position_or_visibility_of_a_dock_is_worked_on() {
        let dock = Object::instance(ObjectKind::Dock, "main-dock");
        let bar = Object::instance(ObjectKind::StatusBar, "top");
        assert!(is_strip_page(&dock));
        assert!(is_strip_page(&bar), "a Bar as a Dock");
        assert!(!is_strip_page(&Object::Type {
            kind: ObjectKind::Dock
        }));
        // Only `Position` and `Visibility` move it.
        assert_eq!(strip_section(&Section::Position), Some(0));
        assert_eq!(strip_section(&Section::Visibility), Some(1));
        for other in [
            Section::Size,
            Section::Contents,
            Section::Appearance,
            Section::Animations,
            Section::Placement,
            Section::Defaults,
            Section::OnDesktop,
        ] {
            assert_eq!(strip_section(&other), None, "{other:?}");
        }
        let now = Instant::now();
        let mut strip = StripUi {
            object: Some(dock.clone()),
            ..StripUi::default()
        };
        assert!(!strip.working_on(&dock, now), "nothing worked on");
        strip.hovered[1] = true;
        assert!(strip.working_on(&dock, now), "the pointer over Visibility");
        // Another page: the state is not its own.
        assert!(!strip.working_on(&bar, now));
        strip.hovered = [false; 2];
        strip.pressed = true;
        assert!(strip.working_on(&dock, now), "a slider of Position dragged");
        strip.pressed = false;
        strip.focused = true;
        assert!(strip.working_on(&dock, now), "the keyboard inside");
        strip.focused = false;
        strip.grace_until = Some(now + STRIP_GRACE);
        assert!(strip.working_on(&dock, now), "a value just typed");
        assert!(
            !strip.working_on(&dock, now + STRIP_GRACE),
            "the grace is over"
        );
        // The decision: the page of a Dock or of a Bar, not moved, worked on.
        assert!(strip_wanted(true, false, true));
        assert!(!strip_wanted(false, false, true), "no other page");
        assert!(
            !strip_wanted(true, true, true),
            "Move… shows the places instead"
        );
        assert!(
            !strip_wanted(true, false, false),
            "Size, Appearance…: not wanted"
        );
        assert_eq!(STRIP_GRACE, Duration::from_millis(1_500));
    }

    #[test]
    fn the_sections_are_remembered_per_kind_of_object() {
        let dock = Object::instance(ObjectKind::Dock, "main");
        let side = Object::instance(ObjectKind::Dock, "side");
        let bar = Object::instance(ObjectKind::StatusBar, "top");
        assert_eq!(kind_key(&dock), kind_key(&side));
        assert_ne!(kind_key(&dock), kind_key(&bar));
        assert_eq!(
            kind_key(&Object::Type {
                kind: ObjectKind::Dock
            }),
            kind_key(&dock),
            "all the Docks fold like a Dock"
        );
        let clock = Object::module(ObjectKind::StatusBar, "top", Zone::End, 0, "datetime");
        // The page of a module type has other sections than a placed module's: its own folds.
        assert_ne!(kind_key(&clock), kind_key(&Object::module_type("datetime")));
        assert_eq!(
            kind_key(&Object::module_type("datetime")),
            kind_key(&Object::module_type("datetime"))
        );
    }

    #[test]
    fn a_module_type_opens_its_two_sections_and_its_first_group() {
        let sections = sections_of(
            &Object::module_type("applications"),
            &["Listing".to_owned(), "Window list".to_owned()],
        );
        let page = ObjectPage {
            scope: loof_settings_model::object_page::PageScope {
                scope: Scope::All,
                choices: Vec::new(),
                sentence: String::new(),
            },
            plan: loof_settings_model::options::OptionsPlan {
                object: Object::Root,
                scope: Scope::All,
                scopes: Vec::new(),
                target: None,
                sections: Vec::new(),
                placement: None,
                launcher: false,
            },
            sections: sections
                .into_iter()
                .map(|section| PageSection {
                    section,
                    rows: Vec::new(),
                })
                .collect(),
            hosted: Vec::new(),
        };
        assert_eq!(
            first_open(&page),
            HashSet::from([
                "defaults".to_owned(),
                "on desktop".to_owned(),
                "group-listing".to_owned()
            ])
        );
    }

    #[test]
    fn the_legend_of_the_defaults_names_the_kinds_that_can_keep_their_own() {
        let both = defaults_legend("Applications", Some("bar,dock"));
        assert_eq!(
            both,
            "What Applications starts with, wherever it is placed. A bar or a dock that has its own \
             value keeps it."
        );
        assert!(defaults_legend("Tray", Some("bar")).contains("A bar that"));
        assert!(defaults_legend("Dock thing", Some("dock")).contains("A dock that"));
        assert_eq!(defaults_legend("Applications", None), both);
    }

    #[test]
    fn a_kind_opens_its_first_two_sections() {
        let sections = sections_of(&Object::instance(ObjectKind::Dock, "main"), &[]);
        let page = ObjectPage {
            scope: loof_settings_model::object_page::PageScope {
                scope: Scope::All,
                choices: Vec::new(),
                sentence: String::new(),
            },
            plan: loof_settings_model::options::OptionsPlan {
                object: Object::Root,
                scope: Scope::All,
                scopes: Vec::new(),
                target: None,
                sections: Vec::new(),
                placement: None,
                launcher: false,
            },
            sections: sections
                .into_iter()
                .map(|section| PageSection {
                    section,
                    rows: Vec::new(),
                })
                .collect(),
            hosted: Vec::new(),
        };
        let open = first_open(&page);
        assert_eq!(
            open,
            HashSet::from(["position".to_owned(), "visibility".to_owned()])
        );
        let mut ui = PageUi::default();
        assert_eq!(ui.is_open("dock", "position"), None);
        ui.open.insert("dock".to_owned(), open);
        assert_eq!(ui.is_open("dock", "position"), Some(true));
        assert_eq!(ui.is_open("dock", "appearance"), Some(false));
    }
}
