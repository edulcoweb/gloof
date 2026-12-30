//! Filterable list of applications: a search field above a virtualised list of `icon + name` rows.
//! Settings mounts it in a dialog to pin an installed application; the keyboard
//! launcher will mount it in an Overlay of the host.
//!
//! [`AppPicker`] knows neither where the applications come from nor what picking one does: its
//! owner gives it the entries ([`AppPicker::set_applications`]) and answers its events.
//!
//! - [`AppPickerEvent::Picked`]: a row was clicked, or activated at the keyboard (Enter or Space
//!   in the list, Enter in the filter for the first row).
//! - [`AppPickerEvent::IconsWanted`]: rows are on screen without an icon. Icons are resolved a
//!   screenful at a time, never for the whole list, and one request at a time: the owner answers
//!   each event with [`AppPicker::set_icons`] (`None` for an icon it could not resolve), and the
//!   picker then asks for the rows on screen at that moment. Rows that left the screen meanwhile,
//!   scrolled away or filtered out, are never asked for.
//! - [`AppPickerEvent::Dismissed`]: Escape in the filter.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FontWeight, Image, IntoElement, Render,
    SharedString, WeakEntity, Window, div, img, prelude::*, px,
};

use crate::icons::{Icon, icon16};
use crate::text_input::{TextInput, TextInputEvent};
use crate::tokens::tokens;
use crate::virtual_list::{VirtualList, VirtualListEvent};

const ROW_HEIGHT: f32 = 40.;
const ICON_SIZE: f32 = 24.;
/// Icons asked for by one [`AppPickerEvent::IconsWanted`]: a screenful.
const ICON_BATCH: usize = 12;

/// One application of the list. `id` is opaque to the picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppEntry {
    pub id: SharedString,
    pub label: SharedString,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppPickerEvent {
    Picked(SharedString),
    IconsWanted(Vec<SharedString>),
    Dismissed,
}

/// What the rows read while the list draws them.
#[derive(Default)]
struct Shared {
    /// The entries the filter keeps, in display order.
    rows: Vec<AppEntry>,
    /// Resolved icons; `None` for an application that has none.
    icons: HashMap<SharedString, Option<Arc<Image>>>,
    picked: HashSet<SharedString>,
    /// Rows of the last draw without an icon, while no request is in flight.
    wanted: Vec<SharedString>,
    /// An [`AppPickerEvent::IconsWanted`] awaits its [`AppPicker::set_icons`].
    in_flight: bool,
    /// A flush of `wanted` is already deferred.
    scheduled: bool,
    picked_label: SharedString,
}

pub struct AppPicker {
    filter: Entity<TextInput>,
    list: Entity<VirtualList>,
    /// Every entry, with its label in lower case for the filter.
    all: Vec<(AppEntry, String)>,
    /// What the empty list says instead of its default text: the owner is still reading the
    /// applications, or could not.
    notice: Option<SharedString>,
    shared: Rc<RefCell<Shared>>,
}

impl EventEmitter<AppPickerEvent> for AppPicker {}

/// Does `label` (lower case) hold every word of `query`?
fn matches(label: &str, query: &str) -> bool {
    query
        .split_whitespace()
        .all(|word| label.contains(&word.to_lowercase()))
}

impl AppPicker {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let shared = Rc::new(RefCell::new(Shared {
            picked_label: "Added".into(),
            ..Shared::default()
        }));
        let filter = cx.new(|cx| TextInput::new(cx).with_placeholder("Search applications"));
        cx.subscribe(&filter, |this, _, event: &TextInputEvent, cx| match event {
            TextInputEvent::Changed => this.refilter(cx),
            TextInputEvent::Submitted => this.pick(0, cx),
            TextInputEvent::Cancelled => cx.emit(AppPickerEvent::Dismissed),
        })
        .detach();
        let picker = cx.weak_entity();
        let list = cx.new(|cx| {
            let shared = shared.clone();
            VirtualList::new(
                0,
                px(ROW_HEIGHT),
                move |index, _selected, _window, cx| row(&shared, &picker, index, cx),
                cx,
            )
        });
        cx.subscribe(&list, |this, _, event: &VirtualListEvent, cx| {
            if let VirtualListEvent::Activated(index) = event {
                this.pick(*index, cx);
            }
        })
        .detach();
        Self {
            filter,
            list,
            all: Vec::new(),
            notice: None,
            shared,
        }
    }

    /// Placeholder of the search field.
    pub fn with_placeholder(self, placeholder: impl Into<SharedString>, cx: &mut App) -> Self {
        self.filter
            .update(cx, |filter, cx| filter.set_placeholder(placeholder, cx));
        self
    }

    /// Word shown on a row once [`AppPicker::set_picked`] names it.
    pub fn with_picked_label(self, label: impl Into<SharedString>) -> Self {
        self.shared.borrow_mut().picked_label = label.into();
        self
    }

    /// Replaces the entries. Resolved icons and picked marks are kept for the ids that remain.
    pub fn set_applications(&mut self, applications: Vec<AppEntry>, cx: &mut Context<Self>) {
        self.all = applications
            .into_iter()
            .map(|entry| {
                let label = entry.label.to_lowercase();
                (entry, label)
            })
            .collect();
        self.refilter(cx);
    }

    /// Text of the empty list, instead of "No application." (`None` restores it): the entries are
    /// not there yet, or could not be read.
    pub fn set_notice(&mut self, notice: Option<SharedString>, cx: &mut Context<Self>) {
        self.notice = notice;
        cx.notify();
    }

    /// Number of entries, filter aside.
    pub fn count(&self) -> usize {
        self.all.len()
    }

    /// Answers [`AppPickerEvent::IconsWanted`]: `None` for an application without an icon, or
    /// whose icon could not be resolved (its row shows an initial until the next
    /// [`AppPicker::reset`]). The rows then on screen without an icon are asked for in turn.
    pub fn set_icons(
        &mut self,
        icons: impl IntoIterator<Item = (SharedString, Option<Arc<Image>>)>,
        cx: &mut Context<Self>,
    ) {
        {
            let mut shared = self.shared.borrow_mut();
            shared.icons.extend(icons);
            shared.in_flight = false;
        }
        self.list.update(cx, |_, cx| cx.notify());
    }

    /// Marks exactly the rows of `ids` as done: they show the picked label and no longer pick,
    /// and every other row picks again.
    pub fn set_picked(
        &mut self,
        ids: impl IntoIterator<Item = SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.shared.borrow_mut().picked = ids.into_iter().collect();
        self.list.update(cx, |_, cx| cx.notify());
    }

    /// Puts the keyboard focus in the search field.
    pub fn focus(&self, window: &mut Window, cx: &App) {
        self.filter.read(cx).focus(window);
    }

    /// Empties the search field and puts the keyboard focus in it.
    pub fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter.update(cx, |filter, cx| {
            filter.set_value_at_start("", cx);
            filter.focus(window);
        });
        {
            let mut shared = self.shared.borrow_mut();
            shared.picked.clear();
            // An icon that could not be resolved gets another chance.
            shared.icons.retain(|_, icon| icon.is_some());
        }
        self.refilter(cx);
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        let query = self.filter.read(cx).value().to_owned();
        let rows: Vec<AppEntry> = self
            .all
            .iter()
            .filter(|(_, label)| matches(label, &query))
            .map(|(entry, _)| entry.clone())
            .collect();
        let count = rows.len();
        self.shared.borrow_mut().rows = rows;
        self.list.update(cx, |list, cx| {
            list.set_count(count, cx);
            list.select(None, cx);
            list.set_scroll_top(px(0.), cx);
        });
        cx.notify();
    }

    fn pick(&mut self, index: usize, cx: &mut Context<Self>) {
        let id = {
            let shared = self.shared.borrow();
            let Some(entry) = shared.rows.get(index) else {
                return;
            };
            if shared.picked.contains(&entry.id) {
                return;
            }
            entry.id.clone()
        };
        cx.emit(AppPickerEvent::Picked(id));
    }

    /// Asks the owner for the icons of the rows drawn without one.
    fn flush_wanted(&mut self, cx: &mut Context<Self>) {
        let batch: Vec<SharedString> = {
            let mut shared = self.shared.borrow_mut();
            shared.scheduled = false;
            let mut wanted = std::mem::take(&mut shared.wanted);
            if shared.in_flight {
                return;
            }
            wanted.truncate(ICON_BATCH);
            shared.in_flight = !wanted.is_empty();
            wanted
        };
        if !batch.is_empty() {
            cx.emit(AppPickerEvent::IconsWanted(batch));
        }
    }
}

/// One row: icon, name, and the picked mark. A row drawn without an icon asks for it, unless a
/// request is in flight, through a deferred call: the list is being drawn, the picker cannot be
/// updated from here.
fn row(
    shared: &Rc<RefCell<Shared>>,
    picker: &WeakEntity<AppPicker>,
    index: usize,
    cx: &mut App,
) -> AnyElement {
    let t = tokens(cx);
    let c = &t.colors;
    let (entry, icon, picked, picked_label) = {
        let mut shared = shared.borrow_mut();
        let Some(entry) = shared.rows.get(index).cloned() else {
            return div().into_any_element();
        };
        let icon = shared.icons.get(&entry.id).cloned();
        if icon.is_none() && !shared.in_flight {
            if !shared.wanted.contains(&entry.id) {
                shared.wanted.push(entry.id.clone());
            }
            if !shared.scheduled {
                shared.scheduled = true;
                let picker = picker.clone();
                cx.defer(move |cx| {
                    let _ = picker.update(cx, |picker, cx| picker.flush_wanted(cx));
                });
            }
        }
        let picked = shared.picked.contains(&entry.id);
        (entry, icon.flatten(), picked, shared.picked_label.clone())
    };
    let tile = match icon {
        Some(image) => img(image)
            .size(px(ICON_SIZE))
            .flex_none()
            .into_any_element(),
        // No icon, or not resolved yet: the initial of the name.
        None => div()
            .size(px(ICON_SIZE))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .bg(c.raised)
            .text_size(px(t.typography.caption))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(c.text_muted)
            .child(SharedString::from(
                entry
                    .label
                    .chars()
                    .next()
                    .map(|initial| initial.to_uppercase().to_string())
                    .unwrap_or_default(),
            ))
            .into_any_element(),
    };
    let picker = picker.clone();
    div()
        .id(("app-row", index))
        .size_full()
        // The hover lights a row with the kit's control corners, not a square band.
        .rounded(px(t.radii.control))
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(10.))
        .when(!picked, |row| {
            row.cursor_pointer()
                .hover(|row| row.bg(c.control_bg_hover))
                .on_click(move |_, _, cx| {
                    let _ = picker.update(cx, |picker, cx| picker.pick(index, cx));
                })
        })
        .child(tile)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(t.typography.body))
                .text_color(if picked { c.text_muted } else { c.text })
                .child(entry.label.clone()),
        )
        .children(picked.then(|| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(4.))
                .text_size(px(t.typography.caption))
                .text_color(c.text_muted)
                .child(icon16(Icon::Check).text_color(c.text_muted))
                .child(picked_label)
        }))
        .into_any_element()
}

impl Render for AppPicker {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        let c = &t.colors;
        let shown = self.shared.borrow().rows.len();
        let query = self.filter.read(cx).value().trim().to_owned();
        let count = if shown == 1 {
            "1 application".to_owned()
        } else {
            format!("{shown} applications")
        };
        let body = if shown == 0 {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(t.typography.body))
                .text_color(c.text_muted)
                .child(match &self.notice {
                    Some(notice) => notice.clone(),
                    None if query.is_empty() => "No application.".into(),
                    None => format!("No application matches \u{201c}{query}\u{201d}.").into(),
                })
                .into_any_element()
        } else {
            self.list.clone().into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().flex_1().min_w_0().child(self.filter.clone()))
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(t.typography.caption))
                            .text_color(c.text_faint)
                            .child(SharedString::from(count)),
                    ),
            )
            .child(div().flex_1().min_h_0().child(body))
    }
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn the_filter_keeps_labels_that_hold_every_word() {
        assert!(matches("visual studio code", ""));
        assert!(matches("visual studio code", "  "));
        assert!(matches("visual studio code", "code"));
        assert!(matches("visual studio code", "Studio VIS"));
        assert!(!matches("visual studio code", "studio paint"));
        assert!(!matches("paint", "code"));
    }
}
