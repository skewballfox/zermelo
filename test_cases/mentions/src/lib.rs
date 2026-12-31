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

/// Re-exports of items from another crate. A change to one of them can change
/// a test that uses it.
pub use std::cmp::max as largest;
pub use std::fmt::Write as TextWrite;
pub use std::matches as is_match;

use std::collections::BTreeSet;

/// A module with a re-export.
pub mod words {
    pub use std::iter::repeat_n as copies;
}

#[cfg(test)]
mod tests {
    use std::cmp;
    use std::collections::{BTreeMap, VecDeque as Queue};

    use cmp::min;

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
    fn none_import_in_test_module() {
        let mut map = BTreeMap::new();
        map.insert(1, 2);
        let queue: Queue<i32> = Queue::new();
        assert_eq!(map.len() + queue.len(), min(1, 2));
    }

    #[test]
    fn none_import_in_body() {
        use std::io::Read as _;
        let mut text = String::new();
        "a".as_bytes().read_to_string(&mut text).unwrap();
        assert_eq!(text, "a");
    }

    #[test]
    fn mentions_reexport_by_path() {
        assert_eq!(crate::largest(1, 2), 2);
    }

    #[test]
    fn mentions_reexport_by_glob() {
        assert_eq!(largest(1, 2), 2);
    }

    #[test]
    fn mentions_reexport_import_in_body() {
        use crate::largest as biggest;
        assert_eq!(biggest(1, 2), 2);
    }

    #[test]
    fn mentions_private_import_of_parent() {
        assert_eq!(BTreeSet::<i32>::new().len(), 0);
    }

    #[test]
    fn mentions_module_with_reexport() {
        assert_eq!(words::copies(1, 3).count(), 3);
    }

    #[test]
    fn mentions_reexported_trait() {
        let mut text = String::new();
        text.write_str("a").unwrap();
        assert_eq!(text, "a");
    }

    #[test]
    fn mentions_reexported_macro() {
        assert!(is_match!(1, 1));
    }

    #[test]
    fn mentions_reexported_macro_by_path() {
        assert!(crate::is_match!(1, 1));
    }

    #[test]
    fn unknown_include_str() {
        assert!(!include_str!("lib.rs").is_empty());
    }
}
