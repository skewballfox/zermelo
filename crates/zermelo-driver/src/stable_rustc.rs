use std::io::{self, Write};
use std::process::{Command, ExitCode, ExitStatus};

/// Returns `true` if rustc only prints its version for `args`.
pub fn is_version_query(args: &[String]) -> bool {
    args.iter()
        .any(|arg| matches!(arg.as_str(), "-V" | "-vV" | "-Vv" | "--version"))
}

/// Runs `rustc` so that a build script takes it for a stable compiler.
///
/// - It rejects unstable features. zermelo sets `RUSTC_BOOTSTRAP=-1` for the
///   analysis build. Some build scripts, for example that of `proc-macro2`,
///   remove the variable when they look for a nightly compiler. This function
///   sets it again.
/// - Its version has no `-nightly`. Crates such as `version_check` and
///   `rustc_version` read only the version.
///
/// Otherwise, build scripts enable features that the compiler then rejects.
pub fn run(rustc: &str, args: &[String]) -> ExitCode {
    let mut command = Command::new(rustc);
    command.args(args).env("RUSTC_BOOTSTRAP", "-1");
    let result = if is_version_query(args) {
        print_stable_version(&mut command)
    } else {
        command.status()
    };
    match result {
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

fn print_stable_version(command: &mut Command) -> io::Result<ExitStatus> {
    let output = command.output()?;
    let version = String::from_utf8_lossy(&output.stdout).replace("-nightly", "");
    io::stdout().write_all(version.as_bytes())?;
    io::stderr().write_all(&output.stderr)?;
    Ok(output.status)
}
