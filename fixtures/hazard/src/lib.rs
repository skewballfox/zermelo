//! A crate with an exported symbol. Other code can call `hook` by name, so
//! zermelo must not claim that any test is free of workspace code.

/// A function with a fixed symbol name.
#[unsafe(no_mangle)]
pub extern "C" fn zermelo_fixture_hook() -> i32 {
    7
}

#[cfg(test)]
mod tests {
    #[test]
    fn none_std_only() {
        assert_eq!(1 + 1, 2);
    }
}
