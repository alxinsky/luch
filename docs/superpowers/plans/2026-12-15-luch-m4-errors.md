# Luch Milestone 4 Error Handling and Propagation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add recoverable error handling to Luch: `try` propagation, local `try ... catch err { ... }` with catch-local fallback `return`, `fail expr;`, and bare-return success/error sugar for `Result<T, E>`-returning functions, with exact diagnostics and deterministic ownership/drops on every new exit path.

**Architecture:** Keep the straight pipeline `span`/`diag` → `lexer` → `ast` → `parser` → `check` (+ `const_eval`) → `interp` in `crates/luch`. `check` produces a small `CheckInfo` side table (return modes and try operand/success/error types keyed by span) consumed by the tree-walk interpreter; the AST itself stays unchanged. The checker tracks catch-local return context and per-branch continuation/catch-return move states. The interpreter replaces `Flow` with a `Trap` control/error result so `try` failure unwinds expression evaluation with normal scope drops, and function-level success/failure are ordinary `Result` enum values.

**Tech Stack:** Rust edition 2021, standard library only, no external crates; `cargo test` and `cargo fmt --check`.

**Spec:** `docs/milestones/m4-scope.md` (M4 scope) and `docs/design.md` (§5.3, §5.5, §5.6, §5.8, §6).

## Global Constraints

- Rust edition 2021; no external crates; `cargo test` green after every task; commit after every task; existing M0–M3 tests stay green without semantic changes.
- All source files UTF-8. `Span` uses byte offsets; diagnostics print `path:line:col: error: message` (1-based line, character column). Multi-line, CRLF, and multi-byte UTF-8 positions stay exact. No Rust panics on user errors.
- M4 scope is exactly `docs/milestones/m4-scope.md`: `try expr`, `try expr catch err { ... }`, catch-local `return`, `fail expr;`, bare `return` Result sugar, exact error-type identity, ownership/drop correctness on every new exit path, fixtures/CLI/README. Tree-walk interpreter only.
- Settled M4 decisions:
  - **Syntax/precedence:** `try`, `catch`, `fail` are keywords. `try` is a unary prefix at the same level as `-`/`!`; its operand is the following unary expression including postfix chains, so `try f().x` is `try (f().x)` and `(try f()).x` needs parentheses. `catch err { ... }` attaches immediately after that operand; the resulting `try/catch` expression participates normally in binary/call/return/initializer contexts (`try f() catch e { return 0; } + 1` is `(try/catch) + 1`). Nested `try try f()` parses. `catch` body is a braced statement block with no implicit last-expression value. `fail expr;` is a statement only; `fail;` is a parse error (`expected expression`). `try`/`catch`/`fail` are not valid identifiers. No `?`, `else` handler, `throw`, or exceptions.
  - **AST:** `Expr::Try { expr: Box<Expr>, catch: Option<CatchClause>, span: Span }`; `CatchClause { binder: String, binder_span: Span, body: Block, span: Span }` (`catch` span from `catch` keyword through `}`; body span is `{...}`); `Stmt::Fail { value: Expr, span: Span }` (`span` from `fail` through `;`). `try` span runs from `try` through operand or catch block end.
  - **Statement/value position:** only a direct `Stmt::Expr(Expr::Try { .. })` is unused/statement position. Every other expression position (including nested try operands, conditions, call arguments, binary operands, return/initializer expressions) uses the value. Statement-position catch may fall through normally; bare `return;` exits the catch handler early and execution continues after the try statement; `return value;` there is an error. Value-position catch must have every path either supply `return value;` of type `T` or diverge via `fail`/all-branch exit; falling through or bare `return;` is an error. A catch-local `return` never returns from the enclosing function, inside nested blocks/loops/switch/if as well; nested `try/catch` has its own catch context. `err` is a mutable owned local of type `E` scoped to the catch block, supports assignment/moves/take/patterns, and drops with catch locals in reverse creation order (locals then `err`) unless moved out.
  - **Typing:** `try expr`: `expr: Result<T, E>`; yields `T`; without catch the enclosing function must return `Result<U, E>` with identical error type `E` (no coercion) and failure leaves the function with that `E`. `try ... catch err`: `expr: Result<T, E>`, `err: E`, yields `T`; valid in any function if the catch is in value or statement position as allowed. `fail expr;`: only in a `Result<T, E>`-returning function, `expr` must have exact type `E`; it is an early function failure and is never intercepted by any catch. `Result` constructors/patterns/generics/moves/drops keep M3 behavior. Runtime panics (division/remainder by zero, overflow, bounds, stack overflow) remain diagnostics and are not catchable.
  - **Bare-return sugar:** in a `Result<T, E>`-returning function, an expression of the full result type `Result<T, E>` (including explicit `Ok(...)`/`Error(...)`/`Result.Ok(...)`/`Result.Error(...)`) is returned as-is (`Plain`). Otherwise an expression matching only success type `T` is wrapped as `Ok(x)` (`ResultSuccess`), and one matching only error type `E` is wrapped as `Error(e)` (`ResultError`). If it can match both `T` and `E` (e.g. `T == E`, or both accept the same expression), report ambiguity and require explicit constructors. Result-constructor-headed expressions (`Ok(...)`, `Error(...)`, qualified forms) are always resolved against the full result type, never reinterpreted as a bare nested-Result success/error. Functions returning non-`Result` types keep existing `return` rules. Generic bodies resolve against declared parameter names once (`Result<T, E>` returning `x: T` is success, `e: E` is error; `Result<T, T>` with `x: T` is ambiguous).
  - **Operations/ownership:** `try` consumes its operand using normal owned consumption: copyable `Result<T, E>` places copy (original remains usable/drops once), move-only `Result` places move (source becomes moved). On success the `T` payload is extracted and the wrapper is consumed without dropping the payload or double-dropping; on failure `E` moves into the enclosing failure or catch binder. `fail` evaluates its error expression with owned consumption then runs normal early-return cleanup (statement temps, locals, take params reverse order/custom drops); returned error is not dropped. Bare-return payload evaluation consumes against `T` or `E`. Catch fallback evaluation consumes against `T`; catch-local return/drop cleanup runs before yielding fallback; surrounding function locals are not dropped by catch-local return.
  - **Checker annotations:** `check::check` keeps `Result<(), Vec<Diagnostic>>`; add `pub fn check_with_info(program: &Program) -> Result<CheckInfo, Vec<Diagnostic>>`, where `CheckInfo { return_modes: HashMap<(usize, usize), ReturnMode>, try_infos: HashMap<(usize, usize), TryInfo> }`, `ReturnMode::{Plain, ResultSuccess, ResultError}`, and `TryInfo { operand_ty: Type, success_ty: Type, error_ty: Type, used: bool }`, keyed by `(span.start, span.end)`. `lib::run_source` uses `check_with_info` + `interp::run_with_info`; `interp::run` remains available with default info. Type annotations in `TryInfo` keep declared type parameters and are resolved through interpreter frames at runtime.
  - **Exact diagnostics fixed by this plan** (spans named; lexer/parser reuse existing `expected ..., found ...` style):
    - parse: `expected catch binding name` (missing/invalid binder), `expected '{'` (missing catch body), `expected expression` (missing try operand/`fail` expr), existing `expected ';'` for missing semicolon.
    - try/fail typing: at try span `try operand must have type Result, found X`; `try without catch requires a function returning Result`; `try error type E does not match function 'f' error type F`; `cannot infer try error type`; `cannot infer try success type`. At fail stmt span: `fail is only allowed in a function returning Result`; `fail expression must have error type E, found X`.
    - catch: at catch body span `catch block must return a fallback value or diverge`; at return stmt span `catch fallback must return a value of type T`; `catch fallback must return T, found X`; `catch fallback cannot return a value when try/catch result is unused`.
    - bare returns: at return stmt span `ambiguous return value: expression could be success type 'T' or error type 'E'; use 'Ok(...)' or 'Error(...)'` (when T==E prints that type in both positions); `return expression must have success type 'T' or error type 'E', found 'X'`.
    - Existing diagnostics reused for explicit constructors/patterns/moves/arity/conventions.
  - **Out of scope (deferred):** error conversion/coercion traits, universal error base, error sets/unions, `?`, exceptions/throw/unwinding/catching panics, new `Result` helpers, string concatenation/interpolation, closures/iteration/containers/modules/comptime/FFI/threads/package tooling/native backend.

## Review Focus

Failure modes the spec implies; each gets a test in its owning task:

1. **Catch-local return scope:** `return value;`/`return;` inside catch never returns from the enclosing function, including through nested blocks, loops, switch arms, and nested try/catch; statement-position catch fallthrough and early `return;` continue after the statement. (Tasks 2, 4, 5)
2. **Exact-once ownership and drop order:** copyable vs move-only `Result` operands, payload extraction, `err`/catch locals/fallback values, `fail` cleanup, nested failure propagation, and custom drop order never leak or double-drop. (Tasks 2, 3, 4, 5)
3. **Bare-return resolution and ambiguity:** success vs error resolution for distinct and equal `T`/`E`, nested `Result`, explicit `Ok`/`Error` constructors, generic Result functions, and non-Result functions unchanged. (Task 3, 4)
4. **Failure vs panic separation:** `fail` and `try` failures are ordinary failed `Result` values crossing calls, never caught by an inner/current catch, while arithmetic/runtime diagnostics remain uncatchable errors. (Tasks 2, 4)
5. **Exact spans and parser extent:** precedence/parenthesization, nested try/catch, malformed syntax, and multi-line/CRLF/UTF-8 diagnostics report exact `path:line:col` without Rust panics; all M0–M3 tests stay green. (Tasks 1, 2, 3, 5)

---

### Task 1: Lexer, AST, and parser for `try`, `try ... catch`, and `fail`

**Files:**
- Modify: `crates/luch/src/lexer.rs`, `crates/luch/src/ast.rs`, `crates/luch/src/parser.rs`, mechanical compile arms in `crates/luch/src/check.rs`, `crates/luch/src/interp.rs`
- Test: unit tests in `lexer.rs`, `parser.rs`

**Interfaces:**
- Lexer: add `TokenKind::{KwTry, KwCatch, KwFail}` keyword mappings (`try`, `catch`, `fail`) and `describe` strings `'try'`, `'catch'`, `'fail'`.
- `ast.rs`:
```rust
pub struct CatchClause {
    pub binder: String,
    pub binder_span: Span,
    pub body: Block,
    pub span: Span,
}
// Expr gains:
Try { expr: Box<Expr>, catch: Option<CatchClause>, span: Span }
// Stmt gains:
Fail { value: Expr, span: Span }
```
- Parser:
  - In `parse_unary`, recognize `try`: consume keyword, parse operand with `parse_unary()` (postfix chain included), then if next token is `catch` consume it, parse binder with `expect_ident("catch binding name")`, parse braced `Block` with `parse_block()`, build `CatchClause { span: catch_tok.start..block.end }`; construct `Expr::Try` with span `try_tok.start..end`.
  - In `parse_stmt` recognize `fail`: consume keyword, parse `parse_expr()`, expect `;`, build `Stmt::Fail { value, span: start..semi.end }`.
  - `try` is only an expression; it can appear wherever expressions parse including initializers, assignments, `return`, arguments, conditions in parentheses, struct/array literal fields, and directly as `Stmt::Expr`. `fail` is only a statement.
  - Mechanical placeholder arms so `cargo test` compiles and existing behavior is unchanged: `check.rs` `expr_span` handles `Expr::Try`; `check_expr_base` returns `None` with diagnostic `try expressions are not supported yet`; `check_stmt` for `Stmt::Fail` pushes `fail is not supported yet`; `interp.rs` `expr_span` handles `Expr::Try`, `eval_expr` returns `internal_error`, `exec_stmt_inner` returns `internal_error` for `Stmt::Fail`. `const_eval` falls through `_` for Try.

- [ ] **Step 1: Write failing lexer/parser tests.**
  - Lexer: `kinds("try catch fail")` equals `[KwTry, KwCatch, KwFail, Eof]`.
  - Parser try expression: `int n = try parse_int(text);` -> `Stmt::Let { init: Expr::Try { expr: Call("parse_int"), catch: None, .. } }`.
  - Parser try/catch: `int port = try parse_port(c) catch err { print_string(err); return 8080; };` -> `Expr::Try` with `catch.binder == "err"`, binder span on `err`, catch body two stmts (call expr, return Some), try span starts at `try` and ends at catch `}`.
  - Parser fail: `Result<int, string> load(string p) { fail "x"; }` -> `Stmt::Fail` with `Expr::Str("x")` and span through `;`.
  - Precedence/parenthesization: parse function bodies and assert shapes for `return 1 + try f();` (Binary Add with Try right), `return try f() + 1;` (Binary Add with Try left), `return try f() catch e { return 0; } + 2;` (Binary Add with Try/catch left), `(try f()).x` (Field over Try) vs `try f().x` (Try over Field), `try try f()` nested, and `try f();` as `Stmt::Expr(Expr::Try)`.
  - Syntax errors: `try` alone at EOF -> `expected expression`; `try f() catch {` -> `expected catch binding name`; `try f() catch e 1;` -> expected `'{'`; `fail;` -> `expected expression`; `fail 1` missing `;` -> expected `';'`.

- [ ] **Step 2: Run `cargo test -p luch lexer parser`; expect failure (missing tokens/AST/parser support).**

- [ ] **Step 3: Implement lexer/AST/parser changes and mechanical compile arms.** Keep all existing M0–M3 parser output/behavior identical.

- [ ] **Step 4: Run `cargo test -p luch`; expect all existing + Task 1 tests pass.**

- [ ] **Step 5: Commit.** `git add -A && git commit -m "parse M4 try, catch, fail, and catch bindings"`

---

### Task 2: Checker control flow, `try`/catch/`fail` typing, catch-local returns, moves, and `CheckInfo`

**Files:**
- Modify: `crates/luch/src/check.rs`, `crates/luch/src/lib.rs` (export/use `CheckInfo` as needed; no interp change yet)
- Test: unit tests in `check.rs`

**Interfaces:**
- Add checker public info API:
```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReturnMode { Plain, ResultSuccess, ResultError }
#[derive(Clone, Debug)]
pub struct TryInfo { pub operand_ty: Type, pub success_ty: Type, pub error_ty: Type, pub used: bool }
#[derive(Clone, Default)]
pub struct CheckInfo {
    pub return_modes: HashMap<(usize, usize), ReturnMode>,
    pub try_infos: HashMap<(usize, usize), TryInfo>,
}
pub fn check(program: &Program) -> Result<(), Vec<Diagnostic>>; // delegates to check_with_info
pub fn check_with_info(program: &Program) -> Result<CheckInfo, Vec<Diagnostic>>;
```
- Derive `Clone` for `Checker` (and helper context structs) for non-mutating return-type probing; add `fn_ctx: Option<FnContext { name, ret }>`, `catch_stack: Vec<CatchFrame { fallback: Option<Type>, error_type: Type }>`, and `info: CheckInfo` fields. Save/restore `fn_ctx`/`catch_stack` around `check_function`; reset `info` per `check_with_info`.
- Replace statement flow bool with:
```rust
#[derive(Clone)]
struct StmtResult { continues: bool, catch_states: Vec<MoveState> }
```
  - `check_stmts`, `check_block`, `check_stmt`, `check_if`, `check_else`, `join_if`, `check_switch` return/track `StmtResult`; state argument holds continuing-path state. Sequential combination stops updating continuation when a statement exits; all statements still checked. Catch-local `return` contributes its current state to `catch_states` and exits the current handler block (`continues=false`); `fail` and function `return` exit (`continues=false`, no catch state). `if` joins continuing branch states (union when both continue, sole continuing state when one exits, pre-state when neither), concatenates catch states. `switch` joins continuing arm states similarly and returns `continues=false` only when exhaustive and all arms exit; `while` always can continue (zero iterations) with union(cond state, continuing body state) and propagates body catch states. `check_function` reports missing return when `ret != void` and result still continues (fail counts as exiting; existing tests unchanged).
- Helper `result_parts(ty) -> Option<(T, E)>` for `Result` generic enum; helper `is_result_constructor_expr(expr) -> bool` recognizing bare/qualified `Ok`/`Error`; helper `span_key(span)`.
- `check_try_expr(expr, expected, used, scopes, state) -> Option<Type>`:
  - Build operand expected template `Result<T_hint, fresh E>` where `T_hint = expected.unwrap_or(fresh infer)` when used (fresh infer when unused), check operand with `check_expr`; require resolved actual `Result<T, E>` or report `try operand must have type Result, found X` at try span; consume operand place via `consume_place_if_needed` against full operand `Result<T,E>` (copyable copies, move-only moves).
  - Without catch: require `fn_ctx.ret` be `Result<U, F>`, else `try without catch requires a function returning Result`; unify/resolved `E` with `F`, if concrete `E != F` report `try error type E does not match function 'f' error type F`; if unresolved report `cannot infer try error type`; yield `T`.
  - With catch: create catch scope containing binder `VarInfo { ty: E, kind: Mutable, id }`; push `CatchFrame { fallback: used.then(T), error_type: E }`; check catch body statements in same scope (not an extra block scope) from cloned state; pop scope/context. If used and result continues (falls through) report `catch block must return a fallback value or diverge` at body span. Update `state` to union of success-path state (post operand) and all catch completion states (`continues` catch state if any + `catch_states`); all-fail catch contributes none. Resolve `T`/`E`; report `cannot infer try success type` if used and `T` still has infer, and `cannot infer try error type` if `E` still has infer. Record `TryInfo { operand_ty: Result<T,E>, success_ty: T, error_ty: E, used }` in `info.try_infos` at try span. Yield `T`.
- `Stmt::Fail`: get `fn_ctx.ret`; non-Result -> `fail is only allowed in a function returning Result` at fail stmt span; Result<T,E> -> consume error expression against `E`, mismatch -> `fail expression must have error type E, found X` at fail stmt span; return `StmtResult { continues: false, catch_states: vec![] }`.
- `Stmt::Return`:
  - When `catch_stack` non-empty, it is catch-local: use top frame. If fallback `None` (statement position): `return;` allowed -> `continues=false`, catch_states=[state.clone()]; `return expr;` -> check expr diagnostics and report `catch fallback cannot return a value when try/catch result is unused` at return span, `continues=false`, catch_states=[state].
  - If fallback `Some(T)`: `return;` -> report `catch fallback must return a value of type T`, `continues=false`, catch_states=[state]; `return expr;` -> consume against `T` (use `consume_owned_template` when `T` has infer, otherwise `consume_owned`), compare resolved actual to `T`, mismatch -> `catch fallback must return T, found X` at return span; `continues=false`, catch_states=[state].
  - Outside catch keep non-Result return behavior unchanged (`Plain` mode default); Result bare sugar is Task 3 (for Task 2 keep existing `function returns Result<...>, found ...` behavior until Task 3 tests replace it; existing M3 tests returning explicit `Ok`/`Error` still work because expression type equals `f.ret`).
- `Stmt::Expr`: allow `Expr::Try` as statement by calling `check_try_expr(..., used=false)`; keep existing message `only function calls can be used as statements` for other non-call expressions. In `check_expr_with_infer` add an `Expr::Try` arm that checks with `Some(exp)` and unifies expected; in `check_expr_base` add `Expr::Try` arm calling `check_try_expr(..., used=true)`.
- Registration: ensure `Result` type is available from prelude (already M3). No new prelude functions.

- [ ] **Step 1: Write failing checker tests** (using existing `errs`/`ok`/`diag_positions`; add `check_info(src) -> CheckInfo` helper that lexes/parses/merges and calls `check_with_info`).
  - Try no catch valid/errors: `Result<int, string> parse() { return Error("bad"); } Result<int, string> f() { int n = try parse(); return n; }` ok (still explicit until Task 3); `int f(Result<int, string> r) { int n = try r; return n; }` -> `try without catch requires a function returning Result`; `Result<int, string> f(Result<int, int> r) { int n = try r; return n; }` -> `try error type int does not match function 'f' error type string`; `Result<int, string> f() { int n = try 5; return n; }` -> `try operand must have type Result, found int`; `int f() { try 5; return 0; }` also reports operand diagnostic.
  - Fail valid/errors: `Result<int, string> f(bool b) { if (b) { fail "no"; } return 1; }` (Task 2 check: return 1 currently maybe bare sugar not yet; use `return Ok(1);` until Task 3) ok; `int f() { fail "x"; }` -> `fail is only allowed in a function returning Result`; `Result<int, string> f() { fail 1; }` -> `fail expression must have error type string, found int`; fail in void/main -> diagnostic; fail in loop/catch allowed with matching type.
  - Try/catch valid: `Result<int, string> parse() { return Error("bad"); } int f(Result<int, string> r) { int n = try r catch err { print_string(err); return 8080; }; return n; }` ok; catch err reassigned `err = "other";`, moved/taken via `consume(take string s)`? define `void consume(take string s) {}` and in catch `consume(err);` ok; use after move `consume(err); print_string(err);` -> use of moved value 'err'; `err` not visible after try/catch -> `undefined variable 'err'` at use; catch binder shadows outer variable fine.
  - Catch fallback/definite rules: value-position catch falls through -> `catch block must return a fallback value or diverge`; value-position `return;` -> `catch fallback must return a value of type int`; mismatch `return "x";` -> `catch fallback must return int, found string`; statement position `try r catch err { print_string(err); };` ok; statement position `try r catch err { return; };` ok and does not satisfy function missing return (test `int f(Result<int,string> r) { try r catch e { return; }; }` -> `missing return in function 'f'`); statement position `return 1;` -> `catch fallback cannot return a value when try/catch result is unused`; value catch `return 1;` in `int f(Result<int,string> r) { int n = try r catch e { return 1; }; return n; }` ok and no missing return; catch all paths fail `int f(Result<int,string> r) { int n = try r catch e { fail e; }; return n; }` ok; catch with one branch fallback one branch fail ok; catch with one branch fallback one falls through -> missing fallback diagnostic; nested blocks/loops/switch inside catch with `return fallback;` accepted as catch return (e.g. `while (true) { return 7; }`? while body return plus fallthrough after while still check fallthrough; use `if`/block/switch shapes).
  - Nested try/catch and catch context: inner `try r2 catch e2 { return 3; }` inside outer catch: inner return supplies inner fallback, outer catch still requires its own fallback or fallthrough; inner `fail` propagates through outer catch and counts as divergence; `fail err` inside catch is not caught by catch and moves err.
  - Moves/ownership: define `struct F { int id; } void drop(inout F f) {}` and `Result<F, F> make(...)` or build `Error(F{1})`, `Ok(F{1})`; test `Result<F, F> r = Ok(F { 1 }); int n = try r catch e { ... };` parse? Better `Result<F, string> r` where F move-only, string copyable -> Result move-only; `try r` moves r, later use r -> `use of moved value 'r'`; copyable `Result<int, string>` place `try r` keeps r usable; catch fallback moving outer `F f`: `int use(F f) { ... }`? test catch `return f.x`? More direct checker move states: `int f(Result<int,F> r) { int n = try r catch err { return consume_f(take? ) ...}; ... }`; test catch local move state after try/catch: `int g` with outer F moved in catch fallback `int f(Result<int, F> r) { F x = F{1}; int n = try r catch e { consume(take x); return 0; }; return x.id; }` -> `use of moved value 'x'`; if catch returns fallback without moving x, `return x.id`? x accessible ok; if catch always fails after moving x (`consume(x); fail e;`) then post-try use of x ok? Our state excludes all-fail catch states. Test accordingly.
  - Generic Result: `Result<T, E> id_result<T, E>(Result<T, E> r) { T v = try r; return Ok(v); }` ok; mismatched error param `Result<T, E> bad<T, E>(Result<T, string> r) { T v = try r; return Ok(v); }` -> error mismatch `string` vs `E`; `Result<T, E>` copyability/moves `T: Copyable` etc; `try` in generic body failure propagation and catch binder type `E`; `fail e` where `e: E` in generic Result<T,E> ok; `fail e` where function returns Result<T, string> and e:T -> mismatch.
  - `CheckInfo` assertions: after checking `int f(Result<int, string> r) { int n = try r catch e { return 1; }; return n; }` has a `TryInfo` with operand `Result<int, string>`, success int, error string, used true; direct `try r;` statement used false; fail/statement contexts no annotation needed. Also assert existing M3 explicit Result returns still check.
  - Exact spans: CRLF + multi-byte UTF-8 lines with try error mismatch, fail mismatch, catch missing fallback, catch fallback mismatch at known `(line,col)`.

- [ ] **Step 2: Run `cargo test -p luch check`; expect failure.**

- [ ] **Step 3: Implement `CheckInfo`, checker contexts, `StmtResult` flow refactor, `check_try_expr`, catch-local return rules, fail typing, and move/state integration.** Keep all existing M0–M3 checker behavior and messages intact.

- [ ] **Step 4: Run `cargo test -p luch`; expect all existing + Task 2 tests pass.**

- [ ] **Step 5: Commit.** `git add -A && git commit -m "check M4 try, catch, fail, catch-local returns, and moves"`

---

### Task 3: Checker bare `return` Result sugar, ambiguity, and return annotations

**Files:**
- Modify: `crates/luch/src/check.rs`
- Test: unit tests in `check.rs`

**Interfaces:**
- In `Stmt::Return` outside catch when `f.ret` is `Result<T, E>`:
  - Probe candidate types without committing diagnostics/moves using cloned `Checker`/scopes/state: candidate full `R = f.ret`, candidate `T`, candidate `E`. A candidate succeeds when `check_expr(expr, Some(candidate), ...)` returns `Some(actual)` with resolved `actual == candidate` and pushes no new diagnostics.
  - If `is_result_constructor_expr(expr)`: resolve/commit only against `R` (`Plain`), never bare sugar; any constructor payload/arity diagnostics come from normal checking.
  - Otherwise: if `R` succeeds -> commit `consume_owned(expr, Some(&R), ...)`, `ReturnMode::Plain`; else if both `T` and `E` succeed -> commit check against `T` (for diagnostics/moves), record mode `Plain` (program invalid), push pinned ambiguity diagnostic at return span; else if only `T` succeeds -> commit `consume_owned(expr, Some(&T), ...)`, `ReturnMode::ResultSuccess`; else if only `E` succeeds -> commit `consume_owned(expr, Some(&E), ...)`, `ReturnMode::ResultError`; else choose a commit expected type (constructor -> `R`; else expression naming a variant of T/E enum -> that enum type; else bare struct literal whose target is T/E struct -> that struct type; else None) to emit child diagnostics, then if returned type known and matches none push `return expression must have success type 'T' or error type 'E', found 'X'` at return span (mode `Plain`).
  - Record `CheckInfo.return_modes[(span.start, span.end)]` for every Result-returning `return expr;` (`Plain` may be omitted but store explicitly for clarity). Non-Result returns keep existing behavior without entries; catch-local returns take precedence and are not sugar-wrapped.
- Ensure `check_with_info` returns modes/try infos; `check` still returns `Result<(), Vec<Diagnostic>>`.

- [ ] **Step 1: Write failing checker tests.**
  - Success/error sugar: `Result<int, string> ok() { return 7; }` ok, mode `ResultSuccess`; `Result<int, string> bad() { return "oops"; }` ok, mode `ResultError`; `Result<int, string> explicit_ok() { return Ok(7); }` and `return Result.Ok(7);` / `return Error("oops");` / `return Result.Error("oops");` ok, mode `Plain`; returning a `Result<int, string>` variable or call (`return other();`) ok `Plain`.
  - Ambiguity/explicit: `Result<int, int> f(int x) { return x; }` -> ambiguous diagnostic at return span; same with `return Ok(x);` ok and `return Error(x);` ok (Plain); struct `struct P { int x; }` `Result<P, P> f(P p) { return p; }` ambiguous, `return Ok(p);` ok; generic `Result<T, T> f<T>(T x) { return x; }` ambiguous; `Result<T, E> f<T, E>(T x, E e) { return x; }` ok mode `ResultSuccess`; `Result<T, E> g<T, E>(T x, E e) { return e; }` ok mode `ResultError`; generic function called with `T=int,E=int` remains accepted (checked once) for distinct declared params.
  - Nested Result: `Result<Result<int, string>, string> f(Result<int, string> inner) { return inner; }` ok mode `ResultSuccess` (outer Ok wraps inner); `return Ok(Ok(1));` ok Plain; `return Ok(1);` reports constructor payload diagnostic (outer `Ok` expects `Result<int, string>`, found int), not silently treated as inner success; `Result<Result<int, string>, Result<int, string>> f(Result<int, string> r) { return r; }` ambiguous; explicit `return Ok(r);`/`return Error(r);` ok.
  - Wrong type: `Result<int, string> f(bool b) { return b; }` -> `return expression must have success type 'int' or error type 'string', found 'bool'`; `Result<int, string> f() { return; }` unchanged `missing value in return of function 'f'`; non-Result `int f() { return true; }` unchanged `function 'f' returns int, found bool`.
  - Ownership of bare returns: move-only payload `struct F { int id; } void drop(inout F f) {}` `Result<F, string> f(take F x) { return x; }` ok (moves x); `Result<F, string> f(F x) { return x; }` -> cannot move out of read-only parameter 'x'; copyable `Result<int, string> f(int x) { return x; }` ok; catch-local return in Result function does not use sugar (fallback type is try success, not function result) e.g. `Result<int,string> f(Result<int,string> r) { int n = try r catch e { return 3; }; return n; }` ok; returning `Ok(x)` inside catch? catch fallback expects int so error as expected.
  - Multi-line/CRLF/UTF-8 exact spans for ambiguity and no-match diagnostics.

- [ ] **Step 2: Run `cargo test -p luch check`; expect failure.**

- [ ] **Step 3: Implement return probing/commit, modes, Result constructor detection, nested/generic handling, and pinned diagnostics.**

- [ ] **Step 4: Run `cargo test -p luch`; expect all existing + Task 3 tests pass.**

- [ ] **Step 5: Commit.** `git add -A && git commit -m "check M4 bare return Result sugar and ambiguity"`

---

### Task 4: Interpreter control outcomes, `try`/catch/`fail`, bare returns, and drops

**Files:**
- Modify: `crates/luch/src/interp.rs`, `crates/luch/src/lib.rs`
- Test: unit tests in `interp.rs`

**Interfaces:**
- Public runtime API:
```rust
pub fn run_with_info(program: &Program, info: &CheckInfo) -> Result<RunResult, Diagnostic>;
pub fn run(program: &Program) -> Result<RunResult, Diagnostic>; // uses CheckInfo::default()
```
  `lib::run_source` calls `check::check_with_info` then `interp::run_with_info`; `check_source` behavior unchanged. Update in-file `run_src` test helper to use `check_with_info` + `run_with_info`.
- Replace `Flow` with `Trap` for all interpreter-internal results (eval/exec/call/drop/prepare helpers return `Result<T, Trap>` where needed):
```rust
enum Trap {
    Runtime(Diagnostic),
    Return(Value),
    Fail(Value),
    CatchReturn(Value),
}
impl From<Diagnostic> for Trap { /* Runtime */ }
```
  `run_inner` still returns `Result<RunResult, Diagnostic>`; at top-level `Err(Trap::Runtime(d))` maps to `Err(d)`, other traps are internal errors. Existing runtime-error paths (including division/overflow/stack overflow) return `Trap::Runtime` and are never caught.
- Interpreter fields add `info: &'a CheckInfo`, `catch_stack: Vec<CatchRuntime { fallback_ty: Option<Type> }>`, keep `current_ret`, frames, slots, temps, scopes. Add helpers:
  - `resolve_span_key(span)`, `lookup_try_info(span)` resolves stored types with `self.resolve_type` against current frame; `result_parts_runtime(&Type)` extracts `Result` type args.
  - `make_result_value(&self, ret_ty: &Type, variant: &str, payload: Value, span: Span) -> Result<Value, Trap>` constructing `Value::Enum { type_name: "Result", type_args: [T,E], variant, payload: [Some(payload)] }`.
  - `split_result_value(value: Value, span: Span) -> Result<Result<Value, Value>, Trap>` extracts sole payload from `Result.Ok`/`Result.Error`, consuming wrapper without dropping payload.
- `call_function_with_type_args`:
  - Save/restore `catch_stack` (take and restore) around callee body so callee returns are function-level.
  - Execute body: `Ok(())` -> pop scope, return `Value::Unit`; `Err(Trap::Return(v))` -> pop scope, return `v`; `Err(Trap::Fail(e))` -> pop scope, wrap via `make_result_value(current_ret, "Error", e)` and return it; `Err(Trap::CatchReturn(_))` -> internal error (unexpected across function); `Err(Trap::Runtime(d))` -> discard scopes without drops (preserve existing abort behavior), return that runtime trap. Pop scope/drop order unchanged (locals reverse, take params reverse/custom drops). `pop_scope` on control outcomes must run before returning; if drop itself errors, propagate runtime error.
- Block/statement cleanup:
  - `exec_stmts_with_bindings` pushes scope/bindings (err binder uses `BindingMode::Owned` mutable VarBinding), executes statements; on `Ok(())` pops scope normally; on `Err(Trap::Runtime)` discards scope; on `Err(control @ Return/Fail/CatchReturn)` pops scope with normal drops then propagates `control`. This ensures early return/fail/catch-local return drops locals/err/catch locals.
  - `exec_stmt` drops statement temps on Ok and on non-runtime control traps (Return/Fail/CatchReturn); runtime traps abort without temp drops as before.
  - `exec_stmt_inner` returns `Result<(), Trap>`; loops/if/switch/blocks propagate all traps (no swallowing CatchReturn/Fail).
- Statement execution:
  - `Stmt::Return` inside catch (`!self.catch_stack.is_empty()`): evaluate optional value with expected catch fallback type (`fallback_ty` resolved; if None eval none) using `eval_owned_expr`; return `Err(Trap::CatchReturn(value_or_unit))`. Never wraps Result sugar.
  - `Stmt::Return` outside catch: look up `info.return_modes` by stmt span (default `Plain`):
    - `Plain`: expected current resolved return type (filter Void), `eval_owned_expr` as existing, return `Err(Trap::Return(value))` (explicit `Ok`/`Error` constructors produce Result enum already).
    - `ResultSuccess`/`ResultError`: resolve current ret `Result<T,E>`; evaluate value with expected payload `T`/`E` via `eval_owned_expr`; wrap with `make_result_value(current_ret, "Ok"/"Error", value)`; return `Err(Trap::Return(wrapped))`.
  - `Stmt::Fail`: resolve current ret `Result<T,E>` error type `E`; eval value with expected `E` via `eval_owned_expr`; return `Err(Trap::Fail(error_value))` (temps dropped by exec_stmt; scope drops by block/call unwinding; error moved out not dropped).
- Expression execution:
  - `eval_expr` handles `Expr::Try` via `eval_try`.
  - `eval_try`: lookup resolved `TryInfo` by try span. Evaluate operand with expected operand `Result<T,E>` using `eval_owned_expr` (copyable Result copies place, move-only moves place), split result:
    - `Ok(value)` -> return `value` (payload extracted, wrapper consumed).
    - `Err(error)` with no catch -> `Err(Trap::Fail(error))` propagating function failure out through expression evaluation/scope unwinding (current catch handlers never intercept `Trap::Fail`).
    - `Err(error)` with catch: push `CatchRuntime { fallback_ty: if info.used { Some(success_ty) } else { None } }`; execute catch body via `exec_stmts_with_bindings(&catch.body.stmts, scopes, vec![MatchBinding { name: catch.binder, value: error, ty: error_ty, mode: Owned }])`; pop catch context after. Match body result: `Ok(())` -> if info.used internal error else `Ok(Value::Unit)`; `Err(Trap::CatchReturn(v))` -> if info.used `Ok(v)` else `Ok(Value::Unit)`; `Err(Trap::Fail(e))` -> propagate `Err(Trap::Fail(e))`; `Err(Trap::Runtime(d))` -> propagate; `Err(Trap::Return(v))` -> propagate (should not happen because catch context captures returns).
  - Ensure `place_of_expr`/`ensure_place`/`eval_move_expr` handle `Expr::Try` as non-place rvalue; `expr_span` handles Try.
- Existing M0–M3 runtime behavior/drop tests remain unchanged. Existing `run_src` uses new annotated pipeline.

- [ ] **Step 1: Write failing interpreter tests** using updated `run_src` helper:
  - Basic try propagation/catch: `Result<int, string> parse(int x) { if (x == 0) { return Error("zero"); } return 7; } Result<int,string> use(int x) { int n = try parse(x); return n; } int main(){ ... }` but main must int; use catch in main: `int main(){ int a = try parse(1) catch e { return 1; }; int b = try parse(0) catch e { print_string(e); return 2; }; print_int(a + b); return 0; }` expected output `zero`? Wait a=7 then b failure catch prints zero returns fallback 2, print 9 -> `"zero9"`. Also try propagation between Result functions returning explicit/bare Ok/Error.
  - Catch local fallback/statement: value-position `int port = try parse_port(c) catch err { print_string(err); return 8080; }; print_int(port);` success and failure outputs; statement-position catch fallthrough continues after statement; statement-position bare `return;` exits catch early then continues after statement (not main/function): `int main(){ Result<int,string> r = Error("e"); try r catch e { print_string("caught"); return; print_string("after-return-never"); }; print_string("done"); return 0; }` output `caughtdone`? Wait after `return;` catch exits early skipping `after-return-never`; after try stmt prints done -> `"caughtdone"`; success path catch skipped -> `"done"`.
  - Fail: `Result<int,string> f(){ print_string("a"); fail "bad"; print_string("never"); } int main(){ int x = try f() catch e { print_string("caught:"); print_string(e); return 3; }; return 0; }` stdout `acaught:bad`, exit 3? main returns fallback 3 from catch -> exit 3. Fail bypasses catch inside same function: `Result<int,string> inner(){ fail "x"; } Result<int,string> outer(){ int n = try inner() catch e { print_string("should-not-print"); return 1; }; return n; }` Wait inner returns failed Result caught by outer's catch! That *is* caught because `fail` leaves inner function normally as Error Result; design says fail not caught by current/inner catch, callers see normal failed Result and caller's try catch handles. To test fail not caught by current catch: inside a catch block `fail err;` should propagate out of function not be caught by that same catch: `Result<int,string> f(Result<int,string> r){ int n = try r catch e { print_string("handler"); fail e; }; return n; }` main try f catch prints caught only once (handler prints once, fail leaves f, main catch prints once). Current catch does not recatch fail. Also fail inside inner try catch fallback block. Test fail in loop/block drops.
  - Bare returns: Result<int,string> functions `return 5;`, `return "e";`, explicit Ok/Error, generic `Result<T,E>`, nested Result `Result<Result<int,string>,string>` returns inner variable and explicit Ok(Ok(1)); no runtime ambiguity because checker rejects.
  - Try copy/move: copyable `Result<int,string> r = Ok(5); int n = try r catch e { return 0; }; print_int(n);` then use/drop r later (should still be valid and drop once if contains custom drop? Result<int,string> no drops; use `Option`? define `Result<F,string>` move-only; test moved source unusable checker already; runtime with copyable struct P maybe copy isolation). Move-only `Result<F,string>` where `F` has drop prints id: `Result<F,string> r = Ok(F{1}); F x = try r catch e { return 0; };` x drops once, r moved no drop; error path `Result<F,string> r = Error("e");` error string copyable, F absent. Error payload move-only `Result<int,F>` `r=Error(F{2}); int n=try r catch e { print_int(e.id); return 0; }` catch binder e drops once with custom drop after catch locals. Copyable operand copy: struct P copyable no drop; verify original unchanged.
  - Catch drops/fallback: catch-local `err` and locals drop reverse order when fallback return / normal fallthrough / fail; moved err/local skipped; fallback returned value not dropped until owner scope; custom drop order: define F id/drop prints `dropN`; `Result<int, string> f(F a) { F b = F{2}; int n = try make_err() catch e { F c = F{3}; return a.id; }; return n; }`? a is read-only borrow param not dropped; use take/local. Design thorough exact output for fail: `Result<int,string> f() { F a=F{1}; F b=F{2}; fail "x"; }` when called from catch, drops b then a; error not dropped; catch err/fallback etc.
  - Nested control flow: catch-local return inside nested block/if/switch/while loop; nested try/catch inner fallback vs outer fallback; throw/fail propagation across nested loops; try/catch inside catch; nested catch err names shadow; loop with try failure each iteration drops loop body locals; statement catch return early in loop? `return;` inside catch nested loop exits catch handler (not loop? It exits catch entirely) and continues after try statement.
  - Runtime panics uncatchable: `Result<int,string> f(int x){ print_int(10 / x); return 0; } int main(){ int n = try f(0) catch e { print_string("caught"); return 1; }; return n; }` runtime error `division by zero` exit 1, no `caught`; overflow and stack overflow remain diagnostics; `fail` not catchable by current catch; catch doesn't catch runtime error.
  - Existing M0–M3 unit tests green (update helper only).

- [ ] **Step 2: Run `cargo test -p luch interp`; expect failure.**

- [ ] **Step 3: Implement `Trap` control/error refactor, `run_with_info`, function Result wrapping, statement cleanup on traps, catch contexts, try/catch/fail execution, bare-return modes, and drop/move semantics; keep existing runtime diagnostics/tests intact.**

- [ ] **Step 4: Run `cargo test -p luch`; expect all existing + Task 4 tests pass.**

- [ ] **Step 5: Commit.** `git add -A && git commit -m "interpret M4 try, catch, fail, bare returns, and error drops"`

---

### Task 5: Fixtures, CLI integration tests, README, and final verification

**Files:**
- Create: `crates/luch/tests/fixtures/{errors.luch, try_catch.luch, error_drop_order.luch, try_type_error.luch, m4_utf8_error.luch}`
- Modify: `crates/luch/tests/cli.rs`, `README.md`

**Interfaces / exact fixture expectations:**
- `errors.luch`: Result-returning functions with bare success/error returns, explicit `Ok`/`Error`, `try` propagation across calls, `fail`, catch in `main` printing results; `luch run` exits 0 with exact pinned stdout and empty stderr.
- `try_catch.luch`: success and failure `try ... catch err` in value position with catch-local fallback returns, statement-position catch fallthrough and bare `return;` early exit, nested blocks/loops/nested try/catch, error binding use (switch on error enum/string? use string); exact stdout/exit 0/empty stderr.
- `error_drop_order.luch`: custom `drop` type with ids; `fail` early return drops locals reverse order; `try` failure/catch `err`/catch locals/fallback drop exact order, moved values skipped; exact stdout/exit 0/empty stderr.
- `try_type_error.luch`: exact line/column error e.g. `try error type int does not match function 'f' error type string` (or catch fallback mismatch/ambiguity) with pinned diagnostic; `luch check` exits 1, stdout empty, stderr starts `<path>:<line>:<col>:` and contains pinned message.
- `m4_utf8_error.luch`: CRLF + multi-byte UTF-8 earlier lines and a try/fail/catch error on a later line; `luch check` exits 1 with exact `<path>:line:col: error: ...`.
- README: status Milestone 4 — error handling and propagation; usage examples add error fixtures; Milestone 4 additions section (try, try/catch with catch-local fallback, fail, bare return Result sugar/explicit ambiguity, exact error-type identity, ownership/drops on error paths, runtime panics uncatchable); update deferred list removing error handling; links add M4 plan.

- [ ] **Step 1: Write failing CLI integration tests** in `tests/cli.rs` for the five fixtures, keeping all existing CLI tests unchanged; add fixture sources.
- [ ] **Step 2: Run `cargo test -p luch --test cli`; expect new tests fail.**
- [ ] **Step 3: Implement/verify fixtures and README; fix content differences.**
- [ ] **Step 4: Run full verification:** `cargo test` all green, run `errors.luch`, `try_catch.luch`, `error_drop_order.luch` and compare exact output/exit 0, run `cargo fmt --check` (fix formatting if needed and re-test), check no existing tests changed semantically.
- [ ] **Step 5: Commit.** `git add -A && git commit -m "add M4 fixtures, CLI tests, and README update"`

---

## Plan Self-Review

- Spec coverage: parser/AST/keywords/precedence (Task 1); checker typing/error-type identity/catch-local return/definite rules/moves/CheckInfo (Task 2); checker bare return sugar/ambiguity/explicit constructors/nested/generic (Task 3); interpreter Trap outcomes/try/catch/fail/bare returns/drops/moves/runtime panic separation (Task 4); fixtures/CLI/UTF-8/README/final verification (Task 5).
- Type/interface consistency: `CatchClause`, `Expr::Try`, `Stmt::Fail`, `ReturnMode`/`TryInfo`/`CheckInfo`, `check_with_info`, `run_with_info`, `Trap`, `CatchRuntime`, and pinned diagnostics/messages are used consistently across tasks.
- Review Focus items each map to explicit tests in owning tasks; out-of-scope features are listed in Global Constraints and reflected in README in Task 5.
