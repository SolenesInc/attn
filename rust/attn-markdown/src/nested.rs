use std::collections::BTreeMap;
use std::fmt;
use std::ops::{Deref, DerefMut};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

// The most a level took in the tests is 11,696 bytes, for a table in a debug build (Linux, 2026-12-24).
const LEFT: usize = 128 * 1024;
const MORE: usize = 2 * 1024 * 1024;

/// Runs one level of a walk that nests as deep as a document does. Takes more stack when little is left, as Go does.
pub fn deep<R>(level: impl FnOnce() -> R) -> R {
    stacker::maybe_grow(LEFT, MORE, level)
}

/// A collection whose items can hold more of it to any depth. It can be copied, compared, printed and dropped at any depth.
#[derive(Default)]
pub struct Nested<T: Default>(T);

impl<T: Default> Nested<T> {
    pub fn new() -> Self {
        Self::default()
    }
}

impl<T: Default> Deref for Nested<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: Default> DerefMut for Nested<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.0
    }
}

impl<T: Default> Drop for Nested<T> {
    fn drop(&mut self) {
        let held = std::mem::take(&mut self.0);
        deep(|| drop(held));
    }
}

impl<T: Default + Clone> Clone for Nested<T> {
    fn clone(&self) -> Self {
        deep(|| Self(self.0.clone()))
    }
}

impl<T: Default + PartialEq> PartialEq for Nested<T> {
    fn eq(&self, other: &Self) -> bool {
        deep(|| self.0 == other.0)
    }
}

impl<T: Default + fmt::Debug> fmt::Debug for Nested<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        deep(|| self.0.fmt(f))
    }
}

impl<T: Default + Serialize> Serialize for Nested<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        deep(|| self.0.serialize(serializer))
    }
}

impl<'de, T: Default + Deserialize<'de>> Deserialize<'de> for Nested<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deep(|| T::deserialize(deserializer).map(Self))
    }
}

impl<T: Default> From<T> for Nested<T> {
    fn from(held: T) -> Self {
        Self(held)
    }
}

impl<T: Default + FromIterator<I>, I> FromIterator<I> for Nested<T> {
    fn from_iter<S: IntoIterator<Item = I>>(items: S) -> Self {
        Self(T::from_iter(items))
    }
}

impl<T: Default + IntoIterator> IntoIterator for Nested<T> {
    type Item = T::Item;
    type IntoIter = T::IntoIter;

    fn into_iter(mut self) -> T::IntoIter {
        std::mem::take(&mut self.0).into_iter()
    }
}

impl<'a, T> IntoIterator for &'a Nested<Vec<T>> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<'a, T> IntoIterator for &'a mut Nested<Vec<T>> {
    type Item = &'a mut T;
    type IntoIter = std::slice::IterMut<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter_mut()
    }
}

impl<'a, K, V> IntoIterator for &'a Nested<BTreeMap<K, V>> {
    type Item = (&'a K, &'a V);
    type IntoIter = std::collections::btree_map::Iter<'a, K, V>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}
