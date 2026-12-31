//! Tests that run the same code and detect different mutants.

pub fn total(values: &[i32]) -> i32 {
    values.iter().sum()
}

pub fn double(n: i32) -> i32 {
    n * 2
}

pub fn is_small(n: i32) -> bool {
    n < 10
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn total_checks() {
        assert_eq!(total(&[1, 2]), 3);
    }

    /// Kills no mutant.
    #[test]
    fn total_runs() {
        total(&[1, 2]);
    }

    #[test]
    fn equal_a() {
        assert_eq!(double(2), 4);
    }

    /// Kills the same mutants as `equal_a`.
    #[test]
    fn equal_b() {
        assert_eq!(double(3), 6);
    }

    /// Only this test kills the mutant `true`.
    #[test]
    fn small_high() {
        assert!(!is_small(20));
    }

    /// Has the coverage of `small_high`. Only this test kills the mutant
    /// `false`.
    #[test]
    fn small_low() {
        assert!(is_small(2));
    }
}
