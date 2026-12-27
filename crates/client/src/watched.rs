//! Notices changes.

use std::ops::{Deref, DerefMut};

/// Counts how many times something was open to change, so that what is computed from it can be kept
/// until the count goes up.
pub(crate) struct Watched<T> {
    value: Box<T>,
    revision: u64,
}

impl<T> Watched<T> {
    pub fn new(value: T) -> Self {
        Watched { value: Box::new(value), revision: 0 }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// For changes that do not count.
    pub fn quietly(&mut self) -> &mut T {
        &mut self.value
    }

    pub fn touch(&mut self) {
        self.revision += 1;
    }
}

impl<T> Deref for Watched<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T> DerefMut for Watched<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.touch();
        &mut self.value
    }
}
