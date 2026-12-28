use rustc_attr_ir::find_attr;
use rustc_middle::ty::TyCtxt;
use rustc_span::Symbol;
use rustc_span::def_id::LocalDefId;

/// The attributes that change how the test harness runs a test.
pub struct HarnessAttrs {
    pub ignored: bool,
    pub should_panic: ShouldPanic,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ShouldPanic {
    No,
    AnyMessage,
    /// The panic message must contain this text.
    Expected(Symbol),
}

impl HarnessAttrs {
    pub fn of(tcx: TyCtxt<'_>, test_fn: LocalDefId) -> Self {
        Self {
            ignored: find_attr!(tcx, test_fn, Ignore { .. }),
            should_panic: match find_attr!(tcx, test_fn, ShouldPanic { reason } => *reason) {
                None => ShouldPanic::No,
                Some(None) => ShouldPanic::AnyMessage,
                Some(Some(text)) => ShouldPanic::Expected(text),
            },
        }
    }
}
