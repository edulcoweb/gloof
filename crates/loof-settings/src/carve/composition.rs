//! The composition of the desktop as the views need it, since its management moved into `All settings
//! › Layers` ([`super::look::all_view`]): the mark of an update that waits on a Theme or a
//! layer and `New layer`.
//!
//! The old `Composition` page is gone: its order, switches and removals are the `Layers` view's, the
//! choice of the base Theme is the gallery of the `Theme` page.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{AnyElement, Context, Entity, IntoElement, prelude::*};

use crate::app::Shell;

use super::update_mark::{Open as UpdateOpen, UpdateMark};

/// What the layers keep between two paints: the marks of the updates that wait, which hold a focus
/// handle and outlive the paint.
#[derive(Debug, Default)]
pub struct CompositionUi {
    /// The mark of the update of each Theme or layer that had one on screen: it holds a focus handle,
    /// so it outlives the paint.
    marks: RefCell<HashMap<String, Entity<UpdateMark>>>,
    /// Demonstrations: the bubble of the mark of this Theme shows without hover or focus.
    pinned_tip: Option<String>,
}

impl CompositionUi {
    /// Demonstrations and captures: the bubble of the update mark of `id` shows by itself.
    pub(crate) fn pin_update_tip(&mut self, id: &str) {
        self.pinned_tip = Some(id.to_owned());
    }

    /// The bubble of the mark shows by hover and focus again.
    pub(crate) fn unpin_update_tip(&mut self) {
        self.pinned_tip = None;
    }

    /// The mark of the update of `id`, if it has been painted (the self-test reads it).
    pub(crate) fn update_mark(&self, id: &str) -> Option<Entity<UpdateMark>> {
        self.marks.borrow().get(id).cloned()
    }
}

impl Shell {
    /// The mark of the row of a Theme or a layer whose update waits: the arrow of an update in `info`,
    /// its bubble on hover and on focus, and, on a click or Enter, Updates with the section of this
    /// Theme unfolded. Nothing is decided on this page.
    pub(crate) fn composition_update_mark(
        &self,
        id: &str,
        name: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // The gloof release that ships it, empty until one is packaged.
        let version = self
            .settings
            .update_waiting(id)?
            .shipped_in
            .clone()
            .unwrap_or_default();
        let (shell, target) = (cx.entity(), id.to_owned());
        let open: UpdateOpen = Rc::new(move |_, cx| {
            let target = target.clone();
            shell.update(cx, |shell, cx| shell.review_theme_update(&target, cx));
        });
        let mark = self
            .carve
            .composition
            .marks
            .borrow_mut()
            .entry(id.to_owned())
            .or_insert_with(|| {
                let (name, version, open) = (name.to_owned(), version.clone(), open.clone());
                let id = id.to_owned();
                cx.new(|cx| UpdateMark::new(cx, &id, &name, &version, open))
            })
            .clone();
        let pinned = self.carve.composition.pinned_tip.as_deref() == Some(id);
        mark.update(cx, |mark, _| mark.set(name, &version, open, pinned));
        Some(mark.into_any_element())
    }

    /// `New layer`: an empty layer that applies everywhere, last, and its sheet to name it and
    /// choose where it applies.
    pub(crate) fn composition_new_layer(&mut self, cx: &mut Context<Self>) {
        let id = self.settings.start_new_layer();
        self.changed(cx);
        self.look_open_sheet(&id, cx);
    }
}
