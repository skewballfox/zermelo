//! A workspace with a dependency that looks for a nightly compiler, as
//! `proc-macro2` does. The analysis build must not fail.

/// Returns 43.
#[must_use]
pub fn next() -> i32 {
    probe::answer() + 1
}

#[cfg(test)]
mod tests {
    #[test]
    fn none_std_only() {
        assert_eq!("a".repeat(2), "aa");
    }

    #[test]
    fn mentions_workspace_fn() {
        assert_eq!(crate::next(), 43);
    }
}
