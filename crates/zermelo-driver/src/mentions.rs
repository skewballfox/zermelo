use std::collections::HashSet;

use rustc_hir as hir;
use rustc_hir::def::Res;
use rustc_hir::intravisit::{self, Visitor};
use rustc_middle::hir::nested_filter;
use rustc_middle::ty::{self, GenericArgKind, Ty, TyCtxt, TypeckResults};
use rustc_span::def_id::{DefId, LocalDefId};
use rustc_span::hygiene::{ExpnKind, MacroKind};
use rustc_span::{Span, SyntaxContext, sym};
use zermelo_mir::Verdict;

use crate::location;
use crate::routes::Routes;
use crate::workspace::{Locality, Workspace};

/// Runs the mention analysis on one test function.
pub fn analyze(tcx: TyCtxt<'_>, workspace: &Workspace, test_fn: LocalDefId) -> Verdict {
    let typeck = tcx.typeck(test_fn);
    if typeck.tainted_by_errors.is_some() {
        return Verdict::Unknown {
            reason: "the test has type errors".to_owned(),
        };
    }
    let mut finder = MentionFinder {
        tcx,
        workspace,
        locality: Locality::new(tcx, workspace, test_fn),
        routes: Routes::new(tcx, workspace, test_fn),
        typeck,
        seen_contexts: HashSet::new(),
        result: None,
    };
    let body = tcx.hir_body_owned_by(test_fn);
    finder.visit_body(body);
    finder.result.unwrap_or(Verdict::NoWorkspaceMentions)
}

struct MentionFinder<'a, 'tcx> {
    tcx: TyCtxt<'tcx>,
    workspace: &'a Workspace,
    locality: Locality<'a, 'tcx>,
    routes: Routes<'a, 'tcx>,
    typeck: &'tcx TypeckResults<'tcx>,
    seen_contexts: HashSet<SyntaxContext>,
    result: Option<Verdict>,
}

impl<'tcx> MentionFinder<'_, 'tcx> {
    fn done(&self) -> bool {
        self.result.is_some()
    }

    fn mention(&mut self, what: impl FnOnce() -> String, span: Span) {
        if self.result.is_none() {
            self.result = Some(Verdict::MentionsWorkspace {
                what: what(),
                location: location::of(self.tcx, span),
            });
        }
    }

    fn unknown(&mut self, reason: String) {
        if self.result.is_none() {
            self.result = Some(Verdict::Unknown { reason });
        }
    }

    fn check_route(&mut self, route: Option<String>, span: Span) {
        if let Some(route) = route {
            self.mention(|| format!("{route}, on the way to another item"), span);
        }
    }

    fn check_def(&mut self, def_id: DefId, span: Span) {
        if self.locality.is_workspace(def_id) {
            let tcx = self.tcx;
            self.mention(
                || format!("{} {}", tcx.def_descr(def_id), tcx.def_path_str(def_id)),
                span,
            );
        } else if !def_id.is_local() {
            self.check_process(def_id);
        }
    }

    /// A test can run a binary of the workspace without a mention of its code.
    fn check_process(&mut self, def_id: DefId) {
        let crate_name = self.tcx.crate_name(def_id.krate);
        let is_command = crate_name == sym::std
            && self
                .tcx
                .opt_item_name(def_id)
                .is_some_and(|name| name.as_str() == "Command");
        if is_command {
            self.unknown(
                "the test uses `std::process::Command`, which can run a workspace binary"
                    .to_owned(),
            );
        } else if self.workspace.has_binaries
            && ![sym::std, sym::core, sym::alloc].contains(&crate_name)
        {
            self.unknown(format!(
                "the test uses the crate `{crate_name}`, which can run a workspace binary"
            ));
        }
    }

    fn check_res(&mut self, res: Res, span: Span) {
        match res {
            Res::Def(_, def_id)
            | Res::SelfTyAlias {
                alias_to: def_id, ..
            }
            | Res::SelfCtor(def_id) => {
                self.check_def(def_id, span);
            }
            _ => {}
        }
    }

    fn check_ty(&mut self, ty: Ty<'tcx>, span: Span) {
        for arg in ty.walk() {
            if self.done() {
                return;
            }
            match arg.kind() {
                GenericArgKind::Type(inner) => match inner.kind() {
                    ty::Adt(adt, _) => self.check_def(adt.did(), span),
                    ty::FnDef(def_id, _)
                    | ty::Closure(def_id, _)
                    | ty::Coroutine(def_id, _)
                    | ty::CoroutineClosure(def_id, _)
                    | ty::Foreign(def_id) => self.check_def(def_id, span),
                    ty::Alias(_, alias) => self.check_def(alias_ty_def_id(alias.kind), span),
                    ty::Dynamic(predicates, ..) => {
                        for predicate in predicates {
                            let def_id = match predicate.skip_binder() {
                                ty::ExistentialPredicate::Trait(t) => t.def_id,
                                ty::ExistentialPredicate::Projection(p) => p.def_id,
                                ty::ExistentialPredicate::AutoTrait(def_id) => def_id,
                            };
                            self.check_def(def_id, span);
                        }
                    }
                    _ => {}
                },
                GenericArgKind::Const(constant) => {
                    if let ty::ConstKind::Alias(_, alias) = constant.kind() {
                        self.check_def(alias_const_def_id(alias.kind), span);
                    }
                }
                GenericArgKind::Lifetime(_) => {}
            }
        }
    }

    /// Returns why the verdict is unknown, if a built-in macro gives the test
    /// the content or the path of a file.
    fn file_macro(&self, macro_def: DefId, call_site: Span) -> Option<String> {
        if ![sym::std, sym::core].contains(&self.tcx.crate_name(macro_def.krate)) {
            return None;
        }
        let name = self.tcx.item_name(macro_def);
        if [sym::include, sym::include_str, sym::include_bytes].contains(&name) {
            Some(format!(
                "the test uses `{name}!`, which can copy workspace files into it"
            ))
        } else if [sym::env, sym::option_env].contains(&name) {
            Some(format!(
                "the test uses `{name}!`, which can name a workspace file or binary"
            ))
        } else if name == sym::concat {
            // The compiler expands the arguments of `concat!` without a trace.
            let source = self.tcx.sess.source_map().span_to_snippet(call_site);
            source
                .map_or(true, |source| {
                    ["env!", "include"].iter().any(|word| source.contains(word))
                })
                .then(|| "the test uses `concat!` with the name or content of a file".to_owned())
        } else {
            None
        }
    }

    fn check_args(&mut self, hir_id: hir::HirId, span: Span) {
        for arg in self.typeck.node_args(hir_id) {
            if let GenericArgKind::Type(ty) = arg.kind() {
                self.check_ty(ty, span);
            }
        }
    }

    /// Checks the macros that made `span`. A workspace macro is a mention.
    /// `include!`, `env!` and their siblings make the verdict unknown,
    /// because they can copy workspace files into the test, or name them.
    fn check_span(&mut self, span: Span) {
        if !self.seen_contexts.insert(span.ctxt()) {
            return;
        }
        for expansion in span.macro_backtrace() {
            if let Some(reason) = expansion
                .macro_def_id
                .and_then(|macro_def| self.file_macro(macro_def, expansion.call_site))
            {
                self.unknown(reason);
                return;
            }
            if let ExpnKind::Macro(MacroKind::Bang, path) = expansion.kind {
                self.check_route(self.routes.of_macro(path), expansion.call_site);
            }
            if let Some(macro_def) = expansion.macro_def_id
                && self.locality.is_workspace_crate(macro_def)
            {
                let tcx = self.tcx;
                self.mention(
                    || format!("macro {}", tcx.def_path_str(macro_def)),
                    expansion.call_site,
                );
                return;
            }
        }
    }
}

fn alias_ty_def_id(kind: ty::AliasTyKind) -> DefId {
    match kind {
        ty::AliasTyKind::Projection { def_id }
        | ty::AliasTyKind::Inherent { def_id }
        | ty::AliasTyKind::Opaque { def_id }
        | ty::AliasTyKind::Free { def_id } => def_id,
    }
}

fn alias_const_def_id(kind: ty::AliasConstKind) -> DefId {
    match kind {
        ty::AliasConstKind::Projection { def_id }
        | ty::AliasConstKind::InherentSelf { def_id }
        | ty::AliasConstKind::InherentImpl { def_id }
        | ty::AliasConstKind::Free { def_id }
        | ty::AliasConstKind::Anon { def_id } => def_id,
    }
}

impl<'tcx> Visitor<'tcx> for MentionFinder<'_, 'tcx> {
    type NestedFilter = nested_filter::OnlyBodies;

    fn maybe_tcx(&mut self) -> Self::MaybeTyCtxt {
        self.tcx
    }

    /// Anonymous constants, such as array lengths, have their own type-check
    /// results. Use them while the visitor is in such a body.
    fn visit_nested_body(&mut self, id: hir::BodyId) {
        let owner = self.tcx.hir_body_owner_def_id(id);
        let outer = self.typeck;
        if self.tcx.typeck_root_def_id_local(owner) == owner {
            self.typeck = self.tcx.typeck(owner);
        }
        self.visit_body(self.tcx.hir_body(id));
        self.typeck = outer;
    }

    fn visit_expr(&mut self, expr: &'tcx hir::Expr<'tcx>) {
        if self.done() {
            return;
        }
        self.check_span(expr.span);
        if let Some(ty) = self.typeck.node_type_opt(expr.hir_id) {
            self.check_ty(ty, expr.span);
        }
        for adjustment in self.typeck.expr_adjustments(expr) {
            self.check_ty(adjustment.target, expr.span);
        }
        if let Some(def_id) = self.typeck.type_dependent_def_id(expr.hir_id) {
            self.check_def(def_id, expr.span);
            if let Some(trait_id) = self.tcx.trait_of_assoc(def_id) {
                self.check_route(self.routes.of_trait(expr.hir_id, trait_id), expr.span);
            }
        }
        if let hir::ExprKind::Path(qpath) = &expr.kind {
            let res = self.typeck.qpath_res(qpath, expr.hir_id);
            self.check_res(res, expr.span);
        }
        self.check_args(expr.hir_id, expr.span);
        intravisit::walk_expr(self, expr);
    }

    fn visit_pat(&mut self, pat: &'tcx hir::Pat<'tcx>) {
        if self.done() {
            return;
        }
        self.check_span(pat.span);
        if let Some(ty) = self.typeck.node_type_opt(pat.hir_id) {
            self.check_ty(ty, pat.span);
        }
        intravisit::walk_pat(self, pat);
    }

    fn visit_path(&mut self, path: &hir::Path<'tcx>, _id: hir::HirId) {
        if self.done() {
            return;
        }
        self.check_span(path.span);
        self.check_res(path.res, path.span);
        self.check_route(self.routes.of_path(path), path.span);
        intravisit::walk_path(self, path);
    }

    fn visit_stmt(&mut self, stmt: &'tcx hir::Stmt<'tcx>) {
        if self.done() {
            return;
        }
        self.check_span(stmt.span);
        if let hir::StmtKind::Item(id) = stmt.kind
            && let hir::ItemKind::Use(tree) = self.tcx.hir_item(id).kind
        {
            self.check_route(self.routes.of_use(id.owner_id.def_id, &tree), stmt.span);
        }
        intravisit::walk_stmt(self, stmt);
    }
}
