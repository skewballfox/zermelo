use rustc_attr_ir::{CfgEntry, find_attr};
use rustc_hir::def::{DefKind, Res};
use rustc_hir::{self as hir, HirId, ItemKind, UseKind, UseTree};
use rustc_middle::middle::resolve::Reexport;
use rustc_middle::ty::{TyCtxt, Visibility};
use rustc_span::def_id::{DefId, LocalDefId, LocalModId};
use rustc_span::{Symbol, kw, sym};

use crate::workspace::Workspace;

/// Finds workspace code on the way from a name in a test to its item: a
/// workspace module in the path, or a `use` declaration outside of the test
/// code. A change to such code can make the name refer to another item.
pub struct Routes<'a, 'tcx> {
    tcx: TyCtxt<'tcx>,
    workspace: &'a Workspace,
    test_fn: LocalDefId,
    module: LocalModId,
    imports: Vec<Import>,
    module_is_test_code: bool,
}

/// One `use` declaration in the module of the test.
struct Import {
    id: LocalDefId,
    segments: Vec<Segment>,
    is_private: bool,
}

#[derive(Clone, Copy)]
struct Segment {
    name: Symbol,
    res: Res,
}

impl<'a, 'tcx> Routes<'a, 'tcx> {
    pub fn new(tcx: TyCtxt<'tcx>, workspace: &'a Workspace, test_fn: LocalDefId) -> Self {
        let module = tcx.parent_module_from_def_id(test_fn);
        let imports = tcx
            .hir_module_free_items(module)
            .filter_map(|id| {
                let item = tcx.hir_item(id);
                match item.kind {
                    ItemKind::Use(tree) => Some((item, tree)),
                    _ => None,
                }
            })
            .flat_map(|(item, tree)| {
                let id = item.owner_id.def_id;
                let is_private = tcx.local_visibility(id) == Visibility::Restricted(module);
                leaves(id, &tree)
                    .into_iter()
                    .map(move |(id, segments)| Import {
                        id,
                        segments,
                        is_private,
                    })
            })
            .collect();
        Self {
            tcx,
            workspace,
            test_fn,
            module,
            imports,
            module_is_test_code: is_test_module(tcx, module),
        }
    }

    /// Returns the workspace code that a path goes through, if there is any.
    pub fn of_path<R>(&self, path: &hir::Path<'tcx, R>) -> Option<String> {
        self.of_segments(&segments(path), &mut Vec::new())
    }

    /// Returns the workspace code that a `use` declaration in the test body
    /// goes through, if there is any.
    pub fn of_use(&self, id: LocalDefId, tree: &UseTree<'tcx>) -> Option<String> {
        leaves(id, tree)
            .iter()
            .find_map(|(_, segments)| self.of_segments(segments, &mut Vec::new()))
    }

    /// Returns the workspace code that brings the trait of a method call into
    /// scope, if there is any.
    pub fn of_trait(&self, method_call: HirId, trait_id: DefId) -> Option<String> {
        self.tcx
            .in_scope_traits(method_call)?
            .iter()
            .filter(|candidate| candidate.def_id == trait_id)
            .flat_map(|candidate| candidate.import_ids)
            .find_map(|import| self.of_import(import.to_def_id(), &mut Vec::new()))
    }

    /// Returns the workspace code that a macro call goes through, if there is
    /// any. `path` is the path in the call, for example `crate::check`.
    pub fn of_macro(&self, path: Symbol) -> Option<String> {
        let mut names = path.as_str().split("::");
        let first = names.next()?;
        if names.next().is_some() && matches!(first, "crate" | "self" | "super") {
            return Some(format!("macro path {path}"));
        }
        self.of_name(Symbol::intern(first), &mut Vec::new())
    }

    fn of_segments(&self, segments: &[Segment], visited: &mut Vec<LocalDefId>) -> Option<String> {
        let (_, modules) = segments.split_last()?;
        modules
            .iter()
            .find_map(|segment| match segment.res {
                Res::Def(DefKind::Mod, def_id) if self.is_workspace_crate(def_id) => {
                    Some(format!("module {}", self.describe(def_id)))
                }
                _ => None,
            })
            .or_else(|| self.of_name(segments[0].name, visited))
    }

    /// Checks the `use` declarations that bring `name` into the module of the
    /// test. A name without declarations comes from the prelude.
    fn of_name(&self, name: Symbol, visited: &mut Vec<LocalDefId>) -> Option<String> {
        self.tcx
            .module_children_local(self.module.to_local_def_id())
            .iter()
            .filter(|child| child.ident.name == name)
            .flat_map(|child| &child.reexport_chain)
            .find_map(|step| match *step {
                Reexport::Single(id) | Reexport::Glob(id) => self.of_import(id, visited),
                Reexport::ExternCrate(id) => self.of_extern_crate(id),
                Reexport::MacroUse | Reexport::MacroExport => None,
            })
    }

    fn of_import(&self, import: DefId, visited: &mut Vec<LocalDefId>) -> Option<String> {
        let Some(local) = import.as_local() else {
            return self
                .is_workspace_crate(import)
                .then(|| format!("a `use` in {}", self.describe(self.tcx.parent(import))));
        };
        if self.is_in_test_body(local) {
            // `of_use` checks these declarations.
            return None;
        }
        match self.imports.iter().find(|import| import.id == local) {
            Some(import) if self.module_is_test_code && import.is_private => {
                // In `use log::log;`, the first name can refer to the
                // declaration itself.
                if visited.contains(&local) {
                    return None;
                }
                visited.push(local);
                self.of_segments(&import.segments, visited)
            }
            _ => Some(format!(
                "a `use` in {}",
                self.describe(self.tcx.parent_module_from_def_id(local).to_def_id())
            )),
        }
    }

    /// `extern crate a as b;` gives a new meaning to a name. Without a new
    /// name, and for the crates that the compiler adds, it changes nothing.
    fn of_extern_crate(&self, id: DefId) -> Option<String> {
        let item = self.tcx.hir_expect_item(id.as_local()?);
        match item.kind {
            ItemKind::ExternCrate(Some(original), name) => {
                Some(format!("`extern crate {original} as {name}`"))
            }
            _ => None,
        }
    }

    fn is_in_test_body(&self, def_id: LocalDefId) -> bool {
        let mut current = def_id;
        while let Some(parent) = self.tcx.opt_local_parent(current) {
            if parent == self.test_fn {
                return true;
            }
            current = parent;
        }
        false
    }

    fn is_workspace_crate(&self, def_id: DefId) -> bool {
        def_id.is_local() || self.workspace.contains(self.tcx.crate_name(def_id.krate))
    }

    fn describe(&self, module: DefId) -> String {
        if module.is_crate_root() {
            self.tcx.crate_name(module.krate).to_string()
        } else {
            self.tcx.def_path_str(module)
        }
    }
}

fn segments<R>(path: &hir::Path<'_, R>) -> Vec<Segment> {
    path.segments
        .iter()
        .filter(|segment| segment.ident.name != kw::PathRoot)
        .map(|segment| Segment {
            name: segment.ident.name,
            res: segment.res,
        })
        .collect()
}

/// Splits `use a::{b, c::*};` into `a::b` and `a::c::*`.
fn leaves(id: LocalDefId, tree: &UseTree<'_>) -> Vec<(LocalDefId, Vec<Segment>)> {
    let prefix = segments(tree.prefix);
    match tree.kind {
        UseKind::Single(_) => vec![(id, prefix)],
        UseKind::Glob => {
            // The last segment is a module too, not the imported item.
            let mut path = prefix;
            path.push(Segment {
                name: kw::Underscore,
                res: Res::Err,
            });
            vec![(id, path)]
        }
        UseKind::Nested { items } => items
            .iter()
            .flat_map(|(tree, _, id)| leaves(*id, tree))
            .map(|(id, rest)| (id, prefix.iter().copied().chain(rest).collect()))
            .collect(),
    }
}

/// Returns `true` if all code in `module` is test code: the module or a
/// parent has `#[cfg(test)]`, or the crate is an integration test.
fn is_test_module(tcx: TyCtxt<'_>, module: LocalModId) -> bool {
    // Cargo sets this variable only for integration tests and benchmarks.
    if std::env::var_os("CARGO_TARGET_TMPDIR").is_some() {
        return true;
    }
    let mut current = Some(module.to_local_def_id());
    while let Some(def_id) = current {
        if find_attr!(tcx, def_id, CfgTrace(entries) if entries.iter().any(|(entry, _)| needs_test(entry)))
        {
            return true;
        }
        current = tcx.opt_local_parent(def_id);
    }
    false
}

fn needs_test(entry: &CfgEntry) -> bool {
    match entry {
        CfgEntry::NameValue { name, value, .. } => *name == sym::test && value.is_none(),
        CfgEntry::All(entries, _) => entries.iter().any(needs_test),
        _ => false,
    }
}
