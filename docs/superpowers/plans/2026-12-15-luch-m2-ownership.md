# Luch Milestone 2 Ownership, Parameters, and Destructors Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add Luch's ownership core on top of M1: `inout`/`take` parameters, copyability and moves with use-after-move checking, deterministic `drop` destructors, dot-call/UFCS, and `take` pattern bindings, with exact-span diagnostics and tests.

**Architecture:** Keep the straight pipeline `span`/`diag` → `lexer` → `ast` → `parser` → `check` → `interp` in `crates/luch`. The checker gains a drop map, copyability computation, call-site alias checks, and a per-function place-based move/initialization state over scopes keyed by unique variable IDs; no typed IR or native backend. The interpreter replaces cloned bindings with slot/place references so `inout` mutates caller places, `take` and move-only values transfer ownership, and drops run deterministically on scope exit, return, and overwrite.

**Tech Stack:** Rust edition 2021, standard library only, no external crates; `cargo test` and `cargo fmt --check`.

**Spec:** `docs/milestones/m2-scope.md` (M2 scope) and `docs/design.md` (§5.3, §5.4, §5.8, §5.10).

## Global Constraints

- Rust edition 2021; no external crates; `cargo test` green after every task; commit after every task; existing M0/M1 tests stay green (no existing test should need semantic changes).
- All source files UTF-8. `Span` uses byte offsets; diagnostics print `path:line:col: error: message` (1-based line/column, column counts Unicode scalar values). CRLF and multi-byte UTF-8 positions stay exact. No Rust panic on user errors.
- M2 scope is exactly `docs/milestones/m2-scope.md`: parameter conventions signature-only (`Type name` read-only borrow, `inout Type name` mutable borrow, `take Type name` ownership transfer), call-site alias checking, copyable vs move-only types, moves/use-after-move/maybe-moved through if/else and while, destructors `void drop(inout Type x)` validated and run on scope exit/return/overwrite/take-param end and nested fields reverse order, dot-call/UFCS, `take` pattern bindings with partial moves, unit/CLI/fixture/UTF-8 diagnostics tests, README update.
- Settled M2 decisions:
  - **Copyability:** `int`, `bool`, `string` copyable; struct copyable iff all fields copyable; enum copyable iff all variant payloads copyable; a type with a valid `drop` is move-only and taints containing structs/enums. Copyable values copy on assignment, owned argument passing, return, literal construction, and non-`take` pattern binding. Move-only values move in those owned positions; `take` always moves, even copyable types.
  - **Parameters:** plain `T x` is a read-only borrow (no copy on passing; callee cannot assign, move, or return move-only); `inout T x` is a mutable borrow of a caller mutable place (mutable local/field, `inout` param, `take` param, owned pattern binding; not literal/rvalue/const/read-only; can forward to another `inout`); `take T x` owns and may assign/move/drop the value; plain/inout params are not dropped by the callee, take params are dropped at function end unless moved/returned. Builtin params are read-only; `main` unchanged.
  - **Aliasing:** top-level call/dot-call argument places conflict when paths overlap (equal or one prefix of other) and at least one argument is `inout` or `take`; disjoint field paths (`inout p.x`, `inout p.y`, plain `p.y`) are allowed; two read-only borrows are allowed. Receiver is argument 1.
  - **Moves:** moving a place marks it unavailable; aggregate whole use is rejected if any subplace moved; sibling field access stays allowed; whole assignment reinitializes root and clears all subplace moves; field assignment reinitializes that field but requires ancestors not moved. `if`/`else` join continuing branch states; `while` joins condition moves and body-end state with entry. Moving out of `const`, read-only param, `inout` param, or read-only binding is rejected. Returning an owned value copies if copyable, moves if move-only (so returning a non-copyable read-only/inout param is a move-out error; returning a `take` param is allowed). Non-`take` pattern bindings of copyable payloads copy into mutable locals as in M1; non-`take` bindings of move-only payloads are read-only borrow bindings (cannot assign or move out; runtime holds a read-only snapshot never dropped). `take` bindings move payloads out of owned mutable places/take params/owned pattern bindings or temporaries, mark the whole scrutinee unusable in that branch/arm (and maybe-moved after), while remaining fields still drop.
  - **`drop` validation:** functions named `drop` are destructors resolved by their single parameter type, not callable directly (`undefined function 'drop'`), and multiple `drop` declarations for distinct types are allowed. Valid signature is exactly `void drop(inout T x)` where `T` is a declared struct/enum in the same file.
  - **Drop order:** reverse creation/declaration order. Locals/bindings drop reverse declaration/binding order at scope exit; function body locals drop before parameter scope; owned `take` parameters drop reverse parameter order after body locals; plain/inout params never drop. For a composite, custom `drop` runs first, then remaining initialized fields/payloads recursively in reverse declaration/positional order; moved fields (`None`) are skipped. Assignment evaluates RHS first, then drops the old target value, then stores the new value. Early `return` evaluates the return value first, moves/copies it out, then drops remaining exiting scopes/params before returning. Temporaries are dropped at the end of the smallest enclosing statement (for `if`/`switch`, a temporary scrutinee lives through the branch/arm and drops at the end of that statement), reverse creation order. No `fail`/`try` unwinding exists in M2, so cleanup is guaranteed on normal fallthrough, `return`, and overwrite only.
  - **Dot-call:** `x.f(a)` desugars to `f(x, a)`; receiver convention is first parameter's convention. Resolution searches user (non-drop) free functions only; builtins are not dot-callable (`builtin 'name' cannot be called with dot syntax`). Field access without `(` is always a field; `x.f(...)` is always a dot-call, so field/function same-name collisions are unambiguous. Bare `Ident.Ident(...)` stays `QualifiedCall` for M1 compatibility: declared enum -> variant, declared struct -> existing not-enum error, in-scope variable -> dot-call, otherwise existing `unknown type 'X'`. Arbitrary receiver expressions (`a.b.f()`, `make().f()`) parse as `Expr::MethodCall`.
  - **Exact checker diagnostics fixed by this plan:**
    - drop: `drop must return void`, `drop must take exactly one parameter`, `drop parameter must be inout`, `drop parameter type must be a struct or enum`, `duplicate drop for type 'T'`.
    - moves/bindings: `use of moved value 'x'` / `use of moved value 'p.x'`, `cannot move out of const variable 'x'`, `cannot move out of read-only parameter 'x'`, `cannot move out of inout parameter 'x'`, `cannot move out of read-only binding 'x'`, `cannot assign to read-only binding 'x'`.
    - inout/alias: `inout argument N of 'f' must be a mutable place`, `cannot pass const variable 'x' as inout`, `cannot pass read-only parameter 'x' as inout`, `cannot pass read-only binding 'x' as inout`, `conflicting arguments for place 'path' in call to 'f'`.
    - dot-call: `undefined function 'f'`, `builtin 'print_string' cannot be called with dot syntax`; type/arity errors reuse normal call diagnostics.
  - **Out of scope (deferred):** generics/interfaces/operators/`Option`/`Result`, closures/views/stored references, `for`/iterator/`try`/`catch`/`fail`/modules/`std.io`, comptime/FFI/unsafe/threads, floats/`char`/conversions, native backend, `take` expressions outside parameters/pattern bindings, nested patterns, returning borrowed views.

## Review Focus

Failure modes the spec implies; each gets a test in its owning task:

1. **Copy vs move boundaries and no leaks/double-drops:** copyable values stay independent across assignment/args/returns/literals/patterns; move-only values move, moved fields are skipped by drops, and overwrite/return/scope/partial-move paths drop exactly once (Tasks 3, 4, 5).
2. **Place-based `inout` and aliasing:** mutation through nested fields, `inout` params forwarded onward, and dot-call `inout` receivers reach the original caller place; conflicting overlapping places are rejected while disjoint fields work (Tasks 2, 3, 4).
3. **Deterministic drop order:** nested fields, custom drop before fields, locals/bindings reverse order, early returns, take params, overwritten targets after RHS evaluation, and temporaries produce exact output (Tasks 4, 5).
4. **Control-flow maybe-moved and partial moves:** moves in `if`/`else` branches and loops make later whole uses errors; reassignment restores usability; `take` patterns partially move only the matching branch/arm and keep remaining payload drops correct (Tasks 3, 4, 5).
5. **New-syntax diagnostics and resolution disambiguation:** exact spans on multiline/CRLF/UTF-8 sources for moved values, alias conflicts, bad `drop`, dot-call failures, and preserving M1 `QualifiedCall` behavior for enum variants (Tasks 1, 2, 3, 6).

---

### Task 1: Lexer, AST, and parser for conventions, `take` bindings, and dot-call

**Files:**
- Modify: `crates/luch/src/lexer.rs`, `crates/luch/src/ast.rs`, `crates/luch/src/parser.rs`, mechanical match sites in `crates/luch/src/check.rs`, `crates/luch/src/interp.rs`
- Test: unit tests in `lexer.rs` and `parser.rs`

**Interfaces:**
- Lexer: add `TokenKind::{KwInout, KwTake}` and keyword mappings/descriptions.
- `ast.rs`:
```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamConvention { ReadOnly, Inout, Take }

pub struct Param { pub convention: ParamConvention, /* existing fields */ }
pub struct PatternBinding { pub is_take: bool, pub name: String, pub span: Span }
// Expr gains:
Expr::MethodCall { receiver: Box<Expr>, method: String, method_span: Span, args: Vec<Expr>, span: Span }
```
- Parser:
  - Params accept optional `inout` or `take` before the type; default `ReadOnly`.
  - Pattern bindings accept optional `take` before binding name; `take` without name errors expecting binding name.
  - Postfix `.ident(args)` on non-`Ident` receiver (including field chains and calls) parses as `Expr::MethodCall`; bare `Ident.ident(args)` remains `Expr::QualifiedCall`. Existing chain/field parsing unchanged.
  - Update placeholder match arms in `check.rs`/`interp.rs` to compile (MethodCall bodies come later; return internal/undefined error for now).

- [ ] **Step 1: Write failing lexer/parser tests.**
  - Lexer: `kinds("inout take")` equals `[KwInout, KwTake, Eof]`.
  - Parser param conventions: `void scale(inout Point p, take File f, int n) {}` -> conventions `[Inout, Take, ReadOnly]` and types/names preserved.
  - Parser take bindings: `enum E { A(File f, int n) } int g(E e) { switch e { case A(take f, n): return n; } if e is A(take f, 1) { return 0; } return 1; }` -> first binding `is_take == true` name `f`, second false name `n`; second `IfCond::Is` binding is_take true. Error `case A(take):` mentions expected binding name.
  - Dot-call parsing: `void f(Point p) { p.inc(1); a.b.f(2); make().g(); p.x = 1; }` -> stmt 0 `QualifiedCall` (`type_name "p"`, variant `"inc"`, 1 arg), stmt 1 `MethodCall` receiver `Field(a.b)` method `f`, stmt 2 `MethodCall` receiver `Call(make)` method `g`, stmt 3 still assignment lvalue `p.x`. Existing `Shape.Circle(2)` and `p.x` tests unchanged.

- [ ] **Step 2: Run `cargo test -p luch lexer parser`; expect failure (missing tokens/fields/variants).**

- [ ] **Step 3: Implement lexer/AST/parser changes and update compile matches.** `Param.span` starts at optional convention or type; `PatternBinding.span` remains the name token span; `MethodCall.span` covers receiver through closing `)`.

- [ ] **Step 4: Run `cargo test -p luch`; expect all existing + new Task 1 tests pass.**

- [ ] **Step 5: Commit.** `git add -A && git commit -m "parse M2 parameter conventions, take bindings, and dot-call"`

---

### Task 2: Checker copyability, drop validation, parameter/call conventions, aliasing, and UFCS resolution

**Files:**
- Modify: `crates/luch/src/check.rs`
- Test: unit tests in `check.rs`

**Interfaces:**
- `FnSig { params: Vec<ParamSig>, ret: Type }`, `ParamSig { ty: Type, convention: ParamConvention }`; `VarKind::{Mutable, Const, ReadOnlyParam, InoutParam, TakeParam, ReadOnlyBinding}`; `VarInfo { ty, kind, id: usize }`.
- Registration: non-drop functions register in `functions` by name with duplicate check as before; functions named `drop` are validated and registered in `drops: HashMap<String, ()>` keyed by parameter type (not callable via `functions`), allowing one valid drop per type and validating exact signature messages. Copyability helper `is_copyable(&self, ty: &Type) -> bool` per Global Constraints (used by Tasks 3–5; test via move-only checks in Task 3).
- `PlaceKey { var: usize, path: Vec<String> }` and `place_of_expr(expr, expected, scopes) -> Option<(PlaceKey, VarInfo)>` for Ident/Field chains rooted in variables, respecting bare-variant precedence under expected enum types and enum type-qualified paths. Path overlap helper.
- Call checking helper applies conventions to each parameter/argument: plain read-only borrow (no move), `inout` mutable place validation, `take` accepts place/rvalue (full move tracking in Task 3), arity/type checks reuse existing messages; dot-call is checked by resolving the method name in `functions` (builtin/undefined diagnostics per Global Constraints) and treating receiver as argument 1 (for `QualifiedCall` variable receivers and `MethodCall`), with receiver expected type passed to expression checking for bare literals/variants.
- Alias detection for top-level argument places across receiver+args: prefix overlap conflict if either convention is `Inout` or `Take`; disjoint fields allowed; two read-only allowed.
- `MethodCall` expression checker: resolve method; undefined/builtin diagnostics at `method_span`; receiver/arg arity/type diagnostics as normal call; `QualifiedCall` disambiguation enum -> variant, struct -> existing error, variable -> dot-call, else existing unknown type.

- [ ] **Step 1: Write failing checker tests** using existing `errs`/`ok`/`diag_positions`:
  - Drop valid: `struct A { int x; } void drop(inout A a) { print_int(a.x); } int f() { A a = { 1 }; return a.x; }` ok; two drop functions for two types ok; `void drop(inout A a) { a.x = 2; }` ok; calling `drop(a)` errors `undefined function 'drop'`.
  - Drop errors exact: `void drop(A a) {}` -> `drop parameter must be inout`; `int drop(inout A a) { return 0; }` -> `drop must return void`; `void drop(inout A a, int b) {}` -> `drop must take exactly one parameter`; `void drop(inout int x) {}` -> `drop parameter type must be a struct or enum`; duplicate drops on same `A` -> `duplicate drop for type 'A'`.
  - Conventions valid: `struct P { int x; } void scale(inout P p, int k) { p.x = p.x * k; } int f() { P p = { 2 }; scale(p, 3); return p.x; }` ok; `void inc(inout int x) { x = x + 1; } void twice(inout int x) { inc(x); inc(x); }` ok; `void consume(take P p) { p.x = 5; } int f() { consume(P { 1 }); return 0; }` ok; `void read(P p) { int x = p.x; print_int(x); } int f() { P p = { 1 }; read(P { 1 }); read(p); return 0; }` ok.
  - Inout errors exact: `void g(inout int x) {} int f() { g(1); }` -> `inout argument 1 of 'g' must be a mutable place`; `struct P { int x; } void scale(inout P p, int k) { p.x = p.x * k; } int f() { scale(P { 2 }, 3); return 0; }` -> `inout argument 1 of 'scale' must be a mutable place`; const local/read-only param roots -> `cannot pass const variable 'p' as inout` / `cannot pass read-only parameter 'p' as inout`; `inout` param forwarding ok; nested field path `struct I { Point p; }` + `void bump(inout int x) {}` `bump(o.p.x)` ok.
  - Alias errors/ok: `void g(inout int a, inout int b) {} int f() { int x = 1; g(x, x); return 0; }` -> `conflicting arguments for place 'x' in call to 'g'`; `void h(inout int a, int b) {} ... h(x, x)` same conflict; `void t(take int a, inout int b) {} ... t(x, x)` conflict; `void r(int a, int b) {} ... r(x, x)` ok; `struct P { int x; int y; } void g(inout int a, inout int b, int c) {} int f() { P p = {1,2}; g(p.x, p.y, p.x); return 0; }` ok; `g(p.x, p.x)` conflict `conflicting arguments for place 'p.x' in call to 'g'`; `void whole(inout P p) {}` call `whole(p)` plus `p.x` read conflicts; dot-call `p.inc(p.x)` conflict.
  - Dot-call resolution/ok/errors: `struct P { int x; } int get(P p) { return p.x; } void inc(inout P p) { p.x = p.x + 1; } P make() { return { 4 }; } int f() { P p = { 1 }; p.inc(); print_int(p.get()); print_int(P { 3 }.get()); return make().get(); }` ok; `struct I { P p; } int f() { I i = { { 1 } }; i.p.inc(); return i.p.get(); }` ok; `struct P { int len; } int len(P p) { return p.len; } int f() { P p = { 2 }; return p.len + p.len(); }` ok; `p.nope()` -> `undefined function 'nope'`; `"x".print_string()` -> `builtin 'print_string' cannot be called with dot syntax`; wrong receiver `int len(P p) { return p.x; } struct P { int x; } int f(){ int n = 1; return n.len(); }` -> `argument 1 of 'len' expects P, found int`; zero-param method arity uses normal `function 'f' expects 0 arguments, got 1`.
  - Preserve M1 QualifiedCall enum/struct/unknown-type tests.

- [ ] **Step 2: Run `cargo test -p luch check`; expect failure.**

- [ ] **Step 3: Implement registration/drop validation, `is_copyable`, convention-aware call checking, alias checking, and dot-call/QualifiedCall resolution.** Keep all existing diagnostics/wording intact.

- [ ] **Step 4: Run `cargo test -p luch`; expect all existing + new Task 2 tests pass.**

- [ ] **Step 5: Commit.** `git add -A && git commit -m "check M2 drops, parameter conventions, aliases, and dot-call"`

---

### Task 3: Checker move/initialization dataflow and `take` pattern partial moves

**Files:**
- Modify: `crates/luch/src/check.rs`
- Test: unit tests in `check.rs`

**Interfaces:**
- Unique `VarId` per binding; functions/pattern scopes allocate IDs. `MoveState { moved: HashSet<PlaceKey> }` threaded through statement/expression/pattern checking. Helpers:
  - `check_available(place, span, state)`: rejects if exact, ancestor, or descendant of `place` is moved, message `use of moved value '<path>'`.
  - `move_place(place, span, state)`: requires availability; root kind `Const`/`ReadOnlyParam`/`InoutParam`/`ReadOnlyBinding` rejected with `cannot move out of ...`; allowed for mutable local, `take` param, owned pattern binding; inserts place.
  - `reinit_place(place, state)`: whole assignment clears all same-VarId moves; field assignment requires strict ancestors not moved, clears target and descendants.
- Consumption rules: owned targets (let init, assignment RHS, return, struct literal fields, variant args) copy if target type is copyable and move if move-only; `take` arguments always move places regardless of copyability; plain args borrow/read; `inout` args borrow mutable place; field/Ident reads check availability; moving a field marks that path moved while sibling fields remain usable; pattern non-take binding of copyable payload creates mutable owned local, non-take binding of move-only payload creates read-only binding (`ReadOnlyBinding`, so assigning errors `cannot assign to read-only binding 'x'`, moving errors `cannot move out of read-only binding 'x'`, inout errors `cannot pass read-only binding 'x' as inout`); take binding validates owned scrutinee (mutable local/take param/owned pattern binding or temporary), marks scrutinee place moved in that branch/arm, permits multiple take bindings atomically; comma-alternative binding rule unchanged.
- Control flow: `if is` then state gets take moves; else state from pre; join non-returning branch states. `switch` arms independently start from pre and take moves apply per arm; join continuing arm states. `while` checks condition/body and joins condition-evaluated/body-end state with entry; `if`/`else` join continuing states. Assignment to moved/partial root reinitializes; field assignment to moved exact field allowed, to moved ancestor errors; returning move-only from const/read-only/inout param rejected, from take param/mutable local allowed.

- [ ] **Step 1: Write failing checker tests:**
  - Moves/use-after-move: `struct F { int x; } void drop(inout F f) {} void consume(take F f) {} int g() { F f = { 1 }; consume(f); return f.x; }` -> `use of moved value 'f'`; use in `print_int(f.x)` after move; `int g() { F f = {1}; consume(f); f = F { 2 }; return f.x; }` ok; field move `struct B { F f; int tag; } void consume(take F f) {} int g() { B b = { {1}, 2 }; consume(b.f); print_int(b.tag); return b.tag; }` ok; using `b.f` after move -> `use of moved value 'b.f'`; using whole `b` when subfield moved -> `use of moved value 'b'`; `b.f = F { 3 }; print_int(b.tag);` ok reinit field; `b = B { { 4 }, 5 };` after partial move ok reinit whole.
  - Move out of const/read-only/inout: `struct F { int x; } void drop(inout F f) {} int g() { const F f = { 1 }; return 0; }` ok; `void take_arg(take F f) {} int g() { const F f = {1}; take_arg(f); return 0; }` -> `cannot move out of const variable 'f'`; `void take_arg(take F f) {} void read(F f) { take_arg(f); }` -> `cannot move out of read-only parameter 'f'`; `void take_arg(take F f) {} void mod(inout F f) { take_arg(f); }` -> `cannot move out of inout parameter 'f'`; `F pass(take F f) { return f; }` ok; returning read-only/inout move-only param -> move-out error; `void take_arg(take int x) {} int g() { int x = 1; take_arg(x); return x; }` -> `use of moved value 'x'`, and reassign `x = 2; return x;` ok.
  - Copyable stays copyable: `struct P { int x; } int g() { P p = {1}; P q = p; p.x = 2; return q.x; }` ok; `void read(P p) { P q = p; } int g() { P p={1}; read(p); print_int(p.x); return 0; }` ok; copyable pattern non-take `enum E { A(int v) } int g(E e) { switch e { case A(v): print_int(v); } return 0; }` ok.
  - Pattern/take pattern:
    - Non-take move-only binding: `struct F { int x; } void drop(inout F f) {} enum E { Some(F f), None } int g() { E e = Some(F { 1 }); switch e { case Some(f): print_int(f.x); return 0; case None: return 0; } }` ok; `f.x = 2` in case -> `cannot assign to read-only binding 'f'`; `consume(f)` where `void consume(take F f)` -> `cannot move out of read-only binding 'f'`; plain `read(f)` ok; `bump(f)` inout -> `cannot pass read-only binding 'f' as inout`.
    - `int g() { E e = Some(F {1}); switch e { case Some(take f): print_int(f.x); case None: return 0; } }` ok; using `e` inside take arm after take -> `use of moved value 'e'`; after switch use whole `e` -> `use of moved value 'e'`; `if e is Some(take f) { print_int(f.x); } else { if e is None { return 1; } return 0; } return 0;` ok in else; after if with then not returning -> `use of moved value 'e'`; when then branch returns, after if `if e is None { return 0; } return 1;` ok.
    - `const E e = None; if e is Some(take f) ...` -> move out const variable; plain param -> move out read-only parameter; `inout E e` -> move out inout parameter.
    - Take pattern on temporary allowed: `enum E { Some(F f), None } int g() { switch Some(F {1}) { case Some(take f): return f.x; case None: return 0; } }` ok.
    - Take copyable payload marks scrutinee moved: `enum E { Some(int v) } int g() { E e = Some(1); if e is Some(take v) { print_int(v); } return 0; }` ok; after if use whole/`switch e` -> `use of moved value 'e'`; if then branch returns `if e is Some(take v) { return v; } return 0;` ok.
  - Control flow maybe-moved: `int g(bool c) { F f = {1}; if (c) { consume(f); } return f.x; }` -> use of moved 'f'; with `else { f = F {2}; }` then branch moved vs else reinit -> union has moved -> use error; both branches consume+reinit -> ok; `if (c) { consume(f); return 0; } return f.x;` ok; `while (c) { consume(f); } return f.x;` -> use of moved 'f'; `while (c) { f = F {2}; } return f.x;` ok; `bool pred(take F f) { return true; } ... while (pred(f)) { return 0; } return f.x;` -> use moved (condition evaluated at least once).
  - Spans test: CRLF + UTF-8 source with moved use later reports exact `(line, col, "use of moved value 'f'")`; alias/inout spans exact.

- [ ] **Step 2: Run `cargo test -p luch check`; expect failure.**

- [ ] **Step 3: Implement `MoveState`, place availability/move/reinit rules, branch/loop joins, take pattern validation/partial moves, and integrate with Task 2 call/convention checks.**

- [ ] **Step 4: Run `cargo test -p luch`; expect all existing + new Task 3 tests pass.**

- [ ] **Step 5: Commit.** `git add -A && git commit -m "check M2 moves, initialization, and take pattern partial moves"`

---

### Task 4: Interpreter ownership runtime — slots, places, `inout`, `take`, copy/move, and deterministic drops

**Files:**
- Modify: `crates/luch/src/interp.rs`
- Test: unit tests in `interp.rs`

**Interfaces:**
- Runtime model:
```rust
type SlotId = usize;
#[derive(Clone)] struct PlaceRef { slot: SlotId, path: Vec<PlaceStep> }
#[derive(Clone)] enum PlaceStep { Field(usize), Payload(usize) }
enum BindingRef {
    Owned(SlotId),
    ReadOnly(SlotId), // snapshot for non-take move-only pattern bindings; slot cleared without drop
    Borrowed { place: PlaceRef, mutable: bool },
}
struct Scope { vars: HashMap<String, BindingRef>, owned: Vec<SlotId>, read_only: Vec<SlotId> }
```
  `Value::Struct { type_name: String, fields: Vec<(String, Option<Value>)> }`, `Value::Enum { type_name, variant, payload: Vec<Option<Value>> }`; `Option::None` marks moved/partial fields. Interpreter owns `slots: Vec<Option<Value>>`, `drops: HashMap<&str, &Function>`, `temps: Vec<SlotId>`; functions/structs/enums maps as before (drop functions excluded from callable functions map). Helpers: `place_of_expr`, `get_cloned_at`, `take_at`, `put_at`, `drop_at`, `drop_value`, `alloc_owned`/scope pop drop reverse, `drop_temps_since`.
- `call_function` takes `Vec<CallArg>` where plain args are `BorrowRead(PlaceRef)`, inout `BorrowMut(PlaceRef)`, take `Owned(Value)`; parameter scope maps plain/inout params to `Borrowed` (not owned/dropped), take params to owned slots pushed in declaration order; body executes in nested scope; on return/fallthrough drops body locals then take params reverse, never plain/inout params. `take` arg moves value out of caller place (leaving `None`); `inout` arg mutates caller place via place refs including nested fields and forwarded params.
- `eval_owned_expr(expr, expected)` copies from place if expected type copyable, moves via `take_at` if move-only; `eval_move_expr` always takes place (used for `take` args); rvalues evaluate to owned `Value`. Plain rvalue args evaluate into a temporary slot pushed to `temps` for call duration; statement wrapper drops temps at statement end reverse creation; `while` drops condition temps each iteration.
- Drop execution: `drop_value` for struct/enum invokes user `drop(inout T)` by storing value in a scratch slot, calling it with `BorrowMut`, retrieving mutated value, then recursively dropping remaining `Some` fields/payloads in reverse declaration/positional order; moved `None` skipped. Assignment evaluates RHS first, drops old target (`take_at` then `drop_value`), stores new. `return` evaluates/moves return value before unwinding scopes/params. Scope drop order: locals/bindings reverse creation, then take params reverse declaration, custom drop before fields.
- Exec let/assign/return/if/while/switch/block and call/builtin/struct literal/variant construction use ownership rules; M1 copy isolation preserved for copyable values. MethodCall/take-pattern-specific interpreter execution is completed in Task 5 (placeholder arms may return internal error in Task 4).

- [ ] **Step 1: Write failing interpreter tests** using existing `run_src` helper:
  - Inout mutation: `struct Point { int x; int y; } void scale(inout Point p, int k) { p.x = p.x * k; p.y = p.y * k; } void bump(inout int x) { x = x + 1; } void twice(inout int x) { bump(x); bump(x); } int main() { Point p = { 2, 3 }; scale(p, 4); bump(p.x); twice(p.y); print_int(p.x); print_int(p.y); return 0; }` -> `"915"`; nested field `struct I { Point p; }` mutation via `o.p` call; forwarded `inout` param mutation; original caller updated.
  - Plain borrow vs take: `struct F { int id; } void drop(inout F f) { print_string("drop"); print_int(f.id); } void read(F f) { print_int(f.id); } void consume(take F f) { print_int(f.id); } int main() { F a = { 1 }; read(a); consume(a); F b = { 2 }; consume(b); b = F { 3 }; print_int(b.id); return 0; }` -> `"11drop12drop23drop3"` (read 1; consume a 1+drop1; consume b 2+drop2; b reassigned after move; final drop3).
  - Plain borrow rvalue temporary: `void read(F f) { print_int(f.id); } int main() { read(F { 7 }); return 0; }` -> `"7drop7"`.
  - Drop order locals/params/fields/custom:
    - Locals reverse: `A a = {1}; A b = {2};` main end -> drop B2 then drop A1.
    - Nested block: `A a = {1}; { A b = {2}; } A c = {3};` -> B2, then C3, then A1.
    - Fields reverse and custom before fields: `struct Pair { A first; B second; }` no custom drop main `Pair p = { A{1}, B{2} };` -> B2 then A1; with `void drop(inout Pair p) { print_string("drop Pair"); }` -> `drop Pair` then fields B2, A1.
    - Take param drops after body locals: `void f(take A a) { A local = { 9 }; } int main() { f(A { 1 }); return 0; }` -> A9 then A1; two takes `void g(take A first, take B second) {}` -> B then A; plain/inout params never drop: `void read(A a) {} void mod(inout A a) {} int main() { A a={1}; read(a); mod(a); return 0; }` -> only A1 at main end.
    - Early return: `void early(bool c) { A a = { 1 }; if (c) { A b = { 2 }; return; } A d = { 3 }; }` -> with true drops B2 then A1; with false drops D3 then A1.
  - Overwrite order: `struct F { int id; } void drop(inout F f) { print_string("drop"); print_int(f.id); } int main() { F a = { 1 }; a = F { 2 }; print_int(a.id); return 0; }` -> `"drop12drop2"`; RHS side-effect first: `F next() { print_string("next"); return F { 3 }; } ... a = next(); print_int(a.id);` -> `"nextdrop13drop3"`.
  - Return moves not drops: `F make() { F f = { 1 }; return f; } int main() { F a = make(); print_int(a.id); return 0; }` -> `"1drop1"`; with another local `F other = { 2 }; F f = { 1 }; return f;` -> `"drop21drop1"`.
  - Reassignment after move and partial moved fields runtime: `F f = { 1 }; consume(f); f = F { 2 };` -> callee drops1 then final drop2; moved field skip `struct B { F f; int tag; } ... B b = { F {1}, 2 }; consume(b.f); return 0;` -> consume drops1, b drop skips f (no second drop).
  - Existing M0/M1 tests green; runtime errors unchanged.

- [ ] **Step 2: Run `cargo test -p luch interp`; expect failure.**

- [ ] **Step 3: Implement slot/place runtime, call conventions, move/copy evaluation, scope/temp/param drop scheduling, and destructor execution per interfaces.** Keep existing M0/M1 runtime diagnostics and output behavior.

- [ ] **Step 4: Run `cargo test -p luch`; expect all tests pass.**

- [ ] **Step 5: Commit.** `git add -A && git commit -m "interpret M2 ownership, inout, take, and drop runtime"`

---

### Task 5: Interpreter dot-call execution and `take` pattern partial moves

**Files:**
- Modify: `crates/luch/src/interp.rs`
- Test: unit tests in `interp.rs`

**Interfaces:**
- Execute `Expr::MethodCall` and variable-receiver `QualifiedCall` as dot-call: resolve free function by method name in callable functions map; receiver is argument 1 with its parameter convention (plain borrow/place or temp, inout mutable place, take move), remaining args follow conventions; chain receivers `a.b.f()` resolve place through fields; bare `Ident.Ident(...)` still enum variant first.
- `switch`/`if is` scrutinee resolution: if expression is a place use that place; else evaluate to owned value in a temporary slot owned by the statement; match reads value at place; for `take` bindings move payload `Option::take` out of the matched enum before entering arm/block; non-take copyable bindings clone payload into owned mutable binding; non-take move-only bindings clone a snapshot into a read-only slot never dropped; binding slots created in arm/branch scope in binding order; moved payload `None` stays in scrutinee and is skipped on drop; arm/block local drops happen before binding drops (read-only binding slots cleared without drop). Remaining scrutinee temp drops at end of `if`/`switch` statement; local scrutinee drops at scope exit. Failed match must not move payload.
- Ensure checker-accepted dot-call/take-pattern programs execute; internal errors for mismatched runtime state, never user panics.

- [ ] **Step 1: Write failing interpreter tests:**
  - Dot-call conventions: `struct P { int x; } void inc(inout P p) { p.x = p.x + 1; } int get(P p) { return p.x; } P make(int x) { return { x }; } int main() { P p = { 1 }; p.inc(); p.inc(); print_int(p.get()); print_int(make(4).get()); return 0; }` -> `"34"`; chained field receiver `struct I { P p; } ... i.p.inc(); print_int(i.p.get());`; take receiver `void consume(take F f) { print_int(f.id); } ... f.consume();` drops in callee and marks caller moved.
  - Take pattern partial moves/drop order with `struct F { int id; } void drop(inout F f) { print_string("drop"); print_int(f.id); }`:
    - `enum E { Pair(F f, int tag), Empty } int main() { E e = Pair(F { 1 }, 7); switch e { case Pair(take f, tag): print_int(tag); print_int(f.id); case Empty: println(); } print_string("after"); return 0; }` -> `"71drop1after"` (f drops at arm end; no second drop at main end).
    - Arm local drops before take binding: `case Pair(take f, tag): F local = F { 9 }; print_int(tag);` -> arm end prints drop9 then drop1; output `"7drop9drop1after"`.
    - Remaining payload fields still drop: `enum E { Pair(F first, F second) } int main() { E e = Pair(F { 1 }, F { 2 }); switch e { case Pair(take f, g): print_int(f.id); print_int(g.id); case Empty: return 0; } print_string("after"); return 0; }` -> `f` drops at arm end (`drop1`), `g` read-only borrow prints 2 without dropping, e's remaining second F drops at main scope exit (`drop2`) after `"after"` -> `"12drop1afterdrop2"`; reading `g` works, no double drop.
    - Take copyable payload moves source: `enum E { Some(int v), None } int main() { E e = Some(1); switch e { case Some(take v): print_int(v); case None: return 0; } E f = Some(2); switch f { case Some(take x): print_int(x); case None: return 0; } return 0; }` -> `"12"`.
    - Failed match does not move: `E e = Pair(F { 1 }, F { 2 }); if e is None { return 0; }` then use/drop e normally (take pattern only matches matching variant; e.g. `if e is Empty` no take; or enum `Some(F)` pattern take against mismatched variant? `if e is None { ... }` no take. For take pattern failed match on same variant impossible unless literal; use switch with `case Other` before take? take pattern on variant that doesn't match doesn't move; test `enum E { A(F f), B(F g) } E e = B(F { 2 }); if e is A(take f) { } return 0;` runtime e payload B drops at scope end; f never bound -> drop2 only).
  - Existing M0/M1/M2 Task 4 tests green.

- [ ] **Step 2: Run `cargo test -p luch interp`; expect failure.**

- [ ] **Step 3: Implement dot-call execution and take-pattern runtime/partial moves per interfaces.**

- [ ] **Step 4: Run `cargo test -p luch`; expect all tests pass.**

- [ ] **Step 5: Commit.** `git add -A && git commit -m "interpret M2 dot-call and take pattern partial moves"`

---

### Task 6: Fixtures, CLI integration tests, README, and final verification

**Files:**
- Create: `crates/luch/tests/fixtures/{ownership.luch, moved_error.luch, alias_error.luch, bad_drop.luch, m2_utf8_error.luch}`
- Modify: `crates/luch/tests/cli.rs`, `README.md`

**Interfaces / exact fixture expectations:**
- `ownership.luch`: defines printing-drop type(s), `inout` method via dot-call, `take` param consuming, `take` pattern partial move; `luch run` exits 0 with exact expected stdout and empty stderr (pin exact strings in CLI test).
- `moved_error.luch`: move-only local consumed by `take` function then used on a known line/column; `luch check` exits 1, stdout empty, stderr starts `<fixture path>:<line>:<col>:` and contains `error: use of moved value '...'`.
- `alias_error.luch`: call with same mutable place as two `inout` args; `luch check` exits 1, stderr contains `error: conflicting arguments for place '...' in call to '...'` at exact line/col.
- `bad_drop.luch`: `drop` with wrong signature; `luch check` exits 1, stderr contains exact drop diagnostic at exact line/col.
- `m2_utf8_error.luch`: CRLF + UTF-8 comment earlier in file and an exact-span move/alias error on a later line; `luch check` exits 1 with exact `<path>:line:col: error: ...`.
- README: status Milestone 2; summary of M2 features (conventions, moves/copyability, drops and deterministic order, dot-call, `take` bindings, limitations: no `fail`/`try` unwinding so cleanup only normal fallthrough/return/overwrite; builtins not dot-callable; disjoint field inout allowed); build/test/usage; updated deferred list; links to design, M0, M1, M2 plans.

- [ ] **Step 1: Write failing CLI integration tests** in `tests/cli.rs` for the five fixtures, keeping all existing CLI tests unchanged; add fixtures.
- [ ] **Step 2: Run `cargo test -p luch --test cli`; expect new tests fail.**
- [ ] **Step 3: Verify fixtures/README and fix content differences; update `README.md`.**
- [ ] **Step 4: Run full verification:** `cargo test` (all tests green), run fixture `ownership.luch` and compare exact output/exit 0, run `cargo fmt --check` (run `cargo fmt`, re-test if needed).
- [ ] **Step 5: Commit.** `git add -A && git commit -m "add M2 fixtures, CLI tests, and README update"`

---

## Plan Self-Review

- Spec coverage: conventions/moves/drop/UFCS/take patterns parser (Task 1), type checking/alias/drop validation/UFCS (Task 2), move/init/take-pattern dataflow (Task 3), interpreter ownership/inout/take/drop order (Task 4), dot-call/take-pattern execution (Task 5), fixtures/CLI/UTF-8/README (Task 6).
- Type/interface consistency: `ParamConvention`, `PatternBinding.is_take`, `Expr::MethodCall`, `PlaceKey`, `VarKind`, `MoveState`, `PlaceRef`/`BindingRef`, and drop/call diagnostics are used consistently across tasks.
- Review Focus items each map to explicit tests in owning tasks.
- Out-of-scope features are listed in Global Constraints and will be stated in README.
