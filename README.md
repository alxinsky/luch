# Luch

Luch is a compact, compiled, statically typed, memory-safe programming language: C-like syntax and feel, Rust-like safety and performance, Lua's small-core philosophy, and Go-like fast builds.

**Status: Milestone 1 — composite types and pattern matching.** The design is complete (see [docs/design.md](docs/design.md)); the implementation so far is a small Rust `luch` binary that lexes, parses, type-checks and tree-walk interprets the Milestone 0 scalars plus named structs, enums, and pattern matching.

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
```

`luch run` writes the program's output to stdout and exits with `main`'s return value. Diagnostics are printed as `path:line:col: error: message` and exit 1; usage errors exit 2.

## Milestone 1 subset

- Primitive types: `int` (64-bit signed), `bool`, `string`, `void` (return type only), with mutable and `const` locals.
- Named composite types declared in the file:
  - `struct Name { Type field; Type field = default; }` with optional constant-expression defaults over primitive literals, forward references, duplicate/unknown/void checks, and infinite-size cycle rejection.
  - `enum Name { Variant(Type field, ...), Empty }` with positional payload fields and zero-payload variants.
- Struct values: positional `Point p = { 3, 4 };`, named `Point q = { y = 4, x = 3 };`, explicit `Point { ... }`, and expected-type bare `{ ... }` literals; field access `p.x` / chained `a.b.c`; field assignment `p.x = expr;` on mutable locals. Composite values copy on assignment, argument passing, return, literal construction, and pattern binding.
- Enum values: qualified `Shape.Circle(2)` / `Shape.Empty` and expected-type bare `Circle(2)` / `Empty`; variant arity and payload types are checked.
- `switch expr { case Pattern: ... default: ... }` statements with no fallthrough, scoped cases, enum exhaustiveness checking, literal/constant cases, variant destructuring, and comma-separated payload-less alternatives.
- `if expr is Pattern { ... } else { ... }` binding checks with variant/literal/constant patterns; bindings are scoped to the matched block.
- Functions, `if`/`else if`/`else`, `while`, nested blocks, `return`, `const`, comments, literals, arithmetic/comparisons/logical operators, and parentheses as in M0.
- Temporary bootstrap builtins (no imports yet): `print_int(int)`, `print_string(string)`, `print_bool(bool)`, `println()`.

Equality and ordering remain primitive-only (`int`, `bool`, `string`). Multi-line, CRLF, and UTF-8 diagnostics keep exact `path:line:col` positions.

Not yet implemented: ownership/moves, `inout`/`take`, generics/interfaces, operator overloading, closures, `for ... in`, modules/packages, `Result`/`try`/`catch`/`fail`, `Option`, comptime, `drop`, FFI/`unsafe`, threads, floats/`char`/numeric conversions, and the Cranelift native backend.

## Documents

- [Language design](docs/design.md)
- [Milestone 0 implementation plan](docs/superpowers/plans/2026-12-15-luch-m0-walking-skeleton.md)
- [Milestone 1 implementation plan](docs/superpowers/plans/2026-12-15-luch-m1-composite-types.md)
