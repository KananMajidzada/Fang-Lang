<p align="center">
  <img src="docs/assets/fang-logo.jpeg" alt="Fang logo" width="144" height="144">
</p>

<h1 align="center">Fang</h1>

<p align="center">A native systems programming language.</p>

[Quick start](#quick-start) · [Design](#design) · [Commands](#commands) · [Target support](#target-support) · [Project wiki](#project-wiki)

> Everything important is visible where you're looking.

Fang compiles `.fang` source to native code through LLVM. It gives systems programmers direct control over memory, ownership, and the runtime environment. The Rust bootstrap ships with a small library divided into portable `core` modules and hosted `std` modules.

## Quick start

Build the compiler on Linux x86-64 with Rust and Cargo 1.101.0, LLVM 23.1.7 with `llvm-config` and the X86, AArch64, and RISC-V backends, and LLD 23.1.7. The build links LLVM's shared library. [Toolchain details](PROGRESSION.md#reproduce-the-current-bootstrap)

```sh
cargo build --offline --locked --release
```

Save this as `hello.fang`.

```fang
use std.io

fn main() -> i32 {
    return match io.println("Hello, world!") {
        ok(_) => 0
        err(_) => 1
    }
}
```

```sh
./target/release/fang run hello.fang
```

`use std.io` brings `io.println` into scope. The call returns an error value if writing fails, and `main` turns the result into a process exit status. Next, try the [byte-buffer example](examples/buffer.fang) to see explicit allocation, checked memory access, and tests in one file.

## Design

Fang's minimalism is about how much a reader needs to know to understand a line. Ordinary parameters borrow read-only. `mut` grants exclusive access, and `move` transfers ownership. Both are written in the function signature and at the call site.

```fang
fn increment(mut number: i32) {
    number += 1
}

fn main() -> i32 {
    var number = 41
    increment(mut number)
    return number
}
```

`var` makes the binding mutable. `let` makes it immutable. `increment(mut number)` shows that the call can change the caller's value.

- **Memory** uses explicit allocators. Owned values are cleaned up on scope exit. Fang can run without a garbage collector, a mandatory runtime, or libc.
- **Borrowing** uses `from` to name the source of a returned borrow. A named native function that returns a struct containing shared borrows declares `-> move Holder from source`.
- **Errors** are values. `?` propagates an error and `match` handles it locally. `defer` and `errdefer` register cleanup in the scope that needs it.
- **Low-level access** is visible. Raw pointer operations and C calls require an `unsafe` block. Integer operations use exact types and conversions use `as`.

[Ownership and borrowing](SPEC.md#5-ownership-and-borrowing) · [Memory model](SPEC.md#6-memory-model) · [Error handling](SPEC.md#7-error-handling)

## Commands

| Command | What it does |
| --- | --- |
| `fang check FILE` | Check syntax, types, ownership, and borrowing. |
| `fang build FILE` | Build an executable, object, static library, or Linux x86-64 shared library. Use `-g` for DWARF line tables. |
| `fang run FILE` | Build and run a hosted program. |
| `fang test FILE` | Run tests in separate processes. Use `--summary=json` for totals. Property tests support seeded inputs and single-case replay. |
| `fang fmt FILE` | Format source. Use `--check` to check formatting. |
| `fang version` | Print the compiler version. |

Use `--json` for structured diagnostics. [Command reference](SPEC.md#112-compiler-commands-and-acceptance-checks) · [Property testing and replay](SPEC.md#202-deterministic-property-tests)

`fang build --emit=staticlib answer.fang` produces `libanswer.a` using `llvm-ar`. Define the symbols consumers can link with `extern "C" fn` and pass the archive to the final link with `--link-object libanswer.a`. [Static library example](SPEC.md#21-v3-static-libraries)

`fang build --emit=sharedlib answer.fang` produces `libanswer.so` for Linux x86-64. [Shared libraries](SPEC.md#24-v6-shared-libraries)

The [Fang kernel example](examples/kernel/README.md) runs a serial shell in a QEMU window or terminal using the freestanding compiler profile.

## Target support

| Target | Output |
| --- | --- |
| Linux x86-64 | Hosted and freestanding ELF executables, objects, and static libraries. Hosted builds also support shared libraries. |
| Linux AArch64 | Freestanding ELF executables, objects, and static libraries, with a scalar C ABI subset. |
| Linux RISC-V 64 | Freestanding ELF executables, objects, and static libraries for RV64GC with LP64D, with a scalar C ABI subset. |

The freestanding AArch64 and RISC-V fixtures link Fang code from objects and archives and run under QEMU. [Cross-target build options](SPEC.md#201-freestanding-cross-targets) · [Verification record](PROGRESSION.md)

## Project wiki

| Page | Start here for |
| --- | --- |
| [Language specification](SPEC.md) | Syntax, types, ownership, layout, and diagnostics. |
| [Valid and invalid examples](SPEC.md#14-valid-and-invalid-examples) | Small programs and the rules behind common compiler errors. |
| [Compiler architecture](SPEC.md#11-llvm-compilation-architecture) | How the Rust frontend checks Fang source and LLVM emits native code. |
| [Design decisions](DECISIONS.md) | What was chosen, why, and which alternatives were considered. |
| [Development and verification](PROGRESSION.md) | Bootstrap commands, test results, and open work. |
| [Changelog](CHANGELOG.md) | Changes in the current source tree. |
| [Working on Fang](AGENTS.md) | Repository development and coordination rules. |

The compiler lives in [`src/`](src/), the bundled Fang modules in [`library/`](library/), and native conformance tests in [`tests/`](tests/).
