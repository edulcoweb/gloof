//! "Manage applications": the modal that edits the pinned items of a Dock.
//!
//! Above, the Dock's pinned content as a grid of icons, name on hover: an application is its
//! icon, a group a container wrapping up to four of its icons. An item is unpinned by the button
//! that shows on hover, a group unfolds below the grid on a click, and items are dragged to
//! reorder, to form a group (the middle of an application), to join one (the middle of a group)
//! or to leave one (onto the grid). Below, always, the search of the installed applications: a
//! pick pins into the unfolded group if there is one, else onto the Dock. Beside the search,
//! "File" and "Folder" open the system picker and pin the file or the folder chosen into the
//! same destination.
//!
//! Pinned items are runtime state of the Dock, not of the configuration draft: every
//! gesture goes at once to the core (`settings.applications.*`), which answers with the tree the
//! dialog then shows. The pure part, where a drop lands and what it comes down to, is
//! `manage_plan.rs`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Context, Entity, FontWeight, Image, IntoElement, MouseButton,
    PathPromptOptions, Render, SharedString, Task, Window, div, img, prelude::*, px,
};
use loof_gpui_kit::app_picker::{AppEntry, AppPicker, AppPickerEvent};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::dialog::Dialog;
use loof_gpui_kit::drag::fraction_in;
use loof_gpui_kit::focus::activatable_row;
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::interaction::{is_key, key};
use loof_gpui_kit::text_input::{TextInput, TextInputEvent};
use loof_gpui_kit::toast::ToastKind;
use loof_gpui_kit::tokens::{Tokens, alpha_hsla, tokens};
use loof_gpui_kit::tooltip::tooltip_text;
use loof_ipc::settings::method;
use serde_json::{Value, json};

use super::apps::{icon_cache, thumbnail};
use super::manage_plan::{Op, Place, Shape, Target, place_in, plan};
use crate::app::Shell;

/// Side of the square tile of an item.
const TILE: f32 = 52.;
const GAP: f32 = 10.;
const DIALOG_WIDTH: f32 = 640.;
/// Tallest the list of installed applications gets.
const LIST_HEIGHT: f32 = 300.;
/// Shortest it gets in Carve's column, where the whole dialog has the 560 px of the window.
const COMPACT_LIST_HEIGHT: f32 = 96.;
/// Tallest the pinned grid gets in Carve's column before it scrolls: two rows of items, one while a
/// group is open below it.
const COMPACT_GRID_HEIGHT: f32 = 148.;
const COMPACT_GRID_HEIGHT_WITH_GROUP: f32 = 78.;
/// What the card of the dialog takes besides its body in Carve's column: its padding, its header
/// of two lines, its footer and the gaps between the three, and a margin to the window's edge.
const COMPACT_CHROME: f32 = 180.;
/// The core reads `shell:AppsFolder` again for each listing.
const LIST_TIMEOUT: Duration = Duration::from_secs(15);
/// Quiet time after the last keystroke in the label of a group before it goes to the core.
const RENAME_DELAY: Duration = Duration::from_millis(500);
/// What a group is called until it is renamed, as the core labels it.
const DEFAULT_LABEL: &str = "Group";

/// Where a part of the dialog stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Status {
    Loading,
    Ready,
    Failed(String),
}

/// What a pinned item is when it is not an application: the core says so for a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PinKind {
    Folder,
    File,
}

impl PinKind {
    /// The `kind` of a pinned entry on the wire; anything else is an application.
    fn from_wire(kind: &str) -> Option<Self> {
        match kind {
            "folder" => Some(Self::Folder),
            "file" => Some(Self::File),
            _ => None,
        }
    }
}

/// One pinned item: an application, a folder or a document, or a group holding applications.
#[derive(Clone)]
pub(crate) struct Pin {
    /// Opaque: the core resolves it.
    pub(crate) id: SharedString,
    pub(crate) label: SharedString,
    pub(crate) icon: Option<Arc<Image>>,
    /// `Some` for a folder or a document; `None` for an application and a group.
    pub(crate) kind: Option<PinKind>,
    /// The applications of a group; `None` for an application.
    pub(crate) items: Option<Vec<Pin>>,
}

impl Pin {
    pub(crate) fn app(id: &str, label: &str, icon: Option<Arc<Image>>) -> Self {
        Self {
            id: id.to_owned().into(),
            label: label.to_owned().into(),
            icon,
            kind: None,
            items: None,
        }
    }

    pub(crate) fn path(id: &str, label: &str, kind: PinKind, icon: Option<Arc<Image>>) -> Self {
        Self {
            kind: Some(kind),
            ..Self::app(id, label, icon)
        }
    }

    pub(crate) fn group(id: &str, label: &str, items: Vec<Pin>) -> Self {
        Self {
            id: id.to_owned().into(),
            label: label.to_owned().into(),
            icon: None,
            kind: None,
            items: Some(items),
        }
    }

    fn is_group(&self) -> bool {
        self.items.is_some()
    }
}

/// An item of the pinned tree as the core sent it, icons still URLs.
#[derive(Debug, Clone, PartialEq)]
struct RawPin {
    id: String,
    label: String,
    icon: Option<String>,
    kind: Option<PinKind>,
    items: Option<Vec<RawPin>>,
}

fn raw_pin(value: &Value) -> Option<RawPin> {
    Some(RawPin {
        id: value["id"].as_str()?.to_owned(),
        label: value["label"].as_str()?.to_owned(),
        icon: value["icon"].as_str().map(str::to_owned),
        kind: value["kind"].as_str().and_then(PinKind::from_wire),
        items: value["items"]
            .as_array()
            .map(|items| items.iter().filter_map(raw_pin).collect()),
    })
}

/// The tree of `settings.applications.pinned`, malformed entries skipped.
fn raw_tree(result: &Value) -> Vec<RawPin> {
    result["pinned"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(raw_pin)
        .collect()
}

/// The `id`s of the last listing that the Dock pins.
fn held_ids(result: &Value) -> Vec<SharedString> {
    result["held"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|id| Some(SharedString::from(id.as_str()?.to_owned())))
        .collect()
}

/// The icon URLs of `tree` that `known` does not hold yet.
fn missing_icons(tree: &[RawPin], known: &HashSet<String>) -> Vec<String> {
    let mut urls: Vec<String> = Vec::new();
    for pin in tree {
        for pin in std::iter::once(pin).chain(pin.items.iter().flatten()) {
            if let Some(url) = &pin.icon
                && !known.contains(url)
                && !urls.contains(url)
            {
                urls.push(url.clone());
            }
        }
    }
    urls
}

/// The tree with its icons, from the thumbnails read so far.
fn pins_of(tree: &[RawPin], thumbs: &HashMap<String, Arc<Image>>) -> Vec<Pin> {
    tree.iter()
        .map(|pin| Pin {
            id: pin.id.clone().into(),
            label: pin.label.clone().into(),
            icon: pin.icon.as_ref().and_then(|url| thumbs.get(url).cloned()),
            kind: pin.kind,
            items: pin.items.as_ref().map(|items| pins_of(items, thumbs)),
        })
        .collect()
}

/// Where a dragged item would land: on which target, and at which place of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DropHint {
    target: Target,
    place: Place,
}

/// The open dialog.
pub(crate) struct ManageDialog {
    /// The Dock whose pinned items are edited.
    pub(crate) surface: String,
    /// Each opening has its own: the late answer of an earlier one is dropped.
    generation: u64,
    /// Each reading of the tree has its own: only the latest answer is shown.
    reading: u64,
    pub(crate) tree: Vec<Pin>,
    pub(crate) status: Status,
    pub(crate) list: Status,
    /// The group shown open below the grid.
    pub(crate) unfolded: Option<SharedString>,
    hint: Option<DropHint>,
    /// Thumbnails of the icons read so far, by URL.
    thumbs: HashMap<String, Arc<Image>>,
    /// The label typed for a group that the core does not know yet.
    pending_rename: Option<(SharedString, String)>,
}

impl ManageDialog {
    fn new(surface: &str, generation: u64) -> Self {
        Self {
            surface: surface.to_owned(),
            generation,
            reading: 0,
            tree: Vec::new(),
            status: Status::Loading,
            list: Status::Loading,
            unfolded: None,
            hint: None,
            thumbs: HashMap::new(),
            pending_rename: None,
        }
    }

    /// The pinned tree as ids, for the planning of a drop.
    fn shape(&self) -> Shape {
        self.tree
            .iter()
            .map(|pin| {
                (
                    pin.id.to_string(),
                    pin.items
                        .as_ref()
                        .map(|items| items.iter().map(|item| item.id.to_string()).collect()),
                )
            })
            .collect()
    }

    fn pin(&self, id: &str) -> Option<&Pin> {
        self.tree.iter().find(|pin| pin.id == id)
    }

    /// The group shown open, if it is still there.
    fn open_group(&self) -> Option<&Pin> {
        let id = self.unfolded.as_ref()?;
        self.pin(id).filter(|pin| pin.is_group())
    }

    /// Where the next pick goes: the open group, else the Dock.
    fn destination(&self) -> String {
        self.open_group()
            .map_or_else(|| self.surface.clone(), |group| group.label.to_string())
    }
}

/// An item being dragged.
#[derive(Clone)]
pub(crate) struct DraggedPin {
    pin: Pin,
    /// The group it is dragged out of.
    parent: Option<SharedString>,
}

impl Render for DraggedPin {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        let c = &t.colors;
        div()
            .size(px(TILE))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(12.))
            .border_1()
            .border_color(c.control_border_selected)
            .bg(c.overlay)
            .shadow(vec![t.shadows.overlay.clone()])
            .child(face(&t, &self.pin))
    }
}

/// What a tile shows inside its frame: the icon of an application, the icons of a group.
fn face(t: &Tokens, pin: &Pin) -> AnyElement {
    match &pin.items {
        None => app_icon(t, pin, 34.),
        Some(items) => {
            // Two by two, in a frame of 5 px padding and a 1 px border on a tile.
            let mini = ((TILE - 12. - 3.) / 2.).floor();
            div()
                .w(px(mini * 2. + 3.))
                .flex()
                .flex_wrap()
                .content_start()
                .gap(px(3.))
                .children(items.iter().take(4).map(|item| app_icon(t, item, mini)))
                .into_any_element()
        }
    }
}

/// A folder or a document that has no icon of its own (yet), drawn as a plain glyph.
fn path_glyph(t: &Tokens, kind: PinKind, side: f32) -> AnyElement {
    let c = &t.colors;
    let frame = div().size(px(side)).flex_none().relative();
    match kind {
        PinKind::Folder => frame
            .child(
                div()
                    .absolute()
                    .left(px(side * 0.1))
                    .top(px(side * 0.2))
                    .w(px(side * 0.4))
                    .h(px(side * 0.2))
                    .rounded_t(px(side * 0.06))
                    .bg(alpha_hsla(c.primary_400, 0.85)),
            )
            .child(
                div()
                    .absolute()
                    .left(px(side * 0.1))
                    .right(px(side * 0.1))
                    .top(px(side * 0.32))
                    .bottom(px(side * 0.2))
                    .rounded(px(side * 0.08))
                    .bg(alpha_hsla(c.primary_400, 0.55))
                    .border_1()
                    .border_color(alpha_hsla(c.primary_400, 0.9)),
            )
            .into_any_element(),
        PinKind::File => frame
            .child(
                div()
                    .absolute()
                    .left(px(side * 0.22))
                    .right(px(side * 0.22))
                    .top(px(side * 0.12))
                    .bottom(px(side * 0.12))
                    .rounded(px(side * 0.08))
                    .border_1()
                    .border_color(c.text_muted)
                    .bg(c.raised)
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px((side * 0.07).max(1.)))
                    .px(px(side * 0.08))
                    .children((0..3).map(|_| {
                        div()
                            .h(px((side * 0.04).max(1.)))
                            .w_full()
                            .rounded(px(1.))
                            .bg(c.text_faint)
                    })),
            )
            .into_any_element(),
    }
}

/// The icon of an item, or what stands for it while it has none: the glyph of a folder or a
/// document, else the initial of an application.
fn app_icon(t: &Tokens, pin: &Pin, side: f32) -> AnyElement {
    let label: &str = &pin.label;
    match (&pin.icon, pin.kind) {
        (Some(image), _) => img(image.clone())
            .size(px(side))
            .flex_none()
            .into_any_element(),
        (None, Some(kind)) => path_glyph(t, kind, side),
        (None, None) => div()
            .size(px(side))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(side * 0.22))
            .bg(t.colors.raised)
            .text_size(px((side * 0.42).max(t.typography.micro)))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.colors.text_muted)
            .child(SharedString::from(
                label
                    .chars()
                    .next()
                    .map(|initial| initial.to_uppercase().to_string())
                    .unwrap_or_default(),
            ))
            .into_any_element(),
    }
}

/// The tile of an item. `parent` is the group it is shown in, if any; `hint` where a dragged item
/// would land on it.
fn tile(
    t: &Tokens,
    shell: &Entity<Shell>,
    pin: &Pin,
    parent: Option<&SharedString>,
    open: bool,
    hint: Option<Place>,
) -> AnyElement {
    let c = &t.colors;
    let primary = c.primary_400;
    let id = pin.id.clone();
    let is_group = pin.is_group();
    let hover = SharedString::from(format!("manage-hover-{id}"));
    let (border, background) = if open {
        (c.control_border_selected, c.control_bg_selected)
    } else if is_group {
        (c.control_border_rest, c.raised)
    } else {
        (c.border_subtle, c.surface)
    };
    let tooltip = match &pin.items {
        Some(items) => format!("{} ({})", pin.label, items.len()),
        None => pin.label.to_string(),
    };
    let on_activate = {
        let (shell, id) = (shell.clone(), id.clone());
        move |_: &mut Window, cx: &mut App| {
            if is_group {
                shell.update(cx, |shell, cx| shell.obj_manage_toggle(id.clone(), cx));
            }
        }
    };
    let frame = div()
        .id(SharedString::from(format!("manage-tile-{id}")))
        .group(hover.clone())
        .relative()
        .flex_none()
        .size(px(TILE))
        .flex()
        .items_center()
        .justify_center()
        .p(px(5.))
        .border_1()
        .border_color(border)
        .rounded(px(if is_group { 14. } else { 12. }))
        .bg(background);
    let unpin = {
        let (shell, id) = (shell.clone(), id.clone());
        div()
            .id(SharedString::from(format!("manage-unpin-{id}")))
            .absolute()
            .top(px(-7.))
            .right(px(-7.))
            .size(px(18.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(9.))
            .border_1()
            .border_color(c.border)
            .bg(c.overlay)
            .cursor_pointer()
            .hover(|badge| badge.border_color(c.danger).bg(alpha_hsla(c.danger, 0.25)))
            .invisible()
            .group_hover(hover, |badge| badge.visible())
            .tooltip(tooltip_text(format!("Unpin {}", pin.label)))
            // The badge sits on the tile: its press is neither a click on the tile nor a drag.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
                let id = id.clone();
                shell.update(cx, |shell, cx| shell.obj_manage_unpin(id, cx));
            })
            .child(icon(Icon::Close, px(10.)).text_color(c.text_muted))
    };
    let middle = parent.is_none();
    let bar = |side: Place| {
        let bar = div()
            .absolute()
            .top(px(-3.))
            .bottom(px(-3.))
            .w(px(3.))
            .rounded(px(2.))
            .bg(primary);
        if side == Place::Before {
            bar.left(px(-GAP / 2. - 1.5))
        } else {
            bar.right(px(-GAP / 2. - 1.5))
        }
    };
    activatable_row(frame, t, on_activate)
        .on_key_down({
            let (shell, id) = (shell.clone(), id.clone());
            move |event, _, cx| {
                if is_key(&event.keystroke, key::DELETE) || is_key(&event.keystroke, key::BACKSPACE)
                {
                    let id = id.clone();
                    shell.update(cx, |shell, cx| shell.obj_manage_unpin(id, cx));
                    cx.stop_propagation();
                }
            }
        })
        .tooltip(tooltip_text(tooltip))
        .on_drag(
            DraggedPin {
                pin: pin.clone(),
                parent: parent.cloned(),
            },
            |dragged, _, _, cx| cx.new(|_| dragged.clone()),
        )
        .on_drag_move::<DraggedPin>({
            let (shell, id) = (shell.clone(), id.clone());
            move |event, _, cx| {
                let (dragged_group, dragged_id, dragged_parent) = {
                    let dragged = event.drag(cx);
                    (
                        dragged.pin.is_group(),
                        dragged.pin.id.clone(),
                        dragged.parent.clone(),
                    )
                };
                let inside = event.bounds.contains(&event.event.position);
                let place = inside.then(|| {
                    let (fraction, _) = fraction_in(event.bounds, event.event.position);
                    place_in(fraction, middle && !dragged_group)
                });
                // Nothing to do on itself, nor in the group an application already is in.
                let place = place.filter(|place| {
                    dragged_id != id
                        && !(*place == Place::Onto && dragged_parent.as_ref() == Some(&id))
                });
                let target = Target::Item(id.to_string());
                shell.update(cx, |shell, cx| shell.obj_manage_hint(target, place, cx));
            }
        })
        .on_drop({
            let (shell, id) = (shell.clone(), id.clone());
            move |dragged: &DraggedPin, _, cx| {
                let (dragged, target) = (dragged.clone(), Target::Item(id.to_string()));
                shell.update(cx, |shell, cx| shell.obj_manage_drop(dragged, target, cx));
            }
        })
        .child(face(t, pin))
        .child(unpin)
        .children(match hint {
            Some(Place::Before) => Some(bar(Place::Before).into_any_element()),
            Some(Place::After) => Some(bar(Place::After).into_any_element()),
            // The container the dragged item would go into.
            Some(Place::Onto) => Some(
                div()
                    .absolute()
                    .top(px(-5.))
                    .left(px(-5.))
                    .right(px(-5.))
                    .bottom(px(-5.))
                    .border_2()
                    .border_color(primary)
                    .rounded(px(16.))
                    .bg(alpha_hsla(primary, 0.12))
                    .into_any_element(),
            ),
            None => None,
        })
        .into_any_element()
}

/// Thumbnails of the icons at `urls`, read and reduced off the main thread's work.
fn read_thumbnails(urls: Vec<String>) -> HashMap<String, Arc<Image>> {
    let Some(cache) = icon_cache() else {
        return HashMap::new();
    };
    urls.into_iter()
        .filter_map(|url| thumbnail(&cache, &url).map(|image| (url, image)))
        .collect()
}

/// Params of `settings.applications.pin_path`: the chosen path, and the open group (an `id` of the
/// pinned tree) it goes into, if any.
fn pin_path_params(surface: &str, path: &str, group: Option<&str>) -> Value {
    json!({ "surface": surface, "path": path, "group": group })
}

/// The core command a planned `op` comes down to.
fn command_of(surface: &str, op: &Op) -> (&'static str, Value) {
    match op {
        Op::Group { id, onto } => (
            method::APPLICATIONS_GROUP,
            json!({ "surface": surface, "id": id, "onto": onto }),
        ),
        Op::Ungroup { id } => (
            method::APPLICATIONS_UNGROUP,
            json!({ "surface": surface, "id": id }),
        ),
        Op::Reorder { ids, group } => (
            method::APPLICATIONS_REORDER,
            json!({ "surface": surface, "ids": ids, "group": group }),
        ),
    }
}

impl Shell {
    // -----------------------------------------------------------------------------------------
    // Opening and closing
    // -----------------------------------------------------------------------------------------

    /// The search of installed applications, created with the first dialog.
    fn obj_manage_picker(&mut self, cx: &mut Context<Self>) -> Entity<AppPicker> {
        if let Some(picker) = &self.objects.manage_picker {
            return picker.clone();
        }
        let picker = cx.new(|cx| AppPicker::new(cx).with_picked_label("Pinned"));
        cx.subscribe(
            &picker,
            |shell, _, event: &AppPickerEvent, cx| match event {
                AppPickerEvent::Picked(id) => shell.obj_manage_pin(id.clone(), cx),
                AppPickerEvent::IconsWanted(ids) => shell.obj_manage_icons(ids.clone(), cx),
                AppPickerEvent::Dismissed => {
                    shell.obj_manage_discard(cx);
                    cx.notify();
                }
            },
        )
        .detach();
        self.objects.manage_picker = Some(picker.clone());
        picker
    }

    /// The label field of the open group, created with the first dialog.
    fn obj_manage_label_input(&mut self, cx: &mut Context<Self>) -> Entity<TextInput> {
        if let Some(input) = &self.objects.manage_label {
            return input.clone();
        }
        let input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder(DEFAULT_LABEL)
                .with_max_chars(64)
        });
        cx.subscribe(
            &input,
            |shell, input, event: &TextInputEvent, cx| match event {
                TextInputEvent::Changed => {
                    let text = input.read(cx).value().to_owned();
                    shell.obj_manage_typed(text, cx);
                }
                TextInputEvent::Submitted => shell.obj_manage_flush_label(cx),
                // Escape closes the dialog, which sends what was typed.
                TextInputEvent::Cancelled => {}
            },
        )
        .detach();
        self.objects.manage_label = Some(input.clone());
        input
    }

    /// Opens the dialog on the Dock `surface`: the pinned tree and the installed applications are
    /// asked of the core.
    pub(crate) fn obj_open_manage(
        &mut self,
        surface: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.objects.manage_return = window.focused(cx);
        self.objects.manage_generation += 1;
        let generation = self.objects.manage_generation;
        self.objects.manage = Some(ManageDialog::new(surface, generation));
        let picker = self.obj_manage_picker(cx);
        self.obj_manage_label_input(cx);
        picker.update(cx, |picker, cx| {
            picker.reset(window, cx);
            picker.set_applications(Vec::new(), cx);
            picker.set_notice(Some("Reading the installed applications…".into()), cx);
        });
        // The dialog puts the focus on its first control, a tile, when it first shows: the search
        // is what one comes for, so it takes the focus back a frame later.
        let search = picker.clone();
        window.on_next_frame(move |window, _| {
            window.on_next_frame(move |window, cx| search.read(cx).focus(window, cx));
        });
        self.obj_manage_refresh(cx);
        let call = self.client.call_with_timeout(
            method::APPLICATIONS_LIST,
            json!({ "surface": surface }),
            LIST_TIMEOUT,
        );
        cx.spawn(async move |this, cx| {
            let outcome = call.await;
            let _ = this.update(cx, |shell, cx| {
                let Some(dialog) = shell
                    .objects
                    .manage
                    .as_mut()
                    .filter(|dialog| dialog.generation == generation)
                else {
                    return;
                };
                match outcome {
                    Ok(result) => {
                        dialog.list = Status::Ready;
                        picker.update(cx, |picker, cx| {
                            picker.set_notice(None, cx);
                            picker.set_applications(applications(&result), cx)
                        });
                        // The core knows what the Dock pins of this listing now.
                        shell.obj_manage_refresh(cx);
                    }
                    Err(error) => {
                        let notice =
                            format!("The installed applications could not be read: {error}");
                        picker.update(cx, |picker, cx| picker.set_notice(Some(notice.into()), cx));
                        dialog.list = Status::Failed(error.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Shows the dialog with the given content, without the core: the captures' scenario.
    pub(crate) fn obj_manage_demo(&mut self, demo: ManageDemo, cx: &mut Context<Self>) {
        self.objects.manage_generation += 1;
        let mut dialog = ManageDialog::new(&demo.surface, self.objects.manage_generation);
        dialog.status = Status::Ready;
        dialog.list = Status::Ready;
        dialog.tree = demo.tree;
        dialog.unfolded = demo.unfolded.map(SharedString::from);
        dialog.hint = demo.hint.map(|(id, place)| DropHint {
            target: Target::Item(id),
            place,
        });
        let picker = self.obj_manage_picker(cx);
        let label = self.obj_manage_label_input(cx);
        if let Some(group) = dialog.open_group() {
            label.update(cx, |input, cx| input.set_value(&group.label, cx));
        }
        picker.update(cx, |picker, cx| {
            picker.set_applications(demo.applications, cx);
            picker.set_picked(demo.held.into_iter().map(SharedString::from), cx);
            picker.set_icons(demo.icons, cx);
        });
        self.objects.manage = Some(dialog);
        cx.notify();
    }

    /// Closes the dialog and gives the focus back to what had it.
    pub(crate) fn obj_close_manage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.obj_manage_discard(cx);
        if let Some(handle) = self.objects.manage_return.take() {
            window.focus(&handle);
        }
        cx.notify();
    }

    /// Forgets the dialog; a label typed and not sent yet goes first.
    pub(crate) fn obj_manage_discard(&mut self, cx: &mut Context<Self>) {
        self.obj_manage_flush_label(cx);
        self.objects.manage = None;
    }

    // -----------------------------------------------------------------------------------------
    // Reading
    // -----------------------------------------------------------------------------------------

    /// Reads the pinned tree again; only the latest reading is shown.
    fn obj_manage_refresh(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.objects.manage.as_mut() else {
            return;
        };
        dialog.reading += 1;
        let (generation, reading) = (dialog.generation, dialog.reading);
        let known: HashSet<String> = dialog.thumbs.keys().cloned().collect();
        let call = self.client.call(
            method::APPLICATIONS_PINNED,
            json!({ "surface": dialog.surface }),
        );
        cx.spawn(async move |this, cx| {
            let outcome = match call.await {
                Ok(result) => {
                    let (tree, held) = (raw_tree(&result), held_ids(&result));
                    let urls = missing_icons(&tree, &known);
                    // The cached PNGs are reduced to tile size off the main thread.
                    let thumbs = cx
                        .background_executor()
                        .spawn(async move { read_thumbnails(urls) })
                        .await;
                    Ok((tree, held, thumbs))
                }
                Err(error) => Err(error.to_string()),
            };
            let _ = this.update(cx, |shell, cx| {
                shell.obj_manage_adopt(generation, reading, outcome, cx)
            });
        })
        .detach();
    }

    /// Shows a reading of the tree, unless the dialog moved on.
    #[allow(clippy::type_complexity)]
    fn obj_manage_adopt(
        &mut self,
        generation: u64,
        reading: u64,
        outcome: Result<(Vec<RawPin>, Vec<SharedString>, HashMap<String, Arc<Image>>), String>,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = self
            .objects
            .manage
            .as_mut()
            .filter(|dialog| dialog.generation == generation && dialog.reading == reading)
        else {
            return;
        };
        match outcome {
            Ok((tree, held, thumbs)) => {
                dialog.thumbs.extend(thumbs);
                dialog.tree = pins_of(&tree, &dialog.thumbs);
                dialog.status = Status::Ready;
                // A group that is gone (emptied, unpinned) folds.
                if dialog.unfolded.is_some() && dialog.open_group().is_none() {
                    dialog.unfolded = None;
                }
                if dialog.list == Status::Ready
                    && let Some(picker) = self.objects.manage_picker.clone()
                {
                    picker.update(cx, |picker, cx| picker.set_picked(held, cx));
                }
            }
            Err(error) => dialog.status = Status::Failed(error),
        }
        cx.notify();
    }

    /// Rows came on screen without an icon: the core extracts them, this side reduces them off
    /// the main thread.
    fn obj_manage_icons(&mut self, ids: Vec<SharedString>, cx: &mut Context<Self>) {
        let Some(picker) = self.objects.manage_picker.clone() else {
            return;
        };
        let names: Vec<&str> = ids.iter().map(AsRef::as_ref).collect();
        let call = self
            .client
            .call(method::APPLICATIONS_ICONS, json!({ "ids": names }));
        cx.spawn(async move |_, cx| {
            let Ok(result) = call.await else {
                // Answered all the same: the picker asks for nothing else until then.
                let _ = picker.update(cx, |picker, cx| {
                    picker.set_icons(ids.into_iter().map(|id| (id, None)), cx);
                });
                return;
            };
            let icons = cx
                .background_executor()
                .spawn(async move {
                    let cache: Option<PathBuf> = icon_cache();
                    ids.into_iter()
                        .map(|id| {
                            let image = result["icons"][id.as_ref()]
                                .as_str()
                                .zip(cache.as_deref())
                                .and_then(|(url, cache)| thumbnail(cache, url));
                            (id, image)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = picker.update(cx, |picker, cx| picker.set_icons(icons, cx));
        })
        .detach();
    }

    // -----------------------------------------------------------------------------------------
    // Gestures
    // -----------------------------------------------------------------------------------------

    /// Sends `ops` to the core one after the other, then reads the tree again. A refusal stops
    /// them and is told.
    fn obj_manage_run(&mut self, ops: Vec<Op>, cx: &mut Context<Self>) {
        if ops.is_empty() {
            return;
        }
        let Some(generation) = self.objects.manage.as_ref().map(|dialog| dialog.generation) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            for op in ops {
                let Ok(call) = this.update(cx, |shell, _| {
                    let dialog = shell.objects.manage.as_ref()?;
                    let (name, params) = command_of(&dialog.surface, &op);
                    Some(shell.client.call(name, params))
                }) else {
                    return;
                };
                let Some(call) = call else {
                    return;
                };
                if let Err(error) = call.await {
                    let _ = this.update(cx, |shell, cx| {
                        shell.toast(
                            ToastKind::Error,
                            format!("Could not change the pinned applications: {error}"),
                            cx,
                        )
                    });
                    break;
                }
            }
            // Read again either way: a refusal may mean the Dock changed it meanwhile.
            let _ = this.update(cx, |shell, cx| {
                if shell
                    .objects
                    .manage
                    .as_ref()
                    .is_some_and(|dialog| dialog.generation == generation)
                {
                    shell.obj_manage_refresh(cx);
                }
            });
        })
        .detach();
    }

    /// A row of the search was picked: it is pinned into the open group, else onto the Dock.
    fn obj_manage_pin(&mut self, id: SharedString, cx: &mut Context<Self>) {
        let Some(dialog) = &self.objects.manage else {
            return;
        };
        let generation = dialog.generation;
        let call = self.client.call(
            method::APPLICATIONS_PIN,
            json!({
                "surface": dialog.surface,
                "id": id.as_ref(),
                "group": dialog.open_group().map(|group| group.id.to_string()),
            }),
        );
        cx.spawn(async move |this, cx| {
            let outcome = call.await;
            let _ = this.update(cx, |shell, cx| {
                if let Err(error) = outcome {
                    shell.toast(
                        ToastKind::Error,
                        format!("Could not pin the application: {error}"),
                        cx,
                    );
                }
                if shell
                    .objects
                    .manage
                    .as_ref()
                    .is_some_and(|dialog| dialog.generation == generation)
                {
                    shell.obj_manage_refresh(cx);
                }
            });
        })
        .detach();
    }

    /// Opens the system picker for a file, or for a folder, and pins the choice into the open
    /// group, else onto the Dock. The system dialog is modal to this window and answers later.
    fn obj_manage_browse(&mut self, folder: bool, cx: &mut Context<Self>) {
        // The keyboard recipe must not open a window of the system on the user's desktop.
        if crate::inert::is_on() {
            return;
        }
        let Some(generation) = self.objects.manage.as_ref().map(|dialog| dialog.generation) else {
            return;
        };
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: false,
            prompt: Some(if folder { "Pin folder" } else { "Pin file" }.into()),
        });
        cx.spawn(async move |this, cx| {
            let chosen = receiver.await;
            let _ = this.update(cx, |shell, cx| match chosen {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.into_iter().next() {
                        shell.obj_manage_pin_path(generation, &path, cx);
                    }
                }
                Ok(Err(error)) => shell.toast(
                    ToastKind::Error,
                    format!("Could not open the file picker: {error}"),
                    cx,
                ),
                // Cancelled: nothing changes.
                _ => {}
            });
        })
        .detach();
    }

    /// A file or a folder was chosen: the core checks it and pins it, into the open group if any.
    fn obj_manage_pin_path(&mut self, generation: u64, path: &Path, cx: &mut Context<Self>) {
        let Some(dialog) = self
            .objects
            .manage
            .as_ref()
            .filter(|dialog| dialog.generation == generation)
        else {
            return;
        };
        let Some(path) = path.to_str() else {
            self.toast(ToastKind::Error, "That path cannot be pinned.", cx);
            return;
        };
        let group = dialog.open_group().map(|group| group.id.to_string());
        let call = self.client.call(
            method::APPLICATIONS_PIN_PATH,
            pin_path_params(&dialog.surface, path, group.as_deref()),
        );
        cx.spawn(async move |this, cx| {
            let outcome = call.await;
            let _ = this.update(cx, |shell, cx| {
                if let Err(error) = outcome {
                    shell.toast(ToastKind::Error, format!("Could not pin it: {error}"), cx);
                }
                if shell
                    .objects
                    .manage
                    .as_ref()
                    .is_some_and(|dialog| dialog.generation == generation)
                {
                    shell.obj_manage_refresh(cx);
                }
            });
        })
        .detach();
    }

    /// Unpins an item, a group with everything in it.
    pub(crate) fn obj_manage_unpin(&mut self, id: SharedString, cx: &mut Context<Self>) {
        let Some(dialog) = &self.objects.manage else {
            return;
        };
        let generation = dialog.generation;
        let call = self.client.call(
            method::APPLICATIONS_UNPIN,
            json!({ "surface": dialog.surface, "id": id.as_ref() }),
        );
        cx.spawn(async move |this, cx| {
            let outcome = call.await;
            let _ = this.update(cx, |shell, cx| {
                if let Err(error) = outcome {
                    shell.toast(ToastKind::Error, format!("Could not unpin: {error}"), cx);
                }
                if shell
                    .objects
                    .manage
                    .as_ref()
                    .is_some_and(|dialog| dialog.generation == generation)
                {
                    shell.obj_manage_refresh(cx);
                }
            });
        })
        .detach();
    }

    /// Unfolds the group `id` below the grid, or folds it when it is the open one.
    pub(crate) fn obj_manage_toggle(&mut self, id: SharedString, cx: &mut Context<Self>) {
        self.obj_manage_flush_label(cx);
        let Some(dialog) = self.objects.manage.as_mut() else {
            return;
        };
        if dialog.unfolded.as_ref() == Some(&id) {
            dialog.unfolded = None;
        } else if let Some(group) = dialog.pin(&id).filter(|pin| pin.is_group()) {
            let label = group.label.clone();
            dialog.unfolded = Some(id);
            if let Some(input) = self.objects.manage_label.clone() {
                input.update(cx, |input, cx| input.set_value_at_start(&label, cx));
            }
        }
        cx.notify();
    }

    /// Tells where a dragged item would land on `target`; `None` when the pointer left it.
    pub(crate) fn obj_manage_hint(
        &mut self,
        target: Target,
        place: Option<Place>,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = self.objects.manage.as_mut() else {
            return;
        };
        let next = match place {
            Some(place) => Some(DropHint { target, place }),
            None if dialog
                .hint
                .as_ref()
                .is_some_and(|hint| hint.target == target) =>
            {
                None
            }
            None => return,
        };
        if dialog.hint != next {
            dialog.hint = next;
            cx.notify();
        }
    }

    /// A dragged item was dropped on `target`: where, comes from the last hint.
    pub(crate) fn obj_manage_drop(
        &mut self,
        dragged: DraggedPin,
        target: Target,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = self.objects.manage.as_mut() else {
            return;
        };
        let place = match dialog.hint.take() {
            Some(hint) if hint.target == target => hint.place,
            _ => Place::After,
        };
        let ops = plan(&dialog.shape(), &dragged.pin.id, &target, place);
        cx.notify();
        self.obj_manage_run(ops, cx);
    }

    /// The label field changed: the open group shows it at once, the core hears of it a moment
    /// after the last keystroke.
    fn obj_manage_typed(&mut self, text: String, cx: &mut Context<Self>) {
        let Some(dialog) = self.objects.manage.as_mut() else {
            return;
        };
        let Some(group) = dialog.unfolded.clone() else {
            return;
        };
        let shown = match text.trim() {
            "" => DEFAULT_LABEL.to_owned(),
            label => label.to_owned(),
        };
        if let Some(pin) = dialog.tree.iter_mut().find(|pin| pin.id == group) {
            pin.label = shown.into();
        }
        dialog.pending_rename = Some((group, text));
        self.objects.manage_label_due = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RENAME_DELAY).await;
            let _ = this.update(cx, |shell, cx| shell.obj_manage_flush_label(cx));
        }));
        cx.notify();
    }

    /// Sends the label typed and not sent yet.
    fn obj_manage_flush_label(&mut self, cx: &mut Context<Self>) {
        let due: Option<Task<()>> = self.objects.manage_label_due.take();
        drop(due);
        let Some(dialog) = self.objects.manage.as_mut() else {
            return;
        };
        let Some((group, label)) = dialog.pending_rename.take() else {
            return;
        };
        let call = self.client.call(
            method::APPLICATIONS_RENAME,
            json!({ "surface": dialog.surface, "id": group.as_ref(), "label": label }),
        );
        cx.spawn(async move |this, cx| {
            if let Err(error) = call.await {
                let _ = this.update(cx, |shell, cx| {
                    shell.toast(
                        ToastKind::Error,
                        format!("Could not rename the group: {error}"),
                        cx,
                    )
                });
            }
        })
        .detach();
    }

    // -----------------------------------------------------------------------------------------
    // Rendering
    // -----------------------------------------------------------------------------------------

    /// The dialog, modal: the pinned grid, the open group, and the search of installed
    /// applications.
    pub(crate) fn obj_manage_dialog(
        &mut self,
        t: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let dialog = self.objects.manage.as_ref()?;
        let (surface, status) = (dialog.surface.clone(), dialog.status.clone());
        let (tree, unfolded, hint) = (
            dialog.tree.clone(),
            dialog.open_group().cloned(),
            dialog.hint.clone(),
        );
        let destination = dialog.destination();
        let entity = cx.entity();
        let c = &t.colors;
        let primary = c.primary_400;
        let picker = self.obj_manage_picker(cx);
        let label_input = self.obj_manage_label_input(cx);
        // Over Carve's column (the window is compact) the dialog takes the window's width, a
        // shorter list, and its body scrolls when the open group does not leave room for it all.
        let compact = !self.is_extended();
        let (viewport_width, viewport_height) = self.page_viewport();
        let width = DIALOG_WIDTH.min((viewport_width - 48.).max(320.));
        let list_height = if compact {
            (viewport_height - 450.).clamp(COMPACT_LIST_HEIGHT, LIST_HEIGHT)
        } else {
            LIST_HEIGHT.min((viewport_height - 520.).max(160.))
        };
        let grid_height = match (compact, unfolded.is_some()) {
            (false, _) => 230.,
            (true, false) => COMPACT_GRID_HEIGHT,
            (true, true) => COMPACT_GRID_HEIGHT_WITH_GROUP,
        };
        let note = |text: String, height: f32| {
            div()
                .h(px(height))
                .flex()
                .items_center()
                .justify_center()
                .px(px(12.))
                .text_size(px(t.typography.body))
                .text_color(c.text_muted)
                .child(SharedString::from(text))
                .into_any_element()
        };
        let hint_for = |id: &SharedString| {
            hint.as_ref()
                .filter(|hint| hint.target == Target::Item(id.to_string()))
                .map(|hint| hint.place)
        };

        // The Dock's grid.
        let grid_body = match &status {
            Status::Failed(error) => note(
                format!("The pinned applications could not be read: {error}"),
                TILE,
            ),
            Status::Loading => note("Reading the pinned applications…".to_owned(), TILE),
            Status::Ready if tree.is_empty() => note(
                "Nothing is pinned yet. Pick an application below.".to_owned(),
                TILE,
            ),
            Status::Ready => div()
                .flex()
                .flex_wrap()
                .gap(px(GAP))
                .children(tree.iter().map(|pin| {
                    let open = unfolded.as_ref().is_some_and(|group| group.id == pin.id);
                    tile(t, &entity, pin, None, open, hint_for(&pin.id))
                }))
                .into_any_element(),
        };
        let drop_grid = entity.clone();
        let grid = div()
            .id("manage-grid")
            .flex_none()
            .min_h(px(TILE + 24.))
            .max_h(px(grid_height))
            .overflow_y_scroll()
            .p(px(12.))
            .border_1()
            .border_color(c.border_subtle)
            .rounded(px(10.))
            .bg(c.bg)
            // Something out of a group goes back to the Dock by the grid.
            .drag_over::<DraggedPin>(move |grid, dragged, _, _| {
                if dragged.parent.is_some() {
                    grid.border_color(primary)
                } else {
                    grid
                }
            })
            .on_drop(move |dragged: &DraggedPin, _, cx| {
                let dragged = dragged.clone();
                drop_grid.update(cx, |shell, cx| {
                    shell.obj_manage_drop(dragged, Target::Grid, cx)
                });
            })
            .child(grid_body);
        let tips = div()
            .flex_none()
            .text_size(px(t.typography.caption))
            .text_color(c.text_faint)
            .child(if compact {
                "Hover an item to unpin it. Drag to reorder or to group."
            } else {
                "Hover an item to unpin it. Drag to reorder; drop an application on the middle of another to make a group."
            });

        // The open group.
        let panel = unfolded.as_ref().map(|group| {
            let items = group.items.clone().unwrap_or_default();
            let (drop_panel, fold) = (entity.clone(), entity.clone());
            let (group_id, fold_id) = (group.id.clone(), group.id.clone());
            let drop_group = group.id.to_string();
            div()
                .id("manage-group")
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(10.))
                .p(px(12.))
                .border_1()
                .border_color(c.control_border_selected)
                .rounded(px(10.))
                .bg(c.control_bg_selected)
                .drag_over::<DraggedPin>(move |panel, dragged, _, _| {
                    if dragged.pin.is_group() {
                        panel
                    } else {
                        panel.border_color(primary)
                    }
                })
                .on_drop(move |dragged: &DraggedPin, _, cx| {
                    let (dragged, target) = (dragged.clone(), Target::Group(drop_group.clone()));
                    drop_panel.update(cx, |shell, cx| shell.obj_manage_drop(dragged, target, cx));
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .max_w(px(280.))
                                .child(label_input.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(t.typography.caption))
                                .text_color(c.text_muted)
                                .child(SharedString::from(if items.len() == 1 {
                                    "1 application".to_owned()
                                } else {
                                    format!("{} applications", items.len())
                                })),
                        )
                        .child(
                            Button::icon_button("manage-fold", Icon::ChevronUp)
                                .ghost()
                                .small()
                                .tooltip("Fold the group")
                                .on_click(move |_, cx| {
                                    let id = fold_id.clone();
                                    fold.update(cx, |shell, cx| shell.obj_manage_toggle(id, cx));
                                }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(GAP))
                        .children(items.iter().map(|item| {
                            tile(t, &entity, item, Some(&group_id), false, hint_for(&item.id))
                        })),
                )
        });

        // The search of installed applications; the buttons that pin a file or a folder from the
        // system picker stand on the line of its search field.
        let browse = |id: &'static str, label: &'static str, tip: &'static str, folder: bool| {
            let entity = entity.clone();
            Button::new(id, label)
                .small()
                .tooltip(tip)
                .on_click(move |_, cx| {
                    entity.update(cx, |shell, cx| shell.obj_manage_browse(folder, cx));
                })
        };
        let search = div()
            .flex_none()
            .h(px(list_height))
            .flex()
            .items_start()
            .gap(px(10.))
            .child(div().flex_1().min_w_0().h_full().child(picker))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(6.))
                    .child(browse(
                        "manage-browse",
                        "File",
                        "Pin a file chosen in the system picker",
                        false,
                    ))
                    .child(browse(
                        "manage-browse-folder",
                        "Folder",
                        "Pin a folder chosen in the system picker",
                        true,
                    )),
            );
        let adds_to = div()
            .flex_none()
            .text_size(px(t.typography.small))
            .text_color(c.text_muted)
            .child(SharedString::from(format!("Adds to {destination}")));

        let close = {
            let entity = entity.clone();
            move |window: &mut Window, cx: &mut App| {
                entity.update(cx, |shell, cx| shell.obj_close_manage(window, cx));
            }
        };
        let dialog = Dialog::new("manage-dialog")
            .title("Manage applications")
            .description(if compact {
                format!("Pinned in {surface}. Changes apply at once.")
            } else {
                format!("Pinned applications of {surface}. Changes apply to the Dock at once.")
            })
            .width(width)
            .action(
                Button::new("manage-close", "Close")
                    .ghost()
                    .on_click(close.clone()),
            )
            .on_dismiss(close)
            .dismiss_on_scrim(true)
            .child(
                div()
                    .id("manage-body")
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .when(compact, |body| {
                        body.max_h(px((viewport_height - COMPACT_CHROME).max(200.)))
                            .overflow_y_scroll()
                    })
                    .child(grid)
                    .child(tips)
                    .children(panel)
                    .child(adds_to)
                    .child(search),
            );
        Some(dialog.into_any_element())
    }
}

/// The entries of `settings.applications.list`.
fn applications(result: &Value) -> Vec<AppEntry> {
    result["applications"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|application| {
            Some(AppEntry {
                id: application["id"].as_str()?.to_owned().into(),
                label: application["label"].as_str()?.to_owned().into(),
            })
        })
        .collect()
}

/// What a capture shows when it opens the dialog without a core.
pub(crate) struct ManageDemo {
    pub(crate) surface: String,
    pub(crate) tree: Vec<Pin>,
    /// The id of the group shown open.
    pub(crate) unfolded: Option<String>,
    pub(crate) applications: Vec<AppEntry>,
    /// The ids of `applications` that show as pinned.
    pub(crate) held: Vec<String>,
    pub(crate) icons: Vec<(SharedString, Option<Arc<Image>>)>,
    /// An item held over another: its id and where on it.
    pub(crate) hint: Option<(String, Place)>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tree_reads_applications_and_groups_and_skips_malformed_entries() {
        let result = json!({ "pinned": [
            { "id": "a1", "label": "Alpha", "icon": "https://loof.icons/a.png" },
            { "id": "g1", "label": "Group", "icon": null, "items": [
                { "id": "b2", "label": "Beta", "icon": null },
                { "label": "No id" },
            ]},
            { "label": "No id" },
        ], "held": ["x", 3, "y"] });
        let tree = raw_tree(&result);
        assert_eq!(tree.len(), 2);
        assert_eq!(tree[0].icon.as_deref(), Some("https://loof.icons/a.png"));
        assert_eq!(tree[0].items, None);
        let items = tree[1].items.as_ref().expect("a group");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "b2");
        assert_eq!(held_ids(&result), ["x", "y"]);
        assert!(raw_tree(&json!({})).is_empty());
    }

    #[test]
    fn a_folder_or_a_document_is_told_by_its_kind_and_anything_else_is_an_application() {
        let result = json!({ "pinned": [
            { "id": "f", "label": "Projects", "icon": null, "kind": "folder" },
            { "id": "d", "label": "Notes.txt", "kind": "file" },
            { "id": "a", "label": "App" },
            { "id": "u", "label": "Odd", "kind": "something-new" },
        ]});
        let kinds: Vec<Option<PinKind>> = raw_tree(&result).iter().map(|pin| pin.kind).collect();
        assert_eq!(
            kinds,
            [Some(PinKind::Folder), Some(PinKind::File), None, None]
        );
        // The kind survives into the pin the dialog draws, glyph and all.
        let pins = pins_of(&raw_tree(&result), &HashMap::new());
        assert_eq!(pins[0].kind, Some(PinKind::Folder));
        assert_eq!(pins[1].kind, Some(PinKind::File));
        assert!(pins[0].icon.is_none() && pins[2].kind.is_none());
        assert_eq!(
            Pin::path("p", "Projects", PinKind::Folder, None).kind,
            Some(PinKind::Folder)
        );
    }

    #[test]
    fn a_chosen_path_goes_to_the_core_with_the_open_group_if_any() {
        assert_eq!(
            pin_path_params("main-dock", "C:\\Users\\me\\Documents", None),
            json!({ "surface": "main-dock", "path": "C:\\Users\\me\\Documents", "group": null })
        );
        assert_eq!(
            pin_path_params("main-dock", "C:\\a.txt", Some("g1"))["group"],
            "g1"
        );
        assert_eq!(
            method::APPLICATIONS_PIN_PATH,
            "settings.applications.pin_path"
        );
    }

    #[test]
    fn icons_are_read_once_per_url() {
        let result = json!({ "pinned": [
            { "id": "a", "label": "A", "icon": "u1" },
            { "id": "g", "label": "G", "items": [
                { "id": "b", "label": "B", "icon": "u2" },
                { "id": "c", "label": "C", "icon": "u1" },
                { "id": "d", "label": "D", "icon": "u3" },
            ]},
        ]});
        let known = HashSet::from(["u3".to_owned()]);
        assert_eq!(missing_icons(&raw_tree(&result), &known), ["u1", "u2"]);
    }

    #[test]
    fn the_dialog_shape_and_destination_follow_the_open_group() {
        let mut dialog = ManageDialog::new("main-dock", 1);
        dialog.tree = vec![
            Pin::app("a", "Alpha", None),
            Pin::group(
                "g",
                "Work",
                vec![Pin::app("b", "Beta", None), Pin::app("c", "Gamma", None)],
            ),
        ];
        assert_eq!(
            dialog.shape(),
            [
                ("a".to_owned(), None),
                ("g".to_owned(), Some(vec!["b".to_owned(), "c".to_owned()])),
            ]
        );
        assert_eq!(dialog.destination(), "main-dock");
        dialog.unfolded = Some("g".into());
        assert_eq!(dialog.destination(), "Work");
        // An application is not a group: nothing opens, the Dock is the destination.
        dialog.unfolded = Some("a".into());
        assert_eq!(dialog.destination(), "main-dock");
        dialog.unfolded = Some("gone".into());
        assert!(dialog.open_group().is_none());
    }

    #[test]
    fn a_planned_op_is_the_matching_core_command() {
        let (name, params) = command_of(
            "main-dock",
            &Op::Reorder {
                ids: vec!["a".into(), "b".into()],
                group: Some("g".into()),
            },
        );
        assert_eq!(name, method::APPLICATIONS_REORDER);
        assert_eq!(
            params,
            json!({ "surface": "main-dock", "ids": ["a", "b"], "group": "g" })
        );
        let (name, params) = command_of(
            "main-dock",
            &Op::Group {
                id: "a".into(),
                onto: "b".into(),
            },
        );
        assert_eq!(name, method::APPLICATIONS_GROUP);
        assert_eq!(params["onto"], "b");
        let (name, _) = command_of("main-dock", &Op::Ungroup { id: "a".into() });
        assert_eq!(name, method::APPLICATIONS_UNGROUP);
    }

    #[test]
    fn the_listing_reads_ids_and_labels_and_skips_malformed_entries() {
        let result = json!({ "applications": [
            { "id": "a1", "label": "Alpha" },
            { "id": "b2" },
            { "label": "No id" },
            { "id": "c3", "label": "Gamma", "pinned": true },
        ]});
        let labels: Vec<String> = applications(&result)
            .into_iter()
            .map(|entry| format!("{}={}", entry.id, entry.label))
            .collect();
        assert_eq!(labels, ["a1=Alpha", "c3=Gamma"]);
        assert!(applications(&json!({})).is_empty());
    }
}
