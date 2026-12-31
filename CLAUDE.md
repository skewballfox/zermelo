# zermelo

zermelo measures code coverage for Rust workspaces. It also finds redundant tests: tests that only check a dependency or the standard library, tests that check a property the language already guarantees, and tests that repeat another test.

## Workspace layout

| Crate | Kind | Purpose |
|---|---|---|
| `zermelo-core` | library | Fact graph, cache, checks, findings, reports |
| `zermelo-cargo` | library | Cargo and LLVM adapters: build graph, instrumented tests, per-test coverage |
| `zermelo-checks` | library | The checks |
| `zermelo-report` | library | Terminal and JSON output |
| `zermelo-mir` | library | The data format between the MIR driver and zermelo |
| `cargo-zermelo` (`crates/zermelo-cli`) | binary | The `cargo zermelo` command |
| `zermelo-driver` | binary, **not** a workspace member | The rustc driver for the MIR analysis. Pinned nightly in its `rust-toolchain.toml`. |

`test_cases/` contains sample projects for end-to-end runs. They are not workspace members. In `test_cases/mentions`, `test_cases/programs` and `test_cases/nightly-probe`, each test name starts with the verdict that the MIR driver must give: `none_`, `mentions_` or `unknown_`. In `test_cases/vacuous`, the prefix is `vacuous_` (reported) or `useful_`. In `test_cases/identity`, it is `one_`, `more_` or `unknown_`: how many objects the pointers in the test can point to. In `test_cases/duplicates`, it is `duplicate_` (reported), `base_` (the test that the duplicate copies) or `unique_`. In `test_cases/selection`, Cargo refuses to build some test targets by name. The tests in `test_cases/broken` do not compile.

`docs/LIMITATIONS.md` lists what zermelo cannot do yet. When you add a limitation or find one, add an entry there: the limit, its effect, and possible paths to remove it. Do not list caching as a path; it is already part of the design. When you remove a limitation, delete its entry.

## Before you finish a change

Run these commands. All of them must pass without warnings.

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Lint levels are set in `[workspace.lints]` in the root `Cargo.toml`.

The prek hooks in `.pre-commit-config.yaml` run these checks: formatting and clippy before each commit, and the tests before each push. To install them, run `prek install`.

If you changed `crates/zermelo-driver`, also run these commands in that directory. Its `rust-toolchain.toml` selects the pinned nightly.

```sh
cargo fmt
cargo clippy -- -D warnings
cargo build
```

The end-to-end tests in `crates/zermelo-cli/tests/mir.rs` build and run the driver if the pinned nightly is installed.

To move the pin to a new nightly, change `crates/zermelo-driver/rust-toolchain.toml` and `zermelo_mir::TOOLCHAIN` together. A test checks that they agree. The `rustc-dev` component ships the compiler source in `<sysroot>/lib/rustlib/rustc-src`. Read it to find the current `rustc_*` APIs.

## Documentation

- Write documentation in plain language, as ISO 24495-1 defines it. Readers must be able to find what they need, understand it, and use it.
- In every library crate that is public and usable on its own, write rustdoc in ASD-STE100 Simplified Technical English:
  - one instruction in each sentence
  - no more than 20 words in a procedure sentence, and no more than 25 in a description sentence
  - active voice, and the imperative for instructions
  - simple tenses, and common words with one meaning each (technical names are allowed)
- Give every public item in those crates a doctest. Use `no_run` when the example starts cargo or LLVM tools.
- Keep comments few and short. Prefer code that explains itself.
- Give credit for ideas from published work. Name the authors and link the paper in the rustdoc of the item, and add an entry to `docs/REFERENCES.md`. Look up each reference at its source. Do not cite from memory.

## Types

- Do not use strings for values from a small, known set. Use an enum.
- When a value must be a string (IDs, user input, external formats), wrap it in a newtype such as `struct PackageName(String)`. This prevents mix-ups with other strings.
- Make invalid states impossible to represent. Prefer compile-time invariants to runtime checks. Use:
  - newtypes with validating constructors
  - enums in place of boolean flags, or in place of optional fields that depend on each other
  - `NonZero*` types
  - typestate, where it is worth the cost

## Control flow

- To transform or filter a collection, use an iterator chain.
- Use a `for` loop when the body has early returns, complex control flow, or side effects.
- To branch on an enum or on several distinct cases, use `match`, not an `if`/`else if` chain.

## Errors

- Libraries use `thiserror`. Binaries use `anyhow`. Never use both in one crate.
- Put each error type near the code that produces it, usually one type per module.
- If a crate needs a crate-level error, make it hierarchical: each variant wraps a module error with `#[from]`. Do not make one flat enum with every failure case.

## Tests

- Unit tests check the invariants of our code only.
- Do not test that the standard library or a dependency works as documented. For example, do not test that `serde_json` parses valid JSON. These tests add CI time and find no bugs in our code.
- Do test how our code uses a dependency: custom serde attributes, our trait impls, our parsing and validation rules.

## Data layout

- Organize data by how code reads and changes it.
- Put fields that change together into their own struct. Then code can borrow mutably only the part it changes.
- Functions take the sub-structs they need (`&mut Positions, &Forces`), not `&mut self` on a large state struct.
- If a large struct causes borrow conflicts, change the data layout. Do not work around the conflict with clones, `RefCell`, or `Mutex`.

## Performance

On hot paths:

- Avoid dynamic dispatch. Prefer generics or enums to `dyn Trait`.
- Avoid heap allocation in each iteration. Reuse buffers. Do not allocate `Vec`, `String`, or `Box` inside loops.

## Binaries and libraries

- A binary is a thin wrapper. It parses CLI arguments, loads configuration, reads the environment, sets up logging and the runtime, connects the state, and calls library code. All logic is in library crates.
- Write libraries to be useful outside this application:
  - keep application-specific concepts, names, and assumptions out of library APIs
  - take configuration as typed parameters; do not read environment variables or files
  - do not depend on types from the binary
- When you work in a library, look for coupling to this application and remove it, even if this application is the only user.
