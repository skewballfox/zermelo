//! Compiles a file that needs a nightly feature, without `RUSTC_BOOTSTRAP`.
//! The build scripts of `proc-macro2`, `anyhow` and `thiserror` do the same.
//! Also reads the version of rustc, as `version_check` and `rustc_version` do.

use std::path::Path;
use std::process::{Command, Stdio};
use std::{env, fs};

fn main() {
    println!("cargo::rustc-check-cfg=cfg(nightly)");
    let out_dir = env::var("OUT_DIR").unwrap();
    let file = Path::new(&out_dir).join("nightly.rs");
    fs::write(&file, "#![feature(rustc_private)]").unwrap();

    let program = ["RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "RUSTC"]
        .into_iter()
        .filter_map(env::var_os)
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>();
    let status = Command::new(&program[0])
        .args(&program[1..])
        .env_remove("RUSTC_BOOTSTRAP")
        .stderr(Stdio::null())
        .args(["--crate-type=lib", "--emit=metadata", "--out-dir", &out_dir])
        .arg(&file)
        .status()
        .unwrap();
    let versions = [&program[program.len() - 1..], &program[..]].map(|command| {
        let output = Command::new(&command[0])
            .args(&command[1..])
            .args(["--verbose", "--version"])
            .output()
            .unwrap();
        String::from_utf8(output.stdout).unwrap()
    });
    assert!(versions.iter().all(|version| version.contains("release: 1.")));
    if status.success() || versions.iter().any(|version| version.contains("nightly")) {
        println!("cargo::rustc-cfg=nightly");
    }
}
