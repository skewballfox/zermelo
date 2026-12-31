use std::collections::HashSet;

use rustc_hir::def::DefKind;
use rustc_middle::ty::TyCtxt;
use rustc_span::Symbol;
use rustc_span::def_id::{DefId, LocalDefId};

/// The crate names of the workspace members, and what their tests can run.
pub struct Workspace {
    crates: HashSet<String>,
    /// `true` if Cargo compiles the current crate for tests that can run a
    /// binary of the workspace.
    pub has_binaries: bool,
}

impl Workspace {
    pub fn parse(list: &str) -> Self {
        let crates = list
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect();
        let has_binaries = std::env::vars_os()
            .any(|(name, _)| name.to_string_lossy().starts_with("CARGO_BIN_EXE_"));
        Self {
            crates,
            has_binaries,
        }
    }

    pub fn contains(&self, crate_name: Symbol) -> bool {
        self.crates.contains(crate_name.as_str())
    }
}

/// Decides which definitions are workspace code for one test.
///
/// A crate name that matches a workspace member counts as workspace code,
/// even if it is a dependency with the same name. This can only hide
/// findings, never make a false one.
pub struct Locality<'a, 'tcx> {
    tcx: TyCtxt<'tcx>,
    workspace: &'a Workspace,
    test_fn: LocalDefId,
}

impl<'a, 'tcx> Locality<'a, 'tcx> {
    pub fn new(tcx: TyCtxt<'tcx>, workspace: &'a Workspace, test_fn: LocalDefId) -> Self {
        Self {
            tcx,
            workspace,
            test_fn,
        }
    }

    /// Returns `true` if `def_id` is workspace code. The test function and
    /// the closures and inline constants in it are test code.
    pub fn is_workspace(&self, def_id: DefId) -> bool {
        if let Some(local) = def_id.as_local() {
            return !self.is_test_code(local);
        }
        self.is_workspace_crate(def_id)
    }

    /// Returns `true` if `def_id` comes from a workspace crate. Unlike
    /// [`Self::is_workspace`], test code counts too. Use this for macros.
    pub fn is_workspace_crate(&self, def_id: DefId) -> bool {
        def_id.is_local() || self.workspace.contains(self.tcx.crate_name(def_id.krate))
    }

    /// Closures, inline constants and anonymous constants in the test body
    /// are test code. Items in the test body (for example a nested `fn`) are
    /// not, because the analysis does not read their bodies.
    fn is_test_code(&self, def_id: LocalDefId) -> bool {
        let mut current = def_id;
        loop {
            if current == self.test_fn {
                return true;
            }
            let body_part = matches!(
                self.tcx.def_kind(current),
                DefKind::Closure | DefKind::AnonConst | DefKind::SyntheticCoroutineBody
            );
            if !body_part {
                return false;
            }
            current = self.tcx.local_parent(current);
        }
    }
}
