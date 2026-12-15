# Luch

Luch is a compact, compiled, statically typed, memory-safe programming language: C-like syntax and feel, Rust-like safety and performance, Lua's small-core philosophy, and Go-like fast builds.

**Status: Milestone 0 walking skeleton.** The design is complete (see [docs/design.md](docs/design.md)); the implementation so far is a small Rust `luch` binary that lexes, parses, type-checks and tree-walk interprets a scalar subset of the language.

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

## Milestone 0 subset

- Types: `int` (64-bit signed), `bool`, `string`, `void` (return type only).
- Top-level functions returning a type, e.g. `int add(int a, int b) { ... }`.
- Mutable locals `int x = 1;`, `const` locals, assignment, `if`/`else if`/`else`, `while`, nested blocks, `return`.
- Expressions: integer/boolean/string literals, unary `-`/`!`, binary `+ - * / %`, comparisons, short-circuit `&&`/`||`, calls, parentheses.
- Comments `//` and nested `/* ... */`; decimal/hex/binary/octal integer literals with `_` separators; string escapes.
- Temporary bootstrap builtins (no imports yet): `print_int(int)`, `print_string(string)`, `print_bool(bool)`, `println()`.

Not yet implemented: ownership/moves, `inout`/`take`, structs/enums/pattern matching, generics/interfaces, closures, modules/packages, `for`/`switch`, errors (`Result`/`try`/`catch`), `Option`, comptime, `drop`, FFI, threads, and the Cranelift native backend.

## Documents

- [Language design](docs/design.md)
- [Milestone 0 implementation plan](docs/superpowers/plans/2026-12-15-luch-m0-walking-skeleton.md)
