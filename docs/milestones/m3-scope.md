# Milestone 3 Scope Sketch — Generics, Structural Interfaces, and Operator Overloading

Status: **starting point for planning**, not an implementation plan. A fresh session should read `docs/design.md` (especially §5.2, §5.6, §5.7, §5.8), `README.md`, the M0–M2 plans and `crates/luch` code, then write the full M3 plan with the normal planning workflow.

## Goal

Add Luch's generic programming layer on top of M2's ownership core: generic structs/enums/functions with angle-bracket syntax and inference, structural interfaces as constraints, operator overloading through standard interfaces, the `Copyable` marker constraint, and a prelude containing `Option<T>`, `Result<T, E>`, and the standard interfaces. Stay in the tree-walk interpreter with exact `path:line:col` diagnostics and thorough tests. No native backend yet.

## In scope

1. **Generics**
   - Type parameters on structs, enums, and functions: `struct Box<T> { T value; }`, `enum Option<T> { Some(T value), None }`, `Pair<A, B>`, `T max<T: Ordered + Copyable>(T a, T b)`.
   - Type arguments in type references: `Box<int>`, `Option<Point>`, nested `Box<Box<int>>`; lexer/parser handles `>>` in nested generic types versus comparison operators in expressions.
   - Multiple type parameters, arity checks (wrong number of type arguments is a diagnostic), duplicate type-parameter names, unknown type parameters, unknown type names.
   - Type inference at call sites and construction from argument types and expected type: `max(3, 7)`, `Box<int> b = Box { value = 1 };`, `Box b = { value = 1 };` where expected, `Option<int> x = Some(3);`, `Option<int> n = None;`. Explicit type arguments at call sites are optional for the planner to support; inference is required. Ambiguous/underdetermined inference produces a clear diagnostic.
   - Generic functions are type-checked **once** against their constraints, not per instantiation.
   - Generic type cycles that create infinitely sized values (e.g. `struct Loop<T> { Loop<T> inner; }` or instantiation-expanded cycles) are rejected; monomorphization is not needed in the interpreter, but the checker must reject infinite layouts.
   - `Copyable`, moves, `take`/`inout`, pattern `take`, and `drop` work through type parameters: moving/returning/`take`-ing a `T` needs no `Copyable`; copying a `T` requires `T: Copyable`; destructuring and building generic values follow M2 rules. Dropping an owned `T` works for all `T` (drop/copy/move capabilities supplied via the type witness/runtime descriptor).

2. **Structural interfaces and constraints**
   - Top-level `interface Name { ... }` declarations containing required function signatures, with `Self` standing for the implementing type, e.g.:

     ```
     interface Ordered {
         bool less(Self a, Self b);
     }
     ```

   - **Structural satisfaction**: a type satisfies an interface automatically when matching top-level functions (after substituting `Self`) are visible in the current file/prelude; there is no `implements` clause. No orphan/coherence machinery is needed yet (single file, duplicate function names already rejected), but resolution happens at each call/instantiation site from visible functions and hidden function tables (witnesses/dictionaries) are passed to generic code; record how the interpreter models them.
   - Constraints `T: Interface` and multiple constraints `T: Interface1 + Interface2`; unsatisfied constraints report the missing function/name with a clear diagnostic; interface bodies are checked for valid signatures and unknown types.
   - Constrained type parameters can call interface functions through normal syntax (dot-call on `Self` receivers included); inside a generic body only the operations guaranteed by constraints/built-ins are available.
   - `Copyable` is a compiler-recognized marker constraint satisfied automatically by copyable types (M2 copyability rules, now including generic instantiations: `Box<T>` copyable iff `T: Copyable`, etc.); it is not a structural interface.
   - Interfaces constrain generics statically only: no dynamic dispatch, no trait objects/existential values, no `dyn`.
   - Constraints and interfaces in prelude at minimum: `Equatable`, `Ordered`, arithmetic interfaces (`Add`, `Sub`, `Mul`, `Div`, `Rem` or planner-chosen names), plus `Copyable`. Method names and exact signatures are planner decisions consistent with the design doc (`equal`, `less`, `add`, `sub`, ...).

3. **Operator overloading**
   - Operators on user types are sugar over the standard structural interfaces:
     - `Equatable.equal(Self, Self) -> bool` supplies `==` and `!=`.
     - `Ordered.less(Self, Self) -> bool` supplies `<`, `<=`, `>`, `>=` (define exact derivations; e.g. `a > b` uses `less(b, a)`).
     - Arithmetic interfaces (`add`, `sub`, `mul`, `div`, `rem`) supply `+ - * / %` on matching operand types.
   - Operators on primitives keep their M0/M1 built-in behavior; composite types without an implementation get a clear diagnostic instead of a type mismatch; implementing the named function enables the operator without extra declarations.
   - Generic code can use operators when constraints guarantee them (`T: Ordered` allows `a < b`; `T: Equatable` allows `==`). Operators work inside generic bodies checked once, with the witness table supplying the implementation at instantiation.
   - Planning decision: whether unary `-`/`!` and compound assignment are in M3 (design doc only fixes binary comparisons/arithmetic interfaces); do not invent unsupported surface syntax.

4. **Prelude: `Option`, `Result`, and standard interfaces**
   - A built-in prelude always in scope contains at least:
     - `enum Option<T> { Some(T value), None }` (or equivalent payload syntax consistent with M1 enums).
     - `enum Result<T, E> { Ok(T value), Error(E error) }` (variant names consistent with design §5.5: `Ok` / `Error`).
     - Standard interfaces (`Equatable`, `Ordered`, arithmetic interfaces) and the `Copyable` marker.
   - `Option` and `Result` are ordinary generic enums implemented through the M3 mechanism, not special-cased by the checker/interpreter beyond being prelude declarations. Constructors (`Some(x)`, `None`, `Ok(x)`, `Error(e)`), expected-type inference, qualified forms (`Option.Some`), `switch`/`if ... is ...` patterns, exhaustiveness, copyability/move/drop, and `take` bindings all work.
   - Decide how the prelude is represented (e.g. embedded `.luch` source parsed/checked with the user file vs compiler-built symbols); prelude names can be shadowed only if the planner defines a consistent rule. Exact prelude helper functions are optional and minimal in M3 (`unwrap_or`-style helpers may wait for later std work).

5. **Checking, runtime, tests, docs**
   - Parser/AST: interface declarations, generic parameter lists with constraints on functions/structs/enums, type arguments at type references, `Self` type, prelude enums; no grammar changes to runtime expressions beyond generic type arguments.
   - Type checker: type-parameter environments, generic instantiation and inference, structural satisfaction and witness resolution, constraints, operator resolution, `Copyable`/move/drop rules with type parameters, generic cycle rejection, exhaustive matching on generic enums, exact-span diagnostics.
   - Interpreter: execute generic functions/types through dynamic values/witness tables, interface method calls, overloaded operators, prelude `Option`/`Result`, preserving M2 copy/move/ownership/drop semantics and drop order; no Rust panics for user errors.
   - Existing M0–M2 tests stay green; add unit tests, CLI fixtures, multi-line/CRLF/UTF-8 diagnostics; update `README.md`.

## Out of scope (explicitly deferred)

- `try`/`catch`/`fail` and error-propagation syntax (even though `Result<T, E>` exists as a type).
- Closures/function values, `for ... in`/iterators, string interpolation, slices/arrays/`List`/`Map`/`Set`, COW/refcount runtime, `Shared`/`Weak`.
- Modules/packages/`import`/`export`/`std.io` (single file + prelude still); separate compilation/caching; FFI/`unsafe`; threads/concurrency.
- Comptime, const generics, higher-kinded/associated types, generic methods inside types, dynamic dispatch/trait objects, classes/inheritance.
- Floats/`char`/numeric conversions, `Printable`/formatting redesign, package tooling, Cranelift/native backend.

## Suggested plan shape (for writing-plans)

- Task 1: AST/parser/lexer for interfaces, generic parameter lists/constraints, type arguments, `Self`, and prelude declarations.
- Task 2: type-checker type-parameter environments, generic instantiation/inference, structural satisfaction + witness tables, constraints, operator resolution, `Copyable`/move/drop rules, generic cycle checks.
- Task 3: interpreter execution of generics, interface witness calls, overloaded operators, prelude `Option`/`Result`, generic pattern matching with existing ownership semantics.
- Task 4: fixtures, CLI integration tests, README update, final review.
The planner may split or reorder tasks (for example, generics/type inference before interfaces/operators; prelude can be a separate task); each task should end with tests green and a commit.

## Details the planner should settle explicitly

- Exact generic declaration syntax for structs/enums (`struct Box<T>`), constraints placement (`T: Ordered + Copyable`), and how type arguments are parsed versus `<` comparisons and nested `>>`.
- Interface declaration syntax (function signatures with/without bodies, semicolon terminator), `Self` substitution rules, duplicate method/interface names, and diagnostics for malformed interface bodies.
- Structural satisfaction lookup/caching, witness/function-table representation in checker and interpreter, and behavior when multiple functions with a matching name/signature exist (should be impossible with M2 duplicate rules, but state it).
- Exact operator mapping and derived comparisons; which operator tokens are overloadable; error messages when an operator lacks an interface; mixed primitive/interface cases.
- Generic type inference boundaries (argument-driven, expected-type-driven, constructor inference, nested inference, ambiguity errors) and whether explicit function type arguments (`max<int>(...)`) are supported.
- Prelude representation (embedded source vs built-in), source spans/file name in diagnostics, shadowing rules, and exact payload field names/qualified variant syntax for `Option`/`Result`.
- Copyability/move/drop through type parameters and witness tables; how drop order and runtime descriptors work for generic values in the interpreter; infinite-size instantiation-cycle detection.
- Whether `Option`/`Result` get any helper functions in M3; keep the surface minimal otherwise.
