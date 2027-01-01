# Fang language specification

**Status.** Bootstrap specification through v2. Hosted execution uses Linux x86-64, with additional freestanding ELF targets in §20. **Confirmed** identifies requirements established by the project brief. **Proposed** identifies candidate language rules, including the grammar and examples. **Deferred** identifies capabilities outside this draft's initial implementation scope. **Open** identifies questions that need a decision. Approved semantics belong here. See [DECISIONS.md](DECISIONS.md) for decision status and [PROGRESSION.md](PROGRESSION.md) for implementation status.

## 1. Language philosophy

**Confirmed.** Everything important is visible where you're looking. Fang is a native, general-purpose systems language intended for operating systems, game engines, embedded systems, and native applications. It should be fast, predictable, readable, and tractable for humans and tooling. Ownership, mutation, allocation, and error handling are visible at their use sites. Programs can run without garbage collection, exceptions, a mandatory language runtime, or libc.

Fang source files use `.fang`. The compiler executable is `fang`. The first compiler is written in Rust, initially targets Linux x86-64, and uses LLVM directly. Features need a reason grounded in Fang's goals. Implementation status is established by the tests and development record.

## 2. Lexical grammar

**Proposed.**

- Source is valid UTF-8. LF and CRLF are line breaks. A standalone CR and an initial byte-order mark are errors. The lexer uses byte offsets into the original file.
- Whitespace outside literals is ASCII space, tab, or line break. A `//` comment extends to the line break or EOF. Block comments are deferred.
- Identifiers match `[A-Za-z_][A-Za-z0-9_]*`, are case-sensitive, and use exact spelling. The token `_` is a pattern wildcard.
- Keywords are `as assert break const continue copy defer drop else enum err errdefer export extern false fn from if let match move mut null ok pub return struct test true unsafe use var while`. `export` is reserved. V1 uses `from` for borrowed returns and `drop` for destruction hooks. These two keywords were reserved in v0. Primitive type names and intrinsic names are reserved in their respective namespaces.
- Decimal integers are nonempty digit sequences. Decimal floats require digits on both sides of a decimal point, an exponent, or both. An exponent is `e` or `E`, an optional sign, and one or more digits. A leading sign is a unary operator. Literal suffixes, digit separators, and other numeric bases are deferred. Malformed exponents and identifier characters immediately following a number are lexical errors.
- Double quotes delimit string literals. Single quotes delimit character literals with exactly one decoded Unicode scalar value. The escapes are `\n`, `\r`, `\t`, `\0`, `\\`, `\'`, `\"`, and `\u{H}` with one to six hexadecimal digits representing a Unicode scalar value. Source line breaks and unescaped ASCII control characters are rejected inside literals.
- Use longest-token matching for `->`, `=>`, `==`, `!=`, `<=`, `>=`, `&&`, `||`, `+=`, `-=`, `*=`, `/=`, `%=`, `<<`, `>>`, `...`, and `??`. Reserve `??` pending error recovery design. Single-character punctuation and operators are `( ) [ ] { } , : . = + - * / % < > ! ? & ^ ~`, together with `|`. A semicolon is rejected in the proposed grammar.
- The parser sees each line break as a separator token except when the innermost open delimiter is `(` or `[`. Braces restore significant line breaks inside either delimiter. Outside suppressed line breaks and explicit list separators, an expression cannot continue onto the next line. Braces opening a statement body and `else` following a closing brace are on the same line as their preceding syntax.

## 3. Syntax grammar

**Confirmed.** `let` and `var` distinguish immutable and mutable bindings. Semicolons are unnecessary. The initial syntax must expose `mut`, `move`, and unsafe contexts.

**Proposed.** EBNF uses brackets for optional elements, braces for repetition, and quotes for literal tokens. `NL` is a significant line break. `Lines(X)` is zero or more `X` separated by one or more `NL`, with optional leading and trailing `NL`. `List(X)` is a comma-separated list that may be empty or end with a comma. `BraceList(X)` is a list with optional leading and trailing `NL`, a comma with optional surrounding line breaks or one or more `NL` between entries, and an optional trailing comma. `NonemptyBraceList(X)` requires at least one entry.

```ebnf
File          = Lines(Item) EOF
Item          = Use | Test | ["pub"] Declaration
Use           = "use" Path
Test          = "test" String ["(" Ident ":" "u64" [","] ")"] Block
Declaration   = Function | Foreign | Struct | Enum | Drop
Function      = ["unsafe"] "fn" Ident "(" List(Param) ")" [NativeReturn] Block
NativeReturn  = "->" (Type | ["mut"] ParamType "from" Ident | "move" Type "from" Ident)
Foreign       = CAbi "fn" Ident "(" CList(ForeignParam) ")" ["->" Type] [Block]
CAbi          = "extern" String
CList(X)      = List(X) | X {"," X} "," "..."
Drop          = "drop" Ident ":" Type Block
Param         = [Mode] Ident ":" ParamType
Mode          = "mut" | "move"
ForeignParam  = Ident ":" Type
ParamType     = Type | "[" Type "]" | "str"
Struct        = ["copy" | CAbi] "struct" Ident "{" BraceList(Field) "}"
Enum          = ["copy"] "enum" Ident "{" NonemptyBraceList(Variant) "}"
Field         = ["private"] Ident ":" ["ref"] Type
Variant       = Ident ["(" Type {"," Type} [","] ")"]
Path          = Ident {"." Ident}
Type          = ValueType ["!" Path]
ValueType     = Path | "(" ")" | "[" Type "," Integer "]"
                | "*" ("const" | "mut") ValueType
                | ["unsafe"] "fn" "(" List(ParamSig) ")" [TypeReturn]
                | CAbi "fn" "(" CList(Type) ")" ["->" Type]
TypeReturn    = "->" (Type | ["mut"] ParamType "from" Integer)
ParamSig      = [Mode] ParamType
Block         = "{" Lines(Stmt) "}"
Stmt          = Binding | Assignment | If | While | Return | "break" | "continue"
                | ("defer" | "errdefer" | "unsafe") Block
                | "assert" Expr | Expr
Binding       = ("let" | "var") Ident [":" Type] "=" Expr
                | "let" Ident "from" Expr
Assignment    = Expr ("=" | "+=" | "-=" | "*=" | "/=" | "%=") Expr
If            = "if" Expr Block ["else" (Block | If)]
While         = "while" Expr Block
Return        = "return" [["mut"] Expr]
Expr          = Or
Or            = And {"||" And}
And           = Equality {"&&" Equality}
Equality      = Comparison [("==" | "!=") Comparison]
Comparison    = BitOr [("<" | "<=" | ">" | ">=") BitOr]
BitOr         = BitXor {"|" BitXor}
BitXor        = BitAnd {"^" BitAnd}
BitAnd        = Shift {"&" Shift}
Shift         = Sum {("<<" | ">>") Sum}
Sum           = Product {("+" | "-") Product}
Product       = Cast {("*" | "/" | "%") Cast}
Cast          = Unary {"as" ValueType}
Unary         = ("-" | "!" | "~" | "*" | "move") Unary | Postfix
Postfix       = Primary { "(" List(Arg) ")" | "." Ident | "[" Expr "]" | "?" }
Arg           = ["mut"] Expr
Primary       = ValueName | Literal | "(" [Expr] ")" | "[" List(Expr) "]"
                | Path "." "{" BraceList(InitField) "}" | Match
Match         = "match" Expr "{" NonemptyBraceList(Arm) "}"
Arm           = Pattern "=>" (Expr | Block)
Pattern       = "_" | "true" | "false" | PatName ["(" List(PatBinding) ")"]
PatName       = Path | "ok" | "err"
PatBinding    = Ident | "_"
InitField     = Ident (":" Expr | "from" Expr)
ValueName     = Ident | "ok" | "err"
Literal       = Integer | Float | Char | String | "true" | "false" | "null"
```

`Ident` excludes keywords and `_`. A postfix dot followed by an identifier can be qualification, variant selection, or field access. Name and type resolution distinguish them. A dot followed by `{` starts a named struct initializer. Its prefix must resolve to a struct type. Assignment requires a place on the left (§5). `str` is a contextual type name and is rejected whenever it appears as a storable `Path`. The only accepted ABI string is `"C"`. `private` is contextual before a field name. Variadic signatures can appear on C imports and C function types. Binary sequences associate to the left. Comparison and equality operators cannot chain within their own precedence tier. Postfix operators bind tighter than unary operators. The only implicit unit return occurs on fallthrough from a function whose return type is `()`.

In an unparenthesized function type, a following `!` belongs to that function type's written return type if present. A function type without an arrow can be the success type of a result. Storing or returning fallible function pointers as the success type of another result is deferred until type grouping syntax is agreed.

## 4. Type system

**Confirmed.** Static types, local inference, and no implicit conversions. Define integer overflow, layout, initialization, and ownership independently of LLVM.

**Proposed.**

| Type | Meaning |
| --- | --- |
| `i8`, `i16`, `i32`, `i64`, `isize` | Two's-complement signed integers. `isize` has target pointer width. |
| `u8`, `u16`, `u32`, `u64`, `usize` | Unsigned integers. `usize` has target pointer width. |
| `f32`, `f64` | IEEE 754 binary32 and binary64. |
| `bool`, `char`, `()` | Two truth values, one Unicode scalar value, and the single unit value. |
| `[T, N]`, `[T]`, `str` | Fixed-length array, borrowed slice of elements, and read-only borrowed view of UTF-8 bytes. `N` is a decimal integer literal representable in `usize`. |
| `struct`, `enum` | Nominal records and tagged unions. Payload-free variants cover ordinary enumerations. |
| `*const T`, `*mut T` | Raw pointers to sized types. They may be null and carry no ownership. |
| `fn(…) -> T` | Non-null native function value. Parameter modes and types and the return type are part of its identity. Functions do not capture local state. |
| `T ! E` | Tagged result with success payload `T` and error payload `E` (§7). |

- Every binding has an initializer. An annotation, parameter type, field type, or return type may provide an expected type. Untyped literal operands first use an expected type if compatible or the type of a concrete peer operand in the same arithmetic or comparison expression. A remaining integer literal defaults to `i32`, and a remaining floating literal defaults to `f64`. Integer literal syntax introduces only integer values, and floating syntax only floating values. A negative integer literal requires a signed type and is range checked after applying the sign, so `-128` fits `i8`. An out-of-range literal is an error. A floating literal rounds to its destination type, with overflow to infinity rejected at the literal.
- Infer unannotated locals from their initializer. Operators and calls require exact operand or parameter types after resolving literals. Integer and float types do not unify. An array literal has one element type, using its expected type or any concrete element type before applying literal defaults. An empty array literal needs an expected array type of length zero. Each struct field must be named exactly once. Use `Shape.Variant` for a payload-free variant and `Shape.Variant(…)` with the declared arity for a variant with a payload. Reject recursive layouts through by-value fields, payloads or array elements. Raw pointers and function values break the layout dependency.
- Native function names denote function values. Function signatures are fully declared, except that an omitted return is unit. Function values have exact signature matching, with no variance or ABI conversion. C function values have a distinct ABI. Native `unsafe fn` qualifiers and native borrow origins also participate in exact matching.
- `Copy` is a property of a type. Scalars, unit, raw pointers, and function values are Copy. Arrays and results are Copy if all component types are Copy. Structs and enums are move-only unless declared `copy`. A C-layout struct is Copy by declaration. Copy aggregates require every field and payload to be Copy. Reading a Copy place produces an independent value. Moving syntax is rejected on Copy values.
- Checked integer `+`, `-`, `*`, unary `-`, `/`, and `%` trap on overflow in all build modes. Unary `-` on a nonliteral requires a signed integer or float. Integer division truncates toward zero. Its remainder has the dividend's sign when nonzero. Division and remainder trap for a zero divisor and for the signed minimum paired with `-1`. Literal validation applies throughout the source. Constant folding of a checked operation must preserve whether execution reaches the trap, and runtime traps terminate without scope cleanup (§6).
- Float arithmetic uses round-to-nearest, ties to even, without reassociation or contraction. IEEE behavior applies to infinity, signed zero and comparisons with NaN. NaN payloads are unspecified, and float remainder is deferred. `&&`, `||`, and logical `!` use `bool`. Equality is defined for numbers of identical type, booleans, characters, and equal-typed raw pointers in `unsafe`. Ordering is defined for numbers of identical type and for characters by scalar value. Aggregate equality is deferred.
- `as` converts between integer and float types explicitly. Integer narrowing or signedness change traps if the value is out of range. Integer-to-float and float-width conversions round to nearest, ties to even. Float narrowing may produce infinity. Float-to-integer truncates toward zero and traps on NaN, infinity, or an out-of-range truncated value. `char as u32` yields the scalar value, and `u32 as char` traps on invalid scalars. Other casts, including pointer-integer casts, are deferred.
- Array and slice indices require `usize`. Access checks bounds before computing an element address. `len(x)` returns `usize` for arrays and slices and returns the byte length for `str`. A literal string provides a `str` view of static UTF-8 bytes with no implicit terminator. Use it directly as a shared argument or with `len`. A length operation borrows its operand for the duration of that operation. `str` has no indexing in this draft. An owned `String` and general slice ranges are outside the initial core.

### 4.1 Layout

On the initial target, bytes are eight bits, byte order is little-endian, pointers and pointer-sized integers are eight bytes, fixed-width integer and float scalars use their natural byte size and alignment, `bool` uses one byte with valid encodings 0 and 1, and `char` uses four bytes with Unicode scalar encodings. Unit has size zero and alignment one. A value's bytes represent its type only when all its active components have valid encodings. Padding has unspecified contents and cannot be read as typed data.

Stack-resident values have proper alignment. Arrays store elements in order with the element size as stride. Normal struct fields are laid out in declaration order with alignment padding. A struct's alignment is the maximum of its field alignments or one for an empty struct. Its size is rounded up to that alignment. Enum tags use `u32` assigned by declaration order starting at zero, followed by storage sized and aligned for the largest and most strictly aligned variant payloads. A payload uses the struct rules. A result follows this rule with tag 0 for success and tag 1 for error. Size includes trailing padding. Zero-sized values may share addresses. Layouts exceeding the target's supported size or alignment are rejected, and the maximum object size is at most `isize`'s maximum.

Array views and `str` carry an address and length through the native call ABI. Their descriptor is not a storable Fang value. Fang layout rules define the memory representation for the initial target. The native layout provides no stable binary interface between compiler releases. Use explicitly declared C-layout records for the interoperable subset in §18.3.

## 5. Ownership and borrowing

**Confirmed.** One owner per owned value. Parameters borrow read-only by default. `mut` and `move` are explicit in signatures and at call sites where applicable. V0 rejects returning and storing borrows. V1 permits explicitly sourced returns under §18.1.

**Proposed.**

- A *place* is a parameter or local binding, a field or indexed element of a place, or a raw pointer dereference in `unsafe`. Grouping preserves place identity. A place names storage. A fresh aggregate may be materialized as a read-only temporary for field or element projection. A value-producing expression can create a fresh owned value or read a Copy place. Other reads of move-only places are allowed only in a borrowing context, such as a plain argument or a nonconsuming match.
- An owned binding owns its initializer. An immutable `let` cannot be assigned and a `var` can. Moving a whole owned local or move-owned parameter requires `move x`, including in an initializer, assignment, return, or consuming match. A move invalidates the source. A fresh value can initialize a binding or be returned directly. A move parameter always takes an explicit `move` argument, including on a fresh value. In an ordinary call, an argument with outermost `move` must correspond to a move parameter, after removing any grouping parentheses. Move-owned parameters are immutable bindings. A mutable place can be reinitialized after a move. Partial moves from fields, elements or dereferences are rejected. Replacing an initialized mutable field with a fresh value is allowed.
- A plain parameter of type `T` is a read-only loan of a matching place or temporary, even for Copy types. A `mut` parameter is an exclusive loan of a mutable place and requires `mut` on the argument. A `move` parameter owns its value and requires a sized move-only type. Borrowed arguments do not implicitly clone or allocate. A shared parameter may be reborrowed as shared. An exclusive parameter may be reborrowed as shared or exclusive, with the conflicting use of its parent suspended until the reborrow ends. Borrowed places cannot be moved from.
- Borrowed parameters and nonconsuming match bindings are access paths into their referents. The language has no general reference expression. Saying `return x` for a borrowed Copy parameter returns a Copy value. Returning a move-only parameter borrowed by default is rejected. Slices and `str` appear in borrowed parameter positions and in explicitly borrowed return positions. `str` is shared only. A slice argument is either an existing slice of the exact element type or `slice(array_place)`, used directly in the argument position. `mut slice(array_place)` creates an exclusive slice view of a mutable array. There is no automatic array-to-slice conversion.
- Shared loans permit other shared loans and reads. Exclusive loans exclude all overlapping access except through the authorized loan or a reborrow. Safe overlap checks conservatively treat a local or parameter and its fields, elements and views as one root. The checker may reject simultaneous use of distinct fields of the same root. A raw pointer is governed by the unsafe validity obligations in §6.
- Evaluate call arguments left to right. Each argument loan begins when the argument place or temporary is evaluated, and ends when the call returns. Later arguments, including nested calls, must respect active loans and moves. Exit during argument evaluation ends pending argument loans when unwinding the call's expression scope. Match loans have the lifetime described in §8.
- At control-flow joins, each outer owned binding must have the same live or moved state on all reaching edges. Terminated paths do not join. A loop condition and every back edge, including `continue`, must preserve the loop-entry liveness for outer bindings. A break must agree with the state at other exits, including the false-condition edge. Branch-local and iteration-local bindings are cleaned up on their own exit edges. Named binding liveness still agrees statically at joins. Temporary destruction uses the rules in §18.2.

## 6. Memory model

**Confirmed.** Ownership and scope determine destruction. Allocating functions receive an explicit allocator. Fang provides `defer` and `errdefer` for cleanup. Unsafe operations require a visible unsafe context. Claims about memory safety depend on implementing and testing the relevant rules.

**Proposed.**

- Local variables, control-flow temporaries, and by-value aggregates have automatic storage. The compiler may keep them in registers when their addresses are unobservable. Literal string backing has static storage. Passing, returning, or moving a value is allowed to copy its representation. It does not allocate on the heap or extend a borrow.
- Each lexical scope records the cleanup actions that have been reached, including binding initialization and explicit cleanup registrations. On ordinary exit, `break`, `continue`, `return`, or propagation by `?`, process exited scopes from innermost to outermost and their actions in reverse registration order. Drop initialized owned bindings only. Moving out disables that binding's drop. Reinitializing a moved mutable binding re-enables the original drop at its declaration position. Replacing a live mutable place drops its old value after the replacement has been evaluated successfully and before writing the new value.
- Structural destruction visits struct fields and active enum or result payload fields in reverse declaration order, and array elements from last to first. Scalar destruction has no effect. Borrowed parameters do not own their referents, and raw pointers do not free pointees. Move-only struct hooks and allocator-backed owners follow §18.2.
- Statements and control-flow conditions have full-expression boundaries. Register remaining owned temporaries for destruction in reverse creation order at the end of their full expression. A temporary used as a match scrutinee is registered in the match's own scope, outside the selected arm. Its loan ends and it is destroyed only after scope cleanup in that arm. On early exit, secure any return value or propagated error first, then clean up nested expressions and lexical scopes from the innermost outward. This ends unfinished call loans before cleanup in enclosing scopes.
- `defer { … }` registers its block at the statement's execution. `errdefer { … }` uses the same ordering and runs when the owning scope is exited via propagation or a return carrying an error. A normal exit discards its registration, even if the function later returns an error. An error tag handled locally is not a function exit. Captured outer bindings are resolved at registration, accessed by place at execution, and remain live until the cleanup has run or been discarded. A captured owned binding cannot be moved while the registration is pending, and its mutable value may be updated. Cleanup code cannot move a captured binding, register cleanup, propagate, or use `return`, `break`, or `continue`. Cleanup code may handle errors returned by calls with a local match.
- A trap terminates execution without unwinding or running cleanup. It covers dynamically detected arithmetic faults, invalid checked conversions, out-of-bounds accesses, and failed test assertions. Explicit error returns use ordinary cleanup.
- Functions that allocate receive an explicit allocator argument. There is no implicit global allocator, default heap, or compiler-inserted heap allocation. The allocator contract must cover size, alignment, allocation failure, matching deallocation, and context lifetime. An owner must be able to release an allocation without retaining a Fang borrow in its representation. The owning buffer uses `mem.new(allocator, size)` from `core.mem`. A heap-backed `String` and a general-purpose safe allocation interface remain deferred.
- `unsafe { … }` permits raw address formation `addr(place)` and `addr_mut(place)`, raw dereference `*p`, typed `null`, raw pointer equality, `offset_ptr`, and calls to unsafe or C functions. `addr_mut` requires a mutable place. A raw pointer can be copied, stored, and passed as data outside `unsafe`. Safe ownership checks still apply to named places inside unsafe blocks. Raw address formation requires an accessible place and produces a pointer whose validity does not outlive the storage. The `null` literal requires an expected raw pointer type. Moving, replacing, or ending the lifetime of a value can invalidate pointers to that value.
- A raw access must refer to storage of a live object from which the pointer was derived. The address must be suitably aligned, and the access must stay within the object. Reads require initialized bytes with a valid encoding for the pointee type. Writes require a `*mut T` and writable storage and must preserve value validity and live ownership invariants. A raw access may not conflict with active shared or exclusive loans. Access through a pointer derived from an active loan must stay within that loan's authority, including during reborrows. Raw access may read or assign Copy values. Access to move-only pointees is limited to address formation and passing the pointer until raw ownership operations are specified. Unsafe callers are responsible for these conditions and for any foreign code's actions. No implicit null or provenance checks are promised on dereference.
- Safe code cannot obtain an uninitialized typed value or read uninitialized aggregate padding. Beyond the restricted offset operation in §18.2, further pointer arithmetic, explicit uninitialized storage, volatile operations, atomics, and a concurrency memory model need separate design. The initial core specifies single-threaded ordinary memory.

## 7. Error handling

**Confirmed.** Errors are values. `?` propagates errors. Fang has no exceptions. `??` is a design question.

**Proposed.** `T ! E` is a sized type, with `E` a nonempty nominal enum. It may be passed, returned, or stored under the ordinary ownership rules. An omitted return arrow means `()`. `ok(value)` and `err(value)` construct results given an expected result type from an annotation, return, or argument context. A fallible function returns a result explicitly, including `return ok(())` on unit success. There is no implicit wrapping or fallible fallthrough. Result payloads obey the normal copy and move rules.

Applying postfix `?` to a result value evaluates it once. It yields the owned success payload when successful and returns the owned error payload from the enclosing function when unsuccessful, running the applicable cleanup. The enclosing function must declare a result with the same nominal error type. For a move-only result in a local, use `(move result)?`. There are no implicit error conversions. `match` with `ok(x)` and `err(e)` provides local recovery or explicit error mapping. `??` remains reserved until its handling of the error value, fallback evaluation, ownership, and precedence are approved.

## 8. Control flow

**Proposed.**

- Evaluate operands, callee expressions, arguments, array elements, and field initializers left to right in source order. `&&` and `||` short-circuit. `if` and `while` conditions require `bool`. `if` selects its body after evaluating the condition. `while` evaluates its condition before each iteration and executes the body only when the condition is true. Both are statements. `break` exits the innermost enclosing loop. `continue` starts the next condition evaluation of that loop. Both require an enclosing loop. `return` exits the function. In a function with a result type other than `()`, every path that completes normally must execute a `return` with a value of that type. A loop with no reachable exit can run indefinitely.
- A plain assignment evaluates the destination place once before its right operand. A compound assignment additionally reads the old value once before evaluating the right operand. Accesses during right-operand evaluation may read the destination root, but cannot move it or write to it through another path. This permits `x = x + 1`. A moved `var` may be revived by a plain assignment to the whole variable. The destination must be live for compound assignment or projection.
- `match` is an expression for enum, result, and boolean scrutinees. It evaluates the scrutinee once and picks the first matching arm. Patterns are `_`, boolean literals, enum variants with exact payload arity, and `ok(x)` or `err(e)`. An enum variant may be qualified or inferred by its unqualified name from the scrutinee type. Immediate payload patterns bind one name or ignore the payload with `_`. No guards or nested destructuring are provided. Coverage requires all tags, both booleans, or a wildcard. Duplicate or unreachable arms are errors.
- Ordinary match borrows the scrutinee through the selected arm. Copy payload bindings are independent copies. Move-only payload bindings are shared access paths scoped to that arm. `match move x` or `match move make_value()` consumes a move-only scrutinee. The selected arm owns all active payloads. Register their destruction in payload order before the arm body, including payloads matched by `_`. A move out of a named payload transfers that ownership and suppresses its registered destruction. A whole-scrutinee wildcard in a consuming match drops the whole scrutinee at arm exit. Pattern transfer is the only initial exception to the ban on partial moves, since the original enum is consumed in full.
- A match arm expression provides its value. A block arm provides unit on fallthrough. All continuing arms must have one result type, independent of any arm that exits via `return`, `break` or `continue`. A statement-position expression must have unit type. This prevents accidentally discarding a standalone result. A match statement can handle an error without allocating or unwinding.
- A `test "name"` is a unit-returning body compiled by `fang test`. A property test additionally declares a read-only `u64` input as in §20.2. Within it, `assert expr` requires a boolean expression, evaluates it once, and traps on false. The test harness reports that trap as failure. Tests are excluded from normal executable and object builds. Names must be unique within a module.

## 9. Module system

**Proposed.** The root source file is chosen by the compiler command. Imports resolve from its parent directory, with `use game.math` loading `game/math.fang` and binding the final component `math` as a module qualifier. Imported modules apply the same root-relative lookup. Only public declarations of an imported module are visible. A public struct exposes fields without the `private` modifier, and a public enum exposes all variants. Public signatures, visible fields, and visible payloads must use accessible public types. Unqualified top-level declaration names are visible throughout their file, and local names are introduced after their initializer. Reject duplicate top-level names, import alias collisions, duplicate locals in the same scope, and module import cycles. Inner locals may shadow outer local bindings. Local values and top-level names can be distinguished at lookup by resolving the first segment of a value path against local bindings first. Qualified module access cannot traverse a dependency's private imports. Module resolution reports the searched path and the relevant import chain on failure.

The roots `core` and `std` resolve in the compiler's pinned library tree, separate from the project tree. `core` is intended for platform-independent memory and allocator interfaces, strings, collections, numeric facilities, and C interoperability types. `std` is intended for hosted I/O, filesystem, OS interfaces, time, and hosted testing support. A freestanding build can use available `core` modules, including the byte encoders in §20.3. The bootstrap supplies `core.math.min_i32` and `core.math.max_i32`, and hosted `std.io.print` and `std.io.println` for stdout. The I/O functions take a shared `str` and return `() ! OutputError`. They retry short successful writes, propagate nonpositive write results as `WriteFailed(i64)`, and may have written part of the input on failure. `println` writes a newline after writing the input. V1 also pins `core.mem`, `std.alloc`, and `std.time` as described in §18. Packages, manifests, dependency downloads, and generated source discovery are deferred.

## 10. ABI and interoperability

**Confirmed.** Fang is to support C interoperability. `extern "js"` and `export` are reserved for later WebAssembly design.

**Proposed.** Linux x86-64 uses ELF and the System V AMD64 platform ABI at C boundaries. `extern "C" fn` with no body imports a symbol by its exact declared name. A declaration with a body defines a symbol using that name and the C calling convention. Both forms have by-value parameters rather than Fang loans. On the Fang side, calls to C ABI functions require `unsafe`. The initial interoperable set is fixed-width integer and floating scalars, pointer-width integers when paired with the matching C platform types, and raw pointers where both sides agree on the pointed-to storage. A unit return maps to C `void`. V1 extends the v0 scalar set with `bool`, C function values, explicit C-layout records, and variadic calls in §18.3. Unit parameters, `char`, results, and unwinding across the boundary remain excluded. [System V AMD64 psABI](https://gitlab.com/x86-psABIs/x86-64-ABI).

Fang's native call convention is internal and must correctly pass ownership modes, values, and loans. Imported foreign symbols must be provided explicitly by linked objects or libraries. The linker diagnoses unresolved or conflicting symbols. The compiler does not infer C layout from a Fang struct or add libc for a foreign declaration. C ABI tests will compile independent C fixtures and exercise passing and returning enabled types in both directions.

For a hosted executable, the root defines one ordinary `fn main()` or `fn main() -> i32`. A target-specific startup shim receives control at the OS entry point, establishes the call ABI, invokes `main`, and exits using the Linux system-call interface. A unit return exits with zero. An `i32` return becomes the process exit code observed through Linux's low-eight-bit exit status. The initial shim does not expose command-line arguments or the environment. A fallible main is rejected. An infallible main can match a fallible helper and choose an exit status. Object emission has no entry-point requirement. Test builds use their test entry point.

## 11. LLVM compilation architecture

**Confirmed.** The bootstrap is Rust and compiles directly through LLVM. The frontend owns language semantics. Initial outputs are executable and object files on Linux x86-64. Future targets include ARM64, RISC-V, Windows, macOS, WebAssembly, and bare metal. V3 adds static libraries (§21), and V6 adds Linux x86-64 shared libraries (§24).

**Proposed.**

1. Lex UTF-8 source into tokens with byte spans. Parse the tokens into an AST that preserves source ranges. Resolve imports, paths, and names to declarations. Type checking produces typed calls, places, and control flow. Ownership analysis validates transfers and loans across that flow.
2. Lower checked input to Fang IR. Its basic blocks carry typed values and places, explicit calls, branch and return terminators, checked operations and traps, and cleanup edges. Preserve source spans where useful. Represent target-dependent facts such as pointer width through a target description, with no LLVM types entering the frontend. Validate Fang IR and reject invalid control flow or use of a moved value before code generation.
3. Lower to LLVM IR using a target triple and data layout consistent with Fang's target description. Preserve checked arithmetic, bounds checks, floating semantics, and cleanup ordering at all optimization levels. Emit LLVM attributes only when supported by Fang's rules. Verify LLVM IR before and after each selected optimization pipeline, and treat verifier or lowering failures as internal compiler errors. Use LLVM's pass manager and target machine to optimize and emit object code. Invoke LLD separately to link executables.
4. Use an explicit target, baseline CPU, and compiler-controlled linker arguments. Linux x86-64 is the hosted baseline and §20.1 defines the cross targets. The target description carries architecture, OS, environment, pointer width, byte order, backend CPU and features, object format, ABI, and startup/link strategy. Host discovery must not silently add CPU-specific instructions.

### 11.1 Bootstrap dependencies

| Candidate | Assessment |
| --- | --- |
| [llvm-sys 231.0.6](https://docs.rs/crate/llvm-sys/231.0.6) | Proposed choice. It binds LLVM's C API without an additional wrapper layer and lets the backend use the same API surface a later Fang implementation could call through C interoperability. Fang owns handle lifetimes, error disposal, and backend invariants behind a small Rust module boundary. |
| [Inkwell upstream manifest](https://github.com/TheDan64/inkwell/blob/master/Cargo.toml) | Has an LLVM 23.1 feature and wraps `llvm-sys` with typed APIs and lifetime management. It would reduce some unsafe Rust at the cost of another abstraction and versioned dependency. Reconsider if direct binding code becomes hard to audit. |
| Handwritten C API declarations | Could minimize crate dependencies. It would duplicate declarations, platform discovery, and version checking that the binding package already maintains. |

Proposed baseline is **LLVM 23.1.7** with LLVM development headers, `llvm-config`, the X86 code generator, and the matching shared LLVM library. Pin `llvm-sys` 231.0.6 with `strict-versioning` and `force-dynamic`. Its LLVM compatibility check uses major and minor versions. The reproducible build environment also pins the patch version. Set `LLVM_SYS_231_PREFIX` for a nondefault installation containing `bin/llvm-config`. The bootstrap environment also needs Rust and Cargo (proposed reference toolchain 1.101.0), a native C toolchain for host build dependencies, and matching LLD for supported executable builds. Clang is the reference C ABI fixture compiler. Loading shared LLVM is a dependency of the compiler process only. [LLVM 23.1.7 release](https://github.com/llvm/llvm-project/releases/tag/llvmorg-23.1.7) and [llvm-sys installation and compatibility](https://docs.rs/crate/llvm-sys/231.0.6).

The specification session observed LLVM, Clang, and LLD 23.1.7 and Rust and Cargo 1.101.0 on Linux x86-64. Local LLVM headers expose the verifier, pass-pipeline, data-layout, and object-emission APIs, and `llvm-config` reports shared X86 code generation linkage. After approval, verify the pinned Rust dependency, native linker, object emission, and executable link path together before making a bootstrap compatibility claim. [LLVM C API](https://llvm.org/doxygen/group__LLVMC.html).

The verified v0 bootstrap uses a small set of local declarations for the same LLVM C API. The environment could not resolve the proposed Cargo dependency from its cache or reach the registry. The compiler validates Fang IR, lowers it to LLVM IR text in memory, and uses LLVM to parse, verify, optimize, reverify, and emit native objects. Both Rust build profiles select the same LLVM `default<O1>` pipeline. The test results and reproducible build commands are in [PROGRESSION.md](PROGRESSION.md). [LLVM IR Reader C API](https://llvm.org/docs/doxygen/group__LLVMCCoreIRReader.html).

The v2 direct C API bootstrap requires LLVM 23.1.7 with the X86, AArch64, and RISCV code generators enabled. Cargo links their shared library through `llvm-config`. The Rust bootstrap still builds on Linux x86-64. Clang and LLD 23.1.7 are used by the ABI and cross-link tests. Set `FANG_QEMU_AARCH64` and `FANG_QEMU_RISCV64` to compatible user-mode runners to also execute the cross-target test binaries.

### 11.2 Compiler commands and acceptance checks

| Command | Proposed behavior |
| --- | --- |
| `fang check FILE` | Load imports and check syntax, resolution, types, and ownership, including test bodies. Generate no object. `--freestanding` rejects hosted modules. `--target TRIPLE` validates the selected target profile. |
| `fang build FILE` | Build a native executable. `--emit=obj` selects object generation. `--emit=staticlib` selects a static library (§21) and `--emit=sharedlib` selects a Linux x86-64 shared library (§24). `-g` enables debug line tables (§23). `--freestanding` excludes hosted modules and defaults to object generation. Select a supported cross target with `--target TRIPLE`. Use `--freestanding --entry SYMBOL` to link an executable, optionally using `--linker-script PATH`. `-o PATH` chooses the output path. |
| `fang run FILE` | Build for the supported host and run. Forward normal child exit status. Report signal termination as a driver error. |
| `fang test FILE` | Build and execute discovered tests in deterministic order. Isolate test traps so they report failures and other tests can run. See §20.2 for exact selection and seeded cases and §23 for JSON summaries. |
| `fang fmt FILE` | Normalize indentation and horizontal whitespace while preserving source tokens, comments, and literals. `--check` reports whether changes are needed without writing. |

`build`, `run`, and `test` accept a repeated `--link-object PATH` for static executable links. The path can name an ELF object or a compatible static archive. Object and archive generation require no linked objects.

Reserve exit status 0 for successful compiler invocations, 1 for source, link, test, or formatting-check failures, 2 for invalid invocation, and 3 for internal or tool execution failures. The child exit status of a successful launch through `run` can overlap compiler statuses. Reproducibility requires deterministic path resolution, work ordering, symbol generation, and test discovery. Byte reproducibility is evaluated with fixed sources, path mapping, target, flags, and pinned tools. Commands, arguments, and test harness details remain proposals.

Before marking a feature implemented, exercise its accepting and rejecting cases through the entry points it affects. Cover lexing, parsing, name resolution, type checking, borrow analysis, diagnostic snapshots, IR verification, native execution at optimization levels used for release and development, ABI fixtures, regressions, and freestanding object and link checks. For ownership, include duplicate mutable loans, mixed arguments, moved uses, branch joins, loops, and cleanup order. A passing LLVM verifier does not establish Fang semantics.

## 12. Freestanding compilation

**Confirmed.** Freestanding programs must be able to exclude hosted facilities, a mandatory allocator, a runtime library, and libc.

**Proposed.** First validate freestanding object emission using Linux x86-64 machine code. A freestanding profile excludes hosted imports and the normal `main` shim. The caller provides entry code and linker configuration for execution. See §18.3 for explicit v1 Linux executable links. Bare-metal startup and relocation conventions remain under review. Hosted links use a platform startup shim and explicitly linked objects. They provide weak Linux x86-64 implementations of compiler-emitted memory helpers in individual sections, and LLD discards unused sections. An explicit foreign declaration of one of those symbols leaves its definition to the supplied objects.

The backend must account for compiler-emitted helper references, including memory copies and fills introduced during lowering or optimization. Freestanding links must provide required helper symbols through explicit supplied objects or use lowering that avoids them. The supported configuration must produce a clear error if required symbols remain unresolved. Freestanding conformance tests inspect symbols and link dependencies, then link a minimal entry fixture. Cross-target and bare-metal execution are separate milestones. [LLD linker script documentation](https://lld.llvm.org/ELF/linker_script.html).

## 13. Self-hosting and bootstrapping strategy

**Confirmed.** Fang should eventually build its own compiler, retaining a reproducible path through the Rust bootstrap. Self-hosting starts once the language can express the compiler and its tests correctly.

| Stage | Completion criterion |
| --- | --- |
| 0 | A Rust bootstrap compiler builds from a pinned toolchain and dependency set. |
| 1 | It compiles and runs ordinary Fang programs through LLVM with the tested language and target subset. |
| 2 | Selected frontend or tooling components are implemented in Fang with conformance tests shared with the Rust compiler. |
| 3 | A complete Fang compiler builds with the Rust bootstrap and passes the agreed conformance suite. |
| 4 | The Fang-built compiler rebuilds itself and the rebuilt compiler passes the same suite. |
| 5 | Normal compiler builds use the Fang compiler. A documented clean-build route through the Rust bootstrap remains available. |

**Proposed.** Record the bootstrap source revision, accepted language subset, Rust toolchain, Cargo lockfile, LLVM and linker versions, target, flags, and build and test commands. Document how to provision pinned dependencies and verify bootstrap artifacts. Preserve conformance sources and known compatibility boundaries before installing a new bootstrap. Compare successive compiler behavior, and compare artifacts only once byte reproducibility has been established.

## 14. Valid and invalid examples

**Proposed.** Each example below is a separate source file under this draft. The v0 conformance check exercises these cases with both Rust build profiles. The two examples with multiple independent errors are also checked with each error isolated.

### Valid — borrowed data, explicit mutation and consumption

```fang
enum Shape {
    Circle(f32)
    Rect(f32, f32)
}

fn area(s: Shape) -> f32 {
    return match s {
        Circle(r) => 3.14 * r * r
        Rect(w, h) => w * h
    }
}

struct Counter {
    value: u32
}

fn bump(mut counter: Counter) {
    counter.value += 1
}

fn take(move counter: Counter) -> u32 {
    return counter.value
}

test "rectangle area" {
    assert area(Shape.Rect(2.0, 3.0)) == 6.0
}

test "move after mutation" {
    var counter = Counter.{ value: 0 }
    bump(mut counter)
    assert take(move counter) == 1
}
```

### Valid — explicit error handling, cleanup and entry point

```fang
copy enum InputError {
    Negative
}

fn accept(n: i32) -> i32 ! InputError {
    if n < 0 {
        return err(InputError.Negative)
    }
    return ok(n)
}

fn task(n: i32, mut status: i32) -> i32 ! InputError {
    defer { status += 1 }
    errdefer { status += 10 }
    let value = accept(n)?
    return ok(value * 2)
}

fn main() -> i32 {
    var status: i32 = 0
    return match task(-1, mut status) {
        ok(value) => value
        err(_) => status
    }
}
```

The call returns an error after adding 10 and then 1 to `status`. The main function handles that tag and exits with status 11.

### Valid — scalar C ABI import

```fang
extern "C" fn twice(value: i32) -> i32

fn main() -> i32 {
    unsafe {
        return twice(21)
    }
}
```

The object can be emitted without a definition of `twice`. A linked executable requires an ABI-compatible implementation supplied explicitly.

### Invalid — use after move

```fang
struct Parcel {
    size: u32
}

fn consume(move parcel: Parcel) {}

fn main() -> i32 {
    let parcel = Parcel.{ size: 7 }
    consume(move parcel)
    return parcel.size as i32
}
```

The place used in the return is invalidated by the move. The diagnostic should identify the earlier move.

### Invalid — overlapping mutable and shared arguments

```fang
fn fill(mut destination: i32, source: i32) {
    destination = source
}

fn main() {
    var value = 7
    fill(mut value, value)
}
```

The first argument begins an exclusive loan. The second argument attempts a shared loan of the same root while the exclusive loan is active.

### Invalid — moving a borrowed parameter

```fang
struct Parcel {
    size: u32
}

fn escape(parcel: Parcel) -> Parcel {
    return move parcel
}
```

The read-only parameter cannot provide ownership or return a borrow.

### Invalid — fallible main and an unhandled result

These are independent rejection cases within this file.

```fang
copy enum Failure {
    Failed
}

fn work() -> () ! Failure {
    return err(Failure.Failed)
}

fn ignore() {
    work()
}

fn main() -> () ! Failure {
    return work()
}
```

The expression statement discards a result, and the root entry signature is invalid for an executable.

### Invalid — nonexhaustive match and implicit conversion

```fang
fn choose(x: bool, y: u32) -> i32 {
    return match x {
        true => y
    }
}
```

The match omits `false`, and `y` has type `u32` where `i32` is required.

## 15. Diagnostic requirements

**Confirmed.** Applicable diagnostics include a stable ID, explanation, filename, line and column, highlighted range, related locations, and reliable suggestions when available. Human-readable output is the default. `--json` provides structured output.

**Proposed.** Emit diagnostics on stderr. Assign stable identifiers of the form `FNGdddd`, where each `d` is an ASCII digit, and keep the registry under version control once identifiers are assigned. Provide a primary source span and attach related spans with labels when there is another relevant location, such as a definition, first loan, move, or import. Report the rule violation and its cause. Include a source fix only when the compiler can justify the correction. An ownership diagnostic must not suggest transferring ownership without evidence that it satisfies the surrounding code.

Use zero-based half-open byte offsets and one-based Unicode scalar line/column positions. A tab occupies one logical column, with display expansion confined to the human renderer. Invalid UTF-8 diagnostics locate the offending bytes and omit scalar coordinates when they cannot be determined. Uniformly use the user's source path or the established path mapping. Source-independent driver and linker diagnostics can omit spans when there is no meaningful source location.

In JSON mode emit one JSON object per line, with `schema_version`, `id`, `severity`, `message`, `primary`, `related`, and `suggestions`. A span includes a file path and start and end locations with byte offsets and optional line/column coordinates. `primary` is null when no source location applies. Related entries include a label and span. Suggestions include a message and may include applicable edits with spans and replacement text. Empty arrays represent absent related spans or suggestions. Sort diagnostics by source path and position, with deterministic tie-breaking, and keep human text outside the JSON diagnostic stream. `fang test` executes tests in source discovery order and reports per-test outcomes on stdout. With `--json`, `fang run` and `fang test` forward child stderr to stdout so compiler stderr remains a structured diagnostic stream. Test failures include the test declaration location.

The Stage 0 identifiers below are assigned to the diagnostic categories currently emitted.

| Identifier | Category |
| --- | --- |
| `FNG0001` | Invalid UTF-8 source |
| `FNG0002` | Invalid token in the supported lexical subset |
| `FNG0003` | Unexpected syntax |
| `FNG0004` | Construct outside the supported bootstrap subset |
| `FNG0005` | Return type mismatch or missing return |
| `FNG0006` | Duplicate function declaration |
| `FNG0007` | Numeric literal out of range |
| `FNG0008` | Missing executable entry point |
| `FNG0009` | Unknown local binding |
| `FNG0010` | Duplicate local binding |
| `FNG0011` | Assignment to an immutable binding or shared parameter |
| `FNG0012` | Invalid assignment destination |
| `FNG0013` | Type mismatch in a binding, assignment, expression, or argument |
| `FNG0014` | Bootstrap expression or block nesting limit exceeded |
| `FNG0015` | Invalid hosted entry point signature |
| `FNG0016` | Loop control statement outside a loop |
| `FNG0017` | Unknown function in a direct call |
| `FNG0018` | Invalid direct call target |
| `FNG0019` | Incorrect number of arguments in a direct call |
| `FNG0020` | Argument borrowing mode differs from the parameter |
| `FNG0021` | Exclusive argument requires a mutable place |
| `FNG0022` | Place access conflicts with an active loan or assignment |
| `FNG0023` | Invalid nominal type declaration or reference |
| `FNG0024` | Invalid struct field declaration, initializer, or access |
| `FNG0025` | Recursive or oversized by-value layout |
| `FNG0026` | Copy requirement violated |
| `FNG0027` | Move from a borrowed or partial place, or use after move |
| `FNG0028` | Inconsistent ownership at a control-flow edge |
| `FNG0029` | Invalid cleanup operation or conflict with a pending capture |
| `FNG0030` | Invalid enum declaration, variant, or constructor |
| `FNG0031` | Invalid or nonexhaustive match |
| `FNG0032` | Invalid result type, constructor, or propagation |
| `FNG0033` | Invalid array, slice, string view, or view operation |
| `FNG0034` | Invalid assertion or duplicate test name |
| `FNG0035` | Invalid import, module path, or visibility |
| `FNG0036` | Invalid raw pointer operation or missing unsafe context |
| `FNG0037` | Invalid foreign ABI declaration, symbol, or call |
| `FNG0038` | Invalid returned borrow, origin, or binding |
| `FNG0039` | Invalid or duplicate destruction hook |
| `FNG0040` | Invalid stored-borrow field, initializer, holder, or use |
| `FNG0101` | Invalid command usage |
| `FNG0102` | Filesystem operation failed |
| `FNG0103` | LLVM backend failure |
| `FNG0104` | Linker rejected input or could not be launched |
| `FNG0105` | Program could not launch or terminated by signal |
| `FNG0106` | One or more discovered tests failed |
| `FNG0107` | Formatting required or could not be safely applied |
| `FNG0108` | Invalid Fang intermediate representation |
| `FNG0109` | Static archiver failed or could not be launched |

## 16. Explicitly deferred features

**Deferred.**

- V1 returned borrows are specified in §18.1. V2 shared stored borrows are specified in §19 and §20.4. Exclusive stored borrows, multiple named return origins, and more advanced lifetime analysis remain deferred.
- Heap-backed strings, general-purpose containers, and stateful scoped allocators follow the fixed-size and resizable byte-buffer interfaces in §18.2 and §22.
- Additional C types, variadic definitions, nullable callbacks, platform ABIs beyond Linux x86-64, and stable cross-release binary interfaces are later work. `extern "js"` and `export` are reserved for future WebAssembly work.
- General-purpose bare-metal execution, targets beyond the ELF profiles in §20.1, and shared library output beyond Linux x86-64 remain deferred. See §25 for the QEMU kernel example.
- Generics require a separate design review. Closures, concurrency, effects, package management, advanced tooling, debugger variable and type information, and advanced optimization remain deferred. Self-hosting follows the exit criteria in §13.
- `??`, raw ownership and uninitialized storage operations, and additional control-flow and pattern constructs require explicit decisions before implementation.

## 17. Unresolved design questions

**Open.**

1. **Allocator lifetime and destruction.** V1 retains a capability whose callback state has program lifetime. Review how a future allocator with shorter-lived state can express the lifetime of every allocation it supplies. The infallible hosted `main` rule still places `?` in a fallible helper.
2. **Resource safety surface.** Review safe resizable containers, explicit uninitialized capacity, and whether libraries need more precise destructuring or fallible resource finalization. V1 hooks are infallible and bind a move-only struct.
3. **Propagation and recovery syntax.** Review `T ! E` and the exact-type rule for `?`, and decide whether `??` offers enough beyond `match`. If adopted, decide how it binds or discards the error, who owns each payload, and when the fallback evaluates. Review the infallible entry-point rule and whether hosted convenience should be added later.
4. **Borrowing precision and Copy.** Review root-wide alias checking, strict join equality, explicit `copy` aggregates, and whole-value consuming patterns against early systems examples. Decide when field-disjoint loans, conditional destruction, or richer patterns become necessary.
5. **Unsafe boundaries.** Extend the present live-object provenance and loan obligations before allowing integer-pointer conversions, raw ownership transfer, or concurrent access. Review rules for reentrant C code, including interactions with external C allocations and Fang loans.
6. **Portability and freestanding surface.** The v0 Linux profile uses the static links and helper rules in §12. Decide the first bare-metal target, its entry and relocation conventions, and its helper policy. Review floating-point environment expectations at C boundaries and on caller-supplied startup paths.
7. **Grammar and tooling.** Review significant line breaks and the same-line `else` rule, `Type.{ … }` constructors, type grouping for nested signature results, literal inference, import visibility, and formatter scope. Review additions to the initial `core.math` and `std.io` inventory and whether tooling needs a machine-readable test summary on stdout.
8. **Bootstrap compatibility.** The pinned Rust and direct LLVM C API configuration passed clean debug and release builds. The crate-backed binding candidate still needs a compatibility check. A supported toolchain matrix will require additional configurations. See the reproducible build and native comparison in [PROGRESSION.md](PROGRESSION.md).

## 18. V1 design and acceptance

**Proposed.** V1 extends the verified Linux x86-64 bootstrap. Existing valid v0 programs retain their evaluation order, ownership semantics, and command behavior. This section defines the v1 additions. [PROGRESSION.md](PROGRESSION.md) tracks their implementation and verification.

### 18.1 Returned borrows

Add an explicit relationship between a function's returned place and one input loan. The named input remains the origin across each reborrow. An ordinary return still produces an owned value.

```fang
struct Cell {
    value: i32
}

fn read_cell(cell: Cell) -> i32 from cell {
    return cell.value
}

fn write_cell(mut cell: Cell) -> mut i32 from cell {
    return mut cell.value
}

fn example(mut cell: Cell) {
    if true {
        let part from write_cell(mut cell)
        part += 1
    }
    let part from read_cell(cell)
    let snapshot = part
}
```

- A borrowed return is introduced by `-> T from input` for a shared borrow or `-> mut T from input` for an exclusive borrow. The origin names one parameter. A shared result can derive from a shared or exclusive parameter. An exclusive result requires an exclusive parameter. A move parameter cannot be an origin.
- A borrowed return must select a live place derived from that parameter. Grouping and checked field or array projections preserve the origin. Locals, temporary values, foreign or raw pointer dereferences, and unrelated parameters cannot supply the result. An exclusive return also requires `return mut` and a writable place. Every returning control-flow edge must satisfy the same declared relationship.
- `let name from call(…)` creates a scoped access path. It holds a loan through the end of the containing lexical scope, including cleanup that can use the binding. The access path cannot be rebound or moved. Its referent may be modified through an exclusive access path. An ordinary `let snapshot = name` reads an independent value when the referent is Copy.
- At the call site, the origin argument must provide a live place with sufficient lifetime. The call borrows its arguments left to right as in v0. When the result is bound to an access path, the origin loan extends to that binding's scope. Other argument loans end with the call. A reborrow permits access through the child and suspends conflicting access through its parent. A shared returned path permits compatible reads.
- Scoped access paths can be forwarded as ordinary borrowed arguments. Returning a scoped path or forwarding a borrowed result requires evidence of the same declared origin. The path cannot be embedded in a struct, array, or result or returned as an owned value of a move-only type. Native borrowed returns preserve the address, or the view descriptor when applicable. This convention is internal to Fang.
- Sized places, including unit, return by address. A slice or string returns its address and length by value while retaining its original loan. A function may return a slice formed with `slice(array_place)` when that array derives from the declared input. A slice argument formed directly from an array borrows that array as the origin. String views are shared only.
- A native function type writes its origin by zero-based parameter index, such as `fn(mut Cell) -> mut i32 from 0`. The origin and result mode participate in exact type equality. Direct and indirect calls have the same lifetime rules. A temporary cannot be the origin of an escaping loan.
- Evaluation of a borrowed return reserves its origin during cleanup. If cleanup would perform conflicting access, the compiler rejects the return path. Shared stored borrows follow §19 and §20.4.

Verify address identity and mutation in native programs. Test forwarding, cleanup on ordinary and early exits, overlapping argument loans, nested reborrows, a complete conditional return, and rejection of temporaries, wrong origins, lost exclusive authority, moves, and escape attempts. Check type diagnostics through both human and JSON output.

### 18.2 Allocation and destruction

An allocation takes a visible allocator argument and returns either an owner or a classified allocation error. The owner retains the allocator capability needed to release its storage. An allocation's usable bytes, size, and alignment are defined by the allocator contract. Allocation failure and zero-size requests need explicit coverage. Crossing into an allocator implementation involves an unsafe contract for access, alignment, lifetime, and matching deallocation.

Resource types may mark individual fields with the contextual modifier `private` before the field name. Ordinary fields keep their v0 visibility. A record with private fields can be constructed only in its defining module. Only that module can project its private fields. Private fields can use private types without exposing them in a public signature. These rules let a library uphold the allocator and buffer invariants through its public functions.

A move-only struct can declare one destruction hook in its defining module using `drop value: Type { … }`. The body has exclusive borrowed access to the owner, returns unit, and is called by destruction. It cannot transfer ownership of the borrowed owner. The hook runs before structural destruction of the fields. Enums and result values destroy the active payload, and arrays destroy their elements in reverse order. Consuming an enum or result transfers its active payloads to the selected arm or propagation path. Those payloads retain their own destruction requirements.

Binding destruction interleaves with `defer` and `errdefer` in reverse registration order. Moving a binding suppresses its old drop, and a successful replacement of a live place destroys the old value before the store. Temporary owners are destroyed after their final full expression or on its early exit. A temporary ownership transfer to a call completes when the call is invoked, so an early exit while later arguments are evaluated destroys any pending owned arguments. Traps skip cleanup. Return values are secured before cleanup.

The initial allocator capability stores by-value callbacks whose backing state is independent of enclosing Fang borrows. A capability constructed through an unsafe boundary must have callbacks and backing state valid for all copies of the capability, including copies retained by owners. Safe hosted code can obtain a system allocator capability explicitly. A safe byte buffer retains its allocator capability and requested capacity, initializes all accessible bytes, and releases storage exactly once through its retained allocator. Owned buffers therefore may outlive a local allocator binding without retaining a loan of it. Freestanding users can supply an allocator implementation through the explicit capability contract. No allocator is installed by default.

Native `unsafe fn` declares a caller obligation. A direct or indirect call requires an `unsafe` block. An unsafe function type uses `unsafe fn(…)` and differs from the corresponding safe type. Unsafe operations in the function body still require their own visible block.

The `offset_ptr(pointer, count)` intrinsic requires `unsafe` and a `usize` element count. It preserves the pointer type. The caller must ensure that the base and result refer to the same live allocation, with a one-past result permitted for address formation. The byte displacement must be representable without address wraparound. Dereference still requires valid, aligned, initialized storage or a valid write as applicable.

`core.mem.from_callbacks` is unsafe. Its allocation callback must return null on failure. On success it returns exclusive writable storage of the requested size and alignment. Its release callback accepts the exact successful pointer, size, and alignment once. Both callbacks and their state must remain valid for the program lifetime. The safe `new` function rejects byte counts above `isize` maximum, requests alignment one, and initializes every accessible byte to zero. Empty buffers make no allocator calls. Checked access reports an out-of-bounds error before using a raw pointer. The Linux hosted `std.alloc.system_allocator` uses anonymous mappings and has no libc dependency. [Linux mapping interface](https://man7.org/linux/man-pages/man2/mmap.2.html).

### 18.3 Library, C ABI, and freestanding profiles

`core.mem` provides checked byte and slice transfers against a buffer. An out-of-range transfer returns an error before modifying the destination. An empty transfer at the end is valid. `std.alloc` supplies the Linux system allocator, and `std.time.monotonic` supplies a timestamp through an explicit result. A timestamp exposes seconds and a nanosecond component. The clock is nondecreasing and may give equal readings. The hosted modules use Linux system calls with no libc dependency. Freestanding sources can import `core.mem` and supply their own allocator. [Linux monotonic clock interface](https://man7.org/linux/man-pages/man2/clock_gettime.2.html).

At a Linux x86-64 C boundary, Fang `bool` matches C `_Bool`; the caller and callee must provide values with the C representation. `char` remains a Fang Unicode scalar type. A C function's value has type `extern "C" fn(Types…) -> ReturnType`, distinct from native function types. Calls through this value require `unsafe`. The foreign party must supply a valid callable address with the exact signature and may neither unwind into Fang nor violate the documented pointer and alias rules. Nullable foreign callbacks are outside this subset.

An `extern "C" struct` declares a Copy record with declaration-order fields in the platform's natural C layout. It must be nonempty and can contain interoperable scalars or other C-layout records. It crosses C calls by value using the System V register and memory classes, including whole-argument stack placement when one class runs out of registers. Fixed arrays in C records, packed records, bit-fields, unions, and layout overrides are deferred.

A C import or C function type may end its parameter list with `, ...` after at least one fixed parameter. Calls supply any number of trailing arguments. Trailing arguments must already have a promoted scalar type (`i32`, `u32`, any supported 64-bit integer, `f64`, raw pointer, or C function value). Use explicit casts or literals of the appropriate type. Fang neither inserts C default argument promotions nor defines variadic functions in this subset. The caller must match the trailing types that the C function reads. [System V AMD64 psABI](https://gitlab.com/x86-psABIs/x86-64-ABI/-/blob/master/x86-64-ABI/low-level-sys-info.tex).

Linux freestanding object emission remains `fang build --freestanding FILE`. To link a static ELF executable, use `fang build --freestanding FILE --entry SYMBOL`, with optional `--linker-script PATH` and repeatable `--link-object PATH`. The caller provides a symbol with the platform entry convention, including initial stack handling and termination. Fang supplies neither startup code nor memory helpers for that link. The compiler rejects a missing entry symbol or unresolved required symbols during the link. Linker scripts are LLD inputs supplied by the caller. [LLD ELF linker scripts](https://lld.llvm.org/ELF/linker_script.html). Additional architectures and bare-metal runtime conventions remain separate milestones.

### 18.4 Performance and release checks

Fang checks and verifies the complete source before lowering a native artifact. For hosted executables and test programs with no external link objects, the backend marks native functions internal where the entry shim allows it. LLVM removes unreachable internal definitions before running the regular optimization pipeline. C ABI symbols, object builds, and links with external object inputs keep their existing visibility. The published benchmark compares identical generated `check` and `build` jobs in separate processes and verifies each built executable. See [the measurements and command](PROGRESSION.md#v1-performance).

Before marking v1 complete, run clean debug and release builds, the full v0 and v1 suites, formatter and diagnostic tests, independent C ABI fixtures, hosted and freestanding native checks, and the performance comparison. Record unresolved design work explicitly and keep unverified behavior out of completion claims.

### 18.5 V1 examples

This hosted program uses an explicit allocator and propagates errors in a fallible helper. `main` chooses the process status. The buffer is destroyed on either exit from the helper.

```fang
use core.mem
use std.alloc

fn answer() -> u8 ! mem.BufferError {
    let allocator = alloc.system_allocator()
    var buffer = mem.new(allocator, 8)?
    mem.set(mut buffer, 7, 42)?
    return mem.get(buffer, 7)
}

fn main() -> i32 {
    match answer() {
        ok(value) => { return value as i32 }
        err(error) => { return 1 }
    }
}
```

This function is rejected because the returned place does not derive from the declared origin.

```fang
fn invalid(origin: i32, other: i32) -> i32 from origin {
    return other
}
```

This caller is rejected because an exclusive returned access path still holds the original loan.

```fang
fn exclusive(mut value: i32) -> mut i32 from value {
    return mut value
}

fn invalid(mut value: i32) {
    let path from exclusive(mut value)
    value = 0
}
```

## 19. V2 proposal for stored borrows

**Proposed and implemented for local holders.** The first v2 slice supports shared borrows stored in fields of a local move-only struct. The initializer shows the origin, and the loan lasts as long as its holder.

### 19.1 Declaration and access

```fang
struct Reading {
    value: i32
}

struct View {
    value: ref i32
}

fn main() -> i32 {
    var reading = Reading.{ value: 42 }
    var result: i32 = 0
    if true {
        let view = View.{ value from reading.value }
        result = view.value
    }
    reading.value = 0
    return result
}
```

- In a struct field, contextual `ref T` declares a shared borrowed field. `T` must be sized and cannot itself contain a stored borrow. The contextual form requires a following type, so an existing field whose type name is `ref` keeps its meaning. Private-field visibility applies to borrowed fields.
- `field from place` initializes a borrowed field as part of a complete struct initializer. Each field must still be supplied exactly once. The source must be a live owned local whose type has no stored borrows, or a sequence of ordinary field projections from that local. The source must have exactly type `T`. Each borrowed initializer establishes its shared loan as it is evaluated, in source order.
- A field selection such as `view.value` is a read-only place with the source's original loan root. It can be read by value if `T` is Copy, or passed as a call-duration shared argument. It cannot be assigned, borrowed exclusively, moved out, or used as the origin of a returned or stored borrow in this slice.
- Structs with borrowed fields are move-only. The native implementation stores an address for each borrowed field. The compiler checks the loan lifetime independently of that representation. The stored address is not a Fang raw pointer value.

### 19.2 Lifetime, moves, and cleanup

- Construct the struct directly into an immutable local binding. Each origin must be an earlier local in the same scope or a local in an enclosing scope. The origin must stay live and keep its storage while the loan is active. A later holder in the same scope is destroyed before its earlier origin. A holder in a nested scope is destroyed before leaving that scope.
- A live loan prevents moving, replacing, or exclusively borrowing the origin. The first slice keeps v1's whole-root overlap rule, even when the borrowed field is only one part of that root. A struct can hold shared borrows of more than one root.
- Transfer a whole holder with `let next = move view` to a later binding in the same scope or to an inner scope. This transfers the same loans to `next` without any gap. Existing move and cleanup-capture checks apply. A holder whose ownership state disagrees across reaching control-flow edges is rejected under the existing join rule.
- On all ordinary and early exits, release the loans after destroying the holder and its owned fields, in lexical cleanup order. A later `defer` that uses the holder runs while the loan is still active. If constructing the holder exits early, release its pending loans before enclosing cleanup. Native traps follow the existing trap rule.

The move below conflicts with an active shared stored borrow.

```fang
struct Reading { value: i32 }
struct View { value: ref i32 }

fn invalid() {
    let reading = Reading.{ value: 42 }
    let view = View.{ value from reading.value }
    let moved = move reading
}
```

### 19.3 Scope and acceptance

The local slice keeps stored borrows out of nested aggregates, arrays, enum and result payloads, C layout, and raw access to the holder. Native function boundaries use the explicit rules in §20.4. Leave custom destruction hooks on holders, shared borrows of indexed elements or existing access paths, exclusive stored borrows, field rebinding, and self-references for separate reviews. An ordinary shared call on the referent still uses the v1 parameter rules.

The function-facing profile names a single common origin for a returned holder. Review whether future contracts need distinct named origins per field. Decide separately how exclusive stored borrows reborrow and transfer authority. Keep v1 returned-borrow syntax and semantics as the compatibility baseline for those designs.

Accept the first slice only after native tests verify field access, a move of the whole holder, and use of the origin after the last holder is destroyed. Test normal exits, `return`, `break`, `continue`, `?` during initialization, and `defer` ordering. Rejection tests should cover moving or writing the origin, temporary and borrowed origins, escaping moves, incompatible reaching paths, and use of a moved holder. Human and JSON diagnostics should locate the conflicting operation and its borrowed field initializer.

## 20. V2 completion scope

**Proposed and implemented within the scoped profiles below.** V2 preserves the v1 native workflow while extending stored borrows, adding deterministic and property testing, and expanding language and target coverage. V2 acceptance combines clean debug and release builds with native, ABI, cross-target, and diagnostic checks. Later capabilities in §16 retain their own design reviews.

### 20.1 Freestanding cross targets

`fang check` and `fang build` accept `--target x86_64-unknown-linux-gnu`, `--target aarch64-unknown-linux-gnu`, or `--target riscv64-unknown-linux-gnu`. Linux x86-64 is the default. AArch64 and RISC-V target selection requires `--freestanding`. Those two profiles emit little-endian 64-bit ELF with the same Fang primitive sizes as x86-64. The RISC-V baseline is RV64GC with LP64D. The AArch64 baseline is Armv8-A. Use `--entry` and explicit link objects for executable links under §18.3.

The cross-target C boundary initially accepts fixed-arity `extern "C"` declarations and function types with 32-bit or 64-bit integers, pointer-width integers, raw pointers, or a unit return. Each target uses the corresponding scalar calling convention. Other foreign signatures require their own ABI work. Hosted I/O, allocation, and time remain available on Linux x86-64. Cross-target conformance verifies object architecture, successful explicit static linking, and source or link rejection. Full runtime acceptance also runs the linked fixtures under compatible user-mode QEMU runners. Set `FANG_REQUIRE_CROSS_EXECUTION=1` to fail the integration suite if either runner is missing. [AAPCS64](https://github.com/ARM-software/abi-aa/blob/main/aapcs64/aapcs64.rst) · [LLVM RISC-V target guide](https://llvm.org/docs/RISCVUsage.html).

### 20.2 Deterministic property tests

An ordinary `test "name" { … }` runs once. A property test adds one read-only `u64` input, as in `test "name"(sample: u64) { … }`. The hosted runner supplies 64 generated inputs by default and runs each input in its own process. All discovered test bodies are checked before selection. It uses a fixed SplitMix64 mixing function on the base seed plus the zero-based case index, with unsigned 64-bit wrapping arithmetic. The default base seed is zero. Stop a property at its first failing case and continue with other tests.

`fang test --seed SEED` selects a decimal base seed. `--cases COUNT` sets a positive decimal case count. `--case INDEX` runs one zero-based property case and excludes ordinary tests. `--cases` and `--case` are mutually exclusive. `--exact NAME` selects tests by their exact name in discovery order. On failure, the diagnostics include the test name, case index, base seed, generated input, and declaration location so that the input can be reproduced. Programs retain access to their ordinary effects. Determinism covers test discovery and generated inputs.

### 20.3 Integer bit operations and byte encoding

`~` complements an integer at its declared width. `&`, `^`, and `|` combine equal-typed integers bit by bit. `<<` and `>>` take equal-typed integers. A negative count or a count at least the operand's width traps. Left shift discards bits shifted past the width. Right shift fills with the sign bit for signed integers and zero for unsigned integers. These are fixed-width bit operations. The checked arithmetic rules still apply to arithmetic operators.

From stronger to weaker, precedence is arithmetic, shifts, bitwise AND, XOR, OR, ordering, equality, logical AND, and logical OR. The bitwise binary operators associate left to right. Thus `flags & 1 == 0` compares the masked value with zero.

`core.bytes` provides checked little-endian and big-endian `u32` loads and stores through borrowed byte slices. The operations take an explicit byte offset and return `OutOfBounds` if the four-byte range is outside the slice. A failed store leaves the destination bytes intact.

### 20.4 Shared stored borrows across native calls

An ordinary shared parameter may borrow a local holder or forward another shared holder parameter. The holder's field loans remain active throughout the call. The callee can read borrowed fields or pass them as call-duration shared arguments. Exclusive parameters and ownership-transfer parameters for holders are deferred.

A named native function may return an owning holder with `-> move Holder from source`. The named origin is a sized shared parameter without stored borrows. Every borrowed field in a returned holder must derive from that parameter on every return edge. An eligible function may construct the result directly, return another such call, or return a local holder with an explicit `move`. A call returning an owning holder can initialize a local `let` or be returned by another compatible producer. Its origin argument must be an eligible local place or the caller's own declared producer origin. The resulting holder keeps the source loan active through its destruction. In the producer, cleanup runs while the returned origin loan is active.

The `move` qualifier identifies an owned record containing stored borrows. A v1 `-> T from source` still returns a single access path. Functions returning holders are named calls in this slice. Multiple named return origins, indirect calls returning holders, exclusive stored fields, and crossing the C ABI with a holder are separate work.

### 20.5 V2 examples

```fang
struct View { number: ref i32 }

fn view_of(number: i32) -> move View from number {
    return View.{ number from number }
}

fn read(view: View) -> i32 {
    return view.number
}

fn main() -> i32 {
    let number = 42
    let view = view_of(number)
    return read(view)
}
```

The native program exits with status 42.

```fang
test "unsigned mask and shift"(sample: u64) {
    assert ((sample >> 4) << 4) == sample & ~15
}
```

Run the fifth generated input with `fang test property.fang --exact "unsigned mask and shift" --seed 9 --case 4`.

## 21. V3 static libraries

**Implemented for V3.** `fang build --emit=staticlib FILE` compiles one Fang source root and its imports into a regular GNU archive containing one ELF object and a symbol index. The default output is `lib<stem>.a` in the current directory, and `-o PATH` selects another destination. Use `--freestanding` to exclude hosted modules. AArch64 and RISC-V require `--freestanding` and use the existing targets and C ABI restrictions in §20.1.

A library has no entry-point requirement and contains no Fang startup shim or test bodies. C ABI definitions retain their declared names and platform calling convention. Ordinary Fang functions, including public module functions, have internal linkage in the archive. This lets unrelated libraries use the same native helper names and keeps the compiler's native calling convention within each source root. C imports referenced by the emitted code remain ordinary unresolved symbols for the final link. The archive provides no automatic libc or memory-helper definitions. Use independently built C code or Fang `extern "C"` declarations to consume the exported definitions.

The driver uses `llvm-ar` on PATH or the executable selected by `FANG_LLVM_AR`. The reference tool is LLVM 23.1.7. The archive uses deterministic metadata and stores the object itself for redistribution. With fixed inputs, target, flags, and toolchain, the bytes are independent of the output path and temporary directory. The compiler replaces the destination only after successful generation. A missing archiver reports `FNG0109` and exit status 3. A failing archiver reports `FNG0109` and exit status 1. [LLVM archiver options](https://llvm.org/docs/CommandGuide/llvm-ar.html)

`--emit=staticlib` is mutually exclusive with `--emit=obj`, `--entry`, `--linker-script`, and `--link-object`. Supply archives explicitly to the final `fang build`, `fang run`, `fang test`, or C linker. V3 does not define binary module imports, native Fang ABI stability across compilation units, or shared library semantics.

```fang
extern "C" fn answer() -> i32 { return 42 }
```

Build `answer.fang` with `fang build --emit=staticlib answer.fang`. A second Fang source file can call it through the C ABI.

```fang
extern "C" fn answer() -> i32

fn main() -> i32 {
    unsafe { return answer() }
}
```

Run `fang run caller.fang --link-object libanswer.a` to observe exit status 42. V3 acceptance requires deterministic, self-contained archives, symbol isolation between independent libraries, successful Fang and C consumers, clean failures that preserve outputs, and the existing conformance suites in both compiler profiles. Freestanding archive fixtures must link and execute on AArch64 and RISC-V with QEMU execution required.

## 22. V4 standard library

**Implemented for V4.** Hosted Linux x86-64 adds `std.io.eprint` and `std.io.eprintln`. They mirror the stdout functions on the stderr stream, including explicit write errors and the possibility of partial output before a failure.

The portable `core.utf8` module provides `byte_at(text, index)` for checked byte access to a `str`, `scalar_count(text)` for counting Unicode scalar values, and `is_valid(bytes)` for checking arbitrary byte slices. An out-of-range byte index traps. Count operations use the existing guarantee that a `str` contains valid UTF-8. Validation rejects overlong encodings, surrogate values, truncated sequences, and encodings above U+10FFFF. [UTF-8 format](https://www.rfc-editor.org/rfc/rfc3629)

`core.mem.resize(mut buffer, allocator, size)` replaces a buffer's storage on a size change. It preserves the prefix up to the lesser size and zero-fills newly accessible bytes. A failed allocation leaves the original buffer and allocator intact. A successful replacement releases the original allocation exactly once and retains the supplied allocator for the new allocation. An unchanged size leaves the buffer untouched. A zero-sized buffer has no allocation.

Hosted `std.fs` owns a private Linux file descriptor in each move-only `File`. `open_read(path, mut scratch)` opens for reading and `create(path, mut scratch)` opens for writing and truncates an existing file. Paths are UTF-8, with up to 4095 bytes and no embedded NUL. The caller supplies scratch bytes for the terminating NUL. The functions may write scratch before returning an error. New files request mode 0600 subject to the process umask. Descriptors are close-on-exec.

`read(mut file, mut output)` returns the number of bytes written to the slice. Zero means EOF or an empty request. `write_all(mut file, input)` writes the complete slice or reports an error after any bytes already written. Open, read, and write retry interrupted calls. Operating system errors carry the signed negative Linux error code. `close(move file)` consumes the descriptor and reports close errors without retrying. Automatic destruction attempts to close any remaining descriptor once. It cannot report an error. Neither close operation guarantees durable storage. [Linux open](https://man7.org/linux/man-pages/man2/open.2.html) · [Linux close](https://man7.org/linux/man-pages/man2/close.2.html)

## 23. V5 developer tools

**Implemented for V5.** `fang version` and `fang --version` print the compiler package version. With `--json`, they emit a single JSON object with `schema_version` and `version`.

`fang test --summary=json` writes one JSON object to stdout after execution, with schema version 1 and numeric `passed`, `failed`, and `cases` fields. The first two count tests, and `cases` counts executed child processes, including ordinary tests and failing property cases. An empty unfiltered set produces zeros. Source errors, link errors, and selection errors retain the normal diagnostic path. This option suppresses test-child output and the human progress log. Failure diagnostics still go to stderr, using `--json` when requested. Test exit codes and replay options retain their existing behavior.

`fang build -g` emits DWARF 4 function names and source line tables for optimized machine code. Functions and statement locations use their original source files, including imported modules. Optimized-out code can have no machine address. Debugger value locations and type information are deferred. The option works with executable, object, and library emission and uses LLVM metadata without changing Fang semantics. [LLVM source-level debugging](https://llvm.org/docs/SourceLevelDebugging.html)

## 24. V6 shared libraries

**Implemented for V6.** `fang build --emit=sharedlib FILE` produces a hosted Linux x86-64 ELF shared object, defaulting to `lib<stem>.so`. `-o PATH` selects another output. LLVM emits position-independent code. LLD rejects unresolved required symbols and text relocations. A failed link preserves the destination.

The exported interface consists of C ABI definitions in the compiled Fang source and its imports. Native Fang functions are internal. Explicit native inputs supplied through `--link-object` may resolve foreign dependencies, but their definitions are not exported automatically. Fang supplies no startup shim and adds no libc. Consumers can link from C or load the library explicitly through the host dynamic loader. Fang's own executable commands retain static-link behavior.

V6 uses the existing Linux x86-64 C ABI subset. Stable Fang-native binary interfaces, shared libraries on other targets, and versioned sonames require separate designs.

## 25. Fang kernel example

The [kernel example](examples/kernel/README.md) uses the existing freestanding x86-64 object and explicit static link profile. A Multiboot assembly entry installs a stack and page tables, enters x86-64 mode, and calls Fang. The Fang code implements the serial driver and interactive shell. QEMU runs it with no disk or network devices attached. This example verifies the documented QEMU configuration and does not establish general bare-metal target support.
