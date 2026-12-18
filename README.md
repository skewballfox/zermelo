# zermelo

zermelo measures the code coverage of a Rust workspace. It also finds tests that you may not need:

- tests that run none of your own code, and only check a dependency or the standard library
- tests that run only code that another test already runs

zermelo is at an early stage. The two checks above are **heuristics**: each finding is a lead for you to review, not proof that the test is useless.

## Install

zermelo needs the LLVM coverage tools that match your Rust compiler:

```sh
rustup component add llvm-tools-preview
cargo install --path crates/zermelo-cli
```

If you installed LLVM yourself, zermelo can use your copy, as long as its major version matches rustc's. To choose the tools yourself, set `LLVM_PROFDATA` and `LLVM_COV`.

## Run it

In your workspace, run:

```sh
cargo zermelo
```

zermelo builds your tests with coverage instrumentation and runs each test in its own process. Then it prints the coverage and the findings:

```text
Coverage (7 tests, 0 failed)
  library       100.0%  (10 of 10 regions)
  test code      88.7%  (47 of 53 regions)
  dependencies      -   (no regions)

Possible findings (heuristic): 5
  Z5ea4c13637 [coverage-subsumed] test sample/sample tests::clamp_low
      every library region that the test runs, another test also runs
```

To see why zermelo reported a finding, run `explain` with the finding's ID:

```sh
cargo zermelo explain Z5ea4c13637
```

## Commands

| Command | What it does |
|---|---|
| `cargo zermelo` | Runs the checks and prints the report. |
| `cargo zermelo plan` | Shows which checks will run and what they cost. Runs nothing expensive. |
| `cargo zermelo explain <ID>` | Shows the evidence for one finding from the last run. |
| `cargo zermelo cache path` | Prints the cache directory. |
| `cargo zermelo cache clear` | Deletes all cached results. |

## Options

| Option | Default | What it does |
|---|---|---|
| `--level fast\|standard\|deep` | `fast` | Sets how much work to do. Today, all checks are in `fast`. |
| `--format text\|json` | `text` | Sets the output format. |
| `--fail-on sound\|exact\|heuristic\|never` | `sound` | Exits with status 1 if a finding is at least this strong. |
| `--manifest-path <PATH>` | nearest `Cargo.toml` | Sets the workspace to check. |
| `--jobs <N>`, `-j` | number of CPUs | Sets how many tests run at the same time. |
| `--test-timeout <SECONDS>` | `300` | Stops a test that runs longer than this. |
| `--quiet`, `-q` | off | Hides progress messages. |

## Use it in CI

The default `--fail-on sound` fails the job only on findings that are proven. The current checks are heuristics, so they never fail the job on their own.

Exit statuses:

- `0`: no findings at or above the `--fail-on` level
- `1`: at least one finding at or above the `--fail-on` level
- `2`: a check failed, or zermelo could not run

To make later runs fast, cache `target/zermelo/cache` between CI runs.

## How caching works

zermelo stores expensive results, such as per-test coverage, in `target/zermelo/cache`. A result is reused only if nothing it depends on has changed: the source files, `Cargo.lock`, the Rust toolchain, the compiler flags, and the LLVM version. If you change any of these, zermelo computes the result again.

## Known limits

- Doc tests are not run.
- Tests with a custom harness (`harness = false`) are skipped and listed in the report.
- If `RUSTFLAGS` or `CARGO_ENCODED_RUSTFLAGS` is set, zermelo uses those flags and ignores `build.rustflags` in `.cargo/config.toml`, the same way Cargo does.
- The standard library is not instrumented, so code from it does not show in the coverage.
