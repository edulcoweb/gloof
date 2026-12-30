//! Retention of the built input, without claiming to select a displayed pose.
use crate::{FocusId, HitboxId, Pixels, Point, Size, WeakFocusHandle, window::Frame};
use std::{
    cell::{RefCell, RefMut},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};

/// Shared STA owner of a mutable callback, never a copy of its state.
pub struct Shared<T>(Rc<RefCell<T>>);
impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}
impl<T> Shared<T> {
    pub fn new(value: T) -> Self {
        Self(Rc::new(RefCell::new(value)))
    }
    pub fn try_borrow_mut(&self) -> Result<RefMut<'_, T>, std::cell::BorrowMutError> {
        self.0.try_borrow_mut()
    }
    pub fn same_owner(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// Spatial snapshot and input owners of a built frame.
/// The models behind the callbacks stay alive, neither frozen nor cloned.
pub struct InputScene {
    serial: u64,
    geometry: u64,
    frame: Frame,
    scale_factor: f32,
    viewport: Size<Pixels>,
    tab_stops: Vec<RetainedTabStop>,
}

/// Tab history without an extra strong owner of the focus.
/// The indices are those of the scene, even if the live handle changes index.
pub enum RetainedTabStop {
    Insert {
        handle: WeakFocusHandle,
        tab_index: isize,
        tab_stop: bool,
    },
    Group(isize),
    GroupEnd,
}

impl InputScene {
    /// Diagnostic fixture on the real Frame, without App, HWND or compositor.
    /// The callback does nothing; its owner is there to check the releases.
    #[doc(hidden)]
    pub fn headless_fixture(offset: f32, owner: Rc<()>) -> Rc<Self> {
        Self::capture(
            &Frame::loof_headless_fixture(offset, owner),
            1.,
            crate::size(crate::px(128.), crate::px(128.)),
        )
        .expect("fixture serial")
    }
    pub(crate) fn capture(
        frame: &Frame,
        scale_factor: f32,
        viewport: Size<Pixels>,
    ) -> Option<Rc<Self>> {
        if !scale_factor.is_finite() || scale_factor <= 0. {
            return None;
        }
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let serial = NEXT
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .ok()?;
        Some(Rc::new(Self {
            serial,
            geometry: geometry_fingerprint(frame, scale_factor, viewport),
            frame: frame.retain_input(),
            scale_factor,
            viewport,
            tab_stops: frame
                .tab_stops
                .insertion_history
                .iter()
                .map(|operation| {
                    use crate::tab_stop::TabStopOperation;
                    match operation {
                        TabStopOperation::Insert(handle) => RetainedTabStop::Insert {
                            handle: handle.downgrade(),
                            tab_index: handle.tab_index,
                            tab_stop: handle.tab_stop,
                        },
                        TabStopOperation::Group(index) => RetainedTabStop::Group(*index),
                        TabStopOperation::GroupEnd => RetainedTabStop::GroupEnd,
                    }
                })
                .collect(),
        }))
    }
    pub fn serial(&self) -> u64 {
        self.serial
    }
    /// Fingerprint of what decides a hit test: areas in their order, bounds,
    /// masks, behaviors, scale and window. The HitboxIds, renumbered at
    /// every frame, and the callbacks are left out: two scenes with the same
    /// fingerprint give the same areas for any point, not the same targets.
    pub fn geometry(&self) -> u64 {
        self.geometry
    }
    pub fn scale_factor(&self) -> f32 {
        self.scale_factor
    }
    pub fn viewport(&self) -> Size<Pixels> {
        self.viewport
    }
    pub fn listener_count(&self) -> usize {
        self.frame.mouse_listeners.len()
    }
    pub fn input_handler_count(&self) -> usize {
        self.frame.input_handlers.len()
    }
    pub fn tab_stops(&self) -> &[RetainedTabStop] {
        &self.tab_stops
    }
    /// Structural resolution only: it does not prove that the target is still relevant.
    /// The target must belong to both the old and the new dispatch tree.
    /// Chooses no fallback and does not move the Windows focus.
    pub fn resolve_focus_in(
        &self,
        id: FocusId,
        current: &InputScene,
    ) -> Option<crate::FocusHandle> {
        self.frame.dispatch_tree.focusable_node_id(id)?;
        current.frame.dispatch_tree.focusable_node_id(id)?;
        self.tab_stops.iter().find_map(|entry| match entry {
            RetainedTabStop::Insert { handle, .. } if handle.id == id => handle.upgrade(),
            _ => None,
        })
    }
    /// Historical hit test, neither a native dispatch nor a proof of WM_NCHITTEST.
    pub fn hit_test(&self, point: Point<Pixels>) -> Vec<HitboxId> {
        self.frame.hit_test(point).ids.into_vec()
    }
}

fn geometry_fingerprint(frame: &Frame, scale_factor: f32, viewport: Size<Pixels>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let mut bounds = |b: &crate::Bounds<Pixels>| {
        for value in [b.origin.x, b.origin.y, b.size.width, b.size.height] {
            f32::from(value).to_bits().hash(&mut hasher);
        }
    };
    bounds(&crate::Bounds {
        origin: crate::point(crate::px(scale_factor), crate::px(0.)),
        size: viewport,
    });
    for hitbox in &frame.hitboxes {
        bounds(&hitbox.bounds);
        bounds(&hitbox.content_mask.bounds);
    }
    for hitbox in &frame.hitboxes {
        std::mem::discriminant(&hitbox.behavior).hash(&mut hasher);
    }
    frame.hitboxes.len().hash(&mut hasher);
    hasher.finish()
}

/// Same geometry for two distinct scenes; an area moved, a behavior or a
/// scale changed: a different fingerprint. The HitboxIds are not hashed.
#[doc(hidden)]
pub fn check_geometry_fingerprint() {
    let viewport = crate::size(crate::px(128.), crate::px(128.));
    let capture = |frame: &Frame, scale: f32| InputScene::capture(frame, scale, viewport).unwrap();
    let mut frame = Frame::loof_headless_fixture(0., Rc::new(()));
    let first = capture(&frame, 1.);
    let second = capture(&frame, 1.);
    assert_ne!(first.serial(), second.serial());
    assert_eq!(first.geometry(), second.geometry());
    let reference = first.geometry();
    assert_ne!(capture(&frame, 2.).geometry(), reference);
    frame.hitboxes[0].bounds.origin.x = crate::px(1.);
    assert_ne!(capture(&frame, 1.).geometry(), reference);
    frame.hitboxes[0].bounds.origin.x = crate::px(0.);
    frame.hitboxes[0].behavior = crate::HitboxBehavior::BlockMouseExceptScroll;
    assert_ne!(capture(&frame, 1.).geometry(), reference);
}

/// Exercises the real FocusHandle, TabStopMap and DispatchTree without App or HWND.
#[doc(hidden)]
pub fn check_weak_focus_retention() {
    let map = std::sync::Arc::new(crate::FocusMap::default());
    let handle = crate::FocusHandle::new(&map).tab_index(7).tab_stop(true);
    let weak = handle.downgrade();
    let id = handle.id;
    let mut frame = Frame::loof_headless_fixture(0., Rc::new(()));
    frame.dispatch_tree.push_node();
    frame.dispatch_tree.set_focus_id(id);
    frame.tab_stops.begin_group(3);
    frame.tab_stops.insert(&handle);
    frame.tab_stops.end_group();
    let viewport = crate::size(crate::px(128.), crate::px(128.));
    let retained = InputScene::capture(&frame, 1., viewport).unwrap();
    assert!(matches!(retained.tab_stops()[0], RetainedTabStop::Group(3)));
    assert!(matches!(
        retained.tab_stops()[1],
        RetainedTabStop::Insert {
            tab_index: 7,
            tab_stop: true,
            ..
        }
    ));
    assert!(matches!(retained.tab_stops()[2], RetainedTabStop::GroupEnd));
    assert!(retained.frame.tab_stops.insertion_history.is_empty());
    assert_eq!(retained.resolve_focus_in(id, &retained).unwrap().id, id);

    // The owner still exists, but the new tree removed the target.
    frame.clear();
    let current = InputScene::capture(&frame, 1., viewport).unwrap();
    assert!(weak.upgrade().is_some());
    assert!(retained.resolve_focus_in(id, &current).is_none());
    // The old scene stays alive; it no longer keeps this handle alive.
    drop(handle);
    assert!(weak.upgrade().is_none());
    assert!(retained.resolve_focus_in(id, &retained).is_none());
    // Same tab index, new identity: no fallback to the replacement.
    // Like flush_effects, remove the slot whose counter fell to zero.
    assert!(map.write().remove(id).is_some());
    let replacement = crate::FocusHandle::new(&map).tab_index(7).tab_stop(true);
    frame.dispatch_tree.push_node();
    frame.dispatch_tree.set_focus_id(replacement.id);
    frame.tab_stops.insert(&replacement);
    let replaced = InputScene::capture(&frame, 1., viewport).unwrap();
    assert_ne!(id, replacement.id);
    assert!(retained.resolve_focus_in(id, &replaced).is_none());
}

/// Counterexample kept: a callback can still own a strong focus.
#[doc(hidden)]
pub fn check_callback_can_still_retain_focus() {
    let map = std::sync::Arc::new(crate::FocusMap::default());
    let handle = crate::FocusHandle::new(&map);
    let weak = handle.downgrade();
    let mut frame = Frame::loof_headless_fixture(0., Rc::new(()));
    frame
        .mouse_listeners
        .push(Some(Shared::new(Box::new(move |_, _, _, _| {
            let _ = &handle;
        }))));
    let retained =
        InputScene::capture(&frame, 1., crate::size(crate::px(128.), crate::px(128.))).unwrap();
    frame.clear();
    assert!(weak.upgrade().is_some());
    drop(retained);
    assert!(weak.upgrade().is_none());
}

/// Checks the capture, then the move/destruction of the inputs of the real Frame.
/// No call to a callback that needs Window/App is simulated here.
#[doc(hidden)]
pub fn check_frame_retention() {
    let owner = Rc::new(());
    let weak = Rc::downgrade(&owner);
    let mut frame = Frame::loof_headless_fixture(0., owner);
    let viewport = crate::size(crate::px(128.), crate::px(128.));
    assert!(InputScene::capture(&frame, f32::NAN, viewport).is_none());
    assert!(InputScene::capture(&frame, 0., viewport).is_none());
    let retained = InputScene::capture(&frame, 1.5, viewport).unwrap();
    assert_eq!(retained.scale_factor(), 1.5);
    assert_eq!(retained.viewport(), viewport);
    let listener = frame.mouse_listeners[0].take().unwrap();
    assert!(listener.same_owner(retained.frame.mouse_listeners[0].as_ref().unwrap()));
    frame.hitboxes[0].bounds.origin.x = crate::px(100.);
    frame.clear();
    drop(listener);
    assert!(weak.upgrade().is_some());
    assert_eq!(
        retained
            .hit_test(crate::point(crate::px(5.), crate::px(5.)))
            .len(),
        1
    );
    assert!(
        retained
            .hit_test(crate::point(crate::px(105.), crate::px(5.)))
            .is_empty()
    );
    drop(retained);
    assert!(weak.upgrade().is_none());
}
