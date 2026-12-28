use std::process::{Command, ExitCode};

/// Runs `command` (rustc and its arguments) so that it rejects unstable
/// features, as a stable compiler does.
///
/// zermelo sets `RUSTC_BOOTSTRAP=-1` for the analysis build. Some build
/// scripts, for example that of `proc-macro2`, remove the variable when they
/// look for a nightly compiler. They then enable a feature that the build of
/// the crate rejects. Such scripts use `RUSTC_WRAPPER`, so this function can
/// set the variable again.
pub fn run(command: &[String]) -> ExitCode {
    let Some((rustc, args)) = command.split_first() else {
        eprintln!("zermelo-driver: the path of rustc is missing");
        return ExitCode::FAILURE;
    };
    match Command::new(rustc)
        .args(args)
        .env("RUSTC_BOOTSTRAP", "-1")
        .status()
    {
        Ok(status) => status
            .code()
            .and_then(|code| u8::try_from(code).ok())
            .map_or(ExitCode::FAILURE, ExitCode::from),
        Err(err) => {
            eprintln!("zermelo-driver: cannot run {rustc}: {err}");
            ExitCode::FAILURE
        }
    }
}
