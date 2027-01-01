//! Tests that run the binary of the package, and one that does not.

use std::path::Path;
use std::process::Command;

#[test]
fn unknown_command() {
    let output = Command::new(env!("CARGO_BIN_EXE_programs")).output().unwrap();
    assert_eq!(output.stdout, b"hello\n");
}

#[test]
fn unknown_env() {
    assert!(Path::new(env!("CARGO_BIN_EXE_programs")).is_file());
}

#[test]
fn unknown_env_by_path() {
    assert!(Path::new(std::env!("CARGO_BIN_EXE_programs")).is_file());
}

#[test]
fn unknown_env_in_concat() {
    assert!(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src/main.rs")).is_file());
}

#[test]
fn unknown_env_in_macro_of_dependency() {
    assert!(Path::new(runner::program!()).is_file());
}

#[test]
fn unknown_dependency() {
    let path = std::env::var("PATH").unwrap_or_default();
    assert!(!runner::output(if path.is_empty() { "echo" } else { "ls" }).is_empty());
}

#[test]
fn none_concat() {
    assert_eq!(concat!("a", "b").len(), 2);
}

#[test]
fn none_std_only() {
    assert_eq!("a b".split(' ').count(), 2);
}
