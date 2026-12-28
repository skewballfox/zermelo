use rustc_ast::LitKind;
use rustc_hir::def::{DefKind, Res};
use rustc_hir::{self as hir, BorrowKind, ExprKind, HirId, StmtKind, UnOp};
use rustc_lexer::{FrontmatterAllowed, TokenKind};
use rustc_middle::ty::{self, Ty, TyCtxt, TypeckResults};
use rustc_span::def_id::{DefId, LocalDefId};
use rustc_span::{Span, Symbol, sym};
use zermelo_mir::{Vacuity, VacuousReason};

use crate::harness::{HarnessAttrs, ShouldPanic};

/// Decides whether a test cannot fail and checks nothing.
///
/// The analysis accepts only the forms that it knows. Everything else gives
/// [`Vacuity::NotProven`].
pub fn analyze(tcx: TyCtxt<'_>, test_fn: LocalDefId, attrs: &HarnessAttrs) -> Vacuity {
    prove(tcx, test_fn, attrs).map_or(Vacuity::NotProven, |reason| Vacuity::Vacuous { reason })
}

fn prove(tcx: TyCtxt<'_>, test_fn: LocalDefId, attrs: &HarnessAttrs) -> Option<VacuousReason> {
    let returns_unit = tcx
        .fn_sig(test_fn)
        .instantiate_identity()
        .skip_normalization()
        .skip_binder()
        .output()
        .is_unit();
    let typeck = tcx.typeck(test_fn);
    if attrs.ignored
        || attrs.should_panic != ShouldPanic::No
        || !returns_unit
        || typeck.tainted_by_errors.is_some()
    {
        return None;
    }
    let body = tcx.hir_body_owned_by(test_fn).value;
    let ExprKind::Block(block, None) = body.kind else {
        return None;
    };
    let prover = Prover {
        tcx,
        typeck,
        test_fn,
    };
    let mut assertions = 0;
    for statement in block.stmts {
        match statement.kind {
            StmtKind::Let(binding) if prover.is_plain_binding(binding) => {}
            StmtKind::Item(item) if prover.is_true_const(item.owner_id.def_id) => {}
            StmtKind::Expr(expr) | StmtKind::Semi(expr) if prover.always_holds(expr) => {
                assertions += 1;
            }
            _ => return None,
        }
    }
    if let Some(tail) = block.expr {
        if !prover.always_holds(tail) {
            return None;
        }
        assertions += 1;
    }
    if !source_agrees(tcx, body.span, assertions) {
        return None;
    }
    match (block.stmts, assertions) {
        ([], 0) => Some(VacuousReason::EmptyBody),
        (_, 0) => None,
        _ => Some(VacuousReason::TrivialAssertions),
    }
}

/// Makes sure that the source of the body has no code that is missing from
/// the HIR. An attribute such as `#[cfg(windows)]`, or a macro that expands
/// to nothing on this platform, can hide a real check.
fn source_agrees(tcx: TyCtxt<'_>, body: Span, assertions: usize) -> bool {
    if body.from_expansion() {
        return false;
    }
    let Ok(source) = tcx.sess.source_map().span_to_snippet(body) else {
        return false;
    };
    let mut macro_calls = 0;
    for token in rustc_lexer::tokenize(&source, FrontmatterAllowed::No) {
        match token.kind {
            TokenKind::Pound => return false,
            TokenKind::Bang => macro_calls += 1,
            _ => {}
        }
    }
    macro_calls == assertions
}

#[derive(Clone, Copy)]
enum Assertion {
    Condition,
    Comparison(Comparison),
}

#[derive(Clone, Copy)]
enum Comparison {
    Equal,
    NotEqual,
}

/// A literal whose value the prover can compare.
#[derive(PartialEq, Eq)]
enum Literal {
    Bool(bool),
    Char(char),
    Str(Symbol),
    Int { negative: bool, magnitude: u128 },
}

/// A local variable, and the fields that lead from it to a value.
#[derive(PartialEq, Eq)]
struct Place {
    local: HirId,
    fields: Vec<Symbol>,
}

struct Prover<'tcx> {
    tcx: TyCtxt<'tcx>,
    typeck: &'tcx TypeckResults<'tcx>,
    test_fn: LocalDefId,
}

impl<'tcx> Prover<'tcx> {
    /// Returns `true` for a call of `assert!`, `assert_eq!` or `assert_ne!`
    /// that cannot fail.
    fn always_holds(&self, expr: &hir::Expr<'tcx>) -> bool {
        let expansion = expr.span.ctxt().outer_expn_data();
        let Some(macro_def) = expansion.macro_def_id else {
            return false;
        };
        if expansion.call_site.from_expansion() {
            return false;
        }
        match self.assertion(macro_def) {
            Some(Assertion::Condition) => {
                asserted_condition(expr).is_some_and(|condition| self.is_true(condition))
            }
            Some(Assertion::Comparison(comparison)) => self.comparison_holds(expr, comparison),
            None => false,
        }
    }

    fn assertion(&self, macro_def: DefId) -> Option<Assertion> {
        [
            (sym::assert_macro, Assertion::Condition),
            (
                sym::assert_eq_macro,
                Assertion::Comparison(Comparison::Equal),
            ),
            (
                sym::assert_ne_macro,
                Assertion::Comparison(Comparison::NotEqual),
            ),
        ]
        .into_iter()
        .find_map(|(name, assertion)| {
            self.tcx
                .is_diagnostic_item(name, macro_def)
                .then_some(assertion)
        })
    }

    fn comparison_holds(&self, expr: &hir::Expr<'tcx>, comparison: Comparison) -> bool {
        let Some((left, right)) = compared_operands(expr) else {
            return false;
        };
        let ty = self.typeck.expr_ty(left);
        if ty != self.typeck.expr_ty(right) || !has_builtin_eq(ty) {
            return false;
        }
        let literals = self.literal(left).zip(self.literal(right));
        match comparison {
            Comparison::Equal => {
                literals.is_some_and(|(left, right)| left == right)
                    || self
                        .place(left)
                        .zip(self.place(right))
                        .is_some_and(|(left, right)| left == right)
            }
            Comparison::NotEqual => literals.is_some_and(|(left, right)| left != right),
        }
    }

    fn is_true(&self, expr: &hir::Expr<'tcx>) -> bool {
        if is_literal_true(expr) {
            return true;
        }
        match expr.kind {
            ExprKind::Path(ref path) if !expr.span.from_expansion() => {
                match self.typeck.qpath_res(path, expr.hir_id) {
                    Res::Def(DefKind::Const, def_id) => def_id
                        .as_local()
                        .is_some_and(|def_id| self.is_true_const(def_id)),
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// Returns `true` for `const NAME: bool = true;` in the test body. A
    /// constant outside of the test can change without a change to the test,
    /// so an assertion about it can fail.
    fn is_true_const(&self, def_id: LocalDefId) -> bool {
        matches!(self.tcx.def_kind(def_id), DefKind::Const)
            && self.tcx.local_parent(def_id) == self.test_fn
            && self
                .tcx
                .hir_maybe_body_owned_by(def_id)
                .is_some_and(|body| is_literal_true(body.value))
    }

    /// Returns `true` for a binding that runs no code and that needs nothing
    /// outside of the test to compile.
    fn is_plain_binding(&self, binding: &hir::LetStmt<'tcx>) -> bool {
        let plain_pattern = matches!(
            binding.pat.kind,
            hir::PatKind::Wild | hir::PatKind::Binding(_, _, _, None)
        );
        plain_pattern
            && !binding.span.from_expansion()
            && binding.els.is_none()
            && binding.ty.is_none_or(is_primitive_annotation)
            && binding.init.is_some_and(|init| self.is_plain_value(init))
    }

    fn is_plain_value(&self, expr: &hir::Expr<'tcx>) -> bool {
        if expr.span.from_expansion() || !is_plain_type(self.typeck.expr_ty(expr)) {
            return false;
        }
        match expr.kind {
            ExprKind::Lit(_) => true,
            ExprKind::Unary(UnOp::Neg, operand) => matches!(operand.kind, ExprKind::Lit(_)),
            ExprKind::Path(_) | ExprKind::Field(..) => self.place(expr).is_some(),
            ExprKind::Tup(items) | ExprKind::Array(items) => {
                items.iter().all(|item| self.is_plain_value(item))
            }
            ExprKind::AddrOf(BorrowKind::Ref, _, value) => self.is_plain_value(value),
            _ => false,
        }
    }

    fn place(&self, expr: &hir::Expr<'tcx>) -> Option<Place> {
        if expr.span.from_expansion() {
            return None;
        }
        match expr.kind {
            ExprKind::Path(ref path) => match self.typeck.qpath_res(path, expr.hir_id) {
                Res::Local(local) => Some(Place {
                    local,
                    fields: Vec::new(),
                }),
                _ => None,
            },
            ExprKind::Field(base, field) if is_plain_type(self.typeck.expr_ty(base)) => {
                let mut place = self.place(base)?;
                place.fields.push(field.name);
                Some(place)
            }
            _ => None,
        }
    }

    fn literal(&self, expr: &hir::Expr<'tcx>) -> Option<Literal> {
        if expr.span.from_expansion() {
            return None;
        }
        let (negative, literal) = match expr.kind {
            ExprKind::Unary(UnOp::Neg, operand) if !operand.span.from_expansion() => {
                match operand.kind {
                    ExprKind::Lit(literal) => (true, literal),
                    _ => return None,
                }
            }
            ExprKind::Lit(literal) => (false, literal),
            _ => return None,
        };
        match literal.node {
            LitKind::Bool(value) => Some(Literal::Bool(value)),
            LitKind::Char(value) => Some(Literal::Char(value)),
            LitKind::Str(value, _) => Some(Literal::Str(value)),
            LitKind::Byte(value) => Some(Literal::Int {
                negative: false,
                magnitude: value.into(),
            }),
            LitKind::Int(value, _) => {
                let magnitude = value.get();
                // A literal that is too large for its type wraps around.
                let max = match self.typeck.expr_ty(expr).kind() {
                    ty::Int(_) => self.int_size(expr).signed_int_max().cast_unsigned(),
                    ty::Uint(_) => self.int_size(expr).unsigned_int_max(),
                    _ => return None,
                };
                (magnitude <= max).then_some(Literal::Int {
                    negative: negative && magnitude != 0,
                    magnitude,
                })
            }
            _ => None,
        }
    }

    fn int_size(&self, expr: &hir::Expr<'tcx>) -> rustc_abi::Size {
        self.typeck.expr_ty(expr).primitive_size(self.tcx)
    }
}

fn is_literal_true(expr: &hir::Expr<'_>) -> bool {
    !expr.span.from_expansion()
        && matches!(expr.kind, ExprKind::Lit(literal) if literal.node == LitKind::Bool(true))
}

/// Returns `condition` from the expansion of `assert!(condition)`, which is
/// `if !condition { panic }`.
pub fn asserted_condition<'tcx>(expr: &hir::Expr<'tcx>) -> Option<&'tcx hir::Expr<'tcx>> {
    let ExprKind::If(negated, _, None) = expr.kind else {
        return None;
    };
    match negated.peel_drop_temps().kind {
        ExprKind::Unary(UnOp::Not, condition) => Some(condition),
        _ => None,
    }
}

/// Returns `left` and `right` from the expansion of
/// `assert_eq!(left, right)`, which is `{ match (&left, &right) { .. } }`.
fn compared_operands<'tcx>(
    expr: &hir::Expr<'tcx>,
) -> Option<(&'tcx hir::Expr<'tcx>, &'tcx hir::Expr<'tcx>)> {
    let mut kind = expr.kind;
    while let ExprKind::Block(block, None) = kind {
        kind = match (block.stmts, block.expr) {
            ([], Some(inner)) => inner.kind,
            _ => return None,
        };
    }
    let ExprKind::Match(scrutinee, _, _) = kind else {
        return None;
    };
    let ExprKind::Tup([left, right]) = scrutinee.kind else {
        return None;
    };
    match (left.kind, right.kind) {
        (
            ExprKind::AddrOf(BorrowKind::Ref, _, left),
            ExprKind::AddrOf(BorrowKind::Ref, _, right),
        ) => Some((left, right)),
        _ => None,
    }
}

/// Returns `true` if the language or `core` defines `==` for all parts of
/// `ty`, and `x == x` is always true. An `Eq` impl of another type can be
/// wrong, so an assertion that uses it can fail.
fn has_builtin_eq(ty: Ty<'_>) -> bool {
    match ty.kind() {
        ty::Bool | ty::Char | ty::Int(_) | ty::Uint(_) | ty::Str => true,
        ty::Ref(_, inner, _) | ty::Array(inner, _) | ty::Slice(inner) => has_builtin_eq(inner),
        ty::Tuple(items) => items.iter().all(has_builtin_eq),
        _ => false,
    }
}

/// Returns `true` if values of `ty` have no code of their own, such as a
/// `Drop` or `Deref` impl.
fn is_plain_type(ty: Ty<'_>) -> bool {
    match ty.kind() {
        ty::Bool | ty::Char | ty::Int(_) | ty::Uint(_) | ty::Float(_) | ty::Str => true,
        ty::Ref(_, inner, _) | ty::Array(inner, _) | ty::Slice(inner) => is_plain_type(inner),
        ty::Tuple(items) => items.iter().all(is_plain_type),
        _ => false,
    }
}

/// Returns `true` if a type annotation names only primitive types. A
/// binding such as `let _: &dyn Trait = &value;` is a compile-time check.
fn is_primitive_annotation(ty: &hir::Ty<'_>) -> bool {
    match ty.kind {
        hir::TyKind::Path(hir::QPath::Resolved(None, path)) => {
            matches!(path.res, Res::PrimTy(_))
        }
        hir::TyKind::Ref(_, inner, _) | hir::TyKind::Slice(inner) => is_primitive_annotation(inner),
        hir::TyKind::Tup(items) => items.iter().all(is_primitive_annotation),
        _ => false,
    }
}
