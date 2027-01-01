# Architectural and language decisions

Each entry records a decision as proposed, accepted, rejected, or superseded. Entries are chronological. Acceptance requires project approval. When an accepted decision changes, add a new entry and link it to the superseded decision. [SPEC.md](SPEC.md) defines the language rules and distinguishes approved requirements from proposals.

## 2026-12-30

### FANG-001 — Bootstrap pipeline and approval boundary

**Status** accepted.

- **Problem.** Establish a native compilation path and keep the initial session within the specification milestone.
- **Selected solution.** Use a Rust bootstrap with a Fang frontend and intermediate representation, then LLVM IR, optimization, and native object emission. Start on Linux x86-64 and deliver the specification and coordination documents for review before implementation.
- **Alternatives considered.** Transpilation, starting the bootstrap in Fang, and coding frontend stages before settling their semantics.
- **Reasoning.** The project brief requires direct LLVM compilation, a Rust bootstrap and specification review first.
- **Consequences.** Frontend semantics remain independent of LLVM. Self-hosting follows conformance milestones. Compiler implementation awaits approval.
- **Specification.** [§1](SPEC.md#1-language-philosophy), [§11](SPEC.md#11-llvm-compilation-architecture), [§13](SPEC.md#13-self-hosting-and-bootstrapping-strategy).

### FANG-002 — LLVM binding and reference toolchain

**Status** proposed.

- **Problem.** Select a maintained Rust binding and reproducible LLVM toolchain without spreading LLVM dependencies across the compiler.
- **Selected solution.** Use `llvm-sys` 231.0.6, LLVM and LLD 23.1.7, and Rust and Cargo 1.101.0 as a reference environment. Contain C API handles, validation, and lowering within the backend. Match the LLVM release and use the shared LLVM library for the compiler.
- **Alternatives considered.** Inkwell for wrapped builder and handle APIs, or direct hand-maintained Rust declarations.
- **Reasoning.** A thin binding uses the same LLVM C API available to a future Fang compiler and already provides LLVM discovery and linkage support. Local tool inspection found the LLVM APIs and X86 support required for the first compatibility check.
- **Consequences.** The Rust backend must audit FFI lifetime and error handling. The pinned crate and installed libraries still need a compatibility build after approval. Generated Fang programs have no dependency on LLVM from this choice.
- **Specification.** [§11.1](SPEC.md#111-bootstrap-dependencies), [§17](SPEC.md#17-unresolved-design-questions).

### FANG-003 — Source structure, values and modules

**Status** proposed.

- **Problem.** Establish a small grammar and type system that can be parsed and reviewed consistently.
- **Selected solution.** Use line-separated statements, explicit struct initializers, nominal aggregate types, local literal inference with checked explicit conversions, and root-relative file imports. Keep the initial modules within an acyclic graph with file-level visibility.
- **Alternatives considered.** Optional statement terminators with general newline continuation, positional struct construction, whole-program inference, and a package manifest for import resolution.
- **Reasoning.** Local syntax and root-relative paths make declarations and dependencies visible while supporting deterministic resolution and formatting.
- **Consequences.** Some multiline expressions require delimiters. Package discovery and wider visibility controls need additional design.
- **Specification.** [§2](SPEC.md#2-lexical-grammar), [§3](SPEC.md#3-syntax-grammar), [§4](SPEC.md#4-type-system), [§9](SPEC.md#9-module-system).

### FANG-004 — Initial ownership and structural cleanup

**Status** proposed.

- **Problem.** Enforce explicit ownership and borrowing with a checkable initial flow model.
- **Selected solution.** Default to shared call-duration loans, use explicit `mut` and `move`, and require opt-in `copy` on nominal Copy types. Check loans conservatively by place root. Require ownership liveness agreement at joins. Destroy live values structurally in reverse order and run lexical cleanup through the same ordered scope mechanism.
- **Alternatives considered.** Inferring Copy from a nominal type's fields, permitting field-disjoint loans initially, and tracking conditional destruction with runtime flags.
- **Reasoning.** A resource wrapper can remain move-only even if its fields are Copy. Whole-root checking and strict joins let the first analyses reject aliasing and double destruction with a small state model.
- **Consequences.** Some safe programs will require reordering or explicit reinitialization. Allocator lifetimes and destructor hooks must be reviewed before approving a safe owning buffer.
- **Specification.** [§4](SPEC.md#4-type-system), [§5](SPEC.md#5-ownership-and-borrowing), [§6](SPEC.md#6-memory-model), [§8](SPEC.md#8-control-flow).

### FANG-005 — Fallible functions and hosted entry

**Status** proposed.

- **Problem.** Define error values, propagation, cleanup, and the process result for a failing operation.
- **Selected solution.** Use `T ! E` with an explicit success or error constructor and exact error-type propagation via `?`. Use exhaustive `match` for local recovery. Limit hosted `main` to unit or `i32`, with an ordinary helper handling operations that propagate. Reserve `??` for review.
- **Alternatives considered.** Automatic conversion from an error to process status, implicit success wrapping, a universal error type, and a dedicated fallback operator.
- **Reasoning.** The called signature exposes failure, and the caller chooses where to propagate or recover. A process exit code is selected explicitly by program code.
- **Consequences.** Fallible helpers need explicit success returns. `errdefer` runs only where an error exits a registered scope. Libraries can define their own nominal error enums.
- **Specification.** [§6](SPEC.md#6-memory-model), [§7](SPEC.md#7-error-handling), [§10](SPEC.md#10-abi-and-interoperability).

### FANG-006 — Initial native ABI and freestanding boundary

**Status** proposed.

- **Problem.** Produce native Linux objects and executables and establish a path to freestanding programs.
- **Selected solution.** Use matching LLVM target settings and LLD, a Linux startup shim with no libc dependency, and a limited scalar and raw-pointer C ABI. Begin freestanding validation with host-architecture object emission and an explicit caller-supplied startup and link fixture.
- **Alternatives considered.** Using a C compiler driver and platform C startup as the normal linker path, specifying aggregate C layout immediately, and starting with a separate bare-metal target.
- **Reasoning.** The first platform can validate native output and the C boundary with a narrow set of ABI types while keeping startup and linking explicit.
- **Consequences.** Aggregate interoperability and a supported bare-metal executable profile remain open. The backend must account for all generated helper symbols in supported configurations.
- **Specification.** [§10](SPEC.md#10-abi-and-interoperability), [§11](SPEC.md#11-llvm-compilation-architecture), [§12](SPEC.md#12-freestanding-compilation).

### FANG-007 — Diagnostic and conformance contracts

**Status** proposed.

- **Problem.** Make diagnostics usable by developers and tools while keeping compiler capability claims verifiable.
- **Selected solution.** Use original-source byte ranges, human-readable messages with related locations, and versioned JSON Lines diagnostics. Verify the same language rules through component tests and end-to-end checks.
- **Alternatives considered.** Text-only diagnostics, a single JSON array per run, and testing only by compiling sample source files.
- **Reasoning.** Stable identifiers, spans, and structured records preserve source context for tools. Component and end-to-end tests catch different classes of regressions.
- **Consequences.** Error identifiers and the schema need explicit compatibility review. The machine-readable behavior of child process output remains open.
- **Specification.** [§11.2](SPEC.md#112-compiler-commands-and-acceptance-checks), [§15](SPEC.md#15-diagnostic-requirements).

### FANG-008 — Bootstrap LLVM C API during offline development

**Status** proposed.

- **Problem.** The initial compatibility build cannot resolve the pinned `llvm-sys` package in the local Cargo cache, and the build environment cannot reach the registry.
- **Selected solution.** The first native slice uses the required calls from the installed LLVM 23.1.7 C API through declarations confined to `src/llvm/ffi.rs`. Cargo checks the installed LLVM version and links its shared library. The backend generates LLVM IR text from typed Fang IR, then uses LLVM APIs to verify and optimize the in-memory module and emit an object.
- **Alternatives considered.** Wait for the pinned crate to become available, or continue frontend work until the binding can be verified.
- **Reasoning.** The build can be reproduced offline with locally available tools and the same versioned LLVM C API discussed in FANG-002. The frontend and its typed IR stay independent of the binding.
- **Consequences.** Local declarations must track the matching LLVM headers. The crate-backed compatibility check remains open. The Stage 0 executable wrapper uses the Linux x86-64 entry ABI with a statically linked process entry point.
- **Specification.** [§10](SPEC.md#10-abi-and-interoperability), [§11.1](SPEC.md#111-bootstrap-dependencies).

### FANG-009 — Straight-line locals and checked arithmetic IR

**Status** proposed.

- **Problem.** Extend the return-only IR to represent local values and arithmetic with explicit failure behavior.
- **Selected solution.** The current straight-line frontend resolves each local to its current Copy value and emits ordered checked `i32` operations. LLVM lowering maps those operations to overflow intrinsics or guarded signed division and remainder, with an explicit trap block.
- **Alternatives considered.** Allocate stack slots for every local or introduce full Fang control-flow and storage analysis for this milestone.
- **Reasoning.** Function-local unit and `i32` values have no observable address in this subset. Tracking the current value preserves copies and assignments, and checked IR operations preserve traps independently of LLVM.
- **Consequences.** Branch joins and addressable places need a representation when control flow or borrowing becomes available. The checked-operation contract remains usable when that representation is added.
- **Specification.** [§4](SPEC.md#4-type-system), [§8](SPEC.md#8-control-flow), [§11](SPEC.md#11-llvm-compilation-architecture), [LLVM arithmetic and trap semantics](https://llvm.org/docs/LangRef.html#arithmetic-with-overflow-intrinsics).

### FANG-010 — Basic blocks and mutable storage

**Status** proposed.

- **Problem.** Preserve initialized locals and evaluation order across conditional branches and short-circuit expressions.
- **Selected solution.** Represent control flow with typed basic blocks and explicit branch, jump, and return terminators. Keep immutable scalar bindings as values and mutable scalars in typed function slots. Merge a short-circuit result through a boolean slot when both outcomes are reachable. Lower slots to LLVM entry-block allocations that can be optimized.
- **Alternatives considered.** Track a separate version of each mutable binding per branch with explicit SSA joins, or place short-circuit result expressions in eagerly evaluated LLVM instructions.
- **Reasoning.** Typed storage gives every access to the same mutable binding a stable destination across joins. Explicit branches keep untaken operations from trapping and let the frontend reason about which paths require returns.
- **Consequences.** A constant condition removes the skipped path from code generation while its source is still checked. The checked arithmetic operations from FANG-009 retain their semantics. Slot layout and addressability need review when the compiler supports borrowing or raw pointers.
- **Specification.** [§4](SPEC.md#4-type-system), [§8](SPEC.md#8-control-flow), [§11](SPEC.md#11-llvm-compilation-architecture), [LLVM memory promotion](https://llvm.org/docs/Passes.html#mem2reg-promote-memory-to-register).

### FANG-011 — Condition headers and loop exits

**Status** proposed.

- **Problem.** Preserve condition evaluation, local initialization, and reachability across loop iterations and nested transfers.
- **Selected solution.** Reuse Fang's existing blocks and jumps with a dedicated condition header. The frontend tracks each enclosing loop's header and exit while checking its body. Back edges and `continue` target the header. A false condition or a reachable `break` makes the continuation after the loop reachable.
- **Alternatives considered.** Add a dedicated IR loop instruction or require a fallthrough return after every loop regardless of its condition.
- **Reasoning.** A dedicated header evaluates the condition without repeating code that precedes the loop. Reusing existing branches preserves the short-circuit and checked arithmetic behavior of the condition. Reachable exits determine whether a return is required after the loop.
- **Consequences.** Lexical visibility and type checking still apply to unreachable body code. Future ownership and cleanup checks need to account for the same back edges and exits.
- **Specification.** [§5](SPEC.md#5-ownership-and-borrowing), [§6](SPEC.md#6-memory-model), [§8](SPEC.md#8-control-flow), [§11](SPEC.md#11-llvm-compilation-architecture).

### FANG-012 — Resolved direct calls

**Status** proposed.

- **Problem.** Resolve zero-argument calls consistently across source order, recursive references, and lexical scopes.
- **Selected solution.** Collect function signatures before checking bodies. Resolve callees through lexical name lookup, then record a function ID in Fang IR. An optional result temporary distinguishes scalar returns from unit returns while keeping unit calls executable.
- **Alternatives considered.** Resolve only earlier declarations or carry unresolved callee names into the backend.
- **Reasoning.** A shared signature table makes forward and recursive references use the same type checks. The backend can use the callee's declaration to emit the matching LLVM call signature. [LLVM call instruction](https://llvm.org/docs/LangRef.html#call-instruction).
- **Consequences.** Future parameter checks can extend the same signature pass. First-class function values and indirect calls require additional type and IR support.
- **Specification.** [§3](SPEC.md#3-syntax-grammar), [§4](SPEC.md#4-type-system), [§9](SPEC.md#9-module-system), [§11](SPEC.md#11-llvm-compilation-architecture).

## 2026-12-31

### FANG-013 — Shared scalar parameters and addressable locals

**Status** proposed.

- **Problem.** Implement default shared scalar borrowing with a calling convention that preserves the identity of a caller's place.
- **Selected solution.** Pass nonunit scalar places as native pointer arguments. Give scalar local bindings typed slots and forward borrowed parameters through their incoming places. Materialize computed arguments in caller-owned slots. Unit participates in arity checking and evaluation and requires no machine argument.
- **Alternatives considered.** Pass Copy scalars by value, or precompute which immutable locals need addresses and keep the rest as frontend SSA values.
- **Reasoning.** The same place can be borrowed twice or forwarded without a copy. Typed slots give both mutable and immutable bindings a consistent path to addressability. The optimizer can promote storage when the address is unobservable. [LLVM memory allocation instruction](https://llvm.org/docs/LangRef.html#alloca-instruction).
- **Consequences.** This refines the immutable-local representation described in FANG-010. The current call convention is internal. Exclusive loans, moves, and escaping references require their own semantics and verification.
- **Specification.** [§4](SPEC.md#4-type-system), [§5](SPEC.md#5-ownership-and-borrowing), [§8](SPEC.md#8-control-flow), [§10](SPEC.md#10-abi-and-interoperability).

### FANG-014 — Scalar loan intervals

**Status** proposed.

- **Problem.** Preserve exclusive access while the caller evaluates later arguments or nested calls.
- **Selected solution.** Track loans by binding root and roll them back at call-expression boundaries. Reserve assignment destinations across right-operand evaluation with reads permitted. Reuse incoming places for reborrows and the existing native pointer convention for `mut`.
- **Alternatives considered.** Check only the final list of argument places, or assign new storage for exclusive parameters.
- **Reasoning.** The evaluation order can expose conflicts before the final argument list exists. Original places preserve mutations and make repeated borrows of the same storage identifiable, even for semantic unit places.
- **Consequences.** This checker covers scalar roots and call-duration loans. Aggregate projections, moves, and escaping references require further implementation and verification.
- **Specification.** [§5](SPEC.md#5-ownership-and-borrowing), [§8](SPEC.md#8-control-flow).

### FANG-015 — Contextual integer literals and checked conversion lowering

**Status** proposed.

- **Problem.** Contextual literal selection must work across nested operators while preserving left-to-right evaluation and exact typed operands.
- **Selected solution.** Propagate type hints through an expression before lowering it. Use signed or unsigned overflow intrinsics for the exact integer width. For integer conversions, widen to a temporary representation that can hold all supported integers and check both target bounds before truncating.
- **Alternatives considered.** Convert expressions implicitly after lowering or use a separate set of conversion rules for each source and target width.
- **Reasoning.** Hints give compatible literal operands their context without evaluating them. A common integer representation keeps narrowing and signedness checks consistent.
- **Consequences.** Pointer-width integers have the current target's 64-bit representation and remain distinct types. Source integer validation applies even when code generation skips an expression.
- **Specification.** [§4](SPEC.md#4-type-system), [§11](SPEC.md#11-llvm-compilation-architecture).

## FANG-016 — Nominal structs and field places

- **Status** Accepted for the bootstrap.
- **Problem** Struct layout and field loans need consistent semantics in checking and native code generation.
- **Selected solution** Resolve nominal struct IDs before lowering functions, validate layout in declaration dependency order, and represent field addresses as projections in Fang IR. Preserve the root of the original place for ownership checks.
- **Alternatives considered** Structural type identity, LLVM type identity in the frontend, and calculating field disjointness for each loan.
- **Reasoning** Nominal IDs preserve type distinctions, and the proposed root-wide rule gives a predictable first implementation. Dependency ordering detects by-value cycles without recursive layout traversal.
- **Consequences** Initializer evaluation follows source order while memory layout follows declaration order. Separate fields of the same root cannot participate in overlapping access when one loan is exclusive.
- **Specification** [Types and layout](SPEC.md#4-type-system) and [Ownership and borrowing](SPEC.md#5-ownership-and-borrowing).

## FANG-017 — Whole-root ownership state and lexical cleanup

**Status** Proposed and implemented in Stage 0.

- **Problem** Transfers, propagation, and pending cleanup can affect bindings shared across control-flow edges.
- **Selected solution** Track moved roots on reaching edges, require agreement at joins, and record cleanup registrations by scope. Resolve captured bindings at registration and lower cleanup on each applicable exit edge.
- **Alternatives considered** Conditional drops, flow-sensitive field splitting, and deferred runtime cleanup stacks.
- **Reasoning** Exact live-state agreement makes ownership errors predictable and removes the need for runtime flags while the language has no custom destruction.
- **Consequences** The checker can reject conditional moves that would require path-dependent destruction. Cleanup has no runtime registry, and multiple exit edges can contain copies of the same lowered cleanup.
- **Specification** [Ownership and borrowing](SPEC.md#5-ownership-and-borrowing), [Memory model](SPEC.md#6-memory-model), and [Error handling](SPEC.md#7-error-handling).

## FANG-018 — V0 library, test harness, and formatting

**Status** Proposed and implemented in Stage 0.

- **Problem** The bootstrap needs reproducible imports, a small hosted and freestanding library surface, isolated tests, and a formatter that understands significant line breaks.
- **Selected solution** Embed the pinned library modules, use a Linux syscall behind explicit stdout result types, link test bodies into one executable and run each in its own process, and verify token preservation after whitespace formatting.
- **Alternatives considered** Host-installed module discovery, mandatory libc for stdout, a single process for all tests, and syntax-tree reprinting.
- **Reasoning** Pinned modules avoid ambient dependency discovery. Process boundaries let subsequent tests run after a trap. Token verification makes formatting sensitive to the actual lexer grammar.
- **Consequences** The bundled I/O surface is stdout on Linux. Test children are spawned independently. Formatting standardizes whitespace while retaining token spellings and comments.
- **Specification** [Control flow](SPEC.md#8-control-flow), [Module system](SPEC.md#9-module-system), and [Compiler commands](SPEC.md#112-compiler-commands-and-acceptance-checks).

## FANG-019 — Linux AMD64 native and C boundaries

**Status** Proposed and verified for the v0 bootstrap.

- **Problem** Support native function values and foreign code without making C the default Fang calling convention or requiring libc.
- **Selected solution** Keep Fang function values on the native loan-bearing convention. Lower explicit C imports and definitions by value using the System V AMD64 ABI and its scalar extension attributes. Require explicit static link inputs for foreign dependencies.
- **Alternatives considered** A single C-like convention for all calls, automatically linking libc, or deferring scalar foreign declarations to v1.
- **Reasoning** Native function values preserve parameter modes. An explicit C boundary makes foreign effects and ABI-compatible scalar types visible.
- **Consequences** C calling convention coverage is limited to the specified scalars and raw pointers. Native Fang function values have an internal ABI. Linux hosted links can discard unused memory helper sections, and freestanding objects leave startup and unresolved helpers to the caller.
- **Specification** [Types](SPEC.md#4-type-system), [Memory model](SPEC.md#6-memory-model), [Interoperability](SPEC.md#10-abi-and-interoperability), and [Freestanding compilation](SPEC.md#12-freestanding-compilation).

## FANG-020 — V0 destruction and validation scope

**Status** Proposed and verified for the v0 bootstrap.

- **Problem** Establish a testable v0 boundary while resource-owning allocation and custom destruction still need design review.
- **Selected solution** Check ownership transfers and cleanup edges in the frontend over the existing structural owned values. Validate Fang IR types, call signatures, storage references, and control-flow targets before LLVM. Verify LLVM IR before and after optimization.
- **Alternatives considered** Adding resource-owning allocation and custom drops to the bootstrap, or relying only on LLVM verification.
- **Reasoning** Structural values have no observable automatic destructor actions in this subset. Explicit lexical cleanup is testable with the current language, and a Fang IR check can identify lowering errors independently of LLVM.
- **Consequences** The v0 library uses nonallocating interfaces. Allocator lifetime, custom destructors, and owning heap containers remain subject to design review. Verification establishes conformance for the tested scope.
- **Specification** [Memory model](SPEC.md#6-memory-model), [Compilation architecture](SPEC.md#11-llvm-compilation-architecture), and [Deferred features](SPEC.md#16-explicitly-deferred-features).

## 2027-01-01

### FANG-021 — Explicit returned borrows

**Status** Proposed for v1.

- **Problem** Expose a returned access path without letting it outlive its referent or bypass the existing loan checks.
- **Selected solution** Name one parameter origin in the return signature. Require explicit scoped binding of the result with `let name from call(…)`, and use `mut` for exclusive access in the signature and return statement.
- **Alternatives considered** Inferred origins, general storable reference values, or implicit borrowing when initializing a local from a function.
- **Reasoning** The function boundary and binding show where the new loan originates and how it is used. Conservative lexical scopes permit verification with the current checker while preserving source compatibility.
- **Consequences** A returned access path has a known origin and lexical end. The first implementation can extend native calls without adding general reference storage or changing owned returns.
- **Specification** [Returned borrows](SPEC.md#181-returned-borrows).

### FANG-022 — Private fields for resource invariants

**Status** Proposed for v1.

- **Problem** An allocator-backed owner needs to control writes to its allocator capability, length, and storage address across module boundaries.
- **Selected solution** Add an opt-in contextual `private` modifier on record fields. Restrict external projection of private fields and external construction of records that contain them.
- **Alternatives considered** Changing default field visibility, introducing library-only resource types, or relying on callers to preserve invariants through public fields.
- **Reasoning** The defining module can mediate creation and updates through checked functions. Existing record field visibility retains its current behavior.
- **Consequences** A public type can hide its storage representation from Fang callers while remaining usable by value. Private field types can remain module-private.
- **Specification** [Allocation and destruction](SPEC.md#182-allocation-and-destruction).

### FANG-023 — Explicit allocator capabilities and owned destruction

**Status** Proposed for v1.

- **Problem** An owning buffer must be able to release its storage after the allocating call and cannot retain a borrow of that call's allocator binding.
- **Selected solution** Retain a by-value allocator capability with callbacks and backing state whose contract covers all capability copies. Define an explicit lexical destruction hook for move-only structs and structural destruction for their containing values.
- **Alternatives considered** Borrowing the allocator in the returned owner, requiring allocator context again at every release, or using a default global heap.
- **Reasoning** A retained capability makes matching deallocation possible after a move. The existing lexical scope order and whole-value liveness rules determine when the owner relinquishes the allocation.
- **Consequences** Safe constructors and private fields enforce buffer invariants. Code that supplies callbacks is responsible for their lifetime and storage contract. The compiler must account for temporary owners as well as named bindings on each exit edge.
- **Specification** [Allocation and destruction](SPEC.md#182-allocation-and-destruction).

### FANG-024 — System V record calls, callbacks, and variadic imports

**Status** Proposed for v1 and verified in the Linux x86-64 bootstrap.

- **Problem.** Interoperate with common C APIs that need records, boolean parameters, callback pointers, and variadic arguments.
- **Selected solution.** Use explicit C-layout struct and function type declarations. Require exact types and an unsafe call context. Classify record arguments and returns in the target backend, including register exhaustion and stack placement. Require variadic arguments in their promoted scalar types.
- **Alternatives considered.** Passing every record by address, trusting LLVM to infer the C record convention from a Fang aggregate, and inserting C argument promotions.
- **Reasoning.** Explicit declarations identify the foreign boundary. ABI classification is target-specific and remains separate from Fang type checking. Explicit trailing types give the programmer control over the contract of each variadic call.
- **Consequences.** Native and C function values are distinct. Foreign parties remain responsible for compatible encodings, pointer validity, callback signatures, and trailing argument types. Tests link and execute independent Clang code in both directions.
- **Specification** [ABI and interoperability](SPEC.md#10-abi-and-interoperability) and [V1 ABI profile](SPEC.md#183-library-c-abi-and-freestanding-profiles).

### FANG-025 — Explicit freestanding executable links

**Status** Proposed for v1 and verified in the Linux x86-64 bootstrap.

- **Problem.** Build a static Linux ELF executable with caller-controlled startup and memory layout through Fang's ordinary driver.
- **Selected solution.** Preserve freestanding object output by default. With `--entry`, pass the supplied entry symbol, optional linker script, and explicit objects to LLD without a compiler startup shim or memory helpers.
- **Alternatives considered.** Require manual object linking for every executable or generate a default startup for freestanding sources.
- **Reasoning.** Explicit configuration lets the caller choose the runtime boundary while reusing the driver's artifact and diagnostic handling.
- **Consequences.** The caller must provide the entry convention and any required symbols. Failed links preserve existing artifacts.
- **Specification** [Freestanding compilation](SPEC.md#12-freestanding-compilation) and [V1 link profile](SPEC.md#183-library-c-abi-and-freestanding-profiles).

### FANG-026 — Prune native functions before hosted optimization

**Status** Proposed for v1 and measured in the Linux x86-64 bootstrap.

- **Problem.** Hosted builds spend substantial optimization and machine-code emission time on native functions that no entry path reaches.
- **Selected solution.** After full semantic and Fang IR validation, use LLVM internal linkage for eligible native functions in hosted links with no supplied objects. Remove unreachable internal definitions before the usual O1 pipeline.
- **Alternatives considered.** Optimize every function before link-time section collection, skip semantic checks on unreachable code, or change the optimization level.
- **Reasoning.** LLD's later section collection cannot recover work already done by LLVM. LLVM can determine reachability from function uses and the explicit entry while keeping all language checks.
- **Consequences.** The optimization applies to hosted executable and test links with compiler-controlled inputs. Native object symbols, externally linked symbols, and C boundaries retain their existing linkage.
- **Specification** [V1 performance and release checks](SPEC.md#184-performance-and-release-checks).

### FANG-027 — Shared borrows in local struct fields

**Status** Proposed for v2 and verified in the bootstrap for local shared holders.

- **Problem.** Store a borrow in a struct while keeping its origin, duration, and escape restrictions visible.
- **Selected solution.** Use `ref T` for a shared borrowed field and `field from place` for its initializer. A local move-only holder owns the loan and can transfer it with an explicit move into an equal or shorter lexical scope.
- **Alternatives considered.** Add general reference values and named lifetimes immediately, let the compiler infer borrowed fields from ordinary initializers, or limit holders to bindings that cannot move.
- **Reasoning.** Field-level syntax identifies borrowed storage and its source. The lexical and local restrictions give cleanup order a small first implementation surface. A whole-holder move preserves the ability to transfer ordinary ownership together with the loans.
- **Consequences.** A stored loan attaches to a local binding root and follows that binding's move state. Scope cleanup releases the loan after structural destruction, and the typed IR uses existing address and place operations. Stored borrows across calls and exclusive fields need separate designs.
- **Specification** [V2 proposal for stored borrows](SPEC.md#19-v2-proposal-for-stored-borrows).

### FANG-028 — Freestanding AArch64 and RISC-V ELF

**Status** Proposed and verified for cross-compilation, static linking, and execution of the freestanding test fixtures under QEMU.

- **Problem.** Extend native LLVM emission beyond the hosted x86-64 architecture without bringing its startup or Linux syscall code to other targets.
- **Selected solution.** Select a target explicitly for freestanding checking and builds. Add AArch64 and RV64GC LP64D ELF targets with caller-supplied startup and fixed-arity integer and pointer C boundaries.
- **Alternatives considered.** Ship new hosted runtimes at the same time or introduce target-specific source dialects.
- **Reasoning.** The 64-bit targets share the tested Fang layout while using their own LLVM machines, linker emulations, and C scalar calling conventions. Static native output can be verified with independent Clang objects.
- **Consequences.** Hosted commands remain on Linux x86-64. Broader foreign ABI coverage and hosted execution on the new targets need separate work.
- **Specification** [Freestanding cross targets](SPEC.md#201-freestanding-cross-targets).

### FANG-029 — Seeded property tests and replay

**Status** Proposed and verified.

- **Problem.** Generate diverse test cases while making a failed input reproducible.
- **Selected solution.** Let a property test declare a single read-only `u64` input. Generate inputs from a fixed seed and case index. Keep process isolation for each case, with exact name selection and single-case replay.
- **Alternatives considered.** Add a Cargo property-testing dependency, run all cases in the same process, or read randomness from the OS.
- **Reasoning.** A fixed generator keeps test inputs reproducible. Process isolation preserves the established behavior after a trap.
- **Consequences.** Test code controls how it maps the input to domain values. Diagnostics report enough information to select the failing case.
- **Specification** [Deterministic property tests](SPEC.md#202-deterministic-property-tests).

### FANG-030 — Fixed-width bitwise operators

**Status** Proposed and verified.

- **Problem.** Express masks, shifts, and byte layout directly in systems programs.
- **Selected solution.** Add equal-typed integer operators for bitwise combination, complement, and shifts. Check the count before emitting a shift, and define the result using fixed-width bits.
- **Alternatives considered.** Supply only width-specific library functions, mask invalid shift counts, or treat left shift as checked multiplication.
- **Reasoning.** Visible operators keep mask and byte-codec code small. Runtime count validation keeps out-of-range shifts out of LLVM's undefined cases.
- **Consequences.** Signed right shift propagates the sign bit. The byte codec shares these operations across little-endian and big-endian encodings.
- **Specification** [Integer bit operations and byte encoding](SPEC.md#203-integer-bit-operations-and-byte-encoding).

### FANG-031 — Shared holders across native calls

**Status** Proposed and verified for shared holder parameters and named producers.

- **Problem.** Let library functions inspect a holder or build one without losing the caller's source lifetime.
- **Selected solution.** Borrow holders through existing shared parameters. Require `-> move Holder from source` for a named producer and verify that every stored field in its returned value derives from that one source.
- **Alternatives considered.** Infer lifetimes from function bodies, attach a different parameter origin to each returned field, or admit general lifetime variables first.
- **Reasoning.** A single explicit origin is sufficient for views into one owner. The compiler can check the declaration, forward it across direct calls, and retain the source loan with the new holder.
- **Consequences.** Returned holders use the native owned-value convention. Indirect producers, exclusive stored fields, and unrelated multiple return origins need additional design.
- **Specification** [Shared stored borrows across native calls](SPEC.md#204-shared-stored-borrows-across-native-calls).

### FANG-032 — Deterministic static libraries with a C interface

**Status** Accepted and verified for V3.

- **Problem.** Distribute native Fang code for linking with independently built programs.
- **Selected solution.** Emit a regular GNU archive with an indexed ELF object. Keep C ABI definitions visible and give ordinary Fang functions internal linkage. Use the LLVM archiver and the driver's existing temporary-output handling.
- **Alternatives considered.** Expose the Fang native ABI, ask callers to package general-purpose Fang objects, or introduce shared libraries and binary module imports in the same milestone.
- **Reasoning.** The target C ABI gives independently compiled code a defined boundary. Internal linkage keeps independent modules' helper symbols from colliding. A single object reuses the existing compilation and optimization pipeline and requires no new Cargo dependency.
- **Consequences.** Consumers declare the foreign symbols and supply archives and any dependencies to the final link. The archive command requires `llvm-ar`. Shared libraries and a stable native Fang binary interface need separate designs.
- **Specification** [V3 static libraries](SPEC.md#21-v3-static-libraries).

### FANG-033 — Explicit file ownership and library growth

**Status** Accepted for V4.

- **Problem.** Provide useful hosted I/O and resizable byte storage within the existing ownership and allocator rules.
- **Selected solution.** Use move-only file descriptors with explicit close results and automatic best-effort cleanup, portable UTF-8 helpers, and buffer resize with an explicit allocator.
- **Alternatives considered.** Default allocation, raw descriptor APIs, and adding a general growable container or string type first.
- **Reasoning.** Caller scratch space makes path storage explicit. Library operations can express ownership and failures using existing syntax.
- **Consequences.** Filesystem support is hosted Linux x86-64. UTF-8 helpers and buffer resize are portable. Resize preserves the original allocation on error.
- **Specification** [V4 standard library](SPEC.md#22-v4-standard-library).

### FANG-034 — Machine-readable tooling and DWARF line tables

**Status** Accepted for V5.

- **Problem.** Expose compiler and test results to tools and locate generated code in Fang sources.
- **Selected solution.** Add explicit version and test-summary commands and opt-in DWARF line tables using frontend statement spans.
- **Alternatives considered.** Overloading the existing diagnostic switch for test output and emitting full debugger variable and type data in the first version.
- **Reasoning.** Independent switches preserve current CLI consumers. Line tables support address lookup and breakpoints within the existing optimized code path.
- **Consequences.** `-g` keeps source paths in artifacts. Summary mode suppresses child output. Variable locations and debugger type data remain future work.
- **Specification** [V5 developer tools](SPEC.md#23-v5-developer-tools).

### FANG-035 — Linux x86-64 shared libraries

**Status** Accepted for V6.

- **Problem.** Link or load independently built Fang code into a hosted process.
- **Selected solution.** Emit PIC with LLVM and link an ELF DSO with LLD. Restrict exports to Fang C ABI definitions and resolve required foreign symbols at link time.
- **Alternatives considered.** Exposing Fang-native symbols, adding a runtime loader to the Fang CLI, and making all linked support symbols public.
- **Reasoning.** Existing C ABI definitions identify the intended interface. A linker export map isolates support objects and unrelated native symbols.
- **Consequences.** The host loader owns dynamic loading. Shared libraries introduce no implicit startup code or libc requirement. Other target profiles and versioned sonames remain separate.
- **Specification** [V6 shared libraries](SPEC.md#24-v6-shared-libraries).
