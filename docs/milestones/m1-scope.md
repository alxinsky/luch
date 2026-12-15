# Milestone 1 Scope Sketch — Composite Types and Pattern Matching

Status: **starting point for planning**, not an implementation plan. A fresh session should read `docs/design.md`, `README.md`, the M0 plan at `docs/superpowers/plans/2026-12-15-luch-m0-walking-skeleton.md`, and the `crates/luch` code, then write the full M1 plan with the normal planning workflow.

## Goal

Extend the M0 walking skeleton with user-defined composite data types and pattern matching, staying in the tree-walk interpreter with exact `path:line:col` diagnostics and thorough tests. No native backend yet.

## In scope

1. **Named types**
   - `struct Name { Type field; ... }` with optional per-field defaults. For M1, defaults must be compile-time constant expressions over primitive literals (M1 has no comptime evaluator yet; function calls in defaults are out of scope).
   - `enum Name { Variant(Type field, ...), Empty }` — payload-carrying variants with positional payload fields (declaration names are for documentation/patterns) and zero-payload variants.
   - Named type references, including forward references within the file; duplicate type/field/variant names are errors.
   - Reject infinitely sized value cycles (direct or indirect struct/enum recursion with no indirection type available yet).
   - Suggested: type names live in a namespace separate from function names.

2. **Values and expressions**
   - Struct literals: positional `Point p = { 3, 4 };`, named `Point q = { y = 4, x = 3 };`, explicit `Point { ... }`, and bare `{ ... }` inferred from expected type. No mixing positional and named fields. Missing fields with defaults use the default; missing fields without defaults are compile errors.
   - Field access `p.x` (chained `a.b.c`) and field assignment `p.x = expr;` on mutable locals.
   - Enum construction: qualified `Shape.Circle(2)` and expected-type bare `Circle(2)` (zero-payload `Empty` / `Shape.Empty`); variant arity/type checks.
   - Composite values copy on assignment, argument passing, return, and literal construction (all M1 types are copyable; move-only types arrive with ownership). Mutating a copy does not affect the original.
   - Equality/ordering operators stay primitive-only (`int`, `bool`, `string`); interface-based operators come later.

3. **Statements and patterns**
   - `switch expr { case Pattern: ... default: ... }` as a statement: no fallthrough, no implicit value, cases are scoped, `default` allowed as catch-all.
   - Enum cases destructure variants by position (`case Circle(r):`, `case Rect(w, h):`, `case Empty:`); payload-less variants; primitive literal/constant cases; comma-separated payload-less alternatives (`case 0, 1, -1:`); no payload-less bindings in comma lists.
   - Enum switch must be exhaustive (all variants or `default`); non-enum scrutinees require `default`.
   - `if expr is Pattern { ... } else { ... }`: single patterns only (variant with bindings, payload-less variant, literal/constant); optional `else`; no comma alternatives, ranges, guards, or exhaustiveness check; bindings are scoped to the matched block.
   - No nested patterns, no value-producing switch, no arrow form, no range patterns, no pattern guards.
   - Pattern bindings copy payload values; `take` pattern bindings arrive with ownership.

4. **Checking and runtime**
   - Type checker over named types: field/literal/variant typing, copy rules, pattern typing, exhaustiveness for enums, definite-return behavior unchanged.
   - Interpreter: composite values with copy semantics, field read/write, switch/if-is execution, payload binding, runtime errors unchanged (no panics for user errors).
   - Diagnostics keep exact byte spans and the `path:line:col` contract; include multi-line/CRLF/UTF-8 tests.
   - CLI, `main`, and temporary builtins unchanged; add fixtures, integration tests, and update `README.md`.

5. **Verification**
   - Existing 44 tests stay green; `cargo fmt --check` clean; new unit + CLI tests cover each feature and error message.

## Out of scope (explicitly deferred to later milestones/plans)

- Generics, structural interfaces, operator overloading, `Option<T>`, `Result<T, E>`.
- Ownership (`inout`/`take`, moves, borrows, non-escaping views, `drop`, move-only types, COW containers, `take` pattern bindings).
- Dot-call/UFCS methods (waits for receiver conventions).
- Closures, `for ... in`, iterator protocol, `try`/`catch`/`fail`, `Result`.
- Floats, `char`, numeric conversions (M0 primitives remain: `int`, `bool`, `string`, `void`).
- Modules/packages/`import`/`export`; `std.io`; the bootstrap print builtins stay.
- Comptime, FFI/`unsafe`, threads/concurrency, package tooling, Cranelift/native backend.

## Suggested plan shape (for writing-plans)

- Task 1: AST + parser for struct/enum declarations, struct literals, field access/assignment, enum variant paths.
- Task 2: parser for `switch`/`case`/`default` and `if ... is ...` patterns.
- Task 3: type checker for named types, declarations, literals, fields, variants, copy rules, pattern typing, exhaustiveness.
- Task 4: interpreter for composite values, copying, field assignment, switch/is execution, bindings.
- Task 5: fixtures, CLI integration tests, README update, and final review.
The planner may split or reorder tasks; each should end with tests green and a commit.

## Details the planner should settle explicitly

- Exact ordering/namespace rules for types vs functions and error message wording for duplicates, unknown fields/variants, missing fields, bad payload arity/types, cycles, and non-exhaustive switches.
- Whether expected-type bare variant names shadow/conflict with variables or type names, and how qualified `Type.Variant` is parsed versus field access `value.field`.
- Whether `const` composite locals are allowed (copyable values suggest yes) and how constant defaults are represented/validated.
- No unreachable-pattern analysis required in M1; exhaustive enum coverage is enough.
- Any new diagnostics should carry exact spans, not just statement spans.
