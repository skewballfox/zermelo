//! The functions of the library are in another crate.

use std::sync::Arc;

use identity::{Registry, make_entry};

#[test]
fn one_shared_entry_of_the_library() {
    let mut registry = Registry::new();
    let id = registry.insert(make_entry());
    assert!(Arc::ptr_eq(registry.item(id), registry.indexed(id)));
}
