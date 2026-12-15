# Milestone 2 Scope Sketch — Ownership, Parameters, and Deterministic Destruction

Status: **starting point for planning**, not an implementation plan. A fresh session should read `docs/design.md` (especially §5.3, §5.4, §5.6, §5.8, §5.10), `README.md`, the M0/M1 plans and `crates/luch` code, then write the full M2 plan with the normal planning workflow.

## Goal

Add Luch's ownership core on top of M1's composite types: the `inout` / `take` parameter conventions, moves and use-after-move checking, automatic `drop` destructors and move-only types, dot-call (UFCS) methods, and `take` pattern bindings. Stay in the tree-walk interpreter with exact `path:line:col` diagnostics and thorough tests. No native backend yet.

## In scope

1. **Parameter conventions (keywords signature-only; call sites stay plain)**
   - `Type name` (default): read-only borrow. No copy is made just to pass an argument; callee cannot mutate it or keep it. Places and rvalues (temporaries/literals) are both allowed.
   - `inout Type name`: mutable borrow of the caller's place (mutable local or field path). Callee may mutate in place; caller keeps ownership. Literals, `const` bindings and read-only places are rejected as `inout` arguments.
   - `take Type name`: ownership transfer. `take` always moves, even for copyable types; the caller's place is moved-from and unusable until reassigned. Rvalues are allowed (the callee owns and drops the temporary).
   - Call-site alias checking: passing the same place as two `inout` arguments is an error; conflicting `inout` + read-only/take uses of the same place are errors at least for the same variable. Whether disjoint fields (`inout p.x`, `inout p.y`) are allowed is for the planner to settle.
   - Return values are owned by the caller; no returning borrowed views/parameters yet. `main` and builtins keep working with these conventions (builtin parameters are read-only).

2. **Copyable vs move-only and moves**
   - Primitives and `string` are copyable. A struct is copyable iff all fields are copyable; an enum is copyable iff all variants' payloads are copyable.
   - A type that defines `drop` is **move-only**, and any struct/enum containing a move-only field/payload is move-only.
   - Copyable values copy on assignment, argument passing, return, literal construction, and pattern binding. Move-only values move in those positions; `take` moves any type.
   - Moving from locals/fields makes that place unusable (exact-span use-after-move diagnostics) until reassigned/reinitialized. Track "maybe moved" through `if`/`else` and `while`; moving out of a `const` or a read-only borrow is rejected.
   - Structural construction/assignment drops/overwrites old owned values correctly (no double drops, no leaks in the interpreter model). Exact rules for moving fields out of structs/enums and partial moves are tied to `take` patterns below.

3. **Destructors (`drop`)**
   - A type gets custom cleanup by defining `void drop(inout Type x)` in the same file (packages/modules come later); the compiler resolves `drop` from the type definition, not by call-site structural lookup. Wrong-signature or duplicate `drop` declarations are diagnosed.
   - The compiler invokes `drop` automatically when an owner dies: scope exit, early `return`, overwrite/reassignment, and at the end of a function for owned `take` parameters. After `drop` runs, fields are dropped automatically; moved-out values are never dropped again.
   - Drop order is deterministic (reverse creation/declaration order; planner pins the exact order for fields, locals and parameters and tests it using printing `drop` implementations).
   - Explicit early cleanup is just a consuming function (`void close(take File f) { ... }`): the argument is dropped at the end of `close`. No new syntax is needed; `drop` idempotence is the user's responsibility.
   - No host/OS resource type is needed for M2: tests define structs with printing `drop` implementations.

4. **Dot-call / UFCS**
   - `x.f(a)` is pure sugar for `f(x, a)`; the first parameter's convention determines the receiver: read-only borrow, `inout` mutation, or `take` consumption.
   - No methods inside structs, no classes, no vtables. Resolve `f` as a free function whose first parameter accepts the receiver's type and whose remaining arguments match. Field-vs-function name collisions and whether builtins can be dot-called are planner decisions (record them).

5. **`take` pattern bindings and partial moves**
   - `switch` cases and `if ... is ...` accept `take` before a binding (`case Some(take f):`, `if opt is Some(take f)`), moving the payload out of the scrutinee.
   - The scrutinee must be an owned local/place or temporary; after a `take` binding it is partially moved (the moved payload is gone, remaining fields still drop normally) and cannot be used as a whole afterwards. Without `take`, binding behavior stays as in M1 (copy/read-only).
   - Non-`take` patterns still copy/borrow as in M1; nested patterns remain out of scope.

6. **Checking, runtime, tests, docs**
   - Type checker: copyability computation, parameter convention checks, call-site alias checks, move/initialization dataflow, `drop` validation, UFCS resolution, `take` pattern partial-move tracking, exact-span diagnostics.
   - Interpreter: copy vs move semantics, in-place `inout` mutation, consuming `take` calls, automatic destructor execution on all exit/overwrite paths, dot-call execution, `take` payload extraction; no Rust panics for user errors.
   - Existing M0/M1 tests stay green (updating only where M1 copy/pass-by-value assumptions must align with the new conventions); add unit, CLI fixture, and multi-line/CRLF/UTF-8 diagnostic tests; update `README.md`.

## Out of scope (explicitly deferred)

- Generics, structural interfaces, operator overloading, `Option<T>`, `Result<T, E>`.
- Closures, borrowed views/slices as types, stored references, COW/std containers/refcounts, `Shared`/`Weak`.
- `for ... in`/iterators, `try`/`catch`/`fail`, modules/packages/`import`/`export`, `std.io` (temporary print builtins stay).
- Comptime, FFI/`unsafe`, threads/concurrency, package tooling, floats/`char`/numeric conversions, Cranelift/native backend.
- `take` expressions outside parameters and pattern bindings; no general reference type syntax.

## Suggested plan shape (for writing-plans)

- Task 1: AST/parser for `inout`/`take` parameter keywords and `take` pattern bindings, plus parser plumbing for dot-call paths/receivers if needed.
- Task 2: type checker copyability, parameter conventions, call rules/aliasing, move/init dataflow, `drop` validation, UFCS resolution, `take` pattern partial moves.
- Task 3: interpreter ownership runtime: value copy/move, in-place `inout`, destructor invocation and drop order/insertion on all exit paths, `take` params, dot-call, `take` pattern extraction.
- Task 4: fixtures, CLI integration tests, README update, and final review.
The planner may split or reorder tasks (for example, core moves/drop before UFCS and `take` patterns); each task should end with tests green and a commit.

## Details the planner should settle explicitly

- Exact diagnostic wording and spans for use-after-move, move-out-of-const/borrow, alias conflicts, missing/wrong `drop` signatures, and dot-call resolution failures.
- Drop order for locals, fields, parameters, temporaries, and values overwritten by assignment; double-move/control-flow paths.
- Whether disjoint field paths may alias in one call; whether `take` patterns require a fully owned local vs allow temporaries; moving out of nested fields.
- Dot-call precedence when a field and a free function share a name; builtin dot-call support; receiver paths like `a.b.f()`.
- How existing M1 copy-by-value argument/return behavior is adjusted for read-only borrows while keeping copyable values safe; const composite locals and moves out of them.
- No `fail`/`try` unwinding exists in M2, so cleanup is required on normal fallthrough, `return`, and overwrite only; ensure this is documented in tests/README.
