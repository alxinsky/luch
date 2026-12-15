# Luch Milestone 3 Generics, Structural Interfaces, and Operators Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add generic structs/enums/functions with inference, structural interfaces and constraints, operator overloading, the `Copyable` marker, and a prelude with `Option<T>`, `Result<T, E>`, and the standard interfaces on top of M2 ownership.

**Architecture:** Keep the straight pipeline `span`/`diag` → `lexer` → `ast` → `parser` → `check` (+ `const_eval`) → `interp` in `crates/luch`. Add an embedded prelude source merged ahead of user declarations. Generic functions are checked once under a scoped type-parameter environment; structs/enums keep declaration type parameters and are instantiated by substitution at use sites. Runtime values carry concrete type arguments; call frames carry type argument maps and resolved witness tables, so generic code executes dynamically without monomorphization or a native backend.

**Tech Stack:** Rust edition 2021, standard library only, no external crates; `cargo test` and `cargo fmt --check`.

**Spec:** `docs/milestones/m3-scope.md` (M3 scope) and `docs/design.md` (§5.1, §5.2, §5.3, §5.6, §5.8, §6).

## Global Constraints

- Rust edition 2021; no external crates; `cargo test` green after every task; commit after every task; existing M0/M1/M2 tests stay green without semantic changes.
- All source files UTF-8. `Span` uses byte offsets; diagnostics print `path:line:col: error: message` (1-based line, column counts Unicode scalar values). Multi-line, CRLF, and multi-byte UTF-8 positions stay exact. No Rust panics on user errors.
- M3 scope is exactly `docs/milestones/m3-scope.md`: generics on structs/enums/functions; angle-bracket type arguments and nested `>>`; inference at calls/constructors from arguments and expected type; interfaces with `Self` and structural satisfaction; multiple constraints `T: A + B`; `Copyable` marker; operator overloading; prelude `Option<T>`/`Result<T, E>`/standard interfaces; M2 ownership/drop rules through type parameters; fixtures, CLI tests, README.
- Settled M3 decisions:
  - **AST/types:** `Type` keeps `Named(String)` for unparameterized refs/type parameters and adds `Generic { name, args }`, `SelfType`, and checker-internal `Infer(u32)` (never emitted by the parser). Generic parameter lists are stored on `StructDecl`, `EnumDecl`, and `Function` (`type_params: Vec<TypeParamDecl>`); interfaces live in `Program.interfaces` and have no type parameters in M3.
  - **Syntax:** `struct Box<T>`, `enum Option<T>`, `T max<T: Ordered + Copyable>(...)`, bounds separated by `+`, trailing commas allowed in parameter/type-argument lists. Type arguments appear only in type references, not in expressions: explicit call type arguments (`max<int>(...)`) are not supported; inference is used. Nested `Box<Box<int>>` tokenizes as two `Gt` tokens and parses without a `>>` token. `Self` is reserved as `Type::SelfType` and is valid only in interface method signatures. `interface Name { Ret method(Params...); ... }` methods have no bodies and end with `;`.
  - **Prelude:** embedded source in `crates/luch/src/prelude.rs` parsed by the normal parser and merged ahead of the user program in `check_source`/`run_source` (public `parse_source` remains user-only). It declares `Equatable` (`bool equal(Self a, Self b)`), `Ordered` (`bool less(Self a, Self b)`), `Add`/`Sub`/`Mul`/`Div`/`Rem` (`Self add/sub/mul/div/rem(Self a, Self b)`), `Option<T> { Some(T value), None }`, and `Result<T, E> { Ok(T value), Error(E error) }`. `Copyable` is a built-in marker name, not an interface declaration. Prelude names cannot be shadowed: user-redeclared prelude types report `duplicate type 'X'` and interfaces report `duplicate interface 'X'`; `interface Copyable` reports `interface 'Copyable' is a built-in marker and cannot be declared`. No prelude helper functions in M3.
  - **Interfaces/constraints:** interface and struct/enum/function namespaces are separate; duplicate interface/method/parameter names are errors. Interface method parameter conventions are part of the signature and must match an implementing top-level function exactly after substituting `Self`. Structural lookup searches top-level functions (current file and prelude), which are unique by M2 duplicate rules, so no ambiguity arises; if a future duplicate candidate appears it is rejected as duplicate function. A type parameter satisfies an interface bound if listed on that parameter; concrete types satisfy structurally or via built-in primitive rules. Built-in satisfaction: `int` satisfies `Equatable`, `Ordered`, and all five arithmetic interfaces; `bool` and `string` satisfy `Equatable`; `int`/`bool`/`string` satisfy `Copyable`.
  - **Generic witnesses:** a matching generic top-level function may implement an interface for a concrete instantiation (e.g. `bool less<T: Ordered>(Box<T> a, Box<T> b)`); its type arguments and nested constraints are inferred/validated when the witness is selected. Witness resolution is cached per `(concrete type, interface)` in checker helpers and represented at runtime as frame witness tables keyed by concrete type/interface/method.
  - **Inference boundaries:** call inference flows left-to-right from argument types plus the caller's expected result type; constructor/struct/variant inference uses expected type or fields/payload types. Bare `Variant(...)` still needs an expected enum type; qualified `Type.Variant(...)` may infer generic enum arguments from payload arguments or expected type. If a type parameter remains unresolved, report `cannot infer type parameter 'T' in call to 'f'` (calls) or `cannot infer type parameter 'T' for type 'Name'` (struct/variant/let type). A local declaration may omit all type arguments of a generic type and infer from its initializer (`Box b = { value = 1 };`); elsewhere arity is checked. Generic functions are checked once against their declared bounds; an operation not guaranteed by bounds is an error even if never called.
  - **Copyable/moves/drops through type parameters:** `is_copyable` is computed under the active type-parameter environment; a type parameter is copyable iff constrained `Copyable`, and `Box<T>` is copyable iff `T: Copyable` and the type has no `drop`. Copying a place of a type parameter (or generic type containing an unbound parameter) that is not known copyable reports `cannot copy value of type 'T' without 'Copyable' constraint`; moving/`take`/returning an owned value needs no `Copyable`. Non-`take` pattern bindings of a type parameter follow M2: mutable owned copy when `Copyable`, otherwise read-only borrow binding. Dropping an owned value of type parameter `T` works for every `T` using the runtime value's concrete type; custom `drop` declarations remain non-generic and apply to non-generic structs/enums only (`drop cannot be generic` / `drop parameter type must be a non-generic struct or enum`); generic structs/enums still drop fields/payloads recursively at runtime. Infinite-size cycle rejection considers declared type names ignoring type arguments (including generic/mutual cycles).
  - **Operators:** primitives keep M0/M1 built-in behavior exactly. For a non-primitive type (or constrained type parameter), `==`/`!=` use `Equatable.equal` with `!=` as negation; `<`/`<=`/`>`/`>=` use `Ordered.less` with `a <= b` = `!less(b, a)`, `a > b` = `less(b, a)`, `a >= b` = `!less(a, b)`; `+ - * / %` map to `Add.add`, `Sub.sub`, `Mul.mul`, `Div.div`, `Rem.rem` returning the operand type. No unary or compound-assignment overloading in M3. Missing constraint for a type parameter reports `operator '<op>' on T requires 'T: <Interface>'`; missing implementation for a concrete type reports `cannot apply '<op>' to X and Y: type 'X' does not satisfy interface '<Interface>': no matching function '<method>'` (or `function '<method>' has the wrong signature`). Constrained type parameters may call interface methods by plain call or dot-call; inside a generic body the interface method signature is used rather than a concrete same-named function.
  - **Exact diagnostics fixed by this plan** (spans at the parameter/bound/type/method/call/expression named):
    - generics: `duplicate type parameter 'T'`, `unknown interface 'I'`, `duplicate constraint 'I' on type parameter 'T'`, `type 'Box' expects 1 type argument, got 2` / `expects 2 type arguments, got 1`, `type 'Point' takes no type arguments`, `type parameter 'T' cannot take type arguments`, `'Self' is only allowed inside an interface`, `unknown type 'X'`.
    - interfaces: `duplicate interface 'X'`, `interface 'Copyable' is a built-in marker and cannot be declared`, `duplicate method 'm' in interface 'I'`, existing `duplicate parameter 'p'`, `unknown type 'X'`.
    - inference/constraints: `cannot infer type parameter 'T' in call to 'f'`, `cannot infer type parameter 'T' for type 'Name'`, `type 'X' does not satisfy interface 'I': no matching function 'm'`, `type 'X' does not satisfy interface 'I': function 'm' has the wrong signature`, `type 'X' does not satisfy constraint 'Copyable'`, `cannot copy value of type 'T' without 'Copyable' constraint`.
    - operators: `operator '<op>' on T requires 'T: <Interface>'`, `cannot apply '<op>' to X and Y: type 'X' does not satisfy interface '<Interface>': no matching function '<method>'` / `function '<method>' has the wrong signature`.
    - interface/type errors on declarations reuse existing `unknown type`, `type 'void' is only allowed as a return type`, duplicate checks.
  - **Out of scope (deferred):** `try`/`catch`/`fail` and error propagation, closures/function values/iteration/slices/containers/COW/Shared/Weak, modules/packages/import/export/std.io/separate compilation/FFI/unsafe/threads, comptime/const generics/higher-kinded/associated/generic methods/dynamic dispatch/dyn/classes, floats/char/conversions/Printable/formatting redesign, package tooling, native backend.

## Review Focus

Failure modes the spec implies; each gets a test in its owning task:

1. **Generic copy/move/drop boundaries:** unconstrained `T` moves without `Copyable`, copying a `T`/`Box<T>` without `T: Copyable` is rejected, non-`take` pattern bindings honor `Copyable`, and dropping owned `T` values of both copyable and move-only concrete types drops exactly once (Tasks 2, 3, 4).
2. **Inference soundness and ambiguity:** argument-driven, expected-type, constructor/struct, nested generic, and prelude `Option`/`Result` inference all work; underdetermined or conflicting inference produces exact diagnostics instead of guessing (Tasks 2, 3, 4).
3. **Structural satisfaction and witness dispatch:** concrete and generic witnesses, primitive built-ins, multiple constraints, `Self` substitution, constrained plain/dot-call interface methods, and operator derivations work inside checked-once generic bodies and at runtime (Tasks 2, 3, 5).
4. **Prelude as ordinary declarations:** `Option`/`Result` constructors, qualified forms, expected-type inference, `switch`/`is`/exhaustiveness, `take` bindings, moves/drops, and duplicate-name rejection behave exactly like user generic enums with no special-casing (Tasks 1–5).
5. **Generic cycles and exact diagnostics:** direct, mutual, and instantiation-expanded type cycles are rejected; syntax/generic/interface/operator errors on multi-line, CRLF, and UTF-8 sources report exact spans without panics (Tasks 1, 2, 3, 6).

---

### Task 1: Lexer, AST, parser, and prelude source for generics, interfaces, and `Self`

**Files:**
- Modify: `crates/luch/src/lexer.rs`, `crates/luch/src/ast.rs`, `crates/luch/src/parser.rs`
- Create: `crates/luch/src/prelude.rs`; add `pub mod prelude;` to `crates/luch/src/lib.rs`
- Modify mechanical compile sites in `crates/luch/src/check.rs`, `interp.rs`, `const_eval.rs`, `lib.rs` (new AST fields/variants ignored until later tasks; existing behavior unchanged)
- Test: unit tests in `lexer.rs`, `parser.rs`

**Interfaces:**
- Lexer: add `TokenKind::KwInterface` with keyword mapping/description.
- `ast.rs`:
```rust
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Type {
    Int, Bool, String, Void,
    Named(String),
    Generic { name: String, args: Vec<Type> },
    SelfType,
    Infer(u32), // checker-internal; parser never emits
}
// Display: Box<int>, Self, _
pub struct TypeParamDecl { pub name: String, pub name_span: Span, pub bounds: Vec<TypeParamBound>, pub span: Span }
pub struct TypeParamBound { pub name: String, pub span: Span }
pub struct InterfaceDecl { pub name: String, pub name_span: Span, pub methods: Vec<InterfaceMethod>, pub span: Span }
pub struct InterfaceMethod { pub name: String, pub name_span: Span, pub params: Vec<Param>, pub ret: Type, pub ret_span: Span, pub span: Span }
pub struct Program { pub types: Vec<TypeDecl>, pub functions: Vec<Function>, pub interfaces: Vec<InterfaceDecl> }
// StructDecl/EnumDecl/Function gain pub type_params: Vec<TypeParamDecl>.
```
- `prelude.rs`: `pub const SOURCE: &str` containing the standard interfaces and `Option<T>`/`Result<T, E>` declarations from Global Constraints, plus `pub fn program() -> Program` that lexes/parses `SOURCE` (panics only on internal prelude bugs, tested). Prelude is not merged into `parse_source` yet.
- Parser:
  - Top level accepts `interface Name { Ret name(params...); ... }`; method params use existing convention syntax and trailing commas; missing `;`/body braces report the existing `expected ';', found ...` style.
  - Struct/enum/function parse optional generic parameter list after their names: `<Ident[: Bound (+ Bound)*], ...>`; trailing comma allowed; missing identifier after `<`, `:` or `+` reports `expected type parameter name`/`expected interface name`.
  - `parse_type` parses `Ident` as `SelfType` when text is `Self`; after `Ident` if `<` parse comma-separated type arguments (recursively) until `>`, supporting nested `>>`; empty argument list is a parse error expecting type.
  - Local declaration disambiguation: `Ident` followed by `<` is treated as a local declaration only when tentative parse of a type reference is followed by `Ident` and `=`; otherwise it remains an ordinary expression/comparison. Keep existing `Ident Ident` declaration behavior and expression comparisons unchanged.
  - Existing `QualifiedCall`/`Field`/`StructLiteral` parsing unchanged (no expression type arguments).
- Placeholder checker/interp match arms for `Program.interfaces`, `type_params`, `Type::Generic`, `Type::SelfType`, `Type::Infer` compile; checker treats new generic AST as before/ignores until Task 2, and `const_eval` returns `constant expression expected` for non-literal types.

- [ ] **Step 1: Write failing lexer/parser tests.**
  - Lexer: `kinds("interface")` equals `[KwInterface, Eof]`.
  - Parser generic declarations: `struct Box<T> { T value; }`, `enum Option<T> { Some(T value), None }`, `struct Pair<A, B> { A first; B second; }`, `T max<T: Ordered + Copyable>(T a, T b) { return a; }` -> names/arity/bounds (`Ordered`, `Copyable`) preserved; trailing commas accepted.
  - Type args: `Box<Box<int>> b;` inside a function (`struct Box<T> { T value; } ... int f() { Box<Box<int>> b = Box { value = Box { value = 1 } }; ... }` or parser-only type in declaration) parses nested `Generic { name: "Box", args: [Generic { name: "Box", args: [Int] }] }`; comparison `bool c = a < b;` still parses `Binary(Lt)` and `Box<int> b = ...;` is a local declaration.
  - Interfaces: `interface Ordered { bool less(Self a, Self b); }` yields one interface/method with params `SelfType`; `interface P { void show(Self s); }` return `Void`; missing `;`/method body errors; `Self` outside interface still parses as `SelfType` (checker diagnoses later).
  - Prelude parse test: `prelude::program()` contains interfaces `Equatable`, `Ordered`, `Add`, `Sub`, `Mul`, `Div`, `Rem`, enums `Option` with `Some`/`None`, `Result` with `Ok`/`Error`.
  - Unknown/malformed generic syntax cases produce parser diagnostics without panic.

- [ ] **Step 2: Run `cargo test -p luch lexer parser`; expect failure (missing tokens/AST/parser support).**

- [ ] **Step 3: Implement lexer/AST/parser/prelude changes and compile match-site updates.** Keep all existing M0–M2 parser output/behavior identical.

- [ ] **Step 4: Run `cargo test -p luch`; expect all existing + new Task 1 tests pass.**

- [ ] **Step 5: Commit.** `git add -A && git commit -m "parse M3 generics, interfaces, Self, and prelude declarations"`

---

### Task 2: Checker generic type system, interfaces, prelude merge, and ownership through type parameters

**Files:**
- Modify: `crates/luch/src/check.rs`, `crates/luch/src/lib.rs`
- Test: unit tests in `check.rs`

**Interfaces:**
- Prelude merge in `lib.rs`: `check_source`/`run_source` parse user source, prepend `prelude::program()` declarations (`types`, `functions`, `interfaces`), and pass the merged program to `check`/`interp`; `parse_source` stays user-only.
- Checker environments:
```rust
struct TypeParamInfo { bounds: Vec<String> } // ordered, Copyable included
struct TypeEnv { params: HashMap<String, TypeParamInfo> } // active generic decl/function scope
struct StructInfo { name_span: Span, type_params: Vec<TypeParamDecl>, fields: Vec<FieldDecl> }
struct EnumInfo { name_span: Span, type_params: Vec<TypeParamDecl>, variants: Vec<VariantDecl> }
struct InterfaceInfo { name_span: Span, methods: Vec<InterfaceMethod> }
// Checker fields: interfaces: HashMap<String, InterfaceInfo>, type_env: TypeEnv
```
- Helpers: `subst_type(&Type, &HashMap<String, Type>) -> Type` (replaces `Named` type params recursively, preserves `SelfType`), `subst_self(&Type, &Type) -> Type`, `type_contains_param`, `validate_type_ref(ty, span, allow_void, allow_self, allow_inferred_generic)` with arity/unknown/`Self`/void checks and generic bound checks; `is_copyable(ty)` under active `type_env` (generic instantiations substitute field types; type param copyable iff `Copyable` bound; drop taint; cycle guard).
- Registration/validation order: register structs/enums and interfaces first (keeping duplicate diagnostics; prelude entries first so user redeclarations report at user spans); validate type parameter lists (duplicates, known bounds, duplicate bounds, `Copyable` reserved interface rule); validate structs/enums with their type params active (fields, defaults, nested generic args); validate interface methods (`Self` allowed, duplicate methods/params, unknown types, void rules); check type cycles by declared base names ignoring type args; validate `drop` unchanged except reject generic `drop` declarations/generic target types with the pinned diagnostics; register/check functions (generic functions push their bounds into `type_env` and are checked once; generic drop rejected).
- Generic type references/construction/patterns:
  - Struct/enum lookup by base name with arity/type-arg validation; field/variant payload types substitute declaration params; `resolve_field_path`, struct literals, enum constructions, pattern typing/exhaustiveness/`take` bindings use substituted types.
  - `Box<int> b = Box { value = 1 };` works; local `Box b = { value = 1 };` uses fresh `Infer` args inferred from initializer fields then resolves to `Box<int>`; unresolved reports `cannot infer type parameter 'T' for type 'Box'`. Qualified generic variant `Option.Some(3)` infers from payload; `Option.None`/bare variants require expected type or report pinned inference diagnostic; `Option<int> n = None;` and `Option<int> x = Some(3);` work; `Result<T,E>` variants handle arity/inference on both parameters.
  - Exhaustiveness uses enum base name variants for generic enums (including prelude `Option`/`Result`); patterns with `take`/non-`take` bindings respect substituted payload copyability.
- Ownership through type parameters: `consume_owned`/`move_place`/pattern binding use `is_copyable` under active env; copying places involving unbound type params reports `cannot copy value of type '<ty>' without 'Copyable' constraint`; moves/takes/returns of owned `T` need no `Copyable`; generic `Box<T>` copyability iff `T: Copyable`; dropping owned `T`/generic composites needs no special check.
- Generic type cycle rejection covers `struct Loop<T> { Loop<T> inner; }` and mutual/parameterized cycles (`struct A<T> { B<Box<T>> b; } struct B<T> { A<T> a; }`) with `type 'Name' has infinite size`.

- [ ] **Step 1: Write failing checker tests.**
  - Declarations/prelude: generic struct/enum/function declarations validate; `struct Box<T> { T value; } struct Box<U> {}` duplicate type existing; duplicate type params -> `duplicate type parameter 'T'`; unknown bound -> `unknown interface 'Nope'`; duplicate bound -> `duplicate constraint 'Ordered' on type parameter 'T'`; `struct S<T> { T x; } S<int> s = S { x = 1 };` ok; `S<int, bool>` -> `type 'S' expects 1 type argument, got 2`; `Point<int>` -> `type 'Point' takes no type arguments`; `T<int>` -> `type parameter 'T' cannot take type arguments`; `Option<int> x = None;` and `Result<int, string> r = Ok(1);` ok; user `struct Option {}` -> `duplicate type 'Option'`; user `interface Ordered {}` -> `duplicate interface 'Ordered'`; user `interface Copyable {}` -> `interface 'Copyable' is a built-in marker and cannot be declared`.
  - Interfaces validation: `interface I { bool less(Self a, Self b); }` with implementing `bool less(Point a, Point b)` typechecks; duplicate method -> `duplicate method 'm' in interface 'I'`; duplicate param existing; unknown return/param type -> `unknown type`; `void` param -> `type 'void' is only allowed as a return type`; `Self` in struct/function type -> `'Self' is only allowed inside an interface`; `Self` nested in `Option<Self>` interface signature allowed (checked later when used).
  - Generic copy/move/drop through params:
    - `struct Box<T> { T value; } struct P { int x; } int f() { Box<int> b = Box { value = 1 }; Box<int> c = b; return c.value + b.value; }` ok; `struct F { int x; } void drop(inout F f) {}` then `Box<F> b = Box { value = F { 1 } };` moving/dropping ok; copying `Box<F>` from read-only/mutable source where Copyable needed: `void take_box(take Box<F> b) {} int f(Box<F> b) { Box<F> c = b; return 0; }` -> `cannot copy value of type 'Box<F>' without 'Copyable' constraint` (or pinned message with exact type); `Box<F>` field type move works.
    - `T id<T: Copyable>(T a) { return a; }` ok; `T bad<T>(T a) { return a; }` -> copy diagnostic; `T ok<T>(take T a) { return a; }` ok; `void consume<T>(take T x) {} int f() { T? }` generic move/take/inout calls ok; `T pass<T>(inout T x) { return x; }` -> copy diagnostic unless `Copyable`; moving out of read-only `T` vs mutable local distinction.
    - `enum Maybe<T> { Just(T value), Nothing }` copyability/moves/take patterns: `Maybe<int>` copyable; `Maybe<F>` move-only; generic function `int f<T>(Maybe<T> x) { switch x { case Just(take v): ... } }` ok and marks x moved per M2; non-take binding of unconstrained T is read-only (`cannot assign to read-only binding`), with `T: Copyable` is mutable copy.
  - Generic infinite cycles: direct `struct Loop<T> { Loop<T> inner; }` -> `type 'Loop' has infinite size`; mutual parameterized `A`/`B` -> exact diagnostic for cycle members; non-cyclic `Box<Box<int>>` ok.
  - Generic drop declarations: `void drop<T>(inout Box<T> b) {}` -> `drop cannot be generic`; `void drop(inout Box<T> b) {}` with unknown T -> `unknown type 'T'`/rejected; ensure existing M2 drop tests unchanged.
  - Multi-line/CRLF/UTF-8 exact-span tests for a generic arity/constraint/copy diagnostic.

- [ ] **Step 2: Run `cargo test -p luch check`; expect failure.**

- [ ] **Step 3: Implement type environment, generic declaration/interface validation, prelude merge, substitution, generic construction/patterns/exhaustiveness, copyability/moves/drop through params, cycles, and pinned diagnostics.** Keep existing M0–M2 checker behavior/messages intact.

- [ ] **Step 4: Run `cargo test -p luch`; expect all existing + new Task 2 tests pass.**

- [ ] **Step 5: Commit.** `git add -A && git commit -m "check M3 generic types, interfaces, prelude, and ownership through type params"`

---

### Task 3: Checker generic calls/inference, structural witnesses, constraints, and operator resolution

**Files:**
- Modify: `crates/luch/src/check.rs`
- Test: unit tests in `check.rs`

**Interfaces:**
- `FnSig` gains generic parameter declarations/bounds (`type_params: Vec<TypeParamDecl>`) while retaining substituted param/ret AST types; active `type_env` threaded into call checking.
- Checker helpers:
  - `check_expr`/`consume_owned` inference path using `Type::Infer`: instantiate generic function params fresh, check args left-to-right (concrete expected if resolved; otherwise check expression to actual type and unify template/actual), unify instantiated return type with caller expected type, resolve all infer vars; report unresolved `cannot infer type parameter 'T' in call to 'f'` in declaration type-param order; validate argument count/type errors with resolved types.
  - `type_satisfies_interface(ty, interface, span) -> Result<(), DiagKind>` and `type_satisfies_copyable(ty)` under `type_env`: type parameter bounds; built-in primitive table (`int` Equatable/Ordered/arithmetic, `bool`/`string` Equatable); structural lookup of unique top-level function by method name after `Self` substitution, including generic candidate inference/unification and nested constraint validation; wrong-signature vs no-function distinction; caches optional.
  - `resolve_interface_method_for_type_param(param, method_name)` for plain and dot calls inside generic bodies: search bound interfaces for method; apply `Self -> Named(param)`, substitute method signature, run normal call argument convention/alias/move checks against those params, return ret; prioritize this over concrete user functions when the receiver/first arg has type parameter type. Multiple bound methods with same name must match identical signatures, else diagnostic.
  - Operator checker: primitives keep existing M0/M1 branches; non-primitive non-mixed same types (including type params) map operators to `Equatable`/`Ordered`/arithmetic interfaces per Global Constraints; constrained type param missing bound -> `operator '<op>' on T requires 'T: <Interface>'`; concrete missing/wrong impl -> pinned `cannot apply` messages; arithmetic result type is operand type (`Self`). Logical `&&`/`||` and unary ops unchanged.
  - Generic type reference bounds validation: `S<Point>` checks `Point` satisfies each bound of `S`'s type params (same pinned diagnostics); generic function instantiation checks bounds for each inferred concrete/type-param type arg.
- Calls to generic functions inside generic bodies use outer `type_env` when unifying actual type parameters and checking Copyable/interface bounds; generic body is checked once, not per instantiation.

- [ ] **Step 1: Write failing checker tests.**
  - Call/constructor inference: `T max<T: Ordered + Copyable>(T a, T b) { if a < b { return b; } return a; } struct Point { int x; int y; } bool less(Point a, Point b) { if a.x != b.x { return a.x < b.x; } return a.y < b.y; } int f() { print_int(max(3, 7)); Point p = { 1, 2 }; Point q = { 1, 3 }; Point m = max(p, q); int x = max(3, 7); return m.x + x; }` ok (Point auto Equatable? `!=` on Point requires equal; define `bool equal(Point a, Point b)` or use `<` only; avoid requiring Equatable in this test by using arithmetic fields but `a.x != b.x` is int). `Box<int> b = Box { value = 1 };` ok; `Box b = { value = 1 };` ok; `Box b = Box { value = 1 };` ok; nested `Box<Box<int>> b = Box { value = Box { value = 1 } };` ok; `Option<int> x = Some(3); Option<int> n = None; Option<int> y = Option.Some(4);` ok; `Result<int, string> r = Ok(1); Result<int, string> e = Error("e");` ok; `int f() { int x = id(3); return x; }` with `T id<T>(take T x) { return x; }` expected-result inference ok; explicit `max<int>(3,7)` not supported -> parse/semantic diagnostic (document expected error).
  - Inference errors: `T make<T>() { return ... }` cannot have body returning T without value? Use `T zero<T>()` impossible; define `void need<T>() {}` then `need();`? Type params unused; better `T make<T>(int x) { ... }` can't produce T; use `int f() { Box b = { value = unknown }; }` no; simplest underdetermined generic `void f<T: Copyable>() {}` called `f();` -> `cannot infer type parameter 'T' in call to 'f'`; `struct Box<T> { T value; } int g() { Box b = { }; }` missing field error before inference; use `Option.None` no expected -> `cannot infer type parameter 'T' for type 'Option'`; `max(1, true)` -> argument/type mismatch; `Box<int> b = Box { value = true };` -> field error; `type 'Box' expects 1 type argument, got 0` in parameter/return type; `struct Sorted<T: Ordered> {} Sorted<Point> s;` where Point lacks less -> satisfies diagnostic; `Sorted<int>` ok.
  - Constraints/witnesses: `struct Point { int x; int y; } bool less(Point a, Point b) { return a.x < b.x; } T max<T: Ordered>(take T a, take T b) { if a < b { return b; } return a; } int f() { Point p = {1,0}; Point q = {2,0}; Point m = max(p, q); return m.x; }` ok (also tests auto structural Ordered). `bool eq(Point a, Point b) ...` Equatable; missing less `max(p, q)` -> `type 'Point' does not satisfy interface 'Ordered': no matching function 'less'`; wrong signature `int less(Point a, Point b)` -> `function 'less' has the wrong signature`; multiple constraints `T both<T: Ordered + Copyable>(T a, T b) { return a; }` called with Point/int ok, File -> Copyable constraint diagnostic; constrained method call `T min<T: Ordered>(T a, T b) { if a.less(b) { return a; } return b; }` and plain `less(a,b)` ok, dot-call on T works; unconstrained `void bad<T>(T a, T b) { if a < b { } }` -> `operator '<' on T requires 'T: Ordered'`; `bad2<T>` with `==` -> Equatable; `+` -> Add; generic body with unsupported operation errors even if never called; generic witness `struct Box<T> { T value; } bool less<T: Ordered>(Box<T> a, Box<T> b) { return a.value < b.value; } int f() { Box<int> a = Box { value = 1 }; Box<int> b = Box { value = 2 }; Box<int> m = max(a, b); return m.value; }` ok.
  - Operators concrete: Point with less/equal/add/etc enables `== != < <= > >= + - * / %` checker ok; `Point p; bool b = p == p;` with equal defined ok; without equal -> pinned `cannot apply '==' ...`; without less `<` -> pinned cannot apply; wrong signature less -> function wrong signature; primitives `int/bool/string` comparisons and int ordering/arithmetic unchanged; mixed `Point == int` -> existing cannot apply; `p <= q`/`p > q` accepted when less exists.
  - Generic function checked once: `T bad<T>(T a, T b) { return a + b; }` not called still errors Add bound; with `T: Add` ok; generic calls outer constrained T to inner constrained function: `T max2<T: Ordered + Copyable>(T a, T b) { return max(a, b); }` ok; outer T only Ordered calling inner requiring Copyable errors Copyable constraint.
  - Prelude usage: `Option<int> x = Some(3); int f() { switch x { case Some(v): return v; case None: return 0; } }` ok; non-exhaustive missing `None`/`Some` diagnostic; `Result<int, string> r = Ok(1); switch r { case Ok(v): ... case Error(e): ... }` ok; pattern binding types infer; prelude names duplicate diagnostics.
  - Multi-line/CRLF/UTF-8 exact spans for operator missing/call inference/constraint diagnostics.

- [ ] **Step 2: Run `cargo test -p luch check`; expect failure.**

- [ ] **Step 3: Implement generic call inference/unification, constraint/witness resolution, constrained interface method calls, operator resolution, and type-ref bounds.** Preserve existing M0–M2 diagnostics for primitives and concrete previous cases.

- [ ] **Step 4: Run `cargo test -p luch`; expect all existing + new Task 3 tests pass.**

- [ ] **Step 5: Commit.** `git add -A && git commit -m "check M3 generic calls, constraints, witness tables, and operators"`

---

### Task 4: Interpreter generic values, functions, prelude enums, and ownership/drops

**Files:**
- Modify: `crates/luch/src/interp.rs`
- Test: unit tests in `interp.rs`

**Interfaces:**
- Runtime values/types:
```rust
enum Value {
    // existing variants plus:
    Struct { type_name: String, type_args: Vec<Type>, fields: Vec<(String, Option<Value>)> },
    Enum { type_name: String, type_args: Vec<Type>, variant: String, payload: Vec<Option<Value>> },
    // Int/Bool/Str/Moved/Unit unchanged
}
struct Frame {
    type_args: HashMap<String, Type>,
    witnesses: HashMap<(Type, String), WitnessTable>,
}
// Interpreter gains frames: Vec<Frame>, structs/enums declarations with type_params; type_env = frames.last()
```
- Helpers: `resolve_type(&self, ty) -> Type` substitutes active frame type args; `runtime_type_of_value(&Value) -> Type`; `is_copyable(ty)` handles `Generic`/generic declarations with type-arg substitution + drop taint + cycle guard; `unify_runtime` / `infer_call_type_args` left-to-right from expected return type/argument runtime types using a local `Infer` substitution and `runtime_type_of_value`; runtime inference failures return runtime/internal diagnostics, never panic.
- `call_function` accepts explicit/new frame type args (or computes them for generic calls), builds `Frame`, resolves param/local types under frame, sets `current_ret` to substituted return type; pushes/pops frame in nested calls/drops; drops owned `take` params/body locals exactly as M2 but for concrete runtime values.
- Value construction/execution:
  - Generic struct literals/variants carry concrete `type_args`; explicit/bare/qualified construction uses expected type or left-to-right payload/field runtime inference (e.g. `Box<int>`, `Box b = { value = 1 }`, `Option.Some(3)`); `Option`/`Result` are ordinary enums via prelude map entries; qualified/bare variant fields substitute enum params; defaults work.
  - Field access/lvalue/pattern matching use concrete `type_args` substitution; generic enum patterns/exhaustiveness runtime matching, non-`take` copyability based on substituted payload type, `take` moves payloads and partial drops unchanged.
  - Generic function calls infer type args left-to-right (with expected return type from enclosing eval), pass concrete value/place arguments under M2 conventions, and execute once dynamically; nested generic calls substitute outer type args into inner actual types; recursive generic functions work with depth limit.
  - Generic copy/move/drop: `eval_owned_expr` copies iff resolved expected type concrete copyable; moves otherwise; `drop_value` recursively drops actual `Value` fields/payloads reverse order and invokes non-generic custom `drop` by actual type name; generic struct/enum with move-only/`T` fields drop exactly once, moved fields skipped; no leaks/double drops.
- Existing M0/M1/M2 values/functions remain unchanged without generics; `run_src` uses `run_source` prelude merge for new tests (or helper adds prelude).

- [ ] **Step 1: Write failing interpreter tests** (using existing `run_src` behavior/test helper; prelude-aware source for Option/Result):
  - Generic struct field/construction: `struct Box<T> { T value; } int main() { Box<int> b = Box { value = 7 }; Box b2 = { value = 8 }; Box<Box<int>> nested = Box { value = Box { value = 9 } }; print_int(b.value + b2.value + nested.value.value); return 0; }` -> `"24"`.
  - Generic functions/inference: `T max<T: Ordered + Copyable>(T a, T b) { if a < b { return b; } return a; } int main() { print_int(max(3, 7)); return 0; }` -> `"7"`; `struct P { int x; } bool less(P a, P b) { return a.x < b.x; } P maxp(P a, P b) ...` or generic max with `P` and Ordered (requires Copyable: struct P copyable) -> `"3"`; recursive generic `int sum<T: ...>` maybe simple `T first<T>(T a, T b) { return a; }`; nested generic `Box<Box<int>>`; `T id<T>(take T x) { return x; }` with move-only File and drop output.
  - Prelude Option/Result: `Option<int> x = Some(3); Option<int> n = None; Option<int> q = Option.Some(4); switch x { case Some(v): print_int(v); case None: println(); } if n is None { print_string("none"); } Result<int, string> r = Ok(5); Result<int, string> e = Error("bad"); switch e { case Ok(v): print_int(v); case Error(msg): print_string(msg); } return 0;` -> output; `Option<int>` qualified `Option.None` expected; `Result<int,string>` both variants; copyable Option<Point> copy isolation; Option<File> move-only drop once; `take` patterns `case Some(take f)` with custom drop output/drop order.
  - Generic take/move/drop through params: define `struct F { int id; } void drop(inout F f) { print_string("drop"); print_int(f.id); }` `T pass<T>(take T x) { return x; }`/`void consume<T>(take T x) {}`/`void keep<T: Copyable>(T x) {}`; `struct Box<T> { T value; }` containing F: `Box<F> b = Box { value = F { 1 } }; consume(b);` drops once after consume; `Box<int>` copies stay independent; generic function locals drop reverse order with concrete types; Option<F> switch drops remaining fields correctly.
  - Generic enum/pattern exhaustiveness runtime: `enum Either<A,B> { Left(A a), Right(B b) }` switch/`is`; nested `Option<Box<int>>`; qualified `Option.Some`.
  - Existing M0–M2 unit tests green (no regression).

- [ ] **Step 2: Run `cargo test -p luch interp`; expect failure.**

- [ ] **Step 3: Implement generic runtime frames/substitution/inference, type-arg-carrying values, prelude enum execution, generic construction/pattern/ownership/drop semantics; keep M2 tests unchanged.**

- [ ] **Step 4: Run `cargo test -p luch`; expect all existing + new Task 4 tests pass.**

- [ ] **Step 5: Commit.** `git add -A && git commit -m "interpret M3 generics, prelude enums, and ownership through type params"`

---

### Task 5: Interpreter structural interfaces, witness dispatch, interface methods, and overloaded operators

**Files:**
- Modify: `crates/luch/src/interp.rs`
- Test: unit tests in `interp.rs`

**Interfaces:**
- Witness model:
```rust
#[derive(Clone)]
struct WitnessTable { interface: String, methods: HashMap<String, WitnessTarget> }
#[derive(Clone)]
enum WitnessTarget {
    Builtin(WitnessBuiltin), // Equal, Less, Add, Sub, Mul, Div, Rem
    Function { name: String, type_args: HashMap<String, Type> },
}
```
  - At `call_function` for a generic function (and nested witness calls), build frame witnesses for each type parameter/concrete type arg and each bound interface: `resolve_witness_table(ty, interface)` returns built-ins for primitive satisfaction, or structural user function targets (including generic candidate type-arg inference/validation already accepted by checker; runtime uniformly selects by concrete type). Store keyed by `(ty, interface)` in `Frame.witnesses`.
  - Runtime resolution for interface method calls and operators: when the receiver/first arg type matches a witness entry for a method name, invoke its target (built-in op for primitives or user function with computed type args); otherwise fall back to existing direct user-function lookup/primitive behavior. Constrained calls inside generic bodies route through witnesses; concrete user calls/operators resolve the same unique top-level function.
  - Built-in interface operations: `equal` on int/bool/string, `less` on int, `add/sub/mul/div/rem` on int with checked overflow/div-zero runtime errors preserving M0 messages/spans. Primitive operators in non-generic code keep exact M0/M1 evaluation path/messages.
- Operator evaluation: for non-primitive user types, evaluate operands as read-only borrow places/temps (no unintended copy/move/drop; temporaries dropped by existing statement temp checkpoint), resolve target interface function/builtin, invoke with M2 call conventions, and apply derivations: `!=`/`<=`/`>=` negate `equal`/`less` with reversed args where specified. Arithmetic returns `Self` value. Works for concrete types and inside generic bodies via witnesses; checker-rejected programs never reach runtime.
- Interface method call execution (plain and dot-call): inside generic bodies dispatch to witness method (including primitive built-ins, e.g. `a.less(b)` on `T=int`), outside generic bodies call the matching top-level function with M2 conventions; method signatures/`Self` substitution already checked by Task 3. No dynamic dispatch/trait objects.
- Generic witness functions (`less<T: Ordered>(Box<T>...)`) execute through computed type args/witness frames; nested generic calls/operators in witnesses work.

- [ ] **Step 1: Write failing interpreter tests.**
  - Concrete user operators: `struct Point { int x; int y; } bool equal(Point a, Point b) { return a.x == b.x && a.y == b.y; } bool less(Point a, Point b) { if a.x != b.x { return a.x < b.x; } return a.y < b.y; } Point add(Point a, Point b) { return Point { a.x + b.x, a.y + b.y }; } Point sub(...), mul(...), div(...), rem(...)`; main prints `p == q`, `p != q`, `< <= > >=`, `(p + q).x` etc -> exact output; verify derived comparisons (`<=`, `>`, `>=`) and arithmetic `+ - * / %`, plus short-circuit/primitive operators unchanged.
  - Generic operators/constraints: `T max<T: Ordered + Copyable>(T a, T b) { if a < b { return b; } return a; }` with Point and int outputs; `T same<T: Equatable + Copyable>(T a, T b) { return a == b; }` maybe bool? define bool eq<T: Equatable>(T a,T b){return a == b;} called with Point, int, string; `T sum<T: Add + Copyable>(T a,T b){return a + b;}` with int/Point; `T max_take<T: Ordered>(take T a, take T b) { if a < b { return b; } return a; }` with move-only drop type ordered, output drops exactly once; unconstrained/generic body runtime through witness.
  - Interface method calls in generic bodies: custom `interface Printable { string to_string(Self self); }` with `string to_string(Point p) { ... }`; `string render<T: Printable>(T x) { return x.to_string(); }` and plain `to_string(x)`; constrained `bool check<T: Ordered>(T a, T b) { return a.less(b); }`; built-in `bool same<T: Equatable>(T a, T b) { return a.equal(b); }` called with int/bool/string/Point; `int plus<T: Add>(T a, T b) { return a.add(b); }` with int/Point; dynamic dispatch per instantiation with same generic function called with different types.
  - Generic witness function: `struct Box<T> { T value; } bool less<T: Ordered>(Box<T> a, Box<T> b) { return a.value < b.value; }` then `T max<T: Ordered + Copyable>` called on `Box<int>`/`Box<Point>`; verify witness type args/nested bounds work.
  - Runtime primitive interface behavior: constrained generic called with int/string/bool exercises builtin equality/ordering/arithmetic without user functions; div/rem zero inside generic `Add`? Actually division uses Div interface `div`; generic `T div<T: Div>(take T a, take T b){ return a / b; }` called int 5/0 -> runtime `division by zero` diagnostic, not panic.
  - Existing M0–M2 tests green.

- [ ] **Step 2: Run `cargo test -p luch interp`; expect failure.**

- [ ] **Step 3: Implement witness frame resolution, interface method dispatch, builtin interface ops, overloaded operator execution/derivations, and generic witness execution, preserving existing runtime paths.**

- [ ] **Step 4: Run `cargo test -p luch`; expect all existing + new Task 5 tests pass.**

- [ ] **Step 5: Commit.** `git add -A && git commit -m "interpret M3 interface witnesses and overloaded operators"`

---

### Task 6: Fixtures, CLI integration tests, README, and final verification

**Files:**
- Create: `crates/luch/tests/fixtures/{generics.luch, prelude.luch, generic_error.luch, constraint_error.luch, m3_utf8_error.luch}`
- Modify: `crates/luch/tests/cli.rs`, `README.md`

**Interfaces / exact fixture expectations:**
- `generics.luch`: generic struct/enum (`Box<T>`, `Either<A,B>` or `Option`/`Result`), generic `max<T: Ordered + Copyable>`, printing `drop` through `Box<F>`/`take T`, user `less`/`equal`/`add` operator overloads and constrained interface calls; `luch run` exits 0 with exact expected stdout and empty stderr (pin exact strings in CLI test).
- `prelude.luch`: `Option<int>` and `Result<int, string>` construction/inference (`Some`, `None`, `Ok`, `Error`, qualified `Option.Some`/`Option.None`), `switch`/`if is`/`take` pattern, copy/move/drop behavior; exact stdout/exit 0/empty stderr.
- `generic_error.luch`: underdetermined generic inference or missing constraint at known line/column; `luch check` exits 1, stdout empty, stderr starts `<fixture path>:<line>:<col>:` and contains pinned error message.
- `constraint_error.luch`: generic call with concrete type missing structural interface / operator missing implementation at exact line/column; `luch check` exits 1 with pinned diagnostic and span.
- `m3_utf8_error.luch`: CRLF + multi-byte UTF-8 earlier in file and a generic/interface/operator error on a later line; `luch check` exits 1 with exact `<path>:line:col: error: ...`.
- README: status Milestone 3; summary of M3 features (generics/inference, structural interfaces/constraints/`Copyable`, operators, prelude `Option`/`Result`, ownership/drop through type params, limits: no explicit call type args, no generic custom drop, static interfaces only/no dyn/trait objects); build/test/usage; updated deferred list; links to design, M0, M1, M2, M3 plans.

- [ ] **Step 1: Write failing CLI integration tests** in `tests/cli.rs` for the five fixtures, keeping all existing CLI tests unchanged; add fixture sources.
- [ ] **Step 2: Run `cargo test -p luch --test cli`; expect new tests fail.**
- [ ] **Step 3: Implement/verify fixtures and README; fix content differences.**
- [ ] **Step 4: Run full verification:** `cargo test` (all tests green), run `generics.luch` and `prelude.luch` and compare exact output/exit 0, `cargo fmt --check` (run `cargo fmt`, re-test if needed), check no existing tests changed semantically.
- [ ] **Step 5: Commit.** `git add -A && git commit -m "add M3 fixtures, CLI tests, and README update"`

---

## Plan Self-Review

- Spec coverage: parser/AST/prelude source (Task 1); checker generic type system/interfaces/prelude merge/ownership through type params/cycles (Task 2); checker generic call inference/constraints/witness validation/operators (Task 3); interpreter generics/Prelude Option-Result/ownership-drops (Task 4); interpreter witnesses/interface calls/overloaded operators (Task 5); fixtures/CLI/UTF-8/README/final verification (Task 6).
- Type/interface consistency: `Type::Generic`/`SelfType`/`Infer`, `TypeParamDecl`, `InterfaceDecl`/`InterfaceMethod`, `Program.interfaces`, `TypeEnv`, `FnSig.type_params`, `Frame`, `WitnessTable`/`WitnessTarget`, `Value::Struct/Enum.type_args`, and pinned diagnostics are used consistently across tasks.
- Review Focus items each map to explicit tests in owning tasks; out-of-scope features are listed in Global Constraints and reflected in README in Task 6.
