//! A library that does not compile as a unit test.

#[cfg(test)]
compile_error!("the unit tests of this crate do not compile");

pub fn add_three(a: u32) -> u32 {
    adder::add(a, 3)
}
