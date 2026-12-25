//! Fixed-capacity identity tables for the real development compiler. Their
//! backing byte layout is available before allocation; this is only one part
//! of the full NativeProgram quote, not a native storage entitlement.
use super::{Fault, Result};
use perty_project::authoring::recording::RuntimeBytes;
use std::alloc::Layout;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct BindingEntries(usize);
impl BindingEntries {
    pub const fn new(entries: usize) -> Self {
        Self(entries)
    }
    pub const fn get(self) -> usize {
        self.0
    }
}
#[derive(Debug)]
#[must_use]
pub struct NativeBindings<K: Ord + Copy, V: Copy> {
    entries: Vec<(K, V)>,
    limit: BindingEntries,
    name: &'static str,
}
impl<K: Ord + Copy, V: Copy> NativeBindings<K, V> {
    /// Backing storage only. The containing NativeProgram owns this table's
    /// inline header, so its header belongs in the program header quote.
    pub fn required_heap(entries: BindingEntries) -> Result<RuntimeBytes> {
        let layout = Layout::array::<(K, V)>(entries.0).map_err(|_| Fault::BindingLayout)?;
        Ok(RuntimeBytes::new(
            u64::try_from(layout.size()).map_err(|_| Fault::BindingLayout)?,
        ))
    }
    pub fn prepare(limit: BindingEntries, name: &'static str) -> Result<Self> {
        let _validated_bytes = Self::required_heap(limit)?;
        #[cfg(test)]
        if limit.get() > 0 && faults::refuse() {
            return Err(Fault::BindingAllocation {
                name,
                source: faults::allocation_error(),
            });
        }
        let mut entries = Vec::new();
        entries
            .try_reserve_exact(limit.0)
            .map_err(|source| Fault::BindingAllocation { name, source })?;
        Self::from_reserved(entries, limit, name)
    }
    fn from_reserved(
        entries: Vec<(K, V)>,
        limit: BindingEntries,
        name: &'static str,
    ) -> Result<Self> {
        if !entries.is_empty() || (size_of::<(K, V)>() != 0 && entries.capacity() != limit.0) {
            return Err(Fault::BindingGranted {
                name,
                requested: limit,
                granted: BindingEntries::new(entries.capacity()),
            });
        }
        Ok(Self {
            entries,
            limit,
            name,
        })
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn get(&self, key: &K) -> Option<&V> {
        self.entries
            .binary_search_by_key(key, |&(k, _)| k)
            .ok()
            .and_then(|i| self.entries.get(i))
            .map(|(_, v)| v)
    }
    pub fn contains_key(&self, key: &K) -> bool {
        self.get(key).is_some()
    }
    /// Existing keys replace in place. Insertion never grows backing storage.
    pub fn insert(&mut self, key: K, value: V) -> Result<Option<V>> {
        match self.entries.binary_search_by_key(&key, |&(k, _)| k) {
            Ok(i) => {
                let Some((_, old)) = self.entries.get_mut(i) else {
                    return Err(Fault::BindingLayout);
                };
                Ok(Some(std::mem::replace(old, value)))
            }
            Err(i) => {
                if self.entries.len() >= self.limit.0 {
                    return Err(Fault::BindingCapacity {
                        name: self.name,
                        limit: self.limit,
                    });
                }
                self.entries.insert(i, (key, value));
                Ok(None)
            }
        }
    }
    pub fn keys(&self) -> impl ExactSizeIterator<Item = &K> {
        self.entries.iter().map(|(k, _)| k)
    }
    pub fn iter(&self) -> impl ExactSizeIterator<Item = (&K, &V)> {
        self.entries.iter().map(|(k, v)| (k, v))
    }
    pub fn heap_bytes(&self) -> Result<RuntimeBytes> {
        Self::required_heap(BindingEntries::new(self.entries.capacity()))
    }
    fn try_copy(&self) -> Result<Self> {
        let mut copy = Self::prepare(self.limit, self.name)?;
        copy.entries.extend_from_slice(&self.entries);
        Ok(copy)
    }
}
impl<K: Ord + Copy, V: Copy + PartialEq> PartialEq for NativeBindings<K, V> {
    fn eq(&self, other: &Self) -> bool {
        self.entries == other.entries
    }
}
impl<K: Ord + Copy, V: Copy + Eq> Eq for NativeBindings<K, V> {}
// Inspection convenience for the existing conformance tests. The compiler uses
// fallible get, not indexing; a missing inspection key is a failed test invariant.
#[cfg(test)]
impl<K: Ord + Copy, V: Copy> std::ops::Index<&K> for NativeBindings<K, V> {
    type Output = V;
    fn index(&self, key: &K) -> &V {
        match self.get(key) {
            Some(v) => v,
            None => panic!("missing compiled binding"),
        }
    }
}
fn pair<K, V>((k, v): &(K, V)) -> (&K, &V) {
    (k, v)
}
impl<'a, K: Ord + Copy, V: Copy> IntoIterator for &'a NativeBindings<K, V> {
    type Item = (&'a K, &'a V);
    type IntoIter = std::iter::Map<std::slice::Iter<'a, (K, V)>, fn(&'a (K, V)) -> (&'a K, &'a V)>;
    fn into_iter(self) -> Self::IntoIter {
        self.entries.iter().map(pair::<K, V>)
    }
}
#[derive(Debug)]
pub(super) struct NativeSet<K: Ord + Copy> {
    bindings: NativeBindings<K, ()>,
}
impl<K: Ord + Copy> NativeSet<K> {
    pub(super) fn prepare(entries: BindingEntries, name: &'static str) -> Result<Self> {
        Ok(Self {
            bindings: NativeBindings::prepare(entries, name)?,
        })
    }
    pub(super) fn storage_entries(&self) -> BindingEntries {
        self.bindings.limit
    }
    pub(super) fn heap_bytes(&self) -> Result<RuntimeBytes> {
        self.bindings.heap_bytes()
    }
    pub(super) fn len(&self) -> usize {
        self.bindings.len()
    }
    pub(super) fn iter(&self) -> impl ExactSizeIterator<Item = &K> {
        self.bindings.keys()
    }
    pub(super) fn contains(&self, key: &K) -> bool {
        self.bindings.contains_key(key)
    }
    pub(super) fn insert(&mut self, key: K) -> Result<()> {
        let _previous = self.bindings.insert(key, ())?;
        Ok(())
    }
    pub(super) fn try_copy(&self) -> Result<Self> {
        Ok(Self {
            bindings: self.bindings.try_copy()?,
        })
    }
}
#[cfg(test)]
mod tests;

#[cfg(test)]
pub(super) mod faults {
    use std::cell::Cell;
    thread_local! {static LEFT:Cell<Option<usize>>=const{Cell::new(None)};}
    struct Reset(Option<usize>);
    impl Drop for Reset {
        fn drop(&mut self) {
            LEFT.with(|v| v.set(self.0));
        }
    }
    pub(super) fn refuse() -> bool {
        LEFT.with(|v| match v.get() {
            None => false,
            Some(0) => true,
            Some(n) => {
                v.set(Some(n - 1));
                false
            }
        })
    }
    pub(super) fn allocation_error() -> std::collections::TryReserveError {
        Vec::<u8>::new().try_reserve_exact(usize::MAX).unwrap_err()
    }
    pub(in super::super) fn after<T>(n: usize, body: impl FnOnce() -> T) -> T {
        let reset = Reset(LEFT.with(|v| v.replace(Some(n))));
        let out = body();
        drop(reset);
        out
    }
}
