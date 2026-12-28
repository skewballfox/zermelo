use rustc_hir::def::{DefKind, Res};
use rustc_hir::intravisit::{self, Visitor};
use rustc_hir::{self as hir, ExprKind, HirId, UnOp};
use rustc_middle::hir::nested_filter;
use rustc_middle::ty::{Ty, TyCtxt, TypeckResults};
use rustc_span::def_id::{DefId, LocalDefId};
use rustc_span::{Span, Symbol, sym};
use zermelo_mir::{ExpectedIdentity, PointerAssertion, PointerKind, TypeName};

use crate::location;
use crate::origins::OriginFinder;
use crate::vacuity::asserted_condition;

/// Finds the pointer comparisons in a test and its closures.
pub fn of_test<'tcx>(
    tcx: TyCtxt<'tcx>,
    test_fn: LocalDefId,
    origins: &mut OriginFinder<'tcx>,
) -> Vec<PointerAssertion> {
    let body = tcx.hir_body_owned_by(test_fn);
    let mut finder = Finder {
        tcx,
        typeck: tcx.typeck(test_fn),
        asserted: Vec::new(),
        found: Vec::new(),
    };
    finder.visit_body(body);
    finder
        .found
        .into_iter()
        .map(|comparison| PointerAssertion {
            location: location::of(tcx, comparison.span.source_callsite()),
            pointer: comparison.pointer,
            expected: comparison.expected,
            pointee: TypeName::new(comparison.pointee.to_string()),
            origins: origins.of(test_fn, comparison.pointer, comparison.pointee),
        })
        .collect()
}

struct Comparison<'tcx> {
    span: Span,
    pointer: PointerKind,
    expected: ExpectedIdentity,
    pointee: Ty<'tcx>,
}

struct Finder<'tcx> {
    tcx: TyCtxt<'tcx>,
    typeck: &'tcx TypeckResults<'tcx>,
    /// The function paths of calls that are the condition of an `assert!`.
    asserted: Vec<(HirId, ExpectedIdentity)>,
    found: Vec<Comparison<'tcx>>,
}

impl<'tcx> Finder<'tcx> {
    /// Remembers `f` in `assert!(f(..))` and `assert!(!f(..))`.
    fn check_assertion(&mut self, expr: &hir::Expr<'tcx>) {
        let is_assert = expr
            .span
            .ctxt()
            .outer_expn_data()
            .macro_def_id
            .is_some_and(|id| self.tcx.is_diagnostic_item(sym::assert_macro, id));
        let Some(condition) = is_assert.then(|| asserted_condition(expr)).flatten() else {
            return;
        };
        let (call, expected) = match condition.kind {
            ExprKind::Unary(UnOp::Not, inner) => (inner, ExpectedIdentity::Different),
            _ => (condition, ExpectedIdentity::Same),
        };
        if let ExprKind::Call(callee, _) = call.kind {
            self.asserted.push((callee.hir_id, expected));
        }
    }

    fn pointer_kind(&self, def_id: DefId) -> Option<PointerKind> {
        if self
            .tcx
            .is_diagnostic_item(Symbol::intern("ptr_eq"), def_id)
        {
            return Some(PointerKind::Reference);
        }
        if self.tcx.def_kind(def_id) != DefKind::AssocFn
            || self.tcx.item_name(def_id).as_str() != "ptr_eq"
        {
            return None;
        }
        let owner = self.tcx.inherent_impl_of_assoc(def_id)?;
        let adt = self
            .tcx
            .type_of(owner)
            .instantiate_identity()
            .skip_normalization()
            .ty_adt_def()?
            .did();
        match self.tcx.get_diagnostic_name(adt)? {
            sym::Arc => Some(PointerKind::Arc),
            sym::Rc => Some(PointerKind::Rc),
            _ => None,
        }
    }
}

impl<'tcx> Visitor<'tcx> for Finder<'tcx> {
    type NestedFilter = nested_filter::OnlyBodies;

    fn maybe_tcx(&mut self) -> Self::MaybeTyCtxt {
        self.tcx
    }

    fn visit_expr(&mut self, expr: &'tcx hir::Expr<'tcx>) {
        self.check_assertion(expr);
        if let ExprKind::Path(ref path) = expr.kind
            && let Res::Def(_, def_id) = self.typeck.qpath_res(path, expr.hir_id)
            && let Some(pointer) = self.pointer_kind(def_id)
        {
            let expected = self
                .asserted
                .iter()
                .find(|(callee, _)| *callee == expr.hir_id)
                .map_or(ExpectedIdentity::NotAsserted, |&(_, expected)| expected);
            self.found.push(Comparison {
                span: expr.span,
                pointer,
                expected,
                pointee: self
                    .tcx
                    .erase_and_anonymize_regions(self.typeck.node_args(expr.hir_id).type_at(0)),
            });
        }
        intravisit::walk_expr(self, expr);
    }
}
