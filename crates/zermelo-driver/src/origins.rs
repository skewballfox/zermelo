use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use rustc_middle::ty::{self, Instance, Ty, TyCtxt, TypingEnv};
use rustc_span::def_id::{CrateNum, DefId, LocalDefId};
use rustc_span::{Span, sym};
use zermelo_mir::{OriginSite, Origins, PointerKind, Runs, SiteKind, UnknownOrigins};

use crate::call_graph::{Edge, Graph};
use crate::function_facts::{self, Call, FunctionFacts};
use crate::location;

/// The largest number of functions that the analysis reads for one assertion.
const MAX_FUNCTIONS: usize = 5000;

/// Finds the places that make an object, in all functions that a test can
/// call.
pub struct OriginFinder<'tcx> {
    tcx: TyCtxt<'tcx>,
    /// The crates `core`, `alloc` and `std`.
    std_crates: Vec<CrateNum>,
    functions: HashMap<Instance<'tcx>, Option<Rc<FunctionFacts<'tcx>>>>,
}

impl<'tcx> OriginFinder<'tcx> {
    pub fn new(tcx: TyCtxt<'tcx>) -> Self {
        let std_crates = [sym::Option, sym::Arc, sym::HashMap]
            .into_iter()
            .filter_map(|name| Some(tcx.get_diagnostic_item(name)?.krate))
            .collect();
        Self {
            tcx,
            std_crates,
            functions: HashMap::new(),
        }
    }

    pub fn of(
        &mut self,
        test_fn: LocalDefId,
        comparison: PointerKind,
        pointee: Ty<'tcx>,
    ) -> Origins {
        self.sites(test_fn, comparison, pointee).map_or_else(
            |reason| Origins::Unknown { reason },
            |sites| Origins::Known { sites },
        )
    }

    fn sites(
        &mut self,
        test_fn: LocalDefId,
        comparison: PointerKind,
        pointee: Ty<'tcx>,
    ) -> Result<Vec<OriginSite>, UnknownOrigins> {
        let env = TypingEnv::fully_monomorphized();
        if !pointee.is_sized(self.tcx, env) {
            return Err(UnknownOrigins::UnsizedPointee);
        }
        if comparison == PointerKind::Reference
            && self.tcx.type_is_copy_modulo_regions(env, pointee)
        {
            return Err(UnknownOrigins::CopyPointee);
        }
        let std_knows_pointee = self.only_std(pointee);

        let root = Instance::mono(self.tcx, test_fn.to_def_id());
        let mut graph = Graph::default();
        let mut nodes = HashMap::from([(root, graph.add_node())]);
        let mut reached = vec![(root, self.tcx.def_span(test_fn))];
        let mut facts: Vec<Rc<FunctionFacts<'tcx>>> = Vec::new();
        while let Some(&(function, called_at)) = reached.get(facts.len()) {
            let node = facts.len();
            if node >= MAX_FUNCTIONS {
                return Err(UnknownOrigins::WorkLimit {
                    functions: MAX_FUNCTIONS,
                });
            }
            let function_facts =
                self.facts(function)
                    .ok_or_else(|| UnknownOrigins::MissingBody {
                        function: self.tcx.def_path_str(function.def_id()),
                        location: self.location(called_at),
                    })?;
            if let Some(reason) = &function_facts.unknown {
                return Err(reason.clone());
            }
            if let Some(shared) = function_facts
                .statics
                .iter()
                .find(|shared| self.can_hold(shared.ty, pointee))
            {
                return Err(UnknownOrigins::SharedStatic {
                    item: self.tcx.def_path_str(shared.def_id),
                    location: self.location(shared.span),
                });
            }
            for call in &function_facts.calls {
                if !std_knows_pointee && self.is_closed_std_call(call) {
                    continue;
                }
                let target = match nodes.entry(call.callee) {
                    Entry::Occupied(entry) => *entry.get(),
                    Entry::Vacant(entry) => {
                        reached.push((call.callee, call.span));
                        *entry.insert(graph.add_node())
                    }
                };
                graph.add_edge(
                    node,
                    Edge {
                        target,
                        runs: call.runs,
                    },
                );
            }
            facts.push(function_facts);
        }
        Ok(self.merge(&facts, &graph.runs(), pointee))
    }

    fn facts(&mut self, function: Instance<'tcx>) -> Option<Rc<FunctionFacts<'tcx>>> {
        let tcx = self.tcx;
        self.functions
            .entry(function)
            .or_insert_with(|| function_facts::read(tcx, function).map(Rc::new))
            .clone()
    }

    /// Selects the sites for `pointee`. Two functions can have the same site,
    /// for example two instances of a generic function. The site can then run
    /// one time in each of them.
    fn merge(
        &self,
        facts: &[Rc<FunctionFacts<'tcx>>],
        function_runs: &[Runs],
        pointee: Ty<'tcx>,
    ) -> Vec<OriginSite> {
        let mut sites: BTreeMap<(String, u32, u32, SiteKind), OriginSite> = BTreeMap::new();
        for (function, &function_runs) in facts.iter().zip(function_runs) {
            for site in &function.sites {
                let matches = match site.kind {
                    SiteKind::Constant => self.can_hold(site.ty, pointee),
                    _ => site.ty == pointee,
                };
                if !matches {
                    continue;
                }
                let location = self.location(site.span);
                let key = (
                    location.file.clone(),
                    location.line,
                    location.col,
                    site.kind,
                );
                sites
                    .entry(key)
                    .and_modify(|site| site.runs = Runs::MaybeRepeated)
                    .or_insert(OriginSite {
                        kind: site.kind,
                        location,
                        runs: site.runs.max(function_runs),
                    });
            }
        }
        sites.into_values().collect()
    }

    fn location(&self, span: Span) -> zermelo_mir::Location {
        location::of(self.tcx, span.source_callsite())
    }

    /// Returns `true` for a call that can only run code of the standard
    /// library. Such a call cannot make an object of a type that the standard
    /// library does not know.
    fn is_closed_std_call(&self, call: &Call<'tcx>) -> bool {
        self.std_crates.contains(&call.callee.def_id().krate)
            && call.callee.args.types().all(|ty| self.only_std(ty))
            && call.inputs.iter().all(|&input| {
                self.only_std(input)
                    && !self.any_part(input, |part| {
                        matches!(
                            part.kind(),
                            ty::Dynamic(..) | ty::FnPtr(..) | ty::Closure(..) | ty::FnDef(..)
                        )
                    })
            })
    }

    /// Returns `true` if `ty` names only primitive types and types of the
    /// standard library.
    fn only_std(&self, ty: Ty<'tcx>) -> bool {
        let is_std = |def_id: DefId| self.std_crates.contains(&def_id.krate);
        ty.walk()
            .filter_map(ty::GenericArg::as_type)
            .all(|part| match part.kind() {
                ty::Adt(adt, _) => is_std(adt.did()),
                ty::Foreign(def_id)
                | ty::FnDef(def_id, _)
                | ty::Closure(def_id, _)
                | ty::Coroutine(def_id, _)
                | ty::CoroutineClosure(def_id, _)
                | ty::CoroutineWitness(def_id, _) => is_std(def_id),
                ty::Dynamic(..) => false,
                _ => true,
            })
    }

    /// Returns `true` if a value of type `ty` can lead to a value of type
    /// `pointee`. A `dyn Trait` value can hide any type.
    fn can_hold(&self, ty: Ty<'tcx>, pointee: Ty<'tcx>) -> bool {
        self.any_part(ty, |part| {
            part == pointee || matches!(part.kind(), ty::Dynamic(..))
        })
    }

    /// Tests `ty`, its type arguments, and the types of all fields in it.
    fn any_part(&self, ty: Ty<'tcx>, test: impl Fn(Ty<'tcx>) -> bool) -> bool {
        let mut seen = HashSet::new();
        let mut open = vec![ty];
        while let Some(ty) = open.pop() {
            if !seen.insert(ty) {
                continue;
            }
            if test(ty) {
                return true;
            }
            open.extend(
                ty.walk()
                    .filter_map(ty::GenericArg::as_type)
                    .filter(|&part| part != ty),
            );
            match ty.kind() {
                ty::Adt(adt, args) => open.extend(adt.all_fields().map(|field| {
                    self.tcx.normalize_erasing_regions(
                        TypingEnv::fully_monomorphized(),
                        field.ty(self.tcx, args),
                    )
                })),
                ty::Closure(_, args) => open.extend(args.as_closure().upvar_tys()),
                _ => {}
            }
        }
        false
    }
}
