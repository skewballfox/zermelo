use std::path::Path;
use std::{fs, io};

use rustc_hir as hir;
use rustc_hir::def::{DefKind, Res};
use rustc_hir::intravisit::{self, Visitor};
use rustc_middle::hir::nested_filter;
use rustc_middle::ty::{self, TyCtxt};
use rustc_span::def_id::{LOCAL_CRATE, LocalDefId};
use zermelo_core::{PackageName, TestName};
use zermelo_mir::{CrateFacts, CrateName, TestFacts, Verdict};

use crate::harness::HarnessAttrs;
use crate::origins::OriginFinder;
use crate::workspace::Workspace;
use crate::{body_hash, hazards, location, mentions, pointer_assertions, vacuity};

/// Collects the facts of the local crate. Returns `None` for build scripts.
pub fn collect(tcx: TyCtxt<'_>, workspace: Option<&Workspace>) -> Option<CrateFacts> {
    let crate_name = tcx.crate_name(LOCAL_CRATE).to_string();
    if crate_name.starts_with("build_script_") {
        return None;
    }
    let test_harness = tcx.sess.opts.test;
    let tests = if test_harness {
        tests(tcx, workspace)
    } else {
        Vec::new()
    };
    Some(CrateFacts {
        schema: zermelo_mir::SCHEMA,
        driver_version: env!("CARGO_PKG_VERSION").to_owned(),
        rustc_version: rustc_interface::util::rustc_version_str()
            .unwrap_or("unknown")
            .to_owned(),
        package: PackageName::new(
            std::env::var("CARGO_PKG_NAME").unwrap_or_else(|_| crate_name.clone()),
        ),
        crate_name: CrateName::new(crate_name),
        test_harness,
        hazards: hazards::collect(tcx),
        tests,
    })
}

pub fn write(out_dir: &Path, tcx: TyCtxt<'_>, facts: &CrateFacts) -> io::Result<()> {
    fs::create_dir_all(out_dir)?;
    let path = out_dir.join(zermelo_mir::facts_file_name(
        &facts.crate_name,
        &tcx.sess.opts.cg.extra_filename,
    ));
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, serde_json::to_vec(facts)?)?;
    fs::rename(tmp, path)
}

fn tests(tcx: TyCtxt<'_>, workspace: Option<&Workspace>) -> Vec<TestFacts> {
    let mut origins = OriginFinder::new(tcx);
    let mut tests: Vec<TestFacts> = tcx
        .hir_free_items()
        .filter_map(|item| {
            let def_id = item.owner_id.def_id;
            is_test_descriptor(tcx, def_id)
                .then(|| test_function(tcx, def_id))
                .flatten()
        })
        .map(|test_fn| {
            let verdict = match workspace {
                Some(workspace) => mentions::analyze(tcx, workspace, test_fn),
                None => Verdict::Unknown {
                    reason: format!(
                        "{} is not set, so workspace crates are not known",
                        zermelo_mir::env::WORKSPACE_CRATES
                    ),
                },
            };
            let attrs = HarnessAttrs::of(tcx, test_fn);
            TestFacts {
                name: test_name(tcx, test_fn),
                location: location::of(tcx, tcx.def_span(test_fn)),
                verdict,
                vacuity: vacuity::analyze(tcx, test_fn, &attrs),
                body: body_hash::of_test(tcx, test_fn, &attrs),
                pointer_assertions: pointer_assertions::of_test(tcx, test_fn, &mut origins),
            }
        })
        .collect();
    tests.sort_by(|a, b| a.name.cmp(&b.name));
    tests
}

/// Returns `true` for the items of type `test::TestDescAndFn` that the test
/// harness makes for each `#[test]` function. Older compilers make a
/// `const`, newer ones a `static`.
fn is_test_descriptor(tcx: TyCtxt<'_>, def_id: LocalDefId) -> bool {
    if !matches!(
        tcx.def_kind(def_id),
        DefKind::Const | DefKind::Static { .. }
    ) {
        return false;
    }
    match tcx
        .type_of(def_id)
        .instantiate_identity()
        .skip_normalization()
        .kind()
    {
        ty::Adt(adt, _) => tcx.def_path_str(adt.did()) == "test::TestDescAndFn",
        _ => false,
    }
}

/// Finds the test function that a test descriptor calls.
fn test_function(tcx: TyCtxt<'_>, descriptor: LocalDefId) -> Option<LocalDefId> {
    let mut finder = TestFnFinder { tcx, found: None };
    finder.visit_body(tcx.hir_body_owned_by(descriptor));
    finder.found
}

struct TestFnFinder<'tcx> {
    tcx: TyCtxt<'tcx>,
    found: Option<LocalDefId>,
}

impl<'tcx> Visitor<'tcx> for TestFnFinder<'tcx> {
    type NestedFilter = nested_filter::OnlyBodies;

    fn maybe_tcx(&mut self) -> Self::MaybeTyCtxt {
        self.tcx
    }

    fn visit_path(&mut self, path: &hir::Path<'tcx>, _id: hir::HirId) {
        if self.found.is_none()
            && let Res::Def(DefKind::Fn, def_id) = path.res
            && let Some(local) = def_id.as_local()
        {
            self.found = Some(local);
        }
        intravisit::walk_path(self, path);
    }
}

/// Returns the test name as libtest prints it, for example `tests::adds`:
/// the names of the enclosing modules and of the function, without the crate.
fn test_name(tcx: TyCtxt<'_>, test_fn: LocalDefId) -> TestName {
    let mut segments = Vec::new();
    let mut current = test_fn.to_def_id();
    while let Some(parent) = tcx.opt_parent(current) {
        segments.push(tcx.item_name(current).to_string());
        current = parent;
    }
    segments.reverse();
    TestName::new(segments.join("::"))
}
