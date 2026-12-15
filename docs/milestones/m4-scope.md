# Milestone 4 Scope Sketch — Error Handling and Error Propagation

Status: **starting point for planning**, not an implementation plan. A fresh session should read `docs/design.md` (especially §5.5 Errors, §5.6 generics/witnesses, §5.8 control flow, §5.3 ownership), `README.md`, the M0–M3 plans and `crates/luch` code, then write the full M4 plan with the normal planning workflow. M3's prelude already provides `Result<T, E>` (`Ok` / `Error`); M4 adds the language's error syntax and semantics on top of it.

## Goal

Add recoverable error handling to Luch: `try` propagation, `try ... catch err { ... }` local handling with catch-local `return` fallbacks, the `fail expr;` early-error statement, and bare-return success/error sugar for functions returning `Result<T, E>`. Preserve exact `path:line:col` diagnostics and M2/M3 ownership, move, and drop correctness on every new exit path. Stay in the tree-walk interpreter; no native backend yet.

## In scope

1. **Syntax and grammar**
   - **`try expr`** — an expression that attempts a fallible expression (type `Result<T, E>`); on failure it returns the error from the enclosing function, on success it evaluates to `T`.
     ```
     int n = try parse_int(text);
     ```
   - **`try expr catch err { ... }`** — an expression that attempts the fallible expression and handles failure locally; `err` is an ordinary error-typed binding in scope only inside the catch block; the whole expression has the success type `T`.
     ```
     int port = try parse_port(config) catch err {
         print_string("bad port: ");
         print_string(err);
         println();
         return 8080;          // fallback value of the try/catch
     };
     ```
   - **Catch-local `return`** (design §5.5):
     - When the try/catch value is used, every path through the catch block must supply a fallback by `return value;` of the success type `T`, or diverge via `fail`/another non-returning construct. Falling off the end or `return;` in value position is a compile error.
     - When the try/catch is a statement and its value is unused, catch may simply fall through (execution continues after the statement); `return;` exits the catch block early. There is no implicit last-expression value.
     - A catch-local `return` never returns from the enclosing function; it only supplies the fallback for the try/catch expression. This must hold inside nested blocks/loops within catch too (planner defines exact rules).
   - **`fail expr;`** — a diverging statement that leaves the enclosing `Result`-returning function with a failure. It is an ordinary early return of an error value, not an exception: callers see a normal failed `Result`; it is not caught by the current or an inner `catch`; normal cleanup runs. Required inside catch when a function wants to propagate a (possibly mapped) error rather than supply a fallback. Allowed in any block/loop/catch in a `Result`-returning function.
     ```
     Result<int, string> load(string path) {
         int n = try parse_int(path) catch err {
             fail "wrapped: ";   // error type must match load's error type
         };
         return n;
     }
     ```
     (Planner settles whether error wrapping needs a helper/concatenation; M4 has no string concatenation — use error types that already exist.)
   - **Bare `return` sugar for `Result`-returning functions** (design §5.5, now implemented):
     - In a function returning `Result<T, E>`, `return x;` where `x` has type `T` is a success; `return e;` where `e` has type `E` is a failure, resolved by expected type.
     - If the expression could fit both success and failure (e.g. `T` and `E` are the same type, or nested `Result`), it is a compile error and `Ok(x)` / `Error(e)` must be written explicitly. Explicit constructors are always allowed.
     - Functions returning non-`Result` types keep the existing `return` behavior.
   - Grammar/precedence for `try` and `catch` (what expression `try` applies to, how `catch` attaches, parentheses, nesting, expression positions such as variable initializers, assignment, `return`, call arguments, conditions, and statement position) is for the planner to pin down; examples above must parse and type-check.
   - `try`/catch/fail are keywords/statements only as specified; no `?` sigil, no `else` handler keyword, no exceptions/`throw`.

2. **Typing rules**
   - `try expr`: `expr` must have type `Result<T, E>`; yields `T`. The enclosing function must return `Result<U, E>` with the **identical** error type `E`; no implicit error conversion/coercion. `try` outside a `Result`-returning function or with a different error type is a diagnostic.
   - `try expr catch err { ... }`: `expr: Result<T, E>`, `err: E` (owned binding), expression type `T`; catch fallback must type-check as `T`; statement-position fallthrough rules above.
   - `fail expr;`: `expr` must have the enclosing function's exact `Result` error type `E`; only valid in a `Result`-returning function.
   - `err` binding is a normal typed error value: pattern matching (`switch err`, `if err is ...`), `take` bindings, moves, copies, and drops follow existing M1–M3 rules. `Result<T, E>` and its payloads keep generic/Copyable/move/drop behavior from M3.
   - Definite-return and divergence analysis understand `fail`, `try` failure propagation, and try/catch expressions (including catch paths that always fail or return fallback).
   - Panics/runtime errors (division by zero, overflow, bounds, explicit panic) are still diagnostics and are **not** catchable; `catch` handles only `Result` failures from `try`.

3. **Ownership, drops, and runtime semantics**
   - `try` consumes its `Result` operand according to existing move/copy rules (planner states whether copyable Results copy or move); on success the `T` payload is produced and any remaining wrapper/error state is not double-dropped; on failure the error `E` moves into the enclosing function's return value.
   - `try ... catch` success yields/moves `T`; failure moves `E` into `err`; catch fallback `return value;` moves/copies the fallback; the `err` binding and catch-scoped locals are dropped on every exit path unless moved out.
   - `fail` evaluates its error expression, then runs the same early-return cleanup as `return`: locals/temporaries owned by the function drop in the established M2 order (custom `drop` runs), while the returned error value moves out without being dropped.
   - `return` inside catch supplies the fallback and runs cleanup for catch/block locals appropriately; it must not skip or duplicate drops in the enclosing function; nested try/catch and loops must propagate outcomes and cleanup correctly.
   - Interpreter control flow extends to function-level success/failure results, catch-local return fallbacks, `fail`, and nested `try`/`catch`/loops; no Rust panics for user errors. Existing `Result` constructors/patterns and M2 drop-order/partial-move behavior stay intact.

4. **Checking, runtime, tests, docs**
   - Parser/AST for `try`, `try ... catch`, `fail`, catch-local `return` contexts (existing `return` AST plus contextual interpretation), and any precedence/grouping markers needed.
   - Type checker: exact error-type matching, bare-return resolution and ambiguity errors, catch fallback typing/definite assignment, statement-value contexts, divergence, move/copy/drop checking on all new paths, generic/constrained functions returning `Result`.
   - Interpreter: evaluate try/catch/fail/bare returns, execute drops and moves correctly on every path, propagate failures through normal function calls, keep runtime-error diagnostics separate.
   - Exact-span diagnostics including multi-line/CRLF/UTF-8 cases; add unit tests and CLI fixtures (e.g. `errors.luch`, `try_catch.luch`, drop-order-on-error fixtures); keep all existing M0–M3 tests green; update `README.md`.

## Out of scope (explicitly deferred)

- Closures/function values, `for ... in`/iterators, borrowed views/slices, containers/COW/refcounts/`Shared`/`Weak`.
- Modules/packages/`import`/`export`/`std.io` (single file + prelude still); package tooling.
- Comptime, FFI/`unsafe`, threads/concurrency, floats/`char`/numeric conversions, string interpolation/concatenation additions.
- Error conversion traits, a universal error base type, error sets/unions, `?` operator, `throw`/exceptions/unwinding, catching panics.
- New `Result`/`Option` helper functions beyond what M3 already has (unless trivially required); dynamic dispatch; Cranelift/native backend.
- Any new cleanup construct like `defer`; cleanup remains ownership-based.

## Suggested plan shape (for writing-plans)

- Task 1: AST/parser for `try`, `try ... catch err { ... }`, `fail expr;`, and the grammar/precedence needed for value and statement positions.
- Task 2: type checker for `try`/catch/`fail`, bare-return `Result` sugar and ambiguity, exact error-type identity, catch fallback/divergence rules, and move/drop checks on the new paths.
- Task 3: interpreter support for function-level failure results, try propagation, local catch/fallback returns, `fail`, nested control flow, and cleanup/drop behavior.
- Task 4: fixtures, CLI integration tests, README update, final review.
The planner may split or reorder tasks (e.g. bare-return sugar separate from try/catch); each task should end with tests green and a commit.

## Details the planner should settle explicitly

- Exact grammar and precedence of `try` / `catch` (operand expression extent, chaining/nesting, parenthesization, `try` in `if`/`while` conditions and arguments), and how catch-local `return` interacts with surrounding loops/blocks and nested catch blocks.
- Whether `err` is mutable or read-only, whether it can be reassigned/moved/taken-pattern-matched, and drop timing for `err` and catch temporaries.
- Whether `try` moves or copies a copyable `Result` operand, how `try` on rvalues/temporaries behaves, and how Result wrapper values are represented/dropped in the interpreter without double drops.
- Bare-return resolution details with generic type parameters, nested `Result`, `T == E`, type aliases (none yet), and exact ambiguity diagnostics.
- `fail` in `main`/non-Result functions, inside catch, inside loops, and whether `return;` is allowed as a catch fallback in statement position only.
- Exact error messages and spans for every new diagnostic; confirm runtime panics remain uncatchable.
- Any interpreter representation change for function return outcomes (success/failure) so M2 drop order and M3 witness/type-parameter behavior remain correct.
