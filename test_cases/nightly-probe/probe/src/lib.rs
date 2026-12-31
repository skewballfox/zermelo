//! A dependency that uses a nightly feature if its build script finds one.

#![cfg_attr(nightly, feature(rustc_private))]

/// Returns 42.
#[must_use]
pub fn answer() -> i32 {
    42
}
