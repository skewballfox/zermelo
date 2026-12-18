use std::io;
use std::process::{Command, ExitStatus};

/// An error from an external program.
#[derive(Debug, thiserror::Error)]
pub enum CommandError {
    /// The program did not start.
    #[error("cannot start `{program}`")]
    Spawn {
        /// The program.
        program: String,
        /// The cause.
        #[source]
        source: io::Error,
    },
    /// The program stopped with a failure status.
    #[error("`{program}` failed ({status}): {stderr}")]
    Failed {
        /// The program.
        program: String,
        /// The exit status.
        status: ExitStatus,
        /// The error output of the program.
        stderr: String,
    },
    /// The output of the program is not UTF-8.
    #[error("`{program}` wrote output that is not UTF-8")]
    NotUtf8 {
        /// The program.
        program: String,
    },
}

pub(crate) fn program_name(command: &Command) -> String {
    command.get_program().to_string_lossy().into_owned()
}

/// Runs `command` and returns its standard output.
pub(crate) fn stdout_of(command: &mut Command) -> Result<String, CommandError> {
    let program = program_name(command);
    let output = command.output().map_err(|source| CommandError::Spawn {
        program: program.clone(),
        source,
    })?;
    if !output.status.success() {
        return Err(CommandError::Failed {
            program,
            status: output.status,
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        });
    }
    String::from_utf8(output.stdout).map_err(|_| CommandError::NotUtf8 { program })
}
