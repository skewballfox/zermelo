//! `vacuous-test` must report each `vacuous_*` test and no `useful_*` test.

/// A workspace constant. A change to it can make an assertion fail.
pub const ENABLED: bool = true;

/// A workspace function.
#[must_use]
pub fn parse(text: &str) -> Option<i32> {
    text.parse().ok()
}

/// A type whose `Eq` impl is wrong.
#[derive(Debug, Clone, Copy)]
pub struct NeverEqual;

impl PartialEq for NeverEqual {
    fn eq(&self, _: &Self) -> bool {
        false
    }
}

impl Eq for NeverEqual {}

/// Expands to nothing.
#[macro_export]
macro_rules! nothing {
    () => {};
}

/// A trait. `useful_compile_time_check` makes sure that it is dyn compatible.
pub trait Shape {}

impl Shape for i32 {}

#[cfg(test)]
#[allow(unused, clippy::all, clippy::pedantic, overflowing_literals)]
mod tests {
    use super::*;

    #[test]
    fn vacuous_empty() {}

    #[test]
    fn vacuous_comment() {
        // TODO: #1 write this test!
    }

    #[test]
    fn vacuous_assert_true() {
        assert!(true);
    }

    #[test]
    fn vacuous_assert_true_tail() {
        assert!(true, "with a message")
    }

    #[test]
    fn vacuous_local_const() {
        const ALWAYS: bool = true;
        assert!(ALWAYS);
    }

    #[test]
    fn vacuous_equal_literals() {
        assert_eq!(1, 1);
        assert_eq!("a", "a");
        assert_eq!(-1, -1);
    }

    #[test]
    fn vacuous_different_literals() {
        assert_ne!('a', 'b');
        assert_ne!(1, -1);
    }

    #[test]
    fn vacuous_same_local() {
        let x: i32 = 5;
        let pair = (1, "a");
        assert_eq!(x, x);
        assert_eq!(pair.1, pair.1);
    }

    #[test]
    fn useful_float() {
        let x = 1.5_f64;
        assert_eq!(x, x);
    }

    #[test]
    fn useful_call_next_to_assert_true() {
        parse("1").unwrap();
        assert!(true);
    }

    #[test]
    fn useful_smoke_test() {
        parse("1").unwrap();
    }

    #[test]
    fn useful_workspace_const() {
        assert!(ENABLED);
    }

    #[test]
    #[should_panic]
    fn useful_wrong_eq_impl() {
        let x = NeverEqual;
        assert_eq!(x, x);
    }

    #[test]
    #[should_panic]
    fn useful_should_panic() {
        assert!(true);
        panic!();
    }

    #[test]
    #[ignore = "ignored tests are out of scope"]
    fn useful_ignored() {}

    /// This body is empty only on some platforms.
    #[test]
    fn useful_cfg() {
        #[cfg(any())]
        assert_eq!(parse("1"), Some(1));
    }

    #[test]
    fn useful_empty_macro() {
        crate::nothing!();
    }

    #[test]
    fn useful_cfg_macro() {
        assert!(cfg!(all()));
    }

    #[test]
    fn useful_different_places() {
        let (x, y) = (1, 1);
        assert_eq!(x, y);
    }

    #[test]
    fn useful_arithmetic_binding() {
        let x = 2 - 1;
        assert!(true);
    }

    #[test]
    fn useful_compile_time_check() {
        let _: &dyn Shape = &1;
        assert!(true);
    }

    /// `256u8` wraps around to 0, so this assertion fails.
    #[test]
    #[ignore = "it fails"]
    fn useful_overflowing_literal() {
        assert_ne!(0u8, 256u8);
    }
}
