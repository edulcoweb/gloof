//! Layout probe of the automated tests, inactive as long as a test has not
//! started it: no cost outside a test (one flag test per control and per frame).
//!
//! When it is active, the controls that have a width to guarantee (the track of a
//! [`crate::slider::Slider`], the field of a [`crate::number_field::NumberField`]) record their
//! rectangle in it at each frame, by identifier; the trigger of a
//! [`crate::color_picker::ColorPicker`] does too, for a test to aim a click at it. A test compares these rectangles before and after
//! a state change (modified or inherited value): no control width must depend on it. Nothing is
//! read from the screen: these are GPUI's layout measurements.

use std::cell::RefCell;
use std::collections::BTreeMap;

use gpui::{Bounds, Pixels};

thread_local! {
    static BOUNDS: RefCell<Option<BTreeMap<String, Bounds<Pixels>>>> = const { RefCell::new(None) };
}

/// Starts the probe (starts from zero).
pub fn start() {
    BOUNDS.with(|cell| *cell.borrow_mut() = Some(BTreeMap::new()));
}

/// Stops the probe.
pub fn stop() {
    BOUNDS.with(|cell| *cell.borrow_mut() = None);
}

/// Is the probe active? (To be tested before building the name.)
pub fn is_on() -> bool {
    BOUNDS.with(|cell| cell.borrow().is_some())
}

/// Clears the measurements without stopping the probe: the controls absent from the next page will
/// not remain in the readout.
pub fn clear() {
    BOUNDS.with(|cell| {
        if let Some(map) = cell.borrow_mut().as_mut() {
            map.clear();
        }
    });
}

/// Records a control's rectangle (no effect if the probe is stopped).
pub fn record(name: impl Into<String>, bounds: Bounds<Pixels>) {
    BOUNDS.with(|cell| {
        if let Some(map) = cell.borrow_mut().as_mut() {
            map.insert(name.into(), bounds);
        }
    });
}

/// The measurements of the last frame, by control name.
pub fn snapshot() -> BTreeMap<String, Bounds<Pixels>> {
    BOUNDS.with(|cell| cell.borrow().clone().unwrap_or_default())
}

/// Wraps `child` so that the probe reads its rectangle under `name`; without an active probe,
/// returns `child` as is (no extra node, no different layout).
pub fn measure(name: impl Into<String>, child: gpui::AnyElement) -> gpui::AnyElement {
    use gpui::{IntoElement, ParentElement, Styled, canvas, div};
    if !is_on() {
        return child;
    }
    let name = name.into();
    div()
        .relative()
        .flex_none()
        .child(child)
        .child(
            canvas(
                move |area, _, _| record(name.clone(), area),
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .into_any_element()
}
