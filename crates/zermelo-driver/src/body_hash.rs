use rustc_data_structures::fingerprint::Fingerprint;
use rustc_data_structures::stable_hash::{StableHash, StableHashCtxt, StableHasher};
use rustc_hir::def::DefKind;
use rustc_middle::mir::visit::{MutVisitor, TyContext};
use rustc_middle::mir::{AggregateKind, Body, Const, ConstOperand, Location, Rvalue};
use rustc_middle::ty::{
    self, GenericArgs, Ty, TyCtxt, TypeFoldable, TypeFolder, TypeSuperFoldable,
};
use rustc_span::def_id::{DefId, LocalDefId};
use zermelo_mir::BodyHash;

use crate::harness::{HarnessAttrs, ShouldPanic};

/// Hashes what a test does: its harness attributes, its MIR, and the MIR of
/// its closures.
///
/// MIR has no local variable names outside of debug data, and each path in
/// it is resolved. The hash leaves out debug data and spans. The identity of
/// the test and of its closures is replaced by a number, so that equal bodies
/// of different tests have equal hashes. Each other item, a nested `fn`
/// included, is hashed by its identity. Thus something that this module does
/// not know makes two hashes different, never equal.
pub fn of_test(tcx: TyCtxt<'_>, test_fn: LocalDefId, attrs: &HarnessAttrs) -> BodyHash {
    let mut canonical = Canonicalizer {
        tcx,
        test_fn,
        bodies: vec![test_fn],
        placeholders: Vec::new(),
    };
    let fingerprint: Fingerprint = tcx.with_stable_hashing_context(|mut hcx| {
        let mut hasher = StableHasher::new();
        hcx.while_hashing_spans(false, |hcx| {
            attrs.ignored.stable_hash(hcx, &mut hasher);
            let (panics, expected) = match attrs.should_panic {
                ShouldPanic::No => (false, None),
                ShouldPanic::AnyMessage => (true, None),
                ShouldPanic::Expected(text) => (true, Some(text)),
            };
            panics.stable_hash(hcx, &mut hasher);
            expected.stable_hash(hcx, &mut hasher);
            let mut next = 0;
            while let Some(&def_id) = canonical.bodies.get(next) {
                let promoted = tcx.promoted_mir(def_id.to_def_id());
                promoted.len().stable_hash(hcx, &mut hasher);
                for body in std::iter::once(tcx.optimized_mir(def_id)).chain(promoted) {
                    hash_body(hcx, &mut hasher, &canonical.rewrite(body));
                }
                next += 1;
            }
            canonical.placeholders.stable_hash(hcx, &mut hasher);
        });
        hasher.finish()
    });
    BodyHash::new(fingerprint.to_hex())
}

fn hash_body<Hcx: StableHashCtxt>(hcx: &mut Hcx, hasher: &mut StableHasher, body: &Body<'_>) {
    body.arg_count.stable_hash(hcx, hasher);
    body.spread_arg.stable_hash(hcx, hasher);
    body.local_decls.len().stable_hash(hcx, hasher);
    for local in &body.local_decls {
        local.mutability.stable_hash(hcx, hasher);
        local.ty.stable_hash(hcx, hasher);
    }
    body.basic_blocks.len().stable_hash(hcx, hasher);
    for block in body.basic_blocks.iter() {
        block.is_cleanup.stable_hash(hcx, hasher);
        block.statements.len().stable_hash(hcx, hasher);
        for statement in &block.statements {
            statement.kind.stable_hash(hcx, hasher);
        }
        block.terminator.kind.stable_hash(hcx, hasher);
    }
}

/// Replaces the identity of the test and of its closures with
/// [`Self::placeholder`]. `placeholders` records which body each placeholder
/// stands for, in visit order, so no information is lost.
struct Canonicalizer<'tcx> {
    tcx: TyCtxt<'tcx>,
    test_fn: LocalDefId,
    /// The test function, then its closures in the order of their first use.
    bodies: Vec<LocalDefId>,
    placeholders: Vec<usize>,
}

impl<'tcx> Canonicalizer<'tcx> {
    fn rewrite(&mut self, body: &Body<'tcx>) -> Body<'tcx> {
        let mut body = body.clone();
        body.var_debug_info.clear();
        body.user_type_annotations = ty::CanonicalUserTypeAnnotations::default();
        self.visit_body(&mut body);
        body
    }

    /// An item that is the same in each crate, and that is neither a closure
    /// nor the owner of a promoted constant in a test.
    fn placeholder(&self) -> DefId {
        self.tcx
            .lang_items()
            .sized_trait()
            .expect("a crate with tests has the `Sized` trait")
    }

    fn canonical_def(&mut self, def_id: DefId) -> DefId {
        let Some(local) = def_id.as_local().filter(|&local| self.is_part(local)) else {
            return def_id;
        };
        let index = self
            .bodies
            .iter()
            .position(|&known| known == local)
            .unwrap_or_else(|| {
                self.bodies.push(local);
                self.bodies.len() - 1
            });
        self.placeholders.push(index);
        self.placeholder()
    }

    fn is_part(&self, def_id: LocalDefId) -> bool {
        def_id == self.test_fn
            || (self.tcx.def_kind(def_id) == DefKind::Closure
                && !self.tcx.is_coroutine(def_id.to_def_id())
                && self.tcx.typeck_root_def_id_local(def_id) == self.test_fn)
    }
}

impl<'tcx> TypeFolder<TyCtxt<'tcx>> for Canonicalizer<'tcx> {
    fn cx(&self) -> TyCtxt<'tcx> {
        self.tcx
    }

    fn fold_ty(&mut self, ty: Ty<'tcx>) -> Ty<'tcx> {
        match ty.kind() {
            ty::Closure(def_id, args) => {
                let def_id = self.canonical_def(def_id);
                let args = args.fold_with(self);
                Ty::new_closure(self.tcx, def_id, args)
            }
            _ => ty.super_fold_with(self),
        }
    }
}

impl<'tcx> MutVisitor<'tcx> for Canonicalizer<'tcx> {
    fn tcx(&self) -> TyCtxt<'tcx> {
        self.tcx
    }

    fn visit_ty(&mut self, ty: &mut Ty<'tcx>, _: TyContext) {
        *ty = ty.fold_with(self);
    }

    fn visit_args(&mut self, args: &mut GenericArgs<'tcx>, _: Location) {
        *args = args.fold_with(self);
    }

    fn visit_ty_const(&mut self, constant: &mut ty::Const<'tcx>, _: Location) {
        *constant = constant.fold_with(self);
    }

    fn visit_const_operand(&mut self, constant: &mut ConstOperand<'tcx>, location: Location) {
        self.super_const_operand(constant, location);
        if let Const::Unevaluated(unevaluated, _) = &mut constant.const_ {
            unevaluated.def = self.canonical_def(unevaluated.def);
        }
    }

    fn visit_rvalue(&mut self, rvalue: &mut Rvalue<'tcx>, location: Location) {
        self.super_rvalue(rvalue, location);
        if let Rvalue::Aggregate(kind, _) = rvalue
            && let AggregateKind::Closure(def_id, _) = &mut **kind
        {
            *def_id = self.canonical_def(*def_id);
        }
    }
}
