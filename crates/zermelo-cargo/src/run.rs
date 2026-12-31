use std::io;
use std::num::NonZeroUsize;
use std::ops::ControlFlow;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use camino::Utf8Path;
use zermelo_core::{PackageName, TestName};

use crate::TestStatus;

/// Makes the command that runs one test of a libtest executable.
pub fn test_command(
    executable: &Utf8Path,
    manifest_dir: &Utf8Path,
    package: &PackageName,
    test: &TestName,
) -> Command {
    let mut command = Command::new(executable);
    command
        .args([test.as_str(), "--exact", "--test-threads=1", "-q"])
        .current_dir(manifest_dir)
        .env("CARGO_MANIFEST_DIR", manifest_dir)
        .env("CARGO_PKG_NAME", package.as_str())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

pub fn run_with_timeout(command: &mut Command, timeout: Duration) -> io::Result<TestStatus> {
    let mut child = command.spawn()?;
    let deadline = Instant::now() + timeout;
    // Most tests end in a few milliseconds, so the first pauses are short.
    let mut pause = Duration::from_micros(250);
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(if status.success() {
                TestStatus::Passed
            } else {
                TestStatus::Failed
            });
        }
        if Instant::now() >= deadline {
            child.kill()?;
            child.wait()?;
            return Ok(TestStatus::TimedOut);
        }
        thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_millis(10));
    }
}

/// Runs `work` for each item on up to `jobs` threads. Gives each result, with
/// the index of its item, to `receive` on the calling thread. After
/// [`ControlFlow::Break`], no new item starts.
pub fn for_each_parallel<T: Sync, R: Send>(
    jobs: NonZeroUsize,
    items: &[T],
    work: impl Fn(usize, &T) -> R + Sync,
    mut receive: impl FnMut(usize, R) -> ControlFlow<()>,
) {
    let next = AtomicUsize::new(0);
    let (sender, receiver) = mpsc::channel();
    thread::scope(|scope| {
        for _ in 0..jobs.get().min(items.len()) {
            let sender = sender.clone();
            let (next, work) = (&next, &work);
            scope.spawn(move || {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(index) else { break };
                    if sender.send((index, work(index, item))).is_err() {
                        break;
                    }
                }
            });
        }
        drop(sender);
        for (index, result) in receiver {
            if receive(index, result).is_break() {
                next.store(items.len(), Ordering::Relaxed);
            }
        }
    });
}
