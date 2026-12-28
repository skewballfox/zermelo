use rustc_attr_ir::LangItem;
use rustc_hir::def::DefKind;
use rustc_middle::mir::visit::{TyContext, Visitor};
use rustc_middle::mir::{
    AggregateKind, BasicBlock, Body, CastKind, ConstOperand, Location, Operand, Rvalue, Terminator,
    TerminatorKind,
};
use rustc_middle::ty::{
    self, EarlyBinder, Instance, InstanceKind, Ty, TyCtxt, TypeFoldable, TypingEnv,
};
use rustc_span::def_id::DefId;
use rustc_span::{Span, sym};
use zermelo_mir::{Runs, SiteKind, UnknownOrigins};

use crate::call_graph::{Edge, Graph};
use crate::location;

/// What one function does. The facts do not depend on the type that a test
/// compares, so all tests share them.
#[derive(Default)]
pub struct FunctionFacts<'tcx> {
    pub sites: Vec<Site<'tcx>>,
    pub calls: Vec<Call<'tcx>>,
    pub statics: Vec<StaticUse<'tcx>>,
    /// The first operation that the analysis cannot follow.
    pub unknown: Option<UnknownOrigins>,
}

pub struct Site<'tcx> {
    pub kind: SiteKind,
    /// The type that the site makes. For shared pointers, the pointee. For a
    /// constant, the type that can hold the value.
    pub ty: Ty<'tcx>,
    pub span: Span,
    pub runs: Runs,
}

pub struct Call<'tcx> {
    pub callee: Instance<'tcx>,
    pub inputs: Vec<Ty<'tcx>>,
    pub span: Span,
    pub runs: Runs,
}

pub struct StaticUse<'tcx> {
    pub def_id: DefId,
    pub ty: Ty<'tcx>,
    pub span: Span,
}

/// Reads the body of `instance`. Returns `None` if there is no body.
pub fn read<'tcx>(tcx: TyCtxt<'tcx>, instance: Instance<'tcx>) -> Option<FunctionFacts<'tcx>> {
    match instance.def {
        InstanceKind::Item(def_id) => {
            if tcx.is_coroutine(def_id) {
                return Some(FunctionFacts {
                    unknown: Some(UnknownOrigins::AsyncCode {
                        location: location::of(tcx, tcx.def_span(def_id)),
                    }),
                    ..FunctionFacts::default()
                });
            }
            if let Some(local) = def_id.as_local()
                && matches!(
                    tcx.def_kind(def_id),
                    DefKind::Fn | DefKind::AssocFn | DefKind::Closure
                )
                && tcx.hir_maybe_body_owned_by(local).is_some()
            {
                // The compiler already made this body for its own checks.
                let body = tcx.mir_drops_elaborated_and_const_checked(local);
                if !body.is_stolen() {
                    return Some(Reader::read(tcx, instance, &body.borrow()));
                }
            }
            tcx.is_mir_available(def_id)
                .then(|| Reader::read(tcx, instance, tcx.instance_mir(instance.def)))
        }
        InstanceKind::Shim(_) => Some(Reader::read(tcx, instance, tcx.instance_mir(instance.def))),
        InstanceKind::Intrinsic(_) | InstanceKind::LlvmIntrinsic(_) | InstanceKind::Virtual(..) => {
            None
        }
    }
}

struct Reader<'a, 'tcx> {
    tcx: TyCtxt<'tcx>,
    instance: Instance<'tcx>,
    body: &'a Body<'tcx>,
    block_runs: Vec<Runs>,
    facts: FunctionFacts<'tcx>,
}

impl<'a, 'tcx> Reader<'a, 'tcx> {
    fn read(
        tcx: TyCtxt<'tcx>,
        instance: Instance<'tcx>,
        body: &'a Body<'tcx>,
    ) -> FunctionFacts<'tcx> {
        let mut reader = Self {
            tcx,
            instance,
            body,
            block_runs: block_runs(body),
            facts: FunctionFacts::default(),
        };
        for (block, data) in body.basic_blocks.iter_enumerated() {
            // Cleanup blocks run only after a panic. No assertion runs after
            // a panic, because the analysis rejects code that catches one.
            if !data.is_cleanup {
                reader.visit_basic_block_data(block, data);
            }
        }
        reader.facts
    }

    fn mono<T: TypeFoldable<TyCtxt<'tcx>>>(&self, value: T) -> T {
        self.instance.instantiate_mir_and_normalize_erasing_regions(
            self.tcx,
            TypingEnv::fully_monomorphized(),
            EarlyBinder::bind(self.tcx, value),
        )
    }

    fn runs(&self, block: BasicBlock) -> Runs {
        self.block_runs[block.as_usize()]
    }

    fn unknown(
        &mut self,
        reason: impl FnOnce(zermelo_mir::Location) -> UnknownOrigins,
        span: Span,
    ) {
        if self.facts.unknown.is_none() {
            self.facts.unknown = Some(reason(location::of(self.tcx, span.source_callsite())));
        }
    }

    fn site(&mut self, kind: SiteKind, ty: Ty<'tcx>, span: Span, runs: Runs) {
        self.facts.sites.push(Site {
            kind,
            ty,
            span,
            runs,
        });
    }

    fn call(&mut self, func: Ty<'tcx>, span: Span, runs: Runs) {
        let func = self.mono(func);
        let ty::FnDef(def_id, args) = func.kind() else {
            self.unknown(
                |location| UnknownOrigins::FunctionPointer { location },
                span,
            );
            return;
        };
        let signature = self.tcx.normalize_erasing_late_bound_regions(
            TypingEnv::fully_monomorphized(),
            func.fn_sig(self.tcx),
        );
        if signature.output().is_never() {
            // No assertion runs after this call.
            return;
        }
        if let DefKind::Ctor(..) = self.tcx.def_kind(def_id) {
            self.site(SiteKind::Construct, signature.output(), span, runs);
            return;
        }
        let args = self.tcx.instantiate_bound_regions_with_erased(args);
        let Ok(Some(callee)) =
            Instance::try_resolve(self.tcx, TypingEnv::fully_monomorphized(), def_id, args)
        else {
            self.unknown(|location| UnknownOrigins::UnresolvedCall { location }, span);
            return;
        };
        match callee.def {
            InstanceKind::Virtual(..) => {
                self.unknown(|location| UnknownOrigins::DynamicCall { location }, span);
                return;
            }
            InstanceKind::Intrinsic(id) | InstanceKind::LlvmIntrinsic(id) => {
                self.intrinsic(id, callee, signature.output(), span, runs);
                return;
            }
            InstanceKind::Item(_) | InstanceKind::Shim(_) => {}
        }
        if self
            .tcx
            .trait_of_assoc(def_id)
            .is_some_and(|id| self.tcx.is_lang_item(id, LangItem::Clone))
            && let Some(cloned) = args.types().next()
        {
            self.site(SiteKind::CloneValue, cloned, span, runs);
        }
        self.shared_pointer(callee, signature.output(), span, runs);
        self.facts.calls.push(Call {
            callee,
            inputs: signature.inputs().to_vec(),
            span,
            runs,
        });
    }

    fn intrinsic(
        &mut self,
        def_id: DefId,
        callee: Instance<'tcx>,
        output: Ty<'tcx>,
        span: Span,
        runs: Runs,
    ) {
        match self.tcx.item_name(def_id) {
            sym::catch_unwind => {
                self.unknown(|location| UnknownOrigins::CaughtPanic { location }, span);
            }
            sym::transmute => self.site(SiteKind::Construct, output, span, runs),
            _ => {
                // An intrinsic such as `const_eval_select` calls a function
                // that it gets as a type.
                for ty in callee.args.types() {
                    match ty.kind() {
                        ty::FnDef(..) => self.call(ty, span, runs),
                        ty::Closure(..) | ty::FnPtr(..) | ty::Dynamic(..) => {
                            self.unknown(
                                |location| UnknownOrigins::UnresolvedCall { location },
                                span,
                            );
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    /// Records calls into the modules of `Arc` and `Rc` that make or clone a
    /// shared pointer. Calls inside of these modules do not count: they are
    /// steps of the outer call.
    fn shared_pointer(&mut self, callee: Instance<'tcx>, output: Ty<'tcx>, span: Span, runs: Runs) {
        let callee_id = callee.def_id();
        if !self.is_shared_pointer_code(callee_id)
            || self.is_shared_pointer_code(self.instance.def_id())
        {
            return;
        }
        let name = self.tcx.opt_item_name(callee_id);
        let name = name.as_ref().map_or("", |name| name.as_str());
        let output = if name == "make_mut" {
            callee
                .args
                .types()
                .next()
                .map(|ty| (ty, SiteKind::Allocate))
        } else {
            let kind = if name == "clone" {
                SiteKind::CloneShared
            } else {
                SiteKind::Allocate
            };
            let same_object = matches!(
                name,
                "from_raw"
                    | "from_raw_in"
                    | "upgrade"
                    | "downgrade"
                    | "downcast"
                    | "downcast_unchecked"
                    | "assume_init"
                    | "into_arc"
                    | "into_rc"
                    | "try_unwrap"
            );
            (!same_object)
                .then(|| self.shared_pointee(output))
                .flatten()
                .map(|ty| (ty, kind))
        };
        if let Some((ty, kind)) = output {
            self.site(kind, ty, span, runs);
        }
    }

    /// Returns `T` if `ty` contains an `Arc<T>`, an `Rc<T>`, or another
    /// pointer type from their modules.
    fn shared_pointee(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        ty.walk()
            .filter_map(ty::GenericArg::as_type)
            .find_map(|part| match part.kind() {
                ty::Adt(adt, args) if self.is_shared_pointer_code(adt.did()) => args.types().next(),
                _ => None,
            })
    }

    fn is_shared_pointer_code(&self, def_id: DefId) -> bool {
        [sym::Arc, sym::Rc]
            .into_iter()
            .filter_map(|name| self.tcx.get_diagnostic_item(name))
            .any(|pointer| self.tcx.is_descendant_of(def_id, self.tcx.parent(pointer)))
    }
}

impl<'tcx> Visitor<'tcx> for Reader<'_, 'tcx> {
    fn visit_ty(&mut self, _: Ty<'tcx>, _: TyContext) {}

    fn visit_rvalue(&mut self, rvalue: &Rvalue<'tcx>, location: Location) {
        let span = self.body.source_info(location).span;
        let runs = self.runs(location.block);
        match rvalue {
            Rvalue::Aggregate(kind, _) => {
                let ty = self.mono(rvalue.ty(&self.body.local_decls, self.tcx));
                if !matches!(**kind, AggregateKind::RawPtr(..)) {
                    self.site(SiteKind::Construct, ty, span, runs);
                }
            }
            Rvalue::Repeat(operand, _) => {
                let array = self.mono(rvalue.ty(&self.body.local_decls, self.tcx));
                self.site(SiteKind::Construct, array, span, runs);
                if let Operand::Constant(constant) = operand {
                    let ty = self.mono(constant.const_.ty());
                    self.site(SiteKind::Constant, ty, span, Runs::MaybeRepeated);
                }
            }
            Rvalue::Cast(CastKind::Transmute | CastKind::BoxDerefTransmute, operand, ty) => {
                let from = self.mono(operand.ty(&self.body.local_decls, self.tcx));
                let to = self.mono(*ty);
                if from != to {
                    self.site(SiteKind::Construct, to, span, runs);
                }
            }
            Rvalue::ThreadLocalRef(def_id) => self.static_use(*def_id, span),
            _ => {}
        }
        self.super_rvalue(rvalue, location);
    }

    fn visit_const_operand(&mut self, constant: &ConstOperand<'tcx>, location: Location) {
        if let Some(def_id) = constant.check_static_ptr(self.tcx) {
            self.static_use(def_id, constant.span);
            return;
        }
        let ty = self.mono(constant.const_.ty());
        // `PhantomData<T>` holds no `T`.
        let holds_nothing = matches!(ty.kind(), ty::FnDef(..))
            || ty.is_primitive()
            || ty.ty_adt_def().is_some_and(ty::AdtDef::is_phantom_data);
        if !holds_nothing {
            self.site(
                SiteKind::Constant,
                ty,
                constant.span,
                self.runs(location.block),
            );
        }
    }

    fn visit_terminator(&mut self, terminator: &Terminator<'tcx>, location: Location) {
        let span = terminator.source_info.span;
        let runs = self.runs(location.block);
        match &terminator.kind {
            TerminatorKind::Call { func, .. } | TerminatorKind::TailCall { func, .. } => {
                self.call(func.ty(&self.body.local_decls, self.tcx), span, runs);
            }
            TerminatorKind::Drop { place, .. } => {
                let ty = self.mono(place.ty(&self.body.local_decls, self.tcx).ty);
                if ty.is_trait() {
                    self.unknown(|location| UnknownOrigins::DynamicCall { location }, span);
                } else if ty.needs_drop(self.tcx, TypingEnv::fully_monomorphized()) {
                    self.facts.calls.push(Call {
                        callee: Instance::resolve_drop_glue(self.tcx, ty),
                        inputs: vec![ty],
                        span,
                        runs,
                    });
                }
            }
            TerminatorKind::InlineAsm { .. } => {
                self.unknown(|location| UnknownOrigins::InlineAssembly { location }, span);
            }
            _ => {}
        }
        self.super_terminator(terminator, location);
    }
}

impl Reader<'_, '_> {
    fn static_use(&mut self, def_id: DefId, span: Span) {
        let ty = self.mono(
            self.tcx
                .type_of(def_id)
                .instantiate_identity()
                .skip_normalization(),
        );
        self.facts.statics.push(StaticUse { def_id, ty, span });
    }
}

/// Finds the blocks that can run again in one call of the function.
fn block_runs(body: &Body<'_>) -> Vec<Runs> {
    let mut graph = Graph::default();
    for _ in body.basic_blocks.iter() {
        graph.add_node();
    }
    for (block, data) in body.basic_blocks.iter_enumerated() {
        for target in data.terminator.successors() {
            graph.add_edge(
                block.as_usize(),
                Edge {
                    target: target.as_usize(),
                    runs: Runs::AtMostOnce,
                },
            );
        }
    }
    graph
        .cycles()
        .into_iter()
        .map(|in_cycle| {
            if in_cycle {
                Runs::MaybeRepeated
            } else {
                Runs::AtMostOnce
            }
        })
        .collect()
}
