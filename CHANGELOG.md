# Changelog

## Unreleased

- Simplified the kernel shell output, credited Kanan Majidzada in `version`, and fixed duplicate prompts on CRLF input.
- Added Linux x86-64 shared libraries with C ABI exports and position-independent code.
- Added `fang version`, `fang test --summary=json`, and DWARF source line tables through `fang build -g`.
- Added stderr, owned file descriptors, UTF-8 validation and byte access, and explicit buffer resize.
- Added a freestanding Fang kernel with a QEMU boot and serial-shell smoke test.
- Added `fang build --emit=staticlib` for deterministic static archives with C ABI exports on Linux x86-64, AArch64, and RISC-V.
- Added a project README with the Fang logo, runnable examples, and a guide to the language and compiler documentation.
- Fixed exact test selection for names such as `--json`.
- Added explicit freestanding AArch64 and RISC-V ELF objects and static executable links, with QEMU execution tests for both targets.
- Added seeded property tests with exact-name selection and single-case replay.
- Added fixed-width integer bit operations and checked little-endian and big-endian byte codecs.
- Added shared holder parameters and named native functions that return a holder from an explicit origin.

- Added shared stored borrows in local struct fields, explicit whole-holder moves, and diagnostics for escaping holders or conflicting access to the borrowed source.
- Added a runnable byte-buffer example with Fang tests for reading a written byte and rejecting an out-of-bounds read.
- Added explicit borrowed returns for shared and exclusive places and views. Scoped access paths preserve their origin across direct and indirect native calls.
- Added opt-in private fields, destruction hooks for move-only structs, and automatic cleanup of destructible values on normal and early exits.
- Added native unsafe function types and pointer offsets in unsafe blocks. Added `core.mem` with an explicit allocator and checked owning byte buffers, `std.alloc` with the Linux system allocator, and `std.time` with monotonic timestamps.
- Extended Linux x86-64 C interoperability to booleans, C-layout records by value, typed callbacks, and variadic imports.
- Added freestanding static ELF builds with `--entry`, optional `--linker-script`, and explicitly supplied objects.
- Reduced optimization and machine-code work for hosted links by pruning unreachable internal functions after source and IR checking.

- Fixed brace lists with line breaks before commas, checking of projected roots before index evaluation, and stack exhaustion when reporting invalid long call chains.

- Added typed native function values, explicit raw pointer operations in unsafe blocks, and scalar System V C ABI imports and definitions.
- Added explicit object inputs for static links, Linux freestanding conformance fixtures, and optional hosted memory helpers for LLVM-generated copies and fills.
- Added independent Fang IR validation and source-located test and syntax diagnostics with reliable corrections where applicable.

- Added root-relative imports, public declarations, and cross-file source diagnostics.
- Added pinned `core.math` helpers and hosted stdout printing with explicit results. Added Linux x86-64 freestanding object selection.
- Added `fang test` with process isolation and assertions, and `fang fmt` with token preservation and `--check`.
- Added arrays, checked indexing, shared and exclusive slices, and static UTF-8 string views.
- Added enums, exhaustive matching, tagged results, explicit propagation, and lexical `defer` and `errdefer`.
- Added explicit ownership transfer and reaching-edge checks for moved bindings.

- Added nominal structs, explicit Copy structs, named field initialization, field access, and mutable and shared borrows of field places.
- Added `f32`, `f64`, and Unicode scalar characters with arithmetic, comparisons, or explicit conversions as applicable.

- Added fixed-width and pointer-width integers, contextual literal typing, checked arithmetic, and checked integer conversions.

- Added explicit scalar `mut` parameters and call arguments, stores through exclusive parameters, and diagnostics for conflicting loans.

- Added read-only `i32`, `bool`, and unit parameters with shared borrowing for locals and temporaries, exact argument checks, and forwarding of borrowed parameters.

- Added direct calls to zero-argument functions with unit, `i32`, or `bool` results, including forward references and recursive calls.

- Added `while` loops with scoped locals, `break`, `continue`, and return checking for reachable loop exits.

- Added `bool`, signed `i32` comparisons, equality for `bool` and `i32`, and short-circuit boolean operators.
- Added `if`, `else if`, and `else` statements with lexical scopes, assignment across branches, and return checking for reaching paths.

- Added function-local `let` and `var` bindings with type inference or annotations for unit and `i32`, plus plain and compound assignment to mutable locals.
- Added checked signed `i32` arithmetic, including native traps for overflow, zero divisors, and division or remainder of the minimum value by `-1`.

- Added the first Fang language specification draft, including bootstrap toolchain research, ownership and error-handling proposals, and examples for review.
- Established repository coordination rules, a development progress record, and a design decision log.

- Added the first Linux x86-64 bootstrap slice. `fang check`, `fang build`, and `fang run` support a single source file with zero-argument functions that return unit or an `i32` literal.
- Added native ELF object and executable emission through LLVM, with human-readable and JSON source diagnostics.

## Releases

No releases yet.
