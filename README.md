# Luch

Luch is a compact, compiled, statically typed, memory-safe programming language: C-like syntax and feel, Rust-like safety and performance, Lua's small-core philosophy, and Go-like fast builds.

**Status: Milestone 4 — error handling and propagation.** The design is complete (see [docs/design.md](docs/design.md)); the implementation so far is a small Rust `luch` binary that lexes, parses, type-checks and tree-walk interprets the Milestone 0/1/2/3 subsets plus `try`, `try ... catch err`, catch-local fallback `return`, `fail`, and bare-return `Result<T, E>` sugar, with exact diagnostics and deterministic ownership/drops on error paths.

## Build and test

```sh
cargo build
cargo test
```

## Usage

```sh
cargo run -- check path/to/file.luch   # parse + type-check only
cargo run -- run path/to/file.luch     # check, then run int main()
cargo run -- run crates/luch/tests/fixtures/hello.luch
cargo run -- run crates/luch/tests/fixtures/ownership.luch
cargo run -- run crates/luch/tests/fixtures/generics.luch
cargo run -- run crates/luch/tests/fixtures/prelude.luch
cargo run -- run crates/luch/tests/fixtures/errors.luch
cargo run -- run crates/luch/tests/fixtures/try_catch.luch
cargo run -- run crates/luch/tests/fixtures/error_drop_order.luch
```

`luch run` writes the program's output to stdout and exits with `main`'s return value. Diagnostics are printed as `path:line:col: error: message` and exit 1; usage errors exit 2.

## Milestone 4 additions

- `try expr`: evaluates a `Result<T, E>` expression; on success yields `T`, on failure returns the exact error type `E` from the enclosing `Result<U, E>`-returning function (no error conversion/coercion). Valid in value and statement positions; without `catch` requires a `Result`-returning function with identical error type.
- `try expr catch err { ... }`: handles a `Result<T, E>` failure locally with a mutable owned `err: E` binding scoped to the catch block. Catch-local `return value;` supplies the fallback of type `T` when the try/catch value is used; every catch path must return a fallback or diverge via `fail`. In statement position the catch handler may fall through, and bare `return;` exits the catch handler early without returning from the enclosing function. Catch-local returns work through nested blocks, loops, switches, and nested try/catch expressions.
- `fail expr;`: early function failure with exact error type `E` in `Result<T, E>`-returning functions; an ordinary failed `Result` to callers, never intercepted by the current or an inner catch; runs normal deterministic cleanup/drops.
- Bare `return` sugar in `Result<T, E>` functions: `return x;` where `x: T` returns success and `return e;` where `e: E` returns failure. Ambiguous cases (`T == E`, nested `Result`, expressions matching both) are compile errors requiring explicit `Ok(...)` / `Error(...)`; explicit constructors are always allowed. Non-`Result` returns are unchanged.
- Ownership and drops: `try` consumes its operand as an owned value (copyable `Result` copies, move-only moves); success moves out `T` and failure moves `E` without double-dropping the wrapper; catch `err`, catch locals, and fallback returns drop in reverse creation order unless moved out; `fail` drops locals/take parameters like early `return` while the returned error moves out; custom `drop` runs exactly once on every new exit path.
- Runtime errors/panics (division/remainder by zero, overflow, stack overflow) remain diagnostics and are not catchable; catch handles only `Result` failures from `try`.

## Milestone 3 additions

- Generics: `<T>` parameter lists on structs, enums, and functions, with multiple parameters and `T: Interface + Copyable` constraints; `Box<int>`, `Pair<A, B>`, nested `Box<Box<int>>`; arity/duplicate/unknown-name checks and generic infinite-size cycle rejection.
- Inference: call-site argument and expected-result inference (`max(3, 7)`), generic struct/enum construction from expected type or fields/payloads, omitted-argument local declarations (`Box b = { value = 1 };`), qualified prelude variants (`Option.Some(3)`, `Option.None`, `Result.Ok(1)`), and clear underdetermined-inference diagnostics. Explicit call type arguments (`max<int>(...)`) are not supported in M3.
- Interfaces and constraints: top-level `interface Name { Ret method(Self ...); }`, structural satisfaction by visible top-level functions after substituting `Self`, plain and dot-call interface methods inside checked-once generic bodies, generic witness functions, prelude `Equatable`, `Ordered`, `Add`, `Sub`, `Mul`, `Div`, `Rem`, and the compiler-recognized `Copyable` marker. Static generics only; no dynamic dispatch, trait objects, or `dyn`.
- Operators: primitive operators keep M0/M1 behavior; user types overload `== !=` via `equal`, `< <= > >=` via `less` (with negation/reversal derivations), and `+ - * / %` via `add`/`sub`/`mul`/`div`/`rem`; constrained generic bodies use operators through witness tables.
- Prelude: embedded prelude declarations always in scope, including generic `enum Option<T> { Some(T value), None }` and `enum Result<T, E> { Ok(T value), Error(E error) }` implemented through the normal generic-enum mechanism (constructors, expected-type inference, patterns, exhaustiveness, copyability/moves/drops, `take` bindings). Prelude names cannot be shadowed.
- Ownership through type parameters: moving, `take`, and returning owned `T` need no `Copyable`; copying `T` or `Box<T>` requires `Copyable`; generic values copy/move/drop through their concrete runtime type, preserving M2 drop order and partial-move behavior. Generic custom `drop` declarations are not supported in M3; non-generic structs/enums still get custom `drop`.

## Milestone 2 subset

- Primitive types: `int` (64-bit signed), `bool`, `string`, `void` (return type only), with mutable and `const` locals.
- Named composite types declared in the file:
  - `struct Name { Type field; Type field = default; }` with optional constant-expression defaults over primitive literals, forward references, duplicate/unknown/void checks, and infinite-size cycle rejection.
  - `enum Name { Variant(Type field, ...), Empty }` with positional payload fields and zero-payload variants.
- Struct values: positional, named, explicit, and expected-type bare literals; field access/chained fields; field assignment on mutable places. Enum values: qualified and expected-type bare construction.
- Parameter conventions (signature-only; calls stay plain):
  - `Type name` — read-only borrow, no copy on passing; rejects literals as `inout`, const/read-only borrows as mutable places, and moving out of read-only/inout parameters.
  - `inout Type name` — mutable borrow of a caller mutable place (locals, fields, `inout` params, `take` params, owned pattern bindings); mutates in place and can be forwarded.
  - `take Type name` — ownership transfer; caller place becomes moved-from until reassigned; callee owns and drops the value at function end unless moved/returned.
  - Call-site alias checking rejects overlapping places used with `inout`/`take`; disjoint field paths are allowed. Builtin parameters are read-only.
- Copyability and moves: primitives and `string` are copyable; structs/enums are copyable iff all fields/payloads are; types defining `drop` and composites containing them are move-only. Copyable values copy on assignment, owned argument passing, return, literal construction, and non-`take` pattern binding; move-only values move. Use-after-move is diagnosed with exact spans, tracking maybe-moved places through `if`/`else` and `while`; reassignment reinitializes. Moving a field marks that path moved while sibling fields stay usable.
- Destructors: `void drop(inout Type x)` in the same file defines cleanup for a struct/enum; wrong signatures and duplicate drops are diagnosed. Custom drop runs before fields/payloads are dropped recursively in reverse declaration/positional order; locals/bindings drop reverse creation order, take parameters drop after body locals reverse declaration order, plain/inout parameters never drop. Cleanup runs on normal fallthrough, early `return`, and overwrite (RHS evaluated before old target drops); moved fields are skipped, and custom `drop` may inspect remaining fields (reading a moved-out field is a runtime error). No `fail`/`try` unwinding exists in M2, so cleanup is guaranteed on normal fallthrough, `return`, and overwrite only.
- Dot-call/UFCS: `x.f(a)` is sugar for `f(x, a)` with receiver convention from the first parameter (read-only, `inout`, or `take`); supports field-chain and call receivers (`a.b.f()`, `make().f()`). Resolution searches user free functions only; builtins are not dot-callable; field access without `(` and dot-call with `(` are unambiguous. No methods inside types, classes, or vtables.
- Pattern matching: `switch` statements with no fallthrough, enum exhaustiveness, scoped cases, literal/constant cases, variant destructuring, comma-separated payload-less alternatives; `if expr is Pattern`. `take` pattern bindings (`case Some(take f):`, `if opt is Some(take f)`) move payloads out of owned mutable places/take params/pattern bindings or temporaries, partially move the scrutinee (unusable as a whole, remaining fields drop normally) and skip moved payloads on drop. Non-`take` bindings copy copyable payloads and are read-only borrow-like bindings for move-only payloads. Nested patterns are not yet supported.
- Functions, `if`/`else if`/`else`, `while`, nested blocks, `return`, `const`, comments, literals, arithmetic/comparisons/logical operators, and parentheses as in M0.
- Temporary bootstrap builtins (no imports yet): `print_int(int)`, `print_string(string)`, `print_bool(bool)`, `println()`.

Multi-line, CRLF, and UTF-8 diagnostics keep exact `path:line:col` positions.

Not yet implemented: error conversion/coercion traits, universal error base types, error sets/unions, `?`, exceptions/unwinding or catching panics, new `Result` helper functions, closures/function values, borrowed views/slices, containers/COW/`Shared`/`Weak`, `for ... in`/iterators, modules/packages/`import`/`export`/`std.io`, comptime, const/higher-kinded/associated generics or generic methods, dynamic dispatch/trait objects, floats/`char`/numeric conversions, `Printable`/formatting redesign, FFI/`unsafe`, threads/concurrency, package tooling, and the Cranelift native backend.

## Documents

- [Language design](docs/design.md)
- [Milestone 0 implementation plan](docs/superpowers/plans/2026-12-15-luch-m0-walking-skeleton.md)
- [Milestone 1 implementation plan](docs/superpowers/plans/2026-12-15-luch-m1-composite-types.md)
- [Milestone 2 implementation plan](docs/superpowers/plans/2026-12-15-luch-m2-ownership.md)
- [Milestone 3 implementation plan](docs/superpowers/plans/2026-12-15-luch-m3-generics-interfaces.md)
- [Milestone 4 implementation plan](docs/superpowers/plans/2026-12-15-luch-m4-errors.md)
