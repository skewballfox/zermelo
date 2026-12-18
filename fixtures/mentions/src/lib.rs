//! Each test names the verdict that the MIR driver must give in its name:
//! `none_*` mentions nothing from the workspace, `mentions_*` mentions
//! workspace code, and `unknown_*` cannot be decided.

/// A workspace constant.
pub const LIMIT: usize = 3;

/// A workspace static.
pub static GREETING: &str = "hi";

/// A workspace type.
pub struct Point {
    /// The x coordinate.
    pub x: i32,
}

/// A workspace trait with an impl for a primitive type.
pub trait Double {
    /// Returns two times the value.
    #[must_use]
    fn double(&self) -> Self;
}

impl Double for i32 {
    fn double(&self) -> i32 {
        self * 2
    }
}

/// A workspace macro.
#[macro_export]
macro_rules! triple {
    ($e:expr) => {
        $e * 3
    };
}

/// A workspace type with derived impls.
#[derive(Default, Debug, PartialEq)]
pub struct Config {
    /// A flag.
    pub verbose: bool,
}

/// A workspace function.
#[must_use]
pub fn helper() -> i32 {
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local_helper() -> i32 {
        2
    }

    #[test]
    fn none_std_only() {
        assert_eq!("a".repeat(2), "aa");
    }

    #[test]
    fn none_closure() {
        let f = |x: i32| x + 1;
        assert_eq!(f(1), 2);
    }

    #[test]
    fn none_array_length() {
        let a = [0u8; 4];
        assert_eq!(a.len(), 4);
    }

    #[test]
    #[should_panic(expected = "index out of bounds")]
    fn none_should_panic() {
        let v: Vec<i32> = Vec::new();
        let _ = v[0];
    }

    #[test]
    fn mentions_const() {
        assert_eq!(LIMIT, 3);
    }

    #[test]
    fn mentions_static() {
        assert_eq!(GREETING, "hi");
    }

    #[test]
    fn mentions_type_layout() {
        assert_eq!(std::mem::size_of::<Point>(), 4);
    }

    #[test]
    fn mentions_trait_on_primitive() {
        assert_eq!(2.double(), 4);
    }

    #[test]
    fn mentions_macro() {
        assert_eq!(crate::triple!(2), 6);
    }

    #[test]
    fn mentions_type_annotation() {
        let config: Config = Default::default();
        assert!(!config.verbose);
    }

    #[test]
    fn mentions_array_length_const() {
        let a = [0u8; LIMIT];
        assert_eq!(a.len(), 3);
    }

    #[test]
    fn mentions_in_closure() {
        let f = || helper();
        assert_eq!(f(), 1);
    }

    #[test]
    fn mentions_test_helper() {
        assert_eq!(local_helper(), 2);
    }

    #[test]
    fn mentions_nested_fn() {
        fn inner() -> i32 {
            5
        }
        assert_eq!(inner(), 5);
    }

    #[test]
    fn unknown_include_str() {
        assert!(!include_str!("lib.rs").is_empty());
    }
}
