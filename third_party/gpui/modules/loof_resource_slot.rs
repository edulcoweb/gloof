//! Owned resource, which can be emptied before a fallible operation of the renderer.
use std::ops::{Deref, DerefMut};

pub struct ResourceSlot<T>(Option<T>);

impl<T> ResourceSlot<T> {
    pub fn new(value: T) -> Self {
        Self(Some(value))
    }

    pub fn clear(&mut self) {
        self.0.take();
    }

    pub fn is_present(&self) -> bool {
        self.0.is_some()
    }
}

impl<T> Deref for ResourceSlot<T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.0.as_ref().expect("renderer resource must be ready")
    }
}

impl<T> DerefMut for ResourceSlot<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.0.as_mut().expect("renderer resource must be ready")
    }
}
