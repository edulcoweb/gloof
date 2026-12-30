//! Keyboard navigation of a single-selection group (cards, segments, tabs): a single tab
//! stop, arrows to go from one element to another (the focus follows), Home and End at the
//! ends. Built on GPUI primitives (`FocusHandle`, `tab_stop`, `window.focus`).
//!
//! The movement logic ([`crate::interaction::step_index`]) is tested without a window; this
//! module only adds the wiring of the focus handles.

use gpui::{App, ElementId, FocusHandle, KeyDownEvent, Window};

use crate::interaction::{Axis, step_for_key, step_index};

/// Focus handles of a group of `count` elements, kept from one frame to the next under `id`.
/// Each element passes its own to `track_focus`; only the active element is a Tab stop
/// (`active`), the others stay reachable with the arrows.
pub fn handles(
    id: impl Into<ElementId>,
    count: usize,
    active: Option<usize>,
    window: &mut Window,
    cx: &mut App,
) -> Vec<FocusHandle> {
    let state = window.use_keyed_state(id, cx, |_, _| Vec::<FocusHandle>::new());
    let stored = state.update(cx, |list, cx| {
        if list.len() != count {
            list.clear();
            list.extend((0..count).map(|_| cx.focus_handle()));
        }
        list.clone()
    });
    // When nothing is active, the first element stays reachable with Tab.
    let tab_target = active.unwrap_or(0);
    stored
        .into_iter()
        .enumerate()
        .map(|(index, handle)| handle.tab_index(0).tab_stop(index == tab_target))
        .collect()
}

/// Handles a group key: returns the selected index when an arrow or Home/End moves
/// the selection, and puts the focus on it. `None` for any other key.
pub fn navigate(
    event: &KeyDownEvent,
    axis: Axis,
    current: Option<usize>,
    enabled: &[bool],
    handles: &[FocusHandle],
    window: &mut Window,
) -> Option<usize> {
    let step = step_for_key(&event.keystroke, axis)?;
    let target = step_index(current, enabled, step)?;
    if let Some(handle) = handles.get(target) {
        window.focus(handle);
    }
    Some(target)
}
