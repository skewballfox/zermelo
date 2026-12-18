use rustc_hir::def::DefKind;
use rustc_middle::middle::codegen_fn_attrs::CodegenFnAttrFlags;
use rustc_middle::ty::TyCtxt;
use rustc_span::def_id::LOCAL_CRATE;
use zermelo_mir::{Hazard, HazardKind};

use crate::location;

/// Finds items in the local crate that let its code run without a call.
pub fn collect(tcx: TyCtxt<'_>) -> Vec<Hazard> {
    let mut hazards = Vec::new();
    if tcx.has_global_allocator(LOCAL_CRATE) {
        hazards.push(Hazard {
            item: tcx.crate_name(LOCAL_CRATE).to_string(),
            kind: HazardKind::GlobalAllocator,
            location: location::of(tcx, tcx.def_span(LOCAL_CRATE.as_def_id())),
        });
    }
    for def_id in tcx.hir_crate_items(()).definitions() {
        if !matches!(
            tcx.def_kind(def_id),
            DefKind::Fn | DefKind::AssocFn | DefKind::Static { .. }
        ) {
            continue;
        }
        let attrs = tcx.codegen_fn_attrs(def_id);
        let mut kinds = Vec::new();
        if attrs.symbol_name.is_some() || attrs.contains_extern_indicator() {
            kinds.push(HazardKind::ExportedSymbol);
        }
        if attrs.link_section.is_some() {
            kinds.push(HazardKind::LinkSection);
        }
        if attrs
            .flags
            .intersects(CodegenFnAttrFlags::USED_COMPILER | CodegenFnAttrFlags::USED_LINKER)
        {
            kinds.push(HazardKind::Used);
        }
        for kind in kinds {
            hazards.push(Hazard {
                item: tcx.def_path_str(def_id),
                kind,
                location: location::of(tcx, tcx.def_span(def_id)),
            });
        }
    }
    hazards
}
