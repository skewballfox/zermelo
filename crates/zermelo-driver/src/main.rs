//! The zermelo MIR driver.
//!
//! Cargo runs this program as `RUSTC_WORKSPACE_WRAPPER` for workspace crates.
//! The first argument is the path of rustc. The other arguments are rustc
//! arguments. The driver compiles the crate with the rustc in this binary.
//! After analysis, it writes a `zermelo_mir::CrateFacts` file for the crate.
//!
//! In the analysis build, this program is also `RUSTC` and the
//! `RUSTC_WRAPPER`. See `stable_rustc`.

#![feature(rustc_private)]

extern crate rustc_abi;
extern crate rustc_ast;
extern crate rustc_attr_ir;
extern crate rustc_data_structures;
extern crate rustc_driver;
extern crate rustc_feature;
extern crate rustc_hir;
extern crate rustc_interface;
extern crate rustc_lexer;
extern crate rustc_middle;
extern crate rustc_span;

mod body_hash;
mod call_graph;
mod facts;
mod function_facts;
mod harness;
mod hazards;
mod location;
mod mentions;
mod origins;
mod pointer_assertions;
mod routes;
mod stable_rustc;
mod vacuity;
mod workspace;

use std::path::PathBuf;
use std::process::ExitCode;

use rustc_driver::Compilation;
use rustc_feature::UnstableFeatures;
use rustc_interface::interface::{Compiler, Config};
use rustc_middle::ty::TyCtxt;

use crate::workspace::Workspace;

struct Analyzer {
    out_dir: Option<PathBuf>,
    workspace: Option<Workspace>,
}

impl rustc_driver::Callbacks for Analyzer {
    /// Rejects unstable features, also when a build script of a workspace
    /// crate removed `RUSTC_BOOTSTRAP`. See `stable_rustc`.
    fn config(&mut self, config: &mut Config) {
        if self.out_dir.is_some() {
            config.opts.unstable_features = UnstableFeatures::Disallow;
            // `cargo check` keeps no function bodies in the metadata. The
            // tests of other workspace crates need them for `origins`.
            config.opts.unstable_opts.always_encode_mir = true;
        }
    }

    fn after_analysis(&mut self, _compiler: &Compiler, tcx: TyCtxt<'_>) -> Compilation {
        if let Some(out_dir) = &self.out_dir
            && let Some(facts) = facts::collect(tcx, self.workspace.as_ref())
            && let Err(err) = facts::write(out_dir, tcx, &facts)
        {
            tcx.dcx()
                .fatal(format!("zermelo-driver: cannot write facts: {err}"));
        }
        Compilation::Continue
    }
}

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().collect();
    let program = args.remove(0);
    if args == [zermelo_mir::SCHEMA_ARG] {
        println!("{}", zermelo_mir::SCHEMA);
        return ExitCode::SUCCESS;
    }
    let out_dir = std::env::var_os(zermelo_mir::env::OUT_DIR).map(PathBuf::from);
    if out_dir.is_some() {
        let Ok(rustc) = std::env::var(zermelo_mir::env::RUSTC) else {
            eprintln!("zermelo-driver: {} is not set", zermelo_mir::env::RUSTC);
            return ExitCode::FAILURE;
        };
        // This program is `RUSTC` and both wrappers. Thus Cargo runs
        // `<driver> <driver> <driver> ..` for workspace crates, and
        // `<driver> <driver> ..` for all other crates. Build scripts can
        // also run `<driver> ..`.
        let names = args.iter().take_while(|arg| **arg == program).count();
        args.drain(..names);
        if names < 2 || stable_rustc::is_version_query(&args) {
            return stable_rustc::run(&rustc, &args);
        }
        args.insert(0, rustc);
    }
    let mut analyzer = Analyzer {
        out_dir,
        workspace: std::env::var(zermelo_mir::env::WORKSPACE_CRATES)
            .ok()
            .map(|list| Workspace::parse(&list)),
    };
    rustc_driver::catch_with_exit_code(|| rustc_driver::compiler_entrypoint(&args, &mut analyzer))
}
