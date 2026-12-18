//! A small library with a test suite that contains redundant tests.

/// Adds two numbers.
#[must_use]
pub fn add(a: i32, b: i32) -> i32 {
    a + b
}

/// Limits a value to the range 0..=100.
#[must_use]
pub fn clamp_percent(x: i32) -> i32 {
    if x < 0 {
        0
    } else if x > 100 {
        100
    } else {
        x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_works() {
        assert_eq!(add(2, 3), 5);
    }

    #[test]
    fn add_again() {
        assert_eq!(add(1, 1), 2);
    }

    #[test]
    fn clamp_all_branches() {
        assert_eq!(clamp_percent(-5), 0);
        assert_eq!(clamp_percent(500), 100);
        assert_eq!(clamp_percent(50), 50);
    }

    #[test]
    fn clamp_low() {
        assert_eq!(clamp_percent(-1), 0);
    }

    #[test]
    fn string_trim() {
        assert_eq!("  a ".trim(), "a");
    }

    #[test]
    #[ignore = "shows that ignored tests are skipped"]
    fn ignored() {
        assert_eq!(add(0, 0), 0);
    }
}
