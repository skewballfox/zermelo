//! A dependency that runs binaries, as `assert_cmd` does.

use std::process::Command;

/// Runs a program and returns its output.
#[must_use]
pub fn output(program: &str) -> Vec<u8> {
    Command::new(program).output().unwrap().stdout
}

/// Returns the path of the binary `programs`.
#[macro_export]
macro_rules! program {
    () => {
        env!("CARGO_BIN_EXE_programs")
    };
}
