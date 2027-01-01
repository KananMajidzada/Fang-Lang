# Fang development progression

## Current state

| Area | Status |
| --- | --- |
| Development phase | DONE — V0–V6 compiler and library acceptance for the documented Linux profiles. |
| Current compiler capabilities | DONE — `fang check`, `fang build`, `fang run`, `fang test`, `fang fmt`, and `fang version`. Outputs include ELF executables, objects, static libraries, and Linux x86-64 shared libraries, with optional DWARF line tables. |
| Completed and verified | DONE — V0–V3 conformance, V4 library extensions, V5 tools, V6 shared linking, and headless QEMU boot and shell execution for the Fang kernel. Freestanding object and archive fixtures pass under QEMU on AArch64 and RISC-V. |
| Partially verified | The QEMU kernel GUI launcher is present. Headless serial tests pass, and desktop window initialization remains unverified. |
| Unimplemented features | TODO — Exclusive stored borrows, indirect holder producers, richer lifetime analysis, broader hosted platform support, and shared libraries on other targets. [Deferred features](SPEC.md#16-explicitly-deferred-features) |
| Active tasks | The source comment cleanup is ready to push on top of the published V3–V6 update. |
| Blocked tasks | BLOCKED — The workspace cannot resolve `github.com`. It is also denied connections to Wayland and X11, so QEMU GTK initialization fails. |
| Deferred work | DEFERRED — Exclusive stored borrows, multiple named origins, generics, hosted AArch64 and RISC-V, general bare-metal support, and self-hosting. |
| Known bugs | No outstanding failure reproduced by the current acceptance checks. |
| Technical debt | The local LLVM C declarations must track the pinned LLVM headers. |
| Last successful build | DONE — Clean offline debug and release Cargo builds with incremental compilation disabled on 2027-01-01. |
| Last test results | DONE — 116 passed in each profile, comprising 26 unit and 90 integration tests with QEMU execution required on both cross targets. Both profiles passed the 18 specification examples, the buffer tests, and the x86-64 QEMU kernel smoke test. |

## Relevant files and modules

- [AGENTS.md](AGENTS.md), [SPEC.md](SPEC.md), [DECISIONS.md](DECISIONS.md), and [CHANGELOG.md](CHANGELOG.md) record project rules, semantics, decisions, and delivered changes.
- [Cargo.toml](Cargo.toml), [Cargo.lock](Cargo.lock), and [build.rs](build.rs) define the offline bootstrap and discover the pinned LLVM library.
- [src/lexer.rs](src/lexer.rs) tokenizes the implemented syntax. [src/parser.rs](src/parser.rs) parses statements and expressions. [src/frontend.rs](src/frontend.rs) collects function signatures, resolves calls and locals, and checks types and mutability. [src/ir.rs](src/ir.rs) defines typed basic blocks, values, places for slots, parameters, and struct fields, and native and foreign calls. [src/ir/verify.rs](src/ir/verify.rs) checks the IR before code generation.
- [src/llvm.rs](src/llvm.rs) lowers, verifies, optimizes, and emits native objects. [src/llvm/ffi.rs](src/llvm/ffi.rs) contains LLVM C declarations. [src/target.rs](src/target.rs) defines the Linux x86-64 target configuration.
- [src/main.rs](src/main.rs) exposes the CLI, artifact writing, linker, and test runner. [src/source.rs](src/source.rs) loads modules and maps byte spans to files. [src/diagnostic.rs](src/diagnostic.rs) renders diagnostics. [src/format.rs](src/format.rs) implements token-preserving formatting.
- [src/frontend/types.rs](src/frontend/types.rs) resolves aggregate layout. [src/frontend/sum.rs](src/frontend/sum.rs) checks matches and propagation, and [src/frontend/array.rs](src/frontend/array.rs) checks array and view operations. [src/frontend/callable.rs](src/frontend/callable.rs) checks native function values, and [src/frontend/pointer.rs](src/frontend/pointer.rs) checks raw pointers and foreign calls.
- [src/frontend/borrow_return.rs](src/frontend/borrow_return.rs) tracks scoped returned loans. [src/frontend/destruction.rs](src/frontend/destruction.rs) and [src/llvm/destruction.rs](src/llvm/destruction.rs) lower drops for named and temporary owners. [src/llvm/c_abi.rs](src/llvm/c_abi.rs) classifies and lowers System V C calls.
- [src/frontend/stored_borrow.rs](src/frontend/stored_borrow.rs) checks local stored fields and transfers their loans with the holder.
- The pinned library includes [core.math](library/core/math.fang), [core.bytes](library/core/bytes.fang), [core.mem](library/core/mem.fang), [core.utf8](library/core/utf8.fang), [std.io](library/std/io.fang), [std.fs](library/std/fs.fang), [std.alloc](library/std/alloc.fang), and [std.time](library/std/time.fang).
- [tests/benchmark.py](tests/benchmark.py) generates and times comparable source checks and hosted builds.
- [tests/cli.rs](tests/cli.rs) exercises source checking, ELF and execution, diagnostics, and output preservation.
- [examples/buffer.fang](examples/buffer.fang) demonstrates explicit allocation, checked reads and writes, error propagation, and Fang tests.
- [examples/kernel](examples/kernel/README.md) contains the Fang serial shell, Multiboot entry, linker script, and QEMU smoke test.

## Session — 2026-12-30

- DONE — Inspected the workspace and wrote the five root project documents. The starting directory contained no project files. `git status --short --branch` and `git rev-parse --is-inside-work-tree` reported that it was not a Git repository. Recent Git history was unavailable. The existing empty `.git` directory was left in place.
- DONE — `llvm-config --version --prefix --targets-built` reported LLVM 23.1.7 at `/usr` with X86 enabled. `llvm-config --link-shared --libs core analysis passes target x86codegen` returned `-lLLVM-23`. The local LLVM headers contain `LLVMVerifyModule`, `LLVMRunPasses`, `LLVMCreateTargetDataLayout`, and `LLVMTargetMachineEmitToFile`. The version commands for Rust, Cargo, Clang and LLD reported 1.101.0, 1.101.0, 23.1.7 and 23.1.7 respectively.
- DONE — Reviewed the specification examples against the proposed rules by inspection. Documentation validation checked the expected root files, UTF-8, whitespace, final newlines, heading order, code fences, and relative links including section anchors. `git diff --no-index --check` reported no whitespace errors in the five documents.
- TODO — Verify the proposed pinned Rust and LLVM dependency configuration with a minimal compatibility build after approval. No test now establishes that the binding compiles or that Fang emits native code.

## Session — 2026-12-30 — First native slice

- DONE — Started Stage 0 after the project review response. No Git repository or recent history was accessible in the workspace. The empty `.git` directory was preserved.
- BLOCKED — A separate `cargo run --offline` probe pinned to `llvm-sys` 231.0.6 failed because Cargo had no cached package or index entry. A direct probe of the registry failed DNS resolution. Added the local LLVM C API backend described in FANG-008 and verified it through actual object emission and linking.
- DONE — Added the Rust crate and first compiler pipeline. The driver uses the LLVM X86 baseline CPU, a static relocation model, the LLVM `default<O1>` optimization pipeline with verifier checks before and after, and a separate LLD link. Object-only builds omit the startup shim.
- DONE — `cargo fmt --check`, `cargo check --offline --locked`, and `cargo clippy --offline --locked --all-targets -- -D warnings` passed. `cargo test --offline --locked` and `cargo test --offline --locked --release` each passed 5 unit and 5 integration tests. They cover lexer spans, parser and type errors, duplicate declarations, diagnostic snapshots, distinct ELF output kinds, build reproducibility for the fixture, and process exit status. The 16 text files passed whitespace checks and all 51 relative documentation links resolved.
- DONE — Ran a native executable returning 42 directly and through `fang run`. `llvm-readelf` showed no `PT_INTERP` or `PT_DYNAMIC`. Built a second object with `--emit=obj`, linked it using a Clang-assembled caller-supplied Linux entry and LLD, and observed exit status 37 with no undefined or dynamic symbols. This checks an explicit startup link on Linux x86-64.
- TODO — Extend the frontend and Fang IR with scoped locals and checked `i32` expressions before introducing loan-bearing calls or claiming general ownership support.

## Session — 2026-12-30 — Local bindings and checked arithmetic

- DONE — Added function-scoped `let` and `var`, unit and `i32` annotations or inference, reads, assignment, compound assignment, grouping, and signed arithmetic. The frontend checks name visibility, duplicate bindings, mutability, assignment targets, and types. The parser bounds recursive expression nesting while accepting long flat chains.
- DONE — Fang IR represents the checked operations in evaluation order and each address-free local by its current Copy value. LLVM lowers overflow checks through signed arithmetic intrinsics and guards division and remainder before execution. Optimized native programs trap even when a checked operation's result is unused. Unsupported types, branches, loops, and calls are outside this milestone.
- DONE — `cargo fmt --check`, `cargo check --offline --locked`, and `cargo clippy --offline --locked --all-targets -- -D warnings` passed. `cargo test --offline --locked` and `cargo test --offline --locked --release` each passed nine unit and nine integration tests. Native coverage includes successful compound assignments, signed division and remainder, every arithmetic trap case, unused trapping results, and code after a return. The latter is checked and excluded from execution.
- DONE — A Fang arithmetic object emitted with `--emit=obj` was linked using a Clang-assembled Linux entry and LLD. The executable exited 42 and `llvm-nm -u` found no undefined symbols.
- DONE — Git status and history remained unavailable. Reviewed the changed files against a pre-edit snapshot outside the workspace.

## Session — 2026-12-30 — Booleans and conditionals

- DONE — Added `bool` locals and function returns, boolean logic with short-circuiting, equality for `bool` and `i32`, signed `i32` ordering, and `if`, `else if`, and `else`. Branch-local bindings can shadow names from an enclosing scope. Hosted executables still require unit or `i32` from `main`.
- DONE — Fang IR now has explicit basic blocks and terminators, with typed slots for mutable scalar values and short-circuit results. LLVM emits entry-block allocations for those slots and optimizes the resulting loads and stores. Source in statically skipped paths is still checked. When the frontend cannot establish a condition's value, nonunit return checking considers both outcomes.
- DONE — `cargo fmt --check`, `cargo check --offline --locked`, `cargo clippy --offline --locked --all-targets -- -D warnings`, and `cargo build --offline --locked` passed. `cargo test --offline --locked` and `cargo test --offline --locked --release` each passed 12 unit and 12 integration tests. Coverage includes branch joins, nested shadowing, missing returns, skipped and evaluated traps, and invalid hosted signatures. A separate native smoke test matched 96 deterministic boolean and short-circuit expressions to a reference evaluator.
- DONE — Emitted an object containing a conditional, linked it with a caller-supplied Linux entry and LLD, and observed exit status 42 with no undefined symbols.
- DONE — Git metadata remained unavailable. Reviewed the changed files against a pre-edit snapshot outside the workspace. The 11 changed text files passed whitespace checks and all 59 local documentation links resolved.

## Session — 2026-12-30 — While loops

- DONE — Added `while`, `break`, and `continue`. Each iteration reevaluates the boolean condition and initializes body locals on entry. Loop transfers select the innermost enclosing loop and are diagnosed outside a loop.
- DONE — Lowered loops with the existing Fang IR blocks and jumps. Normal body completion and `continue` return to the condition header. `break` reaches the loop exit. When a condition is known to be true, only a reachable break creates a fallthrough exit. Source in skipped paths is still checked.
- DONE — `cargo fmt --check`, `cargo check --offline --locked`, `cargo clippy --offline --locked --all-targets -- -D warnings`, and `cargo build --offline --locked` passed. `cargo test --offline --locked` and `cargo test --offline --locked --release` each passed 15 unit and 16 integration tests. Coverage includes zero iterations, nested transfers, body-local initialization, return paths, and an arithmetic trap reached on a later condition evaluation.
- DONE — Linked a loop object with a caller-supplied Linux entry and LLD. The executable exited 42 with no undefined symbols. A separate native executable with no reachable loop exit ran until the smoke test terminated it.
- DONE — Git metadata remained unavailable. Reviewed the changes against a pre-edit snapshot outside the workspace. Whitespace checks passed for all 8 changed files and all 63 relative documentation links resolved.

## Session — 2026-12-30 — Direct function calls

- DONE — Added direct calls to same-file zero-argument functions returning unit, `i32`, or `bool`. A signature pass resolves forward and recursive references. Local bindings take precedence over declarations with the same name, and call results are checked by the existing type rules.
- DONE — Fang IR stores a resolved function ID and optional result temporary per call. LLVM emits the call with the callee's declared return type. Unit calls remain executable instructions, including when their result has no representation.
- DONE — `cargo fmt --check`, `cargo check --offline --locked`, `cargo clippy --offline --locked --all-targets -- -D warnings`, and `cargo build --offline --locked` passed. `cargo test --offline --locked` and `cargo test --offline --locked --release` each passed 18 unit and 19 integration tests. Coverage includes recursive signatures, unit and scalar calls, invalid calls, skipped calls, and traps in callees.
- DONE — Linked a Fang object containing calls with a caller-supplied Linux entry and LLD. The executable exited 42 with no undefined symbols. A separate native fixture reordered a diverging call and a trapping call, verifying left-to-right evaluation.
- DONE — Git metadata remained unavailable. Reviewed the changes against a pre-edit snapshot outside the workspace. Whitespace checks passed for all 10 changed files and all 68 relative documentation links resolved.

## Session — 2026-12-31 — Shared scalar parameters

- DONE — Added default read-only parameters of type `i32`, `bool`, and unit to direct calls. Check source arity and argument types, resolve parameters in the function scope, and reject assignment through a shared parameter. Hosted `main` requires zero source parameters, including when a unit parameter would have no machine argument.
- DONE — Fang IR passes existing scalar places directly and materializes computed arguments in caller-owned slots. Forwarded parameters reuse the received place. Arguments are evaluated left to right, including unit expressions, and nonunit parameters lower to native pointer arguments.
- DONE — In a fresh Cargo target directory, `cargo fmt --check`, `cargo check --offline --locked`, `cargo clippy --offline --locked --all-targets -- -D warnings`, and `cargo build --offline --locked` passed. Both `cargo test --offline --locked` and `cargo test --offline --locked --release` passed 21 unit and 23 integration tests. Coverage includes aliasing shared arguments, reborrowing, temporaries, recursion, nested argument depth, and failure before later arguments are evaluated.
- DONE — Linked an object with a separate Linux assembly caller. The caller passed addresses to the Fang function, verified results of 42 and 31 across a change to the borrowed storage, and exited 42 with no undefined symbols.
- DONE — The cached debug compiler was unreadable after the workspace refresh. `CARGO_INCREMENTAL=0 cargo build --offline --locked` rebuilt the workspace binary, and the clean target directory verified the full build and tests.
- DONE — Git metadata remained unavailable and the pre-edit temporary snapshot did not survive the workspace refresh. Reviewed the applied patches and current source directly. Whitespace checks passed for 18 text files, all 72 local documentation links resolved, and the rebuilt workspace compiler ran a shared-parameter program with exit status 42.

## Session — 2026-12-31 — Exclusive scalar parameters

- DONE — Added explicit `mut` on parameters and arguments. Calls reuse the caller's place, allow shared and exclusive reborrows under the loan rules, and reject conflicting overlapping access during later argument evaluation. The frontend tracks logically distinct unit places even when they carry no storage.
- DONE — An assignment reserves its destination while evaluating its right operand. Reads and shared loans are allowed during that evaluation. Statically skipped paths still receive syntax, mode, mutability, and type checks.
- DONE — Ran `cargo fmt --check`, `cargo check --offline --locked`, `cargo clippy --offline --locked --all-targets -- -D warnings`, and `cargo build --offline --locked` in a fresh Cargo target directory. Both debug and release test suites passed 23 unit and 25 integration tests. An assembly caller saw its initialized value of 22 become 42 after calling Fang.
- IN PROGRESS — The active v0 goal continues through integer and aggregate types, moves and destruction, errors and cleanup, modules and basic library, diagnostics, tooling, and native conformance.

## Session — 2026-12-31 — Integer types

- DONE — Added all specified fixed-width and pointer-width integer types. Literal types follow compatible annotations and operand types without implicit conversion. Arithmetic and explicit conversions retain width, signedness, and trap behavior.
- DONE — `cargo fmt --check` and `cargo clippy --offline --locked --all-targets -- -D warnings` passed. Debug and release test runs each passed 24 unit and 27 integration tests, including contextual typing, unsigned arithmetic, signed minimum and maximum values, and conversion traps.

## Session — 2026-12-31 — Floating-point values and characters

- DONE — Implemented `f32` and `f64` literals, arithmetic, comparisons, and checked conversions to integers. Character literals accept one Unicode scalar and support explicit checked conversions from `u32`. The lexer recognizes quoted strings and their escapes.
- DONE — Debug and release test runs each passed 24 unit and 30 integration tests. They covered rounding, NaN comparisons, arithmetic, invalid escapes, and native float and character conversion traps. Clippy passed.

## Session — 2026-12-31 — Structs and projections

- DONE — Added nominal structs, `copy struct`, named initializers in source evaluation order, field access and mutation, and first-class struct storage and returns. Structs support forward declarations, reject recursive by-value layouts and oversized objects, and share one borrow root across their field places.
- DONE — `cargo fmt`, `cargo check --offline --locked`, and `cargo clippy --offline --locked --all-targets -- -D warnings` passed. Debug and release each passed 24 unit and 32 integration tests, including native nested aggregates, copied records, temporary projections, field reborrowing, and invalid declarations and loans. Reduced frontend stack use so the existing nested call limit remains tested.
- IN PROGRESS — Add explicit moves, track use after move, and validate reaching control-flow edges before implementing cleanup and error handling.

## Session — 2026-12-31 — Ownership, tagged values, and cleanup

- DONE — Added explicit moves for whole owned bindings and fresh move-only values, revival by whole assignment, use-after-move diagnostics, and reaching-edge state checks for conditionals, short-circuit expressions, loops, and match arms.
- DONE — Added enum and result layout, constructors, exhaustive match with borrowed or owned payloads, exact error propagation through `?`, and `defer` and `errdefer` on the appropriate lexical exits. Cleanup captures resolve during registration and prevent moving captured bindings while pending.
- DONE — `cargo fmt --check`, both Cargo test profiles, and Clippy with warnings denied passed through this slice. Each profile ran 24 unit and 38 integration tests.

## Session — 2026-12-31 — Views and compiler tooling

- DONE — Added array values, checked indexing, exact element typing, borrowed slice conversion and forwarding, and UTF-8 string views usable directly with shared parameters and `len`. Targeted integration tests passed for execution, index traps, and rejected views.
- DONE — `fang test` discovers tests, excludes them from ordinary native builds, and launches each test in a separate process. `fang fmt` preserves lexical tokens, comments, and literals and supports `--check`. Targeted integration tests for both commands passed.

## Session — 2026-12-31 — Modules and Linux library surface

- DONE — Added root-relative imports, nominal type identity across source files, public visibility, private-type leak checks, and diagnostics with file-specific locations. Added built-in `core.math` and hosted `std.io`.
- DONE — Targeted native tests passed for module calls, deterministic output, UTF-8 stdout, and rejecting hosted imports in freestanding mode.
- IN PROGRESS — Verify the complete module suite and extend Stage 0 with the proposed unsafe pointer operations and scalar C ABI. Explicitly linked objects and an independent C fixture will exercise both call directions.

## Session — 2027-01-01 — V0 completion audit

- DONE — Verified function values through direct and indirect calls, raw pointer checks, and scalar C ABI declarations. The independent Clang fixture passed in both call directions. A freestanding Fang object linked against caller-supplied startup code, exited with status 42, and had zero undefined symbols after linking. Hosted large aggregate copies also linked without libc.
- DONE — Matched the documented grammar for commas surrounded by line breaks in brace lists. Checked projected roots before effectful index evaluation. Kept long call postfix chains flat to prevent recursive stack exhaustion. Regression tests cover all three fixes, diagnostic suggestions, and trap termination with cleanup registered.
- DONE — In a fresh target directory with incremental compilation disabled, `cargo fmt --check`, `cargo check --offline --locked --all-targets`, and `cargo clippy --offline --locked --all-targets -- -D warnings` passed. `cargo build --offline --locked` and `cargo build --offline --locked --release` passed. Both `cargo test --offline --locked` and `cargo test --offline --locked --release` passed 26 unit and 57 integration tests. LLVM verifies native modules before and after its optimization pipeline.
- DONE — Exercised all eight specification examples with both compiler profiles, including two additional checks that isolated independent errors. Both profiles produced identical ELF output for the cleanup example. In supplementary checks, 144 generated integer operations matched a reference evaluator and 200 generated source inputs completed with expected exit statuses and valid JSON diagnostics.
- DONE — Reviewed compiler and documentation changes directly because the workspace has no usable Git metadata. The SHA-256 identifier of the sorted compiler-input checksum list is `1d6e7a8e4dfeb08b24189a5902a7e2cfc759a364ce4fc24b8cbe687526cbb51d`.

## Session — 2027-01-01 — V1 kickoff

- IN PROGRESS — The v1 goal covers design, implementation, and verification. The first implementation slice is explicit returned borrows. Later slices cover allocation and destruction, library expansion, C interoperability, freestanding links, and compiler performance.
- DONE — Inspected the source tree and coordination documents. The workspace still has no accessible Git history. The existing typed IR, target backend, and test infrastructure are the starting point.
- DONE — Recorded proposed semantics and acceptance criteria in [SPEC.md §18](SPEC.md#18-v1-design-and-acceptance). Each slice will record implementation status and verification separately.

## Session — 2027-01-01 — Borrowed returns

- DONE — Implemented explicit origin declarations, `let name from ...`, and shared and exclusive return statements. Scoped access paths retain the origin loan, and nested reborrows suspend conflicting access. Native indirect calls match the positional origin as part of their function type.
- DONE — Lowered sized borrowed places as pointers and views as descriptors, with Fang IR checks for each ABI. Tests cover native identity and mutation, module-private diagnostic paths, checked slice forwarding, and rejected escapes, overlaps, and wrong origins.
- DONE — The v0 baseline passed all 83 tests. After the change, `cargo fmt --check`, `cargo clippy --offline --locked --all-targets -- -D warnings`, and both Cargo test profiles passed. Each profile ran 26 unit and 61 integration tests.
- IN PROGRESS — Add opt-in private fields so the allocation layer can preserve invariants across modules. Define the allocator and destruction contract before introducing a public safe buffer.

## Session — 2027-01-01 — Resource ownership foundations

- DONE — Added opt-in private record fields. The targeted native test verified public construction through a module function, access to ordinary public fields, and diagnostic rejection of external private-field projection and record initialization.
- DONE — Measured the verified v0 release compiler before making performance changes. With one warmup and seven runs each, the median was 15.67 ms for `check` on a 207886-byte source with 2000 generated functions and 117.82 ms for `build` on a 41086-byte source with 400 generated functions. The exact workload and comparison will accompany the performance slice.
- IN PROGRESS — Add hooks, structural destruction, and ownership tracking for lexical and temporary values. The safe buffer depends on cleanup working through argument evaluation, results, pattern transfer, and replacement.

## Session — 2027-01-01 — V1 resource, platform, and ABI completion

- DONE — Verified drop hooks and structural destruction through scope exits, loops, whole ownership transfers, replacement, consuming matches, temporary owners, and early error propagation during argument evaluation.
- DONE — Verified the buffer with the hosted Linux allocator and with a Clang-compiled allocator and explicit freestanding entry. The fixtures cover bounds, zero initialization, bulk slice transfers, zero-sized buffers, overflow rejection, callback privacy, allocation failure, and matching release exactly once.
- DONE — Verified `std.time.monotonic` timestamps and rejection of hosted modules from freestanding builds.
- DONE — Verified System V scalar booleans, C record arguments and returns in registers and memory, mixed register classes and register exhaustion, C callback calls in both directions, and direct and indirect variadic imports against independently compiled Clang fixtures. Valid v0 scalar and native function tests also passed.
- DONE — Verified explicit freestanding links, caller-supplied startup, linker-script placement, undefined-symbol errors, preservation of prior artifacts on failure, and static ELF output without an interpreter or dynamic segment.
- DONE — Verified hosted symbol pruning preserves checked rejection of invalid unreachable code, normal native execution, and relocatable object symbol visibility. Measured the result against the verified v0 baseline.

## V1 performance

[tests/benchmark.py](tests/benchmark.py) generates a `check` source with 2,000 functions and 207,886 bytes and a `build` source with 400 functions and 41,086 bytes. Each source also has a shared record-reading helper and `main`. The build workload reaches one generated function from `main`, which isolates the cost of compiling unused functions and exercises hosted pruning. Both actions use the same inputs for all compiler binaries. The script launches a fresh process per measurement, alternates compiler order, uses a warmup per compiler and action, and verifies the built program exits with status 42 outside the timed interval.

Final comparison used 21 measured samples per compiler and action on Linux x86-64, Intel Core i5-14400F, Rust and Cargo 1.101.0, LLVM and LLD 23.1.7. Numbers are wall-clock milliseconds.

| Workload | V0 median (range) | V1 before optimization median (range) | V1 median (range) |
| --- | --- | --- | --- |
| `check` | 15.95 (15.22–27.08) | 16.32 (15.62–20.87) | 16.12 (15.06–19.80) |
| Hosted `build` | 117.50 (108.96–124.45) | 117.93 (114.80–134.08) | 28.27 (23.53–46.06) |

The generated hosted build took 76% less time at the median. The timing ranges for source checking overlap. The benchmark characterizes these workloads.

To repeat the comparison, build each workspace with the same pinned toolchain and use the corresponding release compiler paths.

```sh
python3 tests/benchmark.py --runs 21 /path/to/v0/fang /path/to/v1/fang
```

The v0 baseline binary used for this comparison had SHA-256 `d5c2a922ea8e64c2e660663c057ed8a136b045d2c7a804476358c611ad4e0182`. The v1 release binary used for the comparison had SHA-256 `7e74e9d15641bb1b399ca6657640235f25269c4b77a1c12cb609f6ca84f8af15`.

## Session — 2027-01-01 — V1 acceptance

- DONE — With a fresh target directory and `CARGO_INCREMENTAL=0`, ran `cargo fmt --check`, `cargo check --offline --locked --all-targets`, `cargo clippy --offline --locked --all-targets -- -D warnings`, `cargo build --offline --locked`, and `cargo build --offline --locked --release`. All passed.
- DONE — `cargo test --offline --locked` and `cargo test --offline --locked --release` each passed 26 unit and 72 integration tests. These suites include diagnostic snapshots, invalid ownership and ABI cases, and LLVM module verification before and after optimization.
- DONE — Both bootstrap profiles passed all 12 specification examples, two isolated rejection checks, and `fang fmt --check` on each of the three new pinned library modules. Both profiles emitted identical native ELF output for the cleanup example.
- DONE — Checked whitespace in 34 text files, all 124 relative documentation links, and uniqueness of all 26 design decision identifiers. The workspace release binary matched the clean release binary byte for byte.
- DONE — Reviewed the compiler, library, tests, and coordination documents directly. Git status and history remain unavailable in this workspace. The SHA-256 of the sorted v1 compiler-input checksum list is `c9aed3049abad57c6800f79418f33c48112c71258f476940077e1e8559211783`.

## Session — 2027-01-01 — Buffer example and v2 proposal

- DONE — Added [examples/buffer.fang](examples/buffer.fang). Both compiler profiles passed `fang fmt examples/buffer.fang --check` and `fang check examples/buffer.fang`. In both profiles `fang run examples/buffer.fang` printed `Wrote and read back byte 42.` with exit status zero, and `fang test examples/buffer.fang` passed the round-trip and out-of-bounds tests.
- DONE — Drafted [SPEC.md §19](SPEC.md#19-v2-proposal-for-stored-borrows) and recorded FANG-027 as proposed. Implementation remains pending. The proposal covers explicit shared fields, whole-holder moves, loan release during cleanup, and acceptance tests.
- DONE — `cargo fmt --check` and `cargo check --offline --locked --all-targets` passed. `cargo test --offline --locked --release` passed 26 unit and 72 integration tests. Reviewed the changed files directly because Git status and recent history were unavailable.

## Session — 2027-01-01 — Local stored borrows

- DONE — Implemented contextual `ref T` fields and `field from place` initializers for immutable local holders. Whole-holder moves preserve the original shared loans. Exit cleanup releases the loans after owned fields are destroyed. The existing LLVM backend lowers the addresses through Fang IR.
- DONE — Added native coverage for multiple origins, field type inference, whole-holder moves, use after loan release, and cleanup on scope exit, `return`, `break`, `continue`, and `?`. Rejection checks exercise pending and active loan conflicts, invalid holders and origins, attempted escapes, join disagreements, and source-located human and JSON diagnostics.
- DONE — With a fresh target directory and `CARGO_INCREMENTAL=0`, `cargo fmt --check`, `cargo check --offline --locked --all-targets`, `cargo clippy --offline --locked --all-targets -- -D warnings`, and debug and release builds passed. `cargo test --offline --locked` and `cargo test --offline --locked --release` each passed 26 unit and 75 integration tests.
- DONE — Both clean compiler profiles ran the positive example in §19 with exit status 42 and rejected the negative example with `FNG0022` and a related loan location. Rebuilt the workspace release compiler and verified `hello.fang` and the two buffer example tests.
- DONE — Reviewed the changed source, documentation, and native fixtures. Git status and history remain unavailable. The SHA-256 of the sorted compiler-input checksum list is `df1d86c9e6b65426b207e9e8cbbb938c02989c2f729081c66d3701ce14517c53`.

## Session — 2027-01-01 — V2 acceptance

- DONE — Added explicit AArch64 and RISC-V freestanding targets. Independent Clang objects linked against Fang-produced objects. Tests verified ELF architecture and type, the RISC-V LP64D flag, entry addresses, absence of unresolved symbols, and diagnostic rejection of unsupported profiles and foreign types. AArch64 and RISC-V user-mode runners were unavailable, so their execution assertions did not run.
- DONE — Added seeded property tests and an exact replay path. A fixture failed at its expected generated input, reproduced the same structured diagnostic with a single-case invocation, and checked that the runner continued to subsequent tests.
- DONE — Added integer bitwise operators, checked shift counts, and the portable `core.bytes` endian codecs. Native property cases verified both encodings and that a failed store leaves the destination intact.
- DONE — Added shared holder parameters and named producers using `-> move Holder from source`. Native tests verified construction across modules, whole-holder moves, forwarding, shared indirect readers, and rejection of unresolved or conflicting origins.
- DONE — With a fresh target directory and `CARGO_INCREMENTAL=0`, `cargo fmt --check`, `cargo check --offline --locked --all-targets`, `cargo clippy --offline --locked --all-targets -- -D warnings`, and clean debug and release builds passed. `cargo test --offline --locked` and `cargo test --offline --locked --release` each passed 26 unit and 82 integration tests.
- DONE — Both compiler profiles passed all 16 specification examples and formatter checks on `core.bytes`, `core.mem`, `std.alloc`, and `std.time`. The workspace release binary matched the clean release binary. `hello.fang` printed its greeting and both tests in `examples/buffer.fang` passed.
- DONE — Repeated the hosted benchmark with 15 samples per compiler against the snapshot taken before the remaining v2 changes. Median `check` time was 17.36 ms before and 17.46 ms after. Median hosted `build` time was 29.37 ms before and 29.26 ms after.
- DONE — Reviewed changes against the workspace snapshot. Git history was unavailable. The SHA-256 of the sorted v2 compiler-input checksum list is `62dc4bfd944fc4dad1cab0f9303104b5a7fe8b8b1c181f459646c09230605a32`.

## Session — 2027-01-01 — V0–V2 completion audit

- DONE — Rechecked the delivered v0 compiler and language core, v1 borrows, destruction, allocator and ABI, and v2 stored borrows, property replay, bitwise operations, byte codecs, and cross-target output. Self-hosting stages 2–5 are separate from these release milestones.
- DONE — Fixed a CLI parsing conflict where `--exact --json` interpreted the test name as the global diagnostics switch. Added tests for the literal name with human and JSON diagnostics.
- DONE — Changed the independent cross fixtures to pass a runtime integer into Fang from the assembly entry. Added `FANG_REQUIRE_CROSS_EXECUTION=1` to require QEMU checks and reused the fixture timeout for execution.
- DONE — Ran a supplementary, bounded instruction-level check on the linked ELF binaries using LLVM's disassembly and separately modeled instruction semantics. Both target architectures and compiler profiles produced status 42 for input 17, status 46 for input 23, an overflow trap for input 1073741824, and status 1 for a mismatched C marker. This checks the recorded instruction paths. The normal integration runners independently model the full guest and Linux user-mode environment. [Arm condition flags](https://developer.arm.com/community/arm-community-blogs/b/architectures-and-processors-blog/posts/condition-codes-1-condition-flags-and-codes) · [RISC-V RV64I](https://docs.riscv.org/reference/isa/unpriv/rv64.html)
- DONE — In a clean target directory with incremental compilation disabled, ran `cargo fmt --check`, `cargo check --offline --locked --all-targets`, `cargo clippy --offline --locked --all-targets -- -D warnings`, and debug and release builds. Both `cargo test --offline --locked` and `cargo test --offline --locked --release` passed 26 unit and 83 integration tests. Both compiler profiles passed all 16 specification examples and four library formatter checks. The rebuilt workspace release binary matched the clean release binary and ran Hello World and the buffer tests.
- BLOCKED — `FANG_REQUIRE_CROSS_EXECUTION=1 cargo test --offline --locked --release --test cli cross_targets_emit_and_link_freestanding_elf` stopped at the missing `FANG_QEMU_AARCH64` runner. Neither architecture's runner was found on PATH or in the package cache. Requests to the Arch Linux and Debian package hosts failed DNS resolution.
- DONE — Reviewed changes against the pre-audit snapshot. Git metadata remains unavailable. The SHA-256 of the sorted compiler-input checksum list is `539a3108583e74ae62c623e2be80d696c445f8d25554c2f1898642097deb261e`.

## Session — 2027-01-01 — Retry cross-target runtime acceptance

- DONE — Re-ran `cargo test --offline --locked --release --test cli cross_targets`. Both cross-target compilation and static linking tests passed.
- BLOCKED — Re-ran the required runtime gate. It exited with status 101 because `FANG_QEMU_AARCH64` was unset. Neither runner was available on PATH or in the local package caches. The regular download of Arch Linux's `qemu-user-static` package failed DNS resolution. The sandbox approval policy rejected an escalated download of the package and its signature into `/tmp`. Full runtime verification still requires both runners. [Arch Linux package](https://archlinux.org/packages/extra/x86_64/qemu-user-static/)

## Session — 2027-01-01 — Prepare GitHub publication

- DONE — Prepared 41 compiler source, library, test, example, and project files for the requested [Fang-Lang repository](https://github.com/KananMajidzada/Fang-Lang). In the temporary Git snapshot, `git diff --cached --check`, `cargo check --offline --locked --all-targets`, and `cargo fmt --check` passed. The snapshot preserves the recorded v2 verification status.
- BLOCKED — The workspace has read-only, empty Git metadata and no configured commit identity. `git ls-remote` could not resolve GitHub. Remote history and write access require an authenticated connection before publishing. No remote changes were made.

## Session — 2027-01-01 — Project README and logo

- DONE — Added a [README](README.md) with the supplied [Fang logo](docs/assets/fang-logo.jpeg), a build guide, runnable examples, an explanation of the language's design, target status, and an index to project documentation.
- DONE — Checked all 25 README links, anchors, and the image path. The stored logo matches the supplied JPEG byte for byte. With the release compiler, the README programs passed `fang check` and ran with exit statuses 0 and 42. Both buffer example tests and `cargo fmt --check` passed.
- BLOCKED — GitHub could not be resolved from the workspace. The README and logo are part of the local publication snapshot.
- BLOCKED — The requested push was authorized. A fresh `git ls-remote` for `HEAD` and the remote branches failed DNS resolution. The 43-file snapshot remains staged locally, and the destination history is unverified.

## Session — 2027-01-01 — Prepare the local publication commit

- DONE — Verified that all 43 publication files matched the workspace before updating this record. `cargo fmt --check` and `cargo check --offline --locked --all-targets` passed.
- BLOCKED — A new GitHub remote probe failed DNS resolution. The workspace root still has no usable Git metadata. Resume publication from the separate snapshot with a verified remote branch and authenticated access.

## Session — 2027-01-01 — Close cross-target runtime acceptance

- DONE — The publishing clone records `fc870a4` as an `update by push` for `origin/main` of `KananMajidzada/Fang-Lang`. The compiler workspace still has no usable Git metadata, and its direct GitHub DNS probe failed.
- DONE — QEMU 11.2.0 was available at `/usr/bin/qemu-aarch64-static` and `/usr/bin/qemu-riscv64-static`. Set `FANG_QEMU_AARCH64` and `FANG_QEMU_RISCV64` to those paths and `FANG_REQUIRE_CROSS_EXECUTION=1`. `cargo test --offline --locked --release --test cli cross_targets` passed both tests. The statically linked Fang and C fixtures exited 42 on each target.
- DONE — With the same environment, `cargo fmt --check`, `cargo check --offline --locked --all-targets`, and `cargo clippy --offline --locked --all-targets -- -D warnings` passed. `cargo test --offline --locked --quiet` and `cargo test --offline --locked --release --quiet` each passed 26 unit and 83 integration tests.
- DONE — Extracted an archive of the publishing clone's `origin/main` into an empty directory and ran `CARGO_INCREMENTAL=0 cargo build --offline --locked --release`. The README program printed `Hello, world!`, both buffer example tests passed, and the release suite passed all 109 tests with QEMU execution required.
- DONE — Updated the local README, changelog, and FANG-028 verification status. The documentation changes follow the initial GitHub push.

## Session — 2027-01-01 — V3 static libraries

- DONE — Checked workspace status and recent publishing-clone history. Root Git metadata remains unavailable. The publishing clone was clean at `fc870a4`, and V3 changes were reviewed against a local pre-edit snapshot that included the QEMU documentation follow-up.
- DONE — Specified and implemented `fang build --emit=staticlib` with deterministic indexed ELF archives, internal linkage for Fang-native functions, existing C ABI exports, and atomic replacement of the output. Documented the LLVM archiver requirement and the explicit archive link inputs. [V3 specification](SPEC.md#21-v3-static-libraries)
- DONE — With a fresh `CARGO_TARGET_DIR`, `CARGO_INCREMENTAL=0`, and QEMU 11.2.0 explicitly required for both cross targets, ran `cargo fmt --check`, `cargo check --offline --locked --all-targets`, `cargo clippy --offline --locked --all-targets -- -D warnings`, and `cargo build --offline --locked` with and without `--release`. Both test profiles passed 26 unit and 85 integration tests using `cargo test --offline --locked --quiet` with and without `--release`.
- DONE — Verified byte-identical archives across output paths, independent library symbol isolation, Fang and C consumers, and preservation of artifacts after invalid source and archiver failures. The AArch64 and RISC-V archive-backed programs linked Fang and C objects and exited 42 under QEMU. Both profiles passed all 18 specification examples, both README programs, and both buffer example tests. The rebuilt workspace release compiler matched the clean release binary byte-for-byte.
- DONE — Reviewed the eight changed files, checked their diff for whitespace errors, and verified 155 local documentation links and asset references.

## Session — 2027-01-01 — Independent V0–V3 recheck

- DONE — Matched the milestone scopes to the compiler tests and reran `cargo fmt --check`, `cargo check --offline --locked --all-targets`, `cargo clippy --offline --locked --all-targets -- -D warnings`, `cargo build --offline --locked`, and `cargo test --offline --locked`. The fresh target directory used `CARGO_INCREMENTAL=0`. The build and test commands also passed with `--release`. Each profile passed 26 unit and 85 integration tests.
- DONE — Ran both suites with QEMU 11.2.0, `FANG_QEMU_AARCH64=/usr/bin/qemu-aarch64-static`, `FANG_QEMU_RISCV64=/usr/bin/qemu-riscv64-static`, and `FANG_REQUIRE_CROSS_EXECUTION=1`. With each runner removed in turn, the strict release test failed with status 101 and identified the missing runner as expected.
- DONE — Both profiles passed all 18 specification examples, three isolated diagnostic rejections, both README examples, both buffer tests, and `fang fmt --check` for all six pinned library modules. The cleanup executable and example archive matched byte-for-byte across profiles. The workspace release compiler matched the fresh release build.
- DONE — Repeated `python3 tests/benchmark.py --runs 21` against a release compiler built from the publishing clone's `fc870a4`. The V2 and V3 check medians were 15.91 ms and 16.06 ms. Hosted build medians were 31.37 ms and 34.00 ms, with overlapping measured ranges. The two compilers produced byte-identical executables for that build workload.
- DONE — The sorted compiler-input checksum list hashes to `73098e66776cc80993cdaa0b226cd8c94067747a4112c25f320da24a7731b73d`. The recheck found no outstanding issue within the documented scope. The publishing clone still records `fc870a4` as its `origin/main`, and the V3 tree is local. [Deferred features](SPEC.md#16-explicitly-deferred-features)

## Session — 2027-01-01 — V4–V6 and the Fang kernel

- DONE — V4 added stderr, owned files with explicit close, portable UTF-8 utilities, and allocator-explicit buffer resizing. Tests cover binary I/O, wrong descriptor modes, missing files, invalid paths, bounds, failed allocation, valid and malformed UTF-8, and exactly-once releases across successful resizes. Both compiler profiles also passed 256 supplementary UTF-8 cases checked against Python's decoder. [V4 specification](SPEC.md#22-v4-standard-library)
- DONE — V5 added `fang version`, `fang test --summary=json`, and `fang build -g`. Verified JSON output and failure diagnostics, DWARF verification with `llvm-dwarfdump`, and source line entries from imported modules. Built and tested an extracted source preview. [V5 specification](SPEC.md#23-v5-developer-tools)
- DONE — V6 added Linux x86-64 shared libraries through LLVM PIC and LLD. Verified direct linking and `dlopen` from C, exported C definitions, hidden support symbols, unresolved-symbol rejection, and output preservation on a failed link. [V6 specification](SPEC.md#24-v6-shared-libraries)
- DONE — Ran `cargo fmt --check`, `cargo check --offline --locked --all-targets`, `cargo clippy --offline --locked --all-targets -- -D warnings`, and offline locked builds and tests in both profiles. Each test profile passed 26 unit and 90 integration tests with `FANG_REQUIRE_CROSS_EXECUTION=1` and QEMU 11.2.0 for AArch64 and RISC-V. The 18 specification examples, buffer tests, and library and kernel formatter checks passed.
- DONE — Ran `sh examples/kernel/kernel.sh test` with both bootstrap profiles. QEMU system 11.2.0 booted the kernel, accepted the documented commands and backspace handling, and returned the expected virtual halt status. The ELF has no undefined symbols. [Kernel example](examples/kernel/README.md)
- BLOCKED — `sh examples/kernel/kernel.sh window` reached QEMU's GTK launch, which failed initialization. Connections to both desktop sockets returned `Operation not permitted`. The normal desktop launcher remains available in the example.
- DONE — Verified the publishing clone was clean at `fc870a4` before this work. Root Git history remains unavailable. The V4–V6 implementation and source preview are local.

## Session — 2027-01-01 — Kernel shell cleanup

- DONE — Simplified the boot banner and help, and added Kanan Majidzada to the kernel's `version` output. Centralized line editing and handled CRLF as one line ending.
- DONE — `fang fmt --check` and `fang check --freestanding` passed for the kernel source. Ran the exact serial transcript test under QEMU using both debug and release compilers. It verified the banner, version credit, CR, LF, CRLF, backspace, empty echo, unknown command, clear, and halt. `llvm-nm --undefined-only` found no undefined kernel ELF symbols.
- DONE — `cargo fmt --check`, `cargo check --offline --locked --all-targets`, and `cargo test --offline --locked --quiet` passed. The release suite passed too. Each profile ran 116 tests with AArch64 and RISC-V QEMU execution required. Root Git metadata remains unavailable and the publishing clone was clean at `fc870a4`.
- BLOCKED — Retried the QEMU `window` launcher. GTK initialization still fails in this workspace. [Kernel guide](examples/kernel/README.md)

## Session — 2027-01-01 — Prepare the V3–V6 GitHub update

- DONE — Compared with the clean publishing clone at `fc870a4` and prepared a 53-file update on top of that commit. The update contains V3–V6, the current kernel and documentation, and the repository's existing license. The local checkout path is recorded in `target/github-update-path`.
- DONE — From the prepared checkout, ran `cargo fmt --check`, `cargo check --offline --locked --all-targets`, `cargo clippy --offline --locked --all-targets -- -D warnings`, and `cargo build --offline --locked` with and without `--release`. Both profiles passed 116 tests with AArch64 and RISC-V QEMU execution required. Both compiler builds passed the kernel QEMU smoke test. The staged diff passed `git diff --cached --check`.
- BLOCKED — `git ls-remote` could not resolve `github.com` from this workspace. The update remains local and can be pushed from a terminal with authenticated GitHub access.

## Session — 2027-01-01 — Source comments

- DONE — Confirmed that the publishing checkout records `f3f10e7` on `origin/main` from a push. Shortened comments in the compiler and kernel and replaced the outdated description of stored-borrow holders.
- DONE — Compared the 14 edited source files with `f3f10e7` after removing comment lines. The remaining lines matched byte for byte. The staged diff passed `git diff --cached --check`.
- DONE — `cargo fmt --check`, `cargo clippy --offline --locked --all-targets -- -D warnings`, and both offline locked test profiles passed. Each profile ran 116 tests with cross-target QEMU execution required. The kernel formatter check and QEMU smoke test passed.
- BLOCKED — The GitHub remote probe could not resolve `github.com` from this workspace. The checkout at `target/github-update-path` can be used from a terminal with GitHub access.

## Reproduce the current bootstrap

Use Rust and Cargo 1.101.0, LLVM 23.1.7 with `llvm-config`, X86, AArch64, and RISCV code generation and its loadable shared library, and LLD 23.1.7 on Linux x86-64. Set `LLVM_CONFIG` to a different `llvm-config` executable path if needed and `FANG_LLD` to the LLD path if `ld.lld` is unavailable on PATH. `cargo build --offline --locked` builds `target/debug/fang`. The LLVM C API path uses no Cargo dependencies. The conformance suite also uses Clang and llvm-nm 23.1.7. Set `FANG_CLANG` to the Clang executable if needed. Set `FANG_QEMU_AARCH64` and `FANG_QEMU_RISCV64` to user-mode QEMU executables to run the optional cross-target execution assertions.

Static library output and its conformance tests use `llvm-ar` 23.1.7. Set `FANG_LLVM_AR` if the executable is outside PATH. Debug-info tests also use `llvm-dwarfdump`, and shared-library conformance uses a hosted Linux C linker and dynamic loader. The [kernel test](examples/kernel/README.md) uses `qemu-system-x86_64` separately from the two cross-target user-mode runners.

To package a committed preview, archive that revision with a versioned prefix and deterministic gzip metadata. Extract into a clean directory and run the checks below. The local preview was assembled from the same project files plus the publishing repository's existing license, with sorted paths and normalized archive metadata.

```sh
mkdir -p target
git archive --format=tar --prefix=fang-0.6.0-dev/ HEAD | gzip -n > target/fang-0.6.0-dev.tar.gz
```

```sh
cargo fmt --check
cargo check --offline --locked --all-targets
cargo clippy --offline --locked --all-targets -- -D warnings
cargo build --offline --locked
cargo build --offline --locked --release
cargo test --offline --locked
cargo test --offline --locked --release
```

With both runner paths available, require the cross-target runtime assertion explicitly.

```sh
FANG_QEMU_AARCH64=/path/to/qemu-aarch64 \
FANG_QEMU_RISCV64=/path/to/qemu-riscv64 \
FANG_REQUIRE_CROSS_EXECUTION=1 \
cargo test --offline --locked --release --test cli cross_targets_emit_and_link_freestanding_elf
```

A source file containing `fn main() -> i32 { return 42 }` can be checked with `target/debug/fang check answer.fang` and built with `target/debug/fang build answer.fang -o answer`. Running `target/debug/fang run answer.fang` returns process status 42.

To reproduce the compiler-input identifier, run this from the repository root.

```sh
{ printf '%s\n' Cargo.lock Cargo.toml build.rs; rg --files src library; } |
    LC_ALL=C sort | xargs sha256sum | sha256sum
```

## Next task and how to resume

Review a small generics proposal next, including ownership modes, Copy constraints, and code generation. Later milestones can extend hosted targets and start self-hosting under the criteria in §13. [Unresolved design questions](SPEC.md#17-unresolved-design-questions)
