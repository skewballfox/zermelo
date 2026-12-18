//! The zermelo MIR driver.
//!
//! Cargo runs this program as `RUSTC_WORKSPACE_WRAPPER`. The first argument
//! is the path of rustc. The other arguments are rustc arguments. The driver
//! compiles the crate with the rustc in this binary. After analysis, it
//! writes a `zermelo_mir::CrateFacts` file for the crate.

#![feature(rustc_private)]

extern crate rustc_driver;
extern crate rustc_hir;
extern crate rustc_interface;
extern crate rustc_middle;
extern crate rustc_span;

mod facts;
mod hazards;
mod location;
mod mentions;
mod workspace;

use std::path::PathBuf;
use std::process::ExitCode;

use rustc_driver::Compilation;
use rustc_interface::interface::Compiler;
use rustc_middle::ty::TyCtxt;

use crate::workspace::Workspace;

struct Analyzer {
    out_dir: Option<PathBuf>,
    workspace: Option<Workspace>,
}

impl rustc_driver::Callbacks for Analyzer {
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
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut analyzer = Analyzer {
        out_dir: std::env::var_os(zermelo_mir::env::OUT_DIR).map(PathBuf::from),
        workspace: std::env::var(zermelo_mir::env::WORKSPACE_CRATES)
            .ok()
            .map(|list| Workspace::parse(&list)),
    };
    rustc_driver::catch_with_exit_code(|| rustc_driver::compiler_entrypoint(&args, &mut analyzer))
}
