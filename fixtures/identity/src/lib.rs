//! Tests that compare pointers. The start of each test name tells what the
//! driver must find: `one_` (one place makes the object, and it runs one time),
//! `more_` (more objects are possible) or `unknown_`.

use std::sync::Arc;

/// Has no `Clone`.
pub struct Entry {
    pub name: String,
}

#[derive(Clone)]
pub struct Copied {
    pub name: String,
}

pub fn make_entry() -> Entry {
    Entry {
        name: String::from("entry"),
    }
}

pub fn make_copied() -> Copied {
    Copied {
        name: String::from("copied"),
    }
}

/// Keeps each object in two lists.
pub struct Registry<T> {
    items: Vec<Arc<T>>,
    index: Vec<Arc<T>>,
}

impl<T> Registry<T> {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            index: Vec::new(),
        }
    }

    pub fn insert(&mut self, value: T) -> usize {
        let shared = Arc::new(value);
        self.items.push(Arc::clone(&shared));
        self.index.push(shared);
        self.items.len() - 1
    }

    pub fn item(&self, id: usize) -> &Arc<T> {
        &self.items[id]
    }

    pub fn indexed(&self, id: usize) -> &Arc<T> {
        &self.index[id]
    }
}

impl<T: Clone> Registry<T> {
    /// Puts a copy of the object in the second list.
    pub fn insert_copy(&mut self, value: T) -> usize {
        let shared = Arc::new(value);
        self.index.push(Arc::new(T::clone(&shared)));
        self.items.push(shared);
        self.items.len() - 1
    }
}

pub trait Store {
    fn store(&mut self, value: Entry) -> usize;
}

impl Store for Registry<Entry> {
    fn store(&mut self, value: Entry) -> usize {
        self.insert(value)
    }
}

pub fn store_dyn(store: &mut dyn Store, value: Entry) -> usize {
    store.store(value)
}

pub fn store_with(store: fn(&mut Registry<Entry>, Entry) -> usize, to: &mut Registry<Entry>) {
    store(to, make_entry());
}

pub fn insert_nested(registry: &mut Registry<Entry>, depth: u32) {
    registry.insert(make_entry());
    if depth > 0 {
        insert_nested(registry, depth - 1);
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::*;

    #[test]
    fn one_shared_entry() {
        let mut registry = Registry::new();
        let id = registry.insert(make_entry());
        assert!(Arc::ptr_eq(registry.item(id), registry.indexed(id)));
    }

    #[test]
    fn one_shared_rc() {
        let first = Rc::new(make_entry());
        let second = Rc::clone(&first);
        assert!(Rc::ptr_eq(&first, &second), "with a message {}", 1);
    }

    #[test]
    fn one_reference() {
        let entry = make_entry();
        let (first, second) = (&entry, &entry);
        assert!(std::ptr::eq(first, second));
    }

    #[test]
    fn more_cloned_pointee() {
        let mut registry = Registry::new();
        let id = registry.insert_copy(make_copied());
        assert!(!Arc::ptr_eq(registry.item(id), registry.indexed(id)));
    }

    #[test]
    fn more_in_a_loop() {
        let mut registry = Registry::new();
        for _ in 0..2 {
            registry.insert(make_entry());
        }
        assert!(!Arc::ptr_eq(registry.item(0), registry.item(1)));
    }

    #[test]
    fn more_on_two_paths() {
        let mut registry = Registry::new();
        registry.insert(make_entry());
        registry.insert(make_entry());
        let same = Arc::ptr_eq(registry.item(0), registry.item(1));
        assert!(!same);
    }

    #[test]
    fn more_by_recursion() {
        let mut registry = Registry::new();
        insert_nested(&mut registry, 1);
        assert!(!Arc::ptr_eq(registry.item(0), registry.item(1)));
    }

    #[test]
    fn more_by_function_value() {
        let shared: Vec<Arc<Entry>> = [make_entry(), make_entry()].map(Arc::new).into();
        assert!(!Arc::ptr_eq(&shared[0], &shared[1]));
    }

    #[test]
    fn unknown_dyn() {
        let mut registry = Registry::new();
        let id = store_dyn(&mut registry, make_entry());
        assert!(Arc::ptr_eq(registry.item(id), registry.indexed(id)));
    }

    #[test]
    fn unknown_function_pointer() {
        let mut registry = Registry::new();
        store_with(Registry::insert, &mut registry);
        assert!(Arc::ptr_eq(registry.item(0), registry.indexed(0)));
    }

    #[test]
    fn unknown_caught_panic() {
        let entry = Arc::new(make_entry());
        let _ = std::panic::catch_unwind(|| ());
        assert!(Arc::ptr_eq(&entry, &entry));
    }

    #[test]
    fn unknown_copy() {
        let value = 1;
        assert!(std::ptr::eq(&value, &value));
    }

    #[test]
    fn unknown_unsized() {
        let text: Arc<str> = "text".into();
        assert!(Arc::ptr_eq(&text, &text));
    }
}
