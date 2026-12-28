//! `duplicate-test` must report each `duplicate_*` test. It must report no
//! `base_*` test (the first test of an identical pair) and no `unique_*` test.

/// A workspace function.
#[must_use]
pub fn add(a: i32, b: i32) -> i32 {
    a + b
}

/// Two modules with the same item name.
pub mod left {
    /// Returns 1.
    #[must_use]
    pub fn value() -> i32 {
        1
    }
}

/// See [`left`].
pub mod right {
    /// Returns 1.
    #[must_use]
    pub fn value() -> i32 {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_same_body() {
        let sum = add(1, 2);
        assert_eq!(sum, 3);
    }

    #[test]
    fn duplicate_same_body() {
        let total = add(1, 2);
        assert_eq!(total, 3);
    }

    #[test]
    fn unique_literal() {
        let sum = add(1, 3);
        assert_eq!(sum, 4);
    }

    #[test]
    fn unique_literal_other() {
        let sum = add(1, 4);
        assert_eq!(sum, 4 + 1);
    }

    #[test]
    fn base_closures() {
        let offset = 10;
        let up = |x: i32| add(x, offset);
        let down = |x: i32| add(x, -offset);
        assert_eq!(up(1), 11);
        assert_eq!(down(1), -9);
    }

    #[test]
    fn duplicate_closures() {
        let delta = 10;
        let more = |n: i32| add(n, delta);
        let less = |n: i32| add(n, -delta);
        assert_eq!(more(1), 11);
        assert_eq!(less(1), -9);
    }

    #[test]
    fn unique_closure_body() {
        let offset = 10;
        let up = |x: i32| add(x, offset);
        let down = |x: i32| add(x, 0 - offset);
        assert_eq!(up(1), 11);
        assert_eq!(down(1), -9);
    }

    /// Calls the closures of `unique_closure_order_other` in the other order.
    #[test]
    fn unique_closure_order() {
        let one = |x: i32| add(x, 1);
        let two = |x: i32| add(x, 2);
        assert!(one(0) < 3);
        assert!(two(0) < 3);
    }

    #[test]
    fn unique_closure_order_other() {
        let one = |x: i32| add(x, 1);
        let two = |x: i32| add(x, 2);
        assert!(two(0) < 3);
        assert!(one(0) < 3);
    }

    #[test]
    #[should_panic]
    fn unique_any_panic() {
        assert_eq!(add(1, 1), 3, "wrong sum");
    }

    #[test]
    #[should_panic(expected = "wrong sum")]
    fn unique_expected_panic() {
        assert_eq!(add(1, 1), 3, "wrong sum");
    }

    /// Without `#[ignore]`, this test fails.
    #[test]
    #[ignore = "differs from the next test only in should_panic"]
    fn unique_no_should_panic() {
        assert_eq!(add(1, 1), 4);
    }

    #[test]
    #[ignore = "differs from the previous test only in should_panic"]
    #[should_panic]
    fn unique_should_panic() {
        assert_eq!(add(1, 1), 4);
    }

    mod uses_left {
        use crate::left::value;

        #[test]
        fn unique_path() {
            assert_eq!(value(), 1);
        }
    }

    mod uses_right {
        use crate::right::value;

        #[test]
        fn unique_path() {
            assert_eq!(value(), 1);
        }
    }
}
