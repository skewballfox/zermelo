//! One file that the tests check, one that they only run, and one without
//! mutants.

pub mod checked;
pub mod constant;
pub mod unchecked;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doubles() {
        assert_eq!(checked::double(2), 4);
    }

    #[test]
    fn runs() {
        unchecked::triple(2);
        constant::next(1);
    }
}
