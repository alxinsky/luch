# Luch

Luch is a compact, compiled, statically typed, memory-safe programming language: C-like syntax and feel, Rust-like safety and performance, Lua's small-core philosophy, and Go-like fast builds.

**Status: Milestone 2 — ownership, parameters, and deterministic destruction.** The design is complete (see [docs/design.md](docs/design.md)); the implementation so far is a small Rust `luch` binary that lexes, parses, type-checks and tree-walk interprets the Milestone 0/1 subsets plus `inout`/`take` parameters, moves and use-after-move checking, automatic `drop` destructors, dot-call/UFCS methods, and `take` pattern bindings.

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
```

`luch run` writes the program's output to stdout and exits with `main`'s return value. Diagnostics are printed as `path:line:col: error: message` and exit 1; usage errors exit 2.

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

Equality and ordering remain primitive-only (`int`, `bool`, `string`). Multi-line, CRLF, and UTF-8 diagnostics keep exact `path:line:col` positions.

Not yet implemented: generics/interfaces/operator overloading, `Option`/`Result`, closures, borrowed views/slices, `for ... in`/iterators, `try`/`catch`/`fail`, modules/packages/`import`/`export`/`std.io`, comptime, floats/`char`/numeric conversions, FFI/`unsafe`, threads/concurrency, package tooling, and the Cranelift native backend.

## Documents

- [Language design](docs/design.md)
- [Milestone 0 implementation plan](docs/superpowers/plans/2026-12-15-luch-m0-walking-skeleton.md)
- [Milestone 1 implementation plan](docs/superpowers/plans/2026-12-15-luch-m1-composite-types.md)
- [Milestone 2 implementation plan](docs/superpowers/plans/2026-12-15-luch-m2-ownership.md)
