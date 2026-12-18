use rustc_middle::ty::TyCtxt;
use rustc_span::Span;
use zermelo_mir::Location;

pub fn of(tcx: TyCtxt<'_>, span: Span) -> Location {
    let source_map = tcx.sess.source_map();
    let loc = source_map.lookup_char_pos(span.lo());
    let file = source_map
        .filename_for_diagnostics(&loc.file.name)
        .to_string();
    let line = u32::try_from(loc.line).unwrap_or(u32::MAX);
    let col = u32::try_from(loc.col_display + 1).unwrap_or(u32::MAX);
    Location::new(file, line, col)
}
