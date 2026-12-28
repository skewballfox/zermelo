//! Functions for the mutation run. The start of each name is the outcome:
//! `checked_` (a test kills a mutant), `unchecked_` (no test kills a mutant),
//! `unviable_` (no mutant compiles) or `skipped_` (zermelo makes no mutant).

/// A type without a default value.
pub struct Point {
    pub x: i32,
}

pub fn checked_add(a: i32, b: i32) -> i32 {
    a + b
}

/// Only the mutant `false` is killed.
pub fn checked_is_even(n: u32) -> bool {
    n % 2 == 0
}

/// The mutants make the loop in `checked_count` endless.
pub fn checked_next(n: u32) -> u32 {
    n + 2
}

pub fn checked_count(end: u32) -> u32 {
    let (mut at, mut steps) = (0, 0);
    while at < end {
        at = checked_next(at);
        steps += 1;
    }
    steps
}

pub fn unchecked_total(values: &[i32]) -> i32 {
    values.iter().sum()
}

pub fn unviable_point(x: i32) -> Point {
    Point { x }
}

pub fn skipped_empty() {}

pub const fn skipped_const(n: u32) -> u32 {
    n + 1
}

/// No test runs this function.
pub fn skipped_not_run() -> u32 {
    7
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds() {
        assert_eq!(checked_add(1, 2), 3);
    }

    #[test]
    fn adds_and_more() {
        assert_eq!(checked_add(2, 2), 4);
        assert!(checked_is_even(4));
    }

    #[test]
    fn counts() {
        assert_eq!(checked_count(6), 3);
    }

    #[test]
    fn runs_without_a_check() {
        unchecked_total(&[1, 2]);
        skipped_empty();
        assert_eq!(unviable_point(3).x, 3);
        assert_eq!(skipped_const(1), 2);
    }

    #[test]
    fn always_fails() {
        assert_eq!(checked_add(1, 1), 3);
    }
}
