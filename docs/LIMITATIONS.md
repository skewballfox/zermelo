# Current limitations

This file lists what zermelo cannot do yet, what each limit affects, and possible ways to remove it. Caching is already part of the design, so it is not listed as a fix.

Each entry has:

- **Limit**: what zermelo does today
- **Effect**: what goes wrong for the user
- **Possible paths**: ways to address it, most promising first

## Coverage

### Test code and library code are told apart by a heuristic

- **Limit:** A region counts as test code if its file is in `tests/`, `benches/` or `examples/`, or if its function path has a `tests` or `test` module.
- **Effect:** A helper in a module with another name (for example `mod checks`, under `#[cfg(test)]`) counts as library code. A library module named `test` counts as test code. Coverage percentages and both current checks can be wrong.
- **Possible paths:**
  1. Use the MIR driver to read the `cfg` trace attributes that rustc keeps after expansion, and mark items under `cfg(test)` exactly.
  2. Compile each crate with and without `--cfg test`, and treat items that exist only in the test build as test code.
  3. Treat only the test functions, and the code that only they can reach, as test code (call-graph reachability).

### Doc tests are not run

- **Limit:** zermelo runs unit tests and integration tests only.
- **Effect:** Coverage from doc tests is missing, so library coverage can look lower than it is. Redundancy between doc tests and other tests is not found.
- **Possible paths:**
  1. Use the pinned nightly that the MIR driver already needs (`--level standard`). Run `cargo test --doc` with `-Z unstable-options --persist-doctests` and `-C instrument-coverage` in `RUSTDOCFLAGS`, then run each kept doc test binary on its own.
  2. Track the stabilization of persisted doc tests, and move to stable when it lands.

### Targets with a custom test harness are skipped

- **Limit:** zermelo lists tests with `--list --format terse`. A `harness = false` target that does not support this is skipped.
- **Effect:** Those tests add no coverage and get no findings.
- **Possible paths:**
  1. Run the whole target as one test, and report coverage for each target instead of each test.
  2. Support the list format of common harness crates, such as `libtest-mimic`, which follows libtest's options.

### Each test reads the coverage map of the whole binary

- **Limit:** For each test, `llvm-cov export` reads the coverage mapping of the entire test binary, dependencies included.
- **Effect:** The time per test grows with the size of the dependency tree, so large workspaces are slow. `--coverage workspace` leaves out the dependencies, but the report then has no coverage of dependencies.
- **Possible paths:**
  1. Read the coverage mapping (`__llvm_covmap` and `__llvm_covfun`) one time for each binary. For each test, read only the counter values from its profile, and join them with the mapping.
  2. Group tests that share a binary, and run one `llvm-cov export` with many profiles if a future LLVM version supports per-profile output.

### Only default features are built

- **Limit:** The instrumented build uses each package's default features.
- **Effect:** Code behind features that are off by default has no coverage. A test can look redundant when another feature set would make it run different code.
- **Possible paths:**
  1. Add a feature selection to `CargoConfig` (default, all, or a list).
  2. Run a feature matrix, like `cargo hack`, and merge the per-test coverage across the matrix.

### `build.rustflags` in `.cargo/config.toml` is ignored when `RUSTFLAGS` is set

- **Limit:** zermelo passes its flags in `CARGO_ENCODED_RUSTFLAGS`. Like Cargo, this replaces `build.rustflags` from the config files.
- **Effect:** Flags in the config file are lost, so the instrumented build can differ from the normal build.
- **Possible paths:**
  1. Read the effective flags with `cargo config get build.rustflags` (unstable) or by parsing the config files in Cargo's order, then add zermelo's flags to them.
  2. Use `--config 'build.rustflags=[...]'` on the cargo command line, which merges with the config files.

### The standard library is not instrumented

- **Limit:** The precompiled standard library has no coverage counters.
- **Effect:** The report cannot show which parts of std a test runs.
- **Possible paths:**
  1. Build std with `-Zbuild-std` and `-C instrument-coverage`, using the pinned nightly.

### Each test runs one time

- **Limit:** zermelo records the result of one run of each test.
- **Effect:** A flaky test can be marked as failed (so it is ignored), or as passed with coverage from an unusual path.
- **Possible paths:**
  1. Run failed tests again. Mark a test as flaky when its runs disagree, and treat its data as unknown.
  2. Compare the coverage of repeated runs. Different coverage also means the test is not deterministic.

### Tests run in parallel processes

- **Limit:** zermelo runs up to `--jobs` test processes at the same time.
- **Effect:** Tests that share an outside resource (a port, a file, a database) can fail together. `cargo test` has a similar risk with threads.
- **Possible paths:**
  1. Use `--jobs 1` as a workaround today.
  2. Support test groups with limits, like the test groups in nextest's configuration.

### Only part of Cargo's test environment is set

- **Limit:** Each test gets `CARGO_MANIFEST_DIR` and `CARGO_PKG_NAME`, and runs in its package directory.
- **Effect:** A test that reads other `CARGO_PKG_*` variables, or needs a library path from a build script, can fail under zermelo but pass under `cargo test`.
- **Possible paths:**
  1. Set all `CARGO_PKG_*` variables from the build graph.
  2. Read `cargo:rustc-link-search` from the build-script messages of the build, and add those directories to the library search path.

## Checks

### `no-local-coverage` is a heuristic

- **Limit:** It reports a test that runs no library regions.
- **Effect:** It can report a test that checks a constant, a type layout, or code from a macro, because these have no coverage regions.
- **Possible paths:**
  1. Use the sound `no-workspace-mentions` check at `--level standard`. It covers these cases.

### `coverage-subsumed` is a heuristic

- **Limit:** It compares the sets of library regions that tests run.
- **Effect:** Two tests can run the same code with different values, or check different results. Both are useful, but one is reported. At `--level deep`, zermelo removes the finding if only this test detects a mutant.
- **Possible paths:**
  1. Use [checked coverage](REFERENCES.md#checked-coverage): compare only the regions that flow into each test's assertions (dynamic slicing from the assertions).

## Mutants

### Each mutant needs a build

- **Limit:** zermelo builds the tests one time for each mutant, and builds mutants one after another. It builds only the test targets that run the mutant. But it builds all targets if a workspace member has an example, or has a binary or a C library without an integration test that it can build.
- **Effect:** The first run at `--level deep` is slow. Its time grows with the number of functions that the tests run.
- **Possible paths:**
  1. Build one executable with all mutants, and select a mutant with an environment variable at run time. Mutants that do not compile must be found first.
  2. Use several copies of the workspace, and build one mutant in each copy at the same time. A test must not run in two copies at the same time, because it can use a fixed port or file. In a test with 24 small mutants, four copies were 1.8 times as fast as one.

### Only some functions get mutants

- **Limit:** zermelo reads the source text to find functions and return types. It makes no mutant for:
  - a function that is `const` or `unsafe`
  - a function that a macro makes
  - a return type without a known trivial value, such as `&T`, `impl Trait` and `Box<dyn Trait>`
  - a file with a byte order mark or a `#!` line
- **Effect:** `pseudo-tested-function` does not report these functions. A type without `Default` gives a mutant that does not compile, with the same effect.
- **Possible paths:**
  1. Take the functions and their types from the MIR driver.
  2. Make values for more types, for example `Box::new(Default::default())`.

### `pseudo-tested-function` is relative to a few trivial values

- **Limit:** The check compares a function only with the replacements that it names in the finding. If the inputs of the tests give one of these values as the correct result, the mutant survives, although the tests check the result. A function can also have no effect that a test can see, for example a function that writes a log.
- **Effect:** A finding can name a function that does not need another test.
- **Possible paths:**
  1. Try more values for each type.
  2. Add an option or an attribute to exclude a function.

### `mutation-subsumed` knows only what the mutants show

- **Limit:** zermelo tries only trivial replacements of whole functions. Two tests that check different inputs of one function often detect the same mutants. A mutant that gives the same result as the original code is counted as a mutant that no test detects.
- **Effect:** `mutation-subsumed` can report a test that checks a case that no other test checks. `kills-no-mutant` can report a test because all mutants of its functions are equal to the original code for the inputs of the test.
- **Possible paths:**
  1. Add mutants that change one operator or one branch.
  2. Compare the values that the tests give to each function.

### The oracle gap covers only the mutants that zermelo tried

- **Limit:** The mutation score counts one to three trivial replacements for each function that a test runs. The coverage counts all library regions of the file, also those of functions without mutants.
- **Effect:** The score of a function is often 0%, 50% or 100%. A small gap does not show that the tests check all results. The gap can be negative. Files without a mutant that compiles are not in the list.
- **Possible paths:**
  1. Add mutants that change one operator or one branch.

### Code that runs in another process is not connected to a test

- **Limit:** zermelo selects the tests for a mutant, and the cached results to use again, from the coverage of the test executable. If a test starts a different executable of the workspace, zermelo does not see the functions that this executable runs.
- **Effect:** `pseudo-tested-function` can report a function that such a test checks. After a change to such a function, a cached result of a mutant can be out of date. `cargo zermelo cache clear` removes the cached results.
- **Possible paths:**
  1. Read the coverage maps of all executables that Cargo builds for the tests.

### Mutants need all path dependencies inside the workspace directory

- **Limit:** zermelo builds mutants in a copy of the workspace directory. A path dependency outside of this directory is not in the copy.
- **Effect:** zermelo skips the checks that need mutants, and gives the reason in the report.
- **Possible paths:**
  1. Copy the outside packages also, and change the paths in the copied `Cargo.toml` files.

## MIR driver

### The driver needs a pinned nightly toolchain

- **Limit:** The driver links `rustc_driver` from one dated nightly. Every workspace crate is compiled again by that nightly, in `target/zermelo/mir`.
- **Effect:** It needs a second toolchain (about 0.5–1 GB) and a second `cargo check` of the project. If the project uses a feature that is newer than the pinned nightly, the build fails, and the check is skipped.
- **Possible paths:**
  1. Keep the pin at or after the current stable, and move it with each stable release. A test in `zermelo-mir` makes sure that the pin in `rust-toolchain.toml` and the `TOOLCHAIN` constant agree.
  2. Move the analysis to `rustc_public`, so that a pin change needs fewer code changes. This does not remove the need for a matching toolchain.
  3. Bundle the toolchain's `librustc_driver` with the driver, as Kani does, so that rustup is not needed.

### Setup builds the driver from source

- **Limit:** The first run at `--level standard` builds the driver with the pinned toolchain. A release build of zermelo installs the driver crate from crates.io.
- **Effect:** The first run takes one or two minutes more, and it needs a network connection for the crate downloads.
- **Possible paths:**
  1. Publish prebuilt driver binaries for each supported platform from CI. Put their SHA-256 checksums into the `cargo-zermelo` binary at build time, and refuse a download that does not match. Then a prebuilt driver is as trustworthy as zermelo itself. Keep the source build as a fallback for other platforms.

### Setup needs rustup

- **Limit:** zermelo installs and finds the pinned toolchain with `rustup run`.
- **Effect:** Without rustup (for example with nix or a distribution's rustc), the check is skipped.
- **Possible paths:**
  1. Let the user give the sysroot of a matching toolchain with `rustc-dev`.
  2. Publish a nix expression and container images that contain the toolchain and the driver.

### `--no-install` can use an old driver

- **Limit:** With `--no-install` (or `CARGO_NET_OFFLINE=true`), zermelo uses the driver binary that exists, without a rebuild.
- **Effect:** In a zermelo development checkout, the driver can be older than its source. zermelo checks only that the toolchain and the data format agree.
- **Possible paths:**
  1. Store a fingerprint of the driver source next to the binary, and skip the check when they differ.

### Build scripts see the version of the pinned toolchain

- **Limit:** In the analysis build, build scripts and crates such as `rustversion` see a stable compiler with the version number of the pinned nightly. This version can be newer than that of the project's compiler.
- **Effect:** A workspace crate that enables code for a newer compiler can look different to the driver than to the project's compiler. A finding about a test that uses such code could be wrong.
- **Possible paths:**
  1. Report the version of the project's compiler. A build script can then disable code that the pinned nightly needs.
  2. Find these crates among the build dependencies of workspace members, and lower the soundness of the check for those members.

### Code that runs before `main`, or replaces a global hook, blocks the check

- **Limit:** Workspace code can run without a call from the test: `#[global_allocator]`, `#[no_mangle]` or `#[export_name]` functions, `#[used]` or `#[link_section]` statics, and crates such as `ctor`, `inventory` and `linkme` (which make such items).
- **Effect:** If any workspace crate has one of these items, the check makes no claim about any test.
- **Possible paths:**
  1. Limit the effect to the test binaries that link the crate with the item.
  2. Model common cases one at a time. For example, an allocator changes only how memory is allocated, which a test that checks values usually does not observe.

### Helper functions in test modules count as workspace code

- **Limit:** Only the test function, and the closures and constants in its body, count as test code. Any other function of the crate, a function nested in the test included, counts as workspace code.
- **Effect:** A test that calls a test helper is never reported. This is safe (no false positive), but the check misses real cases.
- **Possible paths:**
  1. Read the bodies of helpers that are under `#[cfg(test)]` with the same analysis, and treat them as test code. To find them, read the `cfg` trace attributes that rustc keeps after expansion, or compare the items of the build with and without `--cfg test`.

### Test discovery depends on the libtest harness

- **Limit:** The driver finds tests through the `test::TestDescAndFn` items that libtest makes for each `#[test]` function.
- **Effect:** Tests of a custom test framework (`harness = false`, or `#![test_runner]`) are not found. A change to the harness code in a later nightly can hide all tests until the driver is updated. In that case the check reports nothing, which is safe.
- **Possible paths:**
  1. Also read the `rustc_test_marker` attribute, so that a change to one mechanism does not hide the tests.
  2. Add support for the conventions of common harness crates, such as `libtest-mimic`.

### Names that reach a test through workspace imports count as mentions

- **Limit:** If a test uses `HashMap` through `use super::*;`, and the parent module has the `use std::collections::HashMap;`, the test counts as a test that mentions the workspace. Only private `use` declarations in the test module itself, or in the test body, are test code. The test module must have `#[cfg(test)]`, or be part of an integration test.
- **Effect:** The test is not reported, although the `use` declaration in the parent module rarely changes. This is safe (no false positive), but the check misses real cases.
- **Possible paths:**
  1. Report such a test with a weaker soundness, and name the `use` declaration in the evidence.

### `no-workspace-mentions` works on whole tests, not on single assertions

- **Limit:** A test is reported only if no part of it mentions workspace code.
- **Effect:** A test that calls library code but also has an assertion about std only is not reported.
- **Possible paths:**
  1. Compute a backward slice from each assertion on MIR (as flowistry does), and report assertions whose slice mentions no workspace code.

### `include!`, `env!` and `Command` make the result unknown

- **Limit:** The driver does not decide about a test that uses one of these:
  - `include!`, `include_str!` or `include_bytes!`
  - `env!` or `option_env!`
  - `std::process::Command`
  - a dependency, in an integration test of a package with a binary
- **Effect:** The test is never reported, even when the file or the program is not from the workspace.
- **Possible paths:**
  1. Resolve the included path, and decide by whether the file is in a workspace member and is not a test fixture.
  2. Accept `env!` for variables that do not name a file, such as `CARGO_PKG_NAME`.

### `no-workspace-mentions` does not see files that a test reads at run time

- **Limit:** The driver does not see that a test opens a workspace file by its path, or that a dependency starts a workspace binary for a unit test.
- **Effect:** `no-workspace-mentions` can report such a test as proven, although a change to the file or to the binary can make it fail.
- **Possible paths:**
  1. Make no claim about a test that can reach `std::fs` or `std::process`. This needs the function bodies of the dependencies.

### `duplicate-test` is not sound

- **Limit:** It compares the code of two tests. It does not compare what the code reads at run time: global state, the environment, files, the thread name, and the source position of a caller.
- **Effect:** Two identical tests that depend on one of these can behave differently, but one is reported. This is rare. `--fail-on sound` does not fail on these findings.
- **Possible paths:**
  1. Build the call graph of each test, with its dependencies. Report a sound finding when no reachable function uses a `static`, a foreign function, an intrinsic for the caller location, or a call that cannot be resolved.

### `duplicate-test` misses some identical tests

- **Limit:** Items in a test (a nested `fn`, `const`, `static` or type), inline `const` blocks and `async` blocks are compared by identity, not by content. Items in different crates or modules are always different, also when their code is the same. The message of `assert!(condition)` contains the source text of the condition.
- **Effect:** A pair of identical tests is not reported if it uses one of these. Examples are two `#[tokio::test]` functions, a unit test and an integration test, tests that call their own copies of a helper, and `assert!(a > 0)` next to `assert!(b > 0)`.
- **Possible paths:**
  1. Hash the bodies of nested functions, constants and coroutines, as the driver does for closures.
  2. Give the library crate and its unit-test build the same identity, so that unit tests and integration tests compare equal.
  3. Compare helpers by the hash of their bodies.

### `duplicate-test` does not report tests from one macro definition

- **Limit:** Tests with the same source position count as one test. This prevents a report for a shared module that is compiled into many integration tests. But functions that a `macro_rules!` macro names itself also have the same position.
- **Effect:** Identical tests from two calls of such a macro are not reported.
- **Possible paths:**
  1. Record the position of the macro call next to the position of the function.

### `vacuous-test` knows only a few forms

- **Limit:** It reports an empty body, and the assertions `assert!`, `assert_eq!` and `assert_ne!` on literals, on a `true` constant in the test itself, or on the same local variable two times. Compared values must have a built-in type: integers, `bool`, `char`, `str`, and references, tuples, arrays and slices of these. Tests with `#[should_panic]`, `#[ignore]` or a return value are not examined.
- **Effect:** Some tests that cannot fail are not reported. Examples are `assert_eq!(x, x)` on a `String` or on a type from the workspace (its `Eq` impl can be wrong), `assert!(CONST)` on a constant outside of the test (a change to the constant makes the test fail), and `debug_assert!(true)`.
- **Possible paths:**
  1. Accept types from the standard library, and types whose `PartialEq` is derived.
  2. Find constant conditions on MIR after constant propagation, and accept them if they depend on nothing from the workspace.

### `vacuous-test` ignores tests with attributes or other macros in the body

- **Limit:** If the source of a body contains `#` or a macro other than the assertions, the driver makes no claim. A `#[cfg(...)]` statement or a macro can expand to nothing on one platform and to a real check on another.
- **Effect:** A vacuous test with, for example, `#[allow(...)]` or `println!` in its body is not reported.
- **Possible paths:**
  1. Read the `cfg` trace attributes that rustc keeps after expansion, and reject only bodies from which `cfg` removed code.

### Pointer comparisons are only facts

- **Limit:** For each `std::ptr::eq`, `Arc::ptr_eq` and `Rc::ptr_eq` in a test, the driver records the places that can make an object of the compared type. No check uses these facts yet.
- **Effect:** The report does not show a test whose pointer comparison is always true.
- **Possible paths:**
  1. Add a check with the rule in the documentation of `zermelo_mir::PointerAssertion`.

### Pointer facts are unknown if a test calls code that the driver cannot read

- **Limit:** The facts are `unknown` if the test can reach one of these:
  - a method of a `dyn Trait` value, or a function pointer. The standard library uses them too, for example in `HashMap::insert`.
  - a function of a dependency. `cargo check` does not keep the bodies of these functions. The driver can read all workspace crates, but only a part of the standard library. For example, it cannot read `thread::spawn`.
  - `async` code, inline assembly, or code that catches a panic
  - a static that can hold an object of the type
- **Effect:** A check on these facts cannot make a claim about such a test.
- **Possible paths:**
  1. Compile dependencies with the driver also, and keep the function bodies in their metadata.
  2. For a `dyn Trait` call, follow all types that the test converts to this trait.

### Pointer facts stop after 5000 functions

- **Limit:** The driver reads at most 5000 functions for each pointer comparison. An instance of a generic function counts as one function.
- **Effect:** The facts of a test that reaches more functions are `unknown`.
- **Possible paths:**
  1. Combine the facts of each function with those of the functions that it calls, and use the result for all tests.

### Pointer facts do not compare the conditions of paths

- **Limit:** A place counts as repeated if two calls lead to it, also if only one of them can run, for example in the two branches of an `if`. A constant counts as a place if its type can hold the compared type, also if the constant is empty. The driver does not see an object that `unsafe` code makes one field at a time, or from raw bytes.
- **Effect:** Some places are `maybe-repeated` although they run one time. With such `unsafe` code, a place can be missing from the list.
- **Possible paths:**
  1. Keep the paths separate when the branches of one function exclude each other.
  2. Return `unknown` for writes through raw pointers in workspace code.

### Editor support for the driver is heavy

- **Limit:** The driver is outside the workspace, and it links the `rustc_*` crates through `rustc_private`. rust-analyzer does not load it by default. To resolve the `rustc_*` items, rust-analyzer needs `"rust-analyzer.rustc.source": "discover"`, which indexes the whole compiler source.
- **Effect:** Without extra settings, the driver gets no editor support. With them, the first load is slow and uses several GB of memory. If both projects are open in one window, `zermelo-core` and `zermelo-mir` belong to two crate graphs, and their diagnostics can show two times.
- **Possible paths:**
  1. Make the code that touches the compiler as small as possible. Move the decisions (what counts as a mention, what counts as a hazard) into a normal crate that works on plain data, and test it on stable. Then the driver changes rarely, and most work happens with full editor support.
  2. Move the driver to `rustc_public` when it is published on crates.io with semantic versions. Then rust-analyzer can resolve it as a normal dependency, and `rustc.source` is not necessary. Until then, `rustc_public` is also a `rustc_private` crate, and the move alone does not help the editor. Publication is a 2026–2027 Rust project goal ([rust-lang/goals#266](https://github.com/rust-lang/goals/issues/266)), with no release date. In `nightly-2026-12-16` it is `0.1.0-preview`. Also, its API covers MIR, types and items, but not HIR, typeck results or macro expansion data, which the mentions analysis uses. Its `rustc_internal` feature gives access to those, but that feature is outside the semantic versions. Thus the mentions analysis needs a MIR-based design, or new `rustc_public` APIs, before it can move.
