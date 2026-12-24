//! Which handles of the library there are.
//!
//! A handle is an address of the library's own memory. A program of the guest could give any
//! number for one, and the library would follow it in a process of the host. So the library only
//! sees handles that it gave to this program and that are still there.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::Hash;
use std::sync::{Mutex, MutexGuard};

/// A handle and its kind.
type Handle<K> = (K, u64);
type Made<K> = (K, Option<Handle<K>>);

#[derive(Debug)]
struct Known<K> {
    /// Each by its number, with its kind and what it belongs to.
    handles: BTreeMap<u64, Vec<Made<K>>>,
    /// What goes when a handle does.
    children: BTreeMap<u64, BTreeSet<u64>>,
}

/// The handles of a process.
#[derive(Debug)]
pub struct Handles<K>(Mutex<Known<K>>);

impl<K> Default for Handles<K> {
    fn default() -> Self {
        Self(Mutex::new(Known {
            handles: BTreeMap::new(),
            children: BTreeMap::new(),
        }))
    }
}

impl<K: Copy + Eq + Hash> Handles<K> {
    fn known(&self) -> MutexGuard<'_, Known<K>> {
        self.0.lock().unwrap_or_else(|held| held.into_inner())
    }

    pub fn has(&self, kind: K, handle: u64) -> bool {
        let known = self.known();
        let kinds = known.handles.get(&handle);
        kinds.is_some_and(|kinds| kinds.iter().any(|&(this, _)| this == kind))
    }

    /// The library gave `handle`, which goes when `parent` does. One that is known already stays
    /// with the parent it has.
    pub fn add(&self, kind: K, handle: u64, parent: Option<Handle<K>>) {
        if handle == 0 {
            return;
        }
        let mut known = self.known();
        let kinds = known.handles.entry(handle).or_default();
        if let Some((_, had)) = kinds.iter_mut().find(|(this, _)| *this == kind) {
            if had.is_some() || parent.is_none() {
                return;
            }
            *had = parent;
        } else {
            kinds.push((kind, parent));
        }
        if let Some((_, parent)) = parent {
            known.children.entry(parent).or_default().insert(handle);
        }
    }

    /// The handle is gone, and what belonged to it.
    pub fn remove(&self, kind: K, handle: u64) {
        let mut known = self.known();
        let mut gone = vec![(kind, handle)];
        while let Some((kind, handle)) = gone.pop() {
            if let Some(kinds) = known.handles.get_mut(&handle) {
                kinds.retain(|&(this, _)| this != kind);
                if kinds.is_empty() {
                    known.handles.remove(&handle);
                }
            }
            known.leave(kind, handle, &mut gone);
        }
    }

    /// What belonged to the handle is gone, and the handle itself is not.
    pub fn empty(&self, kind: K, handle: u64) {
        let mut gone = Vec::new();
        self.known().leave(kind, handle, &mut gone);
        for (kind, handle) in gone {
            self.remove(kind, handle);
        }
    }
}

impl<K: Copy + Eq> Known<K> {
    /// Finds the children of a handle.
    fn leave(&mut self, kind: K, handle: u64, gone: &mut Vec<Handle<K>>) {
        let Some(children) = self.children.remove(&handle) else {
            return;
        };
        // The same number may be a handle of another kind, whose children stay.
        let mut others = BTreeSet::new();
        for child in children {
            for &(this, parent) in self.handles.get(&child).into_iter().flatten() {
                match parent {
                    Some(parent) if parent == (kind, handle) => gone.push((this, child)),
                    Some((_, parent)) if parent == handle => {
                        others.insert(child);
                    }
                    _ => {}
                }
            }
        }
        if !others.is_empty() {
            self.children.insert(handle, others);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    enum Kind {
        Module,
        Function,
        Stream,
    }

    #[test]
    fn lfr8_a_handle_is_known_only_as_what_it_was_given_as() {
        let handles = Handles::default();
        handles.add(Kind::Stream, 8, None);
        assert!(handles.has(Kind::Stream, 8));
        assert!(!handles.has(Kind::Module, 8) && !handles.has(Kind::Stream, 16));
        handles.remove(Kind::Stream, 8);
        assert!(!handles.has(Kind::Stream, 8));
    }

    #[test]
    fn lfr8_a_modules_functions_go_with_it() {
        let handles = Handles::default();
        handles.add(Kind::Module, 8, None);
        // Another handle of the same number.
        handles.add(Kind::Stream, 8, None);
        handles.add(Kind::Function, 16, Some((Kind::Module, 8)));
        handles.add(Kind::Function, 24, Some((Kind::Stream, 8)));
        // Given again without saying of what.
        handles.add(Kind::Function, 16, None);
        handles.remove(Kind::Module, 8);
        assert!(!handles.has(Kind::Function, 16));
        assert!(handles.has(Kind::Stream, 8) && handles.has(Kind::Function, 24));
        handles.empty(Kind::Stream, 8);
        assert!(handles.has(Kind::Stream, 8) && !handles.has(Kind::Function, 24));
    }
}
