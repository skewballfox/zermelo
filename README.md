# zermelo

zermelo measures the code coverage of a Rust workspace. It also finds tests that you may not need.

| Check | Level | Finds | Soundness |
|---|---|---|---|
| `no-workspace-mentions` | `standard` | tests that mention nothing from your workspace, so no change to your code can change their result | **proven** |
| `vacuous-test` | `standard` | tests that cannot fail, such as an empty test or `assert!(true)` | **proven** |
| `duplicate-test` | `standard` | tests with the same body as another test in the package | exact |
| `pseudo-tested-function` | `deep` | functions that tests run, but whose result no test checks | exact |
| `mutation-subsumed` | `deep` | tests that detect only broken functions that one other test also detects | exact |
| `kills-no-mutant` | `deep` | tests that still pass when the functions that they run return trivial values | heuristic |
| `no-local-coverage` | `fast` | tests that run none of your library code | heuristic |
| `coverage-subsumed` | `fast` | tests that run only code that another test already runs | heuristic |

A **proven** finding is always correct. An **exact** finding is correct for what it compares: `duplicate-test` compares the code of the tests, but not global state or the environment. `pseudo-tested-function` and `mutation-subsumed` replace the body of a function with trivial values, and are correct for the values that they tried. A **heuristic** finding is a lead for you to review. For example, a test that checks one of your constants runs no library code, but it still tests your code.

At `--level deep`, zermelo removes a `coverage-subsumed` finding if the test is the only one that detects a broken function. The report lists each removed finding and the reason.

At the same level, the report also shows the **oracle gap** of each file and function: the coverage percentage minus the percentage of broken versions that the tests detect. A large gap marks code that your tests run but do not check. The coverage counts regions, as in the coverage summary. The gap never fails a run.

zermelo is at an early stage.

## Install

zermelo needs the LLVM coverage tools that match your Rust compiler:

```sh
rustup component add llvm-tools-preview
cargo install --path crates/zermelo-cli
```

If you installed LLVM yourself, zermelo can use your copy, as long as its major version matches rustc's. To choose the tools yourself, set `LLVM_PROFDATA` and `LLVM_COV`. If one of these paths does not work, zermelo skips the checks that need it and exits with status 2.

For `--level standard`, zermelo also needs a pinned nightly toolchain with the `rustc-dev` component, and its own compiler driver. zermelo installs both with rustup the first time that it needs them. The toolchain download is about 1 GB, and it does not change your default toolchain. To install them before the first run, for example in a CI image, run:

```sh
cargo zermelo setup
```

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
| `cargo zermelo setup` | Installs the nightly toolchain and the compiler driver now. |
| `cargo zermelo explain <ID>` | Shows the evidence for one finding from the last run. |
| `cargo zermelo cache path` | Prints the cache directory. |
| `cargo zermelo cache clear` | Deletes all cached results. |

## Options

| Option | Default | What it does |
|---|---|---|
| `--level fast\|standard\|deep` | `fast` | Sets how much work to do. `standard` adds the checks that read compiler data. `deep` adds the checks that change your functions in a copy of the workspace and run the tests again. This can take a long time. |
| `--format text\|json` | `text` | Sets the output format. |
| `--fail-on sound\|exact\|heuristic\|never` | `sound` | Exits with status 1 if a finding is at least this strong. |
| `--gap-rows <N>` | `10` | Sets how many files and functions the oracle gap list shows. `0` hides the list. JSON always has all rows. |
| `--manifest-path <PATH>` | nearest `Cargo.toml` | Sets the workspace to check. |
| `--jobs <N>`, `-j` | number of CPUs | Sets how many tests run at the same time. |
| `--package <NAME>`, `-p` | all packages | Uses only the tests of this package. You can repeat it. |
| `--lib`, `--test <NAME>`, `--bin <NAME>` | all targets | Uses only the unit tests of libraries, this integration test, or the unit tests of this binary. You can combine and repeat them. |
| `--coverage all\|workspace` | `all` | Sets which crates zermelo measures. `workspace` leaves out the dependencies, which makes each test faster in a workspace with large dependencies. The findings are the same. It replaces your own `RUSTC_WORKSPACE_WRAPPER`, if you have one. |
| `--test-timeout <SECONDS>` | `300` | Stops a test that runs longer than this. |
| `--quiet`, `-q` | off | Hides progress messages. |
| `--no-install` | off | Does not install the nightly toolchain or the driver. Checks that need them are skipped. `CARGO_NET_OFFLINE=true` has the same effect. |

## Run a part of the tests

To leave out tests that need a service, such as a database, select packages or test targets as in `cargo test`:

```sh
cargo zermelo -p my-crate --lib
```

The coverage and the findings are then only about the selected tests. A finding that compares tests does not know the other tests. zermelo skips `pseudo-tested-function` and the oracle gap, because a test that did not run can check the function.

## Use it in CI

The default `--fail-on sound` fails the job only on proven findings. Heuristic findings never fail the job on their own. To get proven findings, run with `--level standard`.

Exit statuses:

- `0`: no findings at or above the `--fail-on` level
- `1`: at least one finding at or above the `--fail-on` level
- `2`: a check failed, zermelo skipped a check because a build or an installation failed, or zermelo could not run

zermelo also skips a check if a tool that it needs is not installed. This does not change the exit status.

To make later runs fast, cache `target/zermelo/cache` between CI runs. For `--level standard`, also cache `~/.rustup/toolchains/nightly-2026-12-16-*` and `~/.cargo/zermelo`, or run `cargo zermelo setup` in your CI image.

## How caching works

zermelo stores expensive results, such as per-test coverage, in `target/zermelo/cache`. A result is reused only if nothing it depends on has changed: the source files, `Cargo.lock`, the Rust toolchain, the compiler flags, and the LLVM version. If you change any of these, zermelo computes the result again.

If you stop a run, the next run continues. It does not repeat the tests and the mutants that ended, if nothing changed.

## Known limits

The most important limits today:

- Doc tests are not run.
- Tests with a custom harness (`harness = false`) are skipped and listed in the report.
- The test code and library code split uses file and module names, so it can be wrong.
- `no-workspace-mentions` does not see that a test opens a workspace file by its path, so such a finding can be wrong.
- `no-workspace-mentions` makes no claim if a workspace crate has `#[no_mangle]`, `#[export_name]`, `#[used]` or `#[link_section]` items, or a `#[global_allocator]`.

[docs/LIMITATIONS.md](docs/LIMITATIONS.md) has the full list, with the effect of each limit and possible ways to remove it.

## References

Some checks use ideas from published research. [docs/REFERENCES.md](docs/REFERENCES.md) names the papers and their authors, and tells you where zermelo is different.
