# Luch Milestone 1 Composite Types and Pattern Matching Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Extend the M0 Luch walking skeleton with named struct/enum types, composite literals and field access, copy semantics, `switch`, and `if ... is ...` pattern matching, with exact spans and thorough tests.

**Architecture:** Keep the straight pipeline `span`/`diag` → `lexer` → `ast` → `parser` → `check` (+ `const_eval`) → `interp` in the existing `crates/luch` crate. Named types are resolved by a two-pass checker (register declarations, then validate/check bodies); the interpreter threads an expected type for bare struct literals/variants and stores each binding's type. No ownership checker, typed IR, or native backend yet.

**Tech Stack:** Rust edition 2021, standard library only, no external crates; `cargo test` and `cargo fmt --check`.

**Spec:** `docs/milestones/m1-scope.md` (M1 scope) and `docs/design.md` (language design).

## Global Constraints

- Rust edition 2021; no external crates; `cargo test` green after every task; commit after every task.
- Existing 44 tests stay green; `cargo fmt --check` clean at the end.
- All source files UTF-8. `Span` uses byte offsets; diagnostics print `path:line:col: error: message` (1-based line/column, column counts Unicode scalar values). CRLF and multi-byte UTF-8 positions stay exact.
- M1 scope is exactly `docs/milestones/m1-scope.md`: structs with primitive-literal constant defaults, payload/zero-payload enums, forward type references within the file, duplicate type/field/variant errors, infinite-size cycle rejection, positional/named/explicit/bare struct literals, field read/write, qualified and expected-type bare enum construction, copy semantics for all M1 values, `switch` statement with patterns/exhaustiveness, `if expr is Pattern`, exact diagnostics, fixtures, CLI tests, README update.
- Explicitly out of scope for M1: generics, structural interfaces, operator overloading, `Option`/`Result`, ownership (`inout`/`take`, moves, borrows, views, `drop`, move-only types, COW, `take` bindings), dot-call/UFCS methods, closures, `for`, `try`/`catch`/`fail`, floats/`char`/numeric conversions, modules/imports/`export`, comptime/FFI/threads, native backend. Equality/ordering stay primitive-only (`int`, `bool`, `string`).
- Existing CLI (`luch check`/`luch run`), `main`, and temporary builtins (`print_int`, `print_string`, `print_bool`, `println`) are unchanged.
- Type namespace is separate from function namespace. Rule for dotted expressions: if the base identifier is a declared type name, `Type.member` / `Type.Variant(...)` is a type-qualified variant path; otherwise `value.field` is field access.
- Expected-type bare variant resolution takes precedence over variables/functions/builtins while the expected type is that enum and the variant exists; when the expected type is absent or not that enum, a bare identifier/call resolves as variable/function as in M0.
- Constant defaults are literal/unary/binary expressions over primitive literals (no identifiers/calls/field access); evaluated/validated by a shared `const_eval` helper with checked integer arithmetic. `const` composite locals are allowed (all M1 values copy); field assignment still requires a mutable local.
- Pattern bindings are copied, mutable locals scoped to their matched case/block (same scope as the matched block's declarations); they shadow outer locals and duplicate names within a pattern or block are errors. Comma-separated alternatives must be payload-less: no bindings allowed in any comma list.
- Checker diagnostic wordings fixed by this plan:
  - declarations: `duplicate type 'A'`, `duplicate field 'x'`, `duplicate variant 'V'`, `unknown type 'X'`, `type 'X' has infinite size`, `default for field 'x' has type bool, expected int`; const evaluator returns `constant expression expected`, `division by zero in constant expression`, `remainder by zero in constant expression`, `integer overflow in constant expression`, and existing operator wording for bad operand types.
  - struct literals: `type 'S' is not a struct`, `struct literal needs an expected struct type`, `struct 'P' has no field 'z'`, `duplicate field 'x' in struct literal`, `missing field 'y' in struct 'P'`, `too many fields for struct 'P': expected 2, got 3`, `field 'x' of struct 'P' expects int, found bool`.
  - fields/enums: `cannot access field 'x' on int`, `cannot access field 'x' on type 'Point'`, `type 'P' is not an enum`, `enum 'Shape' has no variant 'Nope'`, `variant 'Circle' expects 1 argument, got 0` (plural `arguments` unless 1), `argument 1 of variant 'Circle' expects int, found bool`, `cannot apply '==' to Point and Point`.
  - patterns/switch: `variant 'Circle' expects 1 binding, got 0` (plural `bindings` unless 1), `variant 'Circle' of enum 'Other' cannot match enum 'Shape'`, `variant pattern cannot match int`, `literal pattern of type int cannot match enum 'Shape'`, `pattern of type bool cannot match int`, `unknown constant 'K'`, `pattern 'k' must refer to a const variable`, `duplicate binding 'x'`, `bindings are not allowed in comma-separated patterns`, `non-exhaustive switch: missing variant 'B'`, `switch on int must have a default case`, `duplicate default case`, `cannot switch on void`.
- Definite return: existing `if`/`block`/`while` rules unchanged; `switch` returns definitely iff it has `default` or is exhaustive on an enum and every arm body definitely returns. `if ... is ...` uses the normal `if` definite-return rule.

## Review Focus

Failure modes the spec implies even when no feature names them; each gets a test in the task that owns the code:

1. **Copy isolation across every copy boundary:** assigning, passing, returning, literal construction, nested struct fields, and pattern payload bindings must deep-copy composites; mutating a copy never affects the original (Tasks 4, 5).
2. **Forward references and cycle rejection:** mutually recursive structs/enums and direct recursion through fields/payloads must be rejected with `type 'X' has infinite size`; forward references and same-file declaration order must work (Task 3).
3. **Expected-type holes and type/value disambiguation:** bare struct literals and bare variants must work in initializer, assignment, argument, return, struct-field, variant-payload, and nested positions; `Type.Variant` must not be confused with `value.field`; bare variants win over same-named variables only under a matching expected enum type (Tasks 2, 3, 4, 5).
4. **Pattern edge cases:** comma alternatives with bindings are rejected, non-enum switches without `default` are rejected, duplicate `default` is rejected, pattern literals/constants must match scrutinee types, binding scope ends at the block/arm and duplicate bindings/locals are rejected (Tasks 3, 4).
5. **Diagnostic spans for new syntax:** multi-line/CRLF/UTF-8 errors on new constructs (duplicate field, unknown field, non-exhaustive switch, default errors, pattern errors) report exact `path:line:col` and never panic (Tasks 2, 3, 5).

---

### Task 1: Lexer, AST, and parser for named types and composite values

**Files:**
- Modify: `crates/luch/src/lexer.rs`, `crates/luch/src/ast.rs`, `crates/luch/src/parser.rs`
- Modify mechanical compile sites in `crates/luch/src/builtins.rs`, `crates/luch/src/check.rs`, `crates/luch/src/interp.rs`
- Test: unit tests in `lexer.rs` and `parser.rs`

**Interfaces:**
- Lexer: add `TokenKind::{Dot, Colon, KwStruct, KwEnum, KwSwitch, KwCase, KwDefault, KwIs}`; lex `.` and `:`; keywords `struct`, `enum`, `switch`, `case`, `default`, `is`; add descriptions for errors.
- `ast.rs`:
```rust
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Type { Int, Bool, String, Void, Named(String) }
impl std::fmt::Display for Type { /* prints int/bool/string/void/name */ }

pub struct Program { pub types: Vec<TypeDecl>, pub functions: Vec<Function> }
pub enum TypeDecl { Struct(StructDecl), Enum(EnumDecl) }
pub struct StructDecl { pub name: String, pub name_span: Span, pub fields: Vec<FieldDecl>, pub span: Span }
pub struct EnumDecl { pub name: String, pub name_span: Span, pub variants: Vec<VariantDecl>, pub span: Span }
pub struct FieldDecl { pub ty: Type, pub ty_span: Span, pub name: String, pub name_span: Span, pub default: Option<Expr>, pub span: Span }
pub struct VariantDecl { pub name: String, pub name_span: Span, pub fields: Vec<FieldDecl>, pub span: Span }

// Function gains `ret_span: Span`; Param gains `ty_span: Span, name_span: Span`.
// Stmt::Let gains `ty_span: Span, name_span: Span`.
pub struct LValue { pub root: String, pub root_span: Span, pub fields: Vec<FieldStep>, pub span: Span }
pub struct FieldStep { pub name: String, pub span: Span }
// Stmt::Assign { target: LValue, value: Expr, span: Span }

pub enum IfCond { Expr(Expr), Is { expr: Expr, pattern: Pattern, span: Span } }
pub struct IfStmt { pub cond: IfCond, pub then_block: Block, pub else_branch: Option<ElseBranch>, pub span: Span }
pub struct SwitchArm { pub patterns: Vec<Pattern>, pub is_default: bool, pub body: Vec<Stmt>, pub span: Span }
// Stmt::Switch { scrutinee: Expr, arms: Vec<SwitchArm>, span: Span }
pub struct Pattern { pub kind: PatternKind, pub span: Span }
pub enum PatternKind {
    Variant { enum_name: Option<(String, Span)>, variant: String, variant_span: Span, bindings: Vec<PatternBinding> },
    Literal(Literal),
    Name(String),
}
pub struct PatternBinding { pub name: String, pub span: Span }
pub enum Literal { Int(i64), Bool(bool), Str(String) }

// Expr gains:
Expr::Field { object: Box<Expr>, field: String, field_span: Span, span: Span }
Expr::QualifiedCall { type_name: String, type_name_span: Span, variant: String, variant_span: Span, args: Vec<Expr>, span: Span }
Expr::StructLiteral { type_name: Option<(String, Span)>, fields: StructLiteralFields, span: Span }
pub enum StructLiteralFields { Positional(Vec<Expr>), Named(Vec<NamedField>) }
pub struct NamedField { pub name: String, pub name_span: Span, pub value: Expr }
```
- Parser grammar for this task:
  - Top level: `struct Name { Type field [= expr]; ... }`, `enum Name { Variant[(Type field, ...)] [, ...] }`, or existing function. Trailing commas allowed in enum variant/payload lists and struct literal lists; struct fields end with `;`.
  - `parse_type` accepts primitives and `Ident` (`Type::Named`) and returns exact type span; local declarations start with primitive type or `Ident Ident`; top-level unknown still errors `expected function definition`.
  - Expressions add postfix `.field` chains, `Ident . Ident ( args )` as `QualifiedCall`, explicit `Ident { ... }`, bare `{ ... }` struct literals, existing calls/identifiers/parentheses. Struct literals parse positional or named (`name = expr`) forms, trailing comma allowed, mixing rejected with `cannot mix positional and named fields`; empty `{}` is positional empty.
  - Statements add field-assignment lvalues `root(.field)* = expr;`; `Stmt::Assign` uses `LValue`.
  - Placeholder match arms in `check.rs`/`interp.rs` for new AST forms may return a diagnostic/internal error for this task except existing M0 forms, which keep identical behavior. Update M0 code for `Type` no longer being `Copy`.

- [ ] **Step 1: Write failing lexer/parser tests.** In `lexer.rs`: `kinds("struct enum switch case default is . :")` equals the corresponding tokens plus `Eof`. In `parser.rs`:
  - `parse_src("struct Point { int x; int y = 0; } enum Shape { Circle(int r), Rect(int w, int h,), Empty }").unwrap()` yields `types` in order; Point fields `x` (no default) and `y` (default `Some(Expr::Int(0, _))`); Shape variants `Circle` (1 named field), `Rect` (2), `Empty` (0).
  - Forward reference parses: `struct Outer { Inner inner; } struct Inner { int v; }`.
  - Struct literal forms: `Point p = { 3, 4 };` -> `StructLiteral { type_name: None, fields: Positional(len 2) }`; `Point q = { y = 4, x = 3, };` -> `Named` names `["y", "x"]`; `Point r = Point { 3, 4 };` -> `type_name: Some(("Point", _))`; `return { 1, 2 };` inside a function parses bare literal.
  - Mixing errors: `Point p = { 1, y = 2 };` and `Point p = { y = 2, 1 };` both return `cannot mix positional and named fields`.
  - Field access/chains and qualified variant calls: `int f(Point a) { return a.x + a.b.c; }` parses nested `Expr::Field`; `Shape s = Shape.Circle(2);` parses `QualifiedCall` with type `"Shape"`, variant `"Circle"`, 1 arg; `Shape.Empty` parses `Field { object: Ident("Shape"), field: "Empty" }`; `Circle(2)` stays `Expr::Call`; `Empty` stays `Expr::Ident`.
  - Field assignment: `void f(Point p) { p.x = 5; }` -> `Stmt::Assign { target: LValue { root: "p", fields: ["x"] } }`; `a.b.c = 1;` -> fields `["b", "c"]`.

- [ ] **Step 2: Run `cargo test -p luch lexer parser`; expect failure (tokens/grammar missing).**

- [ ] **Step 3: Implement lexer/AST/parser changes and adapt compile sites** per the interfaces above. Keep existing M0 parse results identical (including error span for `if true {` in the existing test).

- [ ] **Step 4: Run `cargo test -p luch`; expect all existing + new Task 1 tests pass.**

- [ ] **Step 5: Commit.** `git add -A && git commit -m "add M1 lexer, AST, and parser for named composite types"`

---

### Task 2: Parser for `switch`/`case`/`default` and `if ... is ...` patterns

**Files:**
- Modify: `crates/luch/src/parser.rs`
- Test: unit tests in `parser.rs`

**Interfaces:**
- `parse_switch`: `switch expr { (case pattern (, pattern)* : stmt* | default : stmt*)* }`; arm body runs until next `case`/`default`/`}`; missing closing brace errors at `Eof`; unexpected item before `case`/`default` errors `expected 'case' or 'default'`. `default` arm has `is_default: true`, empty `patterns`.
- `parse_pattern`: literals `int`, `-int`, `true`/`false`, string; `Ident` -> `PatternKind::Name`; `Ident(` bindings `)` -> `PatternKind::Variant { enum_name: None, ... }`; `Ident . Ident` optional `(bindings)` -> `PatternKind::Variant { enum_name: Some(...), ... }`. Bindings are identifiers separated by commas with optional trailing comma; nested patterns are rejected at the first non-identifier token. No comma alternatives inside a single pattern; switch loop parses comma-separated pattern lists.
- `parse_if`: after `if`, `(` keeps existing parenthesized boolean condition; otherwise parse an expression and require `is` followed by a single pattern then block, producing `IfCond::Is`. If the unparenthesized form has no `is` (e.g. `if true {`), return the existing-style error at the start of the condition containing `expected '('` (preserves the M0 test). Else/else-if chains work for both forms.

- [ ] **Step 1: Write failing parser tests.** Add helper `fn first_stmt(src: &str) -> Stmt`:
  - `switch`: `int f(int x) { switch x { case 0, 1, -1: print_int(x); case 2: return 0; default: println(); } return 0; }` -> `Stmt::Switch` with 3 arms; first arm 3 patterns (`Int(0), Int(1), Int(-1)`) and 1 body stmt; second arm 1 pattern; third `is_default` with 1 stmt.
  - Enum patterns: `int f(Shape s) { switch s { case Circle(r): return r; case Rect(w, h): return w; case Empty: return 0; case Shape.Empty: return 0; } return 0; }` -> first `Variant(enum_name None, variant Circle, bindings [r])`, second bindings `[w,h]`, third `Name("Empty")`, fourth `Variant(enum_name Some("Shape"), variant "Empty", bindings [])`.
  - `if ... is ...`: `int f(int x) { if x is 5 { return 1; } else if x is 6 { return 2; } else { return 3; } }` -> outer `IfCond::Is` with `Literal::Int(5)`, `ElseIf` inner with `Literal::Int(6)`, `Else`. Also `if s is Circle(r) { print_int(r); }` parses with binding.
  - Pattern errors: `int f(int x) { switch x { case 1: return 0; case: return 1; } return 0; }` errors at `:` expected pattern; `case Circle(1):` errors expecting binding name; `if x is 0, 1 { return 0; }` errors at `,`; `switch x { case 0 return 0; }` errors `expected ':'`; missing `}` errors at Eof.
  - Existing M0 `if true { ... }` test still passes unchanged.

- [ ] **Step 2: Run `cargo test -p luch parser`; expect failure (new forms unimplemented).**

- [ ] **Step 3: Implement `parse_switch`, `parse_pattern`, and `if ... is ...` parsing.**

- [ ] **Step 4: Run `cargo test -p luch`; expect all tests pass.**

- [ ] **Step 5: Commit.** `git add -A && git commit -m "parse M1 switch patterns and if-is bindings"`

---

### Task 3: Constant evaluator and type checker for named types and patterns

**Files:**
- Create: `crates/luch/src/const_eval.rs`
- Modify: `crates/luch/src/check.rs`, `crates/luch/src/lib.rs` (`pub mod const_eval;`)
- Test: unit tests in `check.rs` and `const_eval.rs`

**Interfaces:**
- `const_eval.rs`:
```rust
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConstValue { Int(i64), Bool(bool), Str(String) }
pub fn eval(expr: &Expr) -> Result<ConstValue, String>;
```
  Only `Int`/`Bool`/`Str`/`Unary`/`Binary` AST nodes are constant; checked arithmetic and checked evaluation; messages exactly per Global Constraints (`constant expression expected`, operator type errors like `cannot apply '+' to bool and int` / `operator '-' expects int, found bool`, and `... in constant expression` for div/rem/overflow). `ConstValue` type maps to `Type::Int/Bool/String`.
- `check(&Program) -> Result<(), Vec<Diagnostic>>` unchanged signature. Two passes: register named types (first declaration wins; duplicate -> `duplicate type 'X'` at name span) and functions, then validate declarations/functions. Build lookup maps (`structs`, `enums`, function sigs with `Vec<Type>`). Validate all named type references in fields, variant payloads, params, returns, lets (`unknown type 'X'` at the exact type span); `void` only allowed as return type (existing message); duplicate fields in structs/variant payloads (`duplicate field 'x'` at field name span), duplicate variants (`duplicate variant 'V'` at variant name span). Detect value cycles over named field/payload type dependencies (including self and indirect struct/enum cycles) and emit `type 'X' has infinite size` at each cycle type's name span in declaration order. Validate field defaults with `const_eval`: type mismatch `default for field 'x' has type <actual>, expected <declared>` at default expr span; other eval errors use the evaluator message at default expr span.
- Bidirectional expression checking: add expected type parameter internally (`Option<&Type>`), passed from let init, assignment value, return value, call/variant arguments, struct literal field values, and recursively through parentheses. Bare struct literal requires expected declared struct (else `struct literal needs an expected struct type`); explicit literal looks up its name (unknown/not struct errors). Bare `Variant(args)`/`Variant` resolves against expected enum's matching variant first (error arity `variant 'X' expects N argument(s), got M`; arg typing with `argument N of variant 'X' expects T, found U`), else falls back to function/builtin lookup as M0. Qualified `Type.Variant(args)`/`Type.Variant` checks type is declared enum (`type 'P' is not an enum`, `enum 'S' has no variant 'V'`) and payload arity/types. Field access: base `Ident` naming a type is type-qualified variant handling (struct -> `cannot access field 'f' on type 'P'`); otherwise value field access gives `cannot access field 'f' on <type>` or struct unknown-field error. `Expr::Call`/`Ident` resolution follows the Global Constraints precedence rule.
- Assignment lvalues: validate root (`undefined variable`, const/param errors existing) and each field path; final value checked with expected target type; mismatch `cannot assign <actual> to <expected>`; field assignment on const/param rejects with existing const/param message. `const` composite locals allowed. `void` field/payload/param/local rejected.
- Operators: keep existing arithmetic/int ordering/bool logical rules; `==`/`!=` only allowed when both types are equal primitives in `{int, bool, string}` (composite equality rejected with existing `cannot apply '==' to Point and Point` format); ordering stays int-only.
- Pattern checking helper `check_pattern(pattern, scrutinee_type, scopes, bindings_out)`:
  - Enum scrutinee: resolve unqualified/qualified variants; errors per Global Constraints; binding count equals payload field count; add binding names/types; duplicate binding error; literal pattern on enum error. Qualified enum unknown/not-enum errors. Non-enum scrutinee: literal must equal scrutinee type (`pattern of type T cannot match U`); bare `Name` resolves const local only (`unknown constant 'K'`, mutable -> `pattern 'k' must refer to a const variable`, const type mismatch); variant patterns rejected (`variant pattern cannot match T`). `void` scrutinee -> `cannot switch on void` (and `if is` rejects pattern on void similarly or `pattern of type ... cannot match void`).
  - Switch: comma lists of length > 1 reject any pattern with bindings (`bindings are not allowed in comma-separated patterns`); duplicate default (`duplicate default case`); enum exhaustiveness emits one `non-exhaustive switch: missing variant 'V'` per missing variant at switch span unless `default`; non-enum without `default` -> `switch on <type> must have a default case`; case/arm bodies checked in a fresh scope with bindings inserted as mutable locals; duplicate local in that scope uses existing `duplicate variable 'x'` message. `default` arms check their body in a fresh scope.
  - `if expr is Pattern`: check expr, pattern, then block with bindings in the same fresh block scope; else branch checked without bindings; no exhaustiveness requirement.
  - Definite return via checker-side block statement analysis (Return true; If requires else and both branches return; Block any stmt; While false; Switch exhaustive/default and all arm bodies return; Let/Assign/Expr false). Existing `missing return in function 'f'` behavior preserved.

- [ ] **Step 1: Write failing checker tests** using existing `errs(src) -> Vec<String>`/`ok(src)`/`diag_positions(src)` helpers:
  - Valid programs (`ok`): struct defaults/positional/named/explicit/bare/chained; `const Point p = { 1, 2 };` reading `p.x`; forward refs; struct + function named `Point` in separate namespaces; enum qualified/bare/zero-payload construction; exhaustive enum switch with all arms returning (function has no trailing return); switch with default; `if s is Circle(r)` and else-if; const primitive pattern; comma alternatives `case 0, 1:` and `case Empty, Unknown:`; pattern binding shadowing outer variable and shadowed block locals restored; enum variant and function same name allowed when not in expected-enum position.
  - Declaration errors exact: duplicate type across struct/enum; duplicate struct field; duplicate variant; duplicate payload field; unknown types in field/param/return/let; void in field/param/local/payload; direct cycle `struct Node { Node next; }` -> `["type 'Node' has infinite size"]`; mutual `A/B` -> both messages; recursive enum -> `["type 'List' has infinite size"]`; default errors (`constant expression expected` for identifier/call, type mismatch exact, division/remainder/overflow/operator errors).
  - Struct literal errors exact: missing fields with defaults ok; missing required one/two -> exact `missing field '...' in struct 'P'` messages; duplicate named, unknown named, too many positional, field type mismatch, explicit unknown/not struct, bare with no expected struct, assignment mismatch.
  - Field errors: unknown field, access on int, access on type name, chained nested ok, field assignment ok on mutable local/chained, const field assign, param field assign, undefined root, field value mismatch.
  - Enum/operator errors: arity/type errors qualified and bare; bare payload variant without call (`variant 'Circle' expects 1 argument, got 0`); struct qualified as enum; unknown type/variant; composite `==` and `<`.
  - Pattern/switch errors exact: non-exhaustive one/two missing variants; non-enum without default for int/bool/string; duplicate default; variant binding arity zero/many; unknown/unqualified/qualified variant; variant from other enum; literal on enum; variant on int; literal type mismatch; unknown constant; mutable const pattern; duplicate binding; comma alternative with binding; binding not visible after block/else/arm; local duplicate with binding; `void` switch; `if is` doesn't require else/exhaustiveness.
  - Diagnostic spans: in `check.rs` add tests asserting `diag_positions` for CRLF + UTF-8 sources with exact `(line, col, message)`: duplicate field at line 4 col 9; unknown field `p.z` at line 4 col 14; unknown variant in switch and missing field diagnostic at literal span; a source with a non-ASCII string literal earlier on the same line before `return 1 + true;` still reports the correct scalar column for `cannot apply '+' to int and bool`. Also `const_eval.rs` unit tests cover checked overflow/div-zero/type errors directly.

- [ ] **Step 2: Run `cargo test -p luch check const_eval`; expect failure.**

- [ ] **Step 3: Implement `const_eval.rs` and the two-pass checker, including expected-type propagation, pattern checking, exhaustiveness, cycle detection, and definite-return analysis.**

- [ ] **Step 4: Run `cargo test -p luch`; expect all existing + new checker tests pass.**

- [ ] **Step 5: Commit.** `git add -A && git commit -m "type-check M1 named types, literals, and patterns"`

---

### Task 4: Interpreter for composite values, copying, field assignment, switch, and if-is

**Files:**
- Modify: `crates/luch/src/interp.rs`
- Test: unit tests in `interp.rs`

**Interfaces:**
- `run(program: &Program) -> Result<RunResult, Diagnostic>` unchanged signature; `main` validation unchanged. Build lookup maps for structs, enums, functions; include a `Binding { value: Value, ty: Type }` in scopes. Extend `Value` with `Struct { type_name: String, fields: Vec<(String, Value)> }` (or map; must deep-clone) and `Enum { type_name: String, variant: String, payload: Vec<Value> }`; preserve `Int/Bool/Str/Unit`.
- Thread expected type (`Option<&Type>`) through `eval_expr`. Constructors:
  - Struct literal: explicit type or expected named struct; evaluate positional/named fields with expected field types; fill omitted fields from declarations' defaults via `const_eval::eval`; produce Struct in declaration field order (or keyed by name).
  - Qualified call/field variant path and expected-type bare `Call`/`Ident`: evaluate arguments with payload field types; produce Enum; zero-payload forms produce empty payload. Bare identifiers/calls with no matching expected variant remain variable/function/builtin as M0.
  - Field access evaluates object (cloning copies) and returns a cloned field; qualified type path wins when base identifier is a declared enum.
  - Assignment: compute target type from binding type/field declarations, evaluate RHS with expected type, replace root binding or mutate nested struct field; all values copied by `Clone` on identifier eval, args, returns, literal construction, and tuple field insertion. Pattern matching clones payload values into bindings and never aliases user-visible values.
- `switch`/`if is` execution: evaluate scrutinee once, evaluate patterns in order (literal, const name, zero-payload variant name, qualified/unqualified variant with cloned payload bindings), execute only the first matching arm/block in a fresh scope with bindings inserted; no fallthrough; propagate `Flow::Return`; `if is` else chain without bindings in else. Pattern bindings are mutable copied locals; bindings shadow outer locals but original scrutinee is unchanged by mutating a binding. Invalid runtime state uses `internal_error`, never panics on user input.
- Existing arithmetic/call-depth/runtime diagnostics unchanged.

- [ ] **Step 1: Write failing interpreter tests** using existing `run_src` helper:
  - Structs/defaults/literals/field access: program with `Point { int x; int y = 0; }`, `Line { Point a; Point b; }`, positional/named/explicit/bare nested literals, `int port = 1 + 2 * 3; string host = "h"; bool ok = !false;` prints `303412102` and `7hotrue` as designed in the test bodies; chained `l.a.x`.
  - Copy isolation: `Point p = {1,2}; Point q = p; q.x = 9; Box b = { p, 3 }; Box c = b; c.corner.y = 8; c.tag = 4;` prints `192834`; function `P make(P p) { P q = p; q.x = 5; return q; }` plus caller mutation prints `57`; enum payload struct binding copy: `enum Wrap { Wrap(Point p) } Wrap w = Wrap(Point { 1 }); switch w { case Wrap(pt): pt.x = 9; } switch w { case Wrap(pt): print_int(pt.x); }` prints `1`.
  - Enums/switch/if-is: shape `area` exhaustive switch with no trailing return, qualified `Shape.Rect`, bare `Circle`, zero-payload `Empty`/`Shape.Empty`; prints `12120022`; `if/else if/else` chain returns `31020`; comma alternatives/negative literal/const pattern/default/no-fallthrough prints `2yesfound`; binding scope/shadow prints `21`; bare variant wins over variable in expected enum position while variable still accessible elsewhere prints `variant7`; `p.x` vs `E.V` disambiguation prints `4ok`.
  - `switch`/`if-is` inside loops and returns propagate correctly; runtime error inside matched arm still surfaces as `runtime error: division by zero`.
  - Existing M0 interpreter tests remain green.

- [ ] **Step 2: Run `cargo test -p luch interp`; expect failure.**

- [ ] **Step 3: Implement interpreter changes per the interfaces above.**

- [ ] **Step 4: Run `cargo test -p luch`; expect all tests pass.**

- [ ] **Step 5: Commit.** `git add -A && git commit -m "interpret M1 composite values and pattern matching"`

---

### Task 5: Fixtures, CLI integration tests, README, and final verification

**Files:**
- Create: `crates/luch/tests/fixtures/{structs.luch, enums.luch, missing_field.luch, nonexhaustive.luch, utf8_error.luch}`
- Modify: `crates/luch/tests/cli.rs`, `README.md`

**Interfaces / exact fixture expectations:**
- `structs.luch`: struct `Point { int x; int y = 0; }` and `Pair { Point a; Point b; }`; main constructs positional/named/explicit literals, `const Point c = s;`, assigns `q.x = c.x;`, prints `x/y/x/y/x/y` + newline; `luch run` exits 0 with stdout `"347570\n"` and empty stderr.
- `enums.luch`: `enum Shape { Circle(int radius), Rect(int width, int height), Empty }`, exhaustive switch `area` returning `radius*radius`/`width*height`/`0` with no trailing return, `describe` using `if ... is ... else if ... else`, main prints areas `9200`, descriptions `3-1`, newline; stdout `"92003-1\n"`, exit 0.
- `missing_field.luch`: `struct Point { int x; int y; }` and `Point p = { x = 1 };` on line 7; `luch check` exits 1, stdout empty, stderr starts with `<fixture path>:7:15:` and contains `error: missing field 'y' in struct 'Point'`.
- `nonexhaustive.luch`: `enum Color { Red, Green, Blue }` and switch on `Color` covering only `Red` at line 8; `luch check` exits 1, stdout empty, stderr contains `<fixture path>:8:5: error: non-exhaustive switch: missing variant 'Green'` and the missing `Blue` diagnostic.
- `utf8_error.luch`: line 1 `// αβγ`, struct `Point { int x; int y; }`, line 8 `Point p = { x = 1, z = 2 };`; `luch check` exits 1, stderr contains `<fixture path>:8:24: error: struct 'Point' has no field 'z'` (CRLF/multi-byte exact-span units remain in `check.rs`).
- `README.md`: status Milestone 1; build/test/usage; M1 supported subset (named structs/enums, defaults, literals/field access/assignment/copy, switch/if-is patterns, builtins); deferred list updated; links to `docs/design.md`, M0 plan, and M1 plan.

- [ ] **Step 1: Write failing CLI integration tests** in `tests/cli.rs` for the five fixtures above, plus keep all existing CLI tests unchanged; add fixtures.

- [ ] **Step 2: Run `cargo test -p luch --test cli`; expect new tests fail.**

- [ ] **Step 3: Verify fixtures/README** and fix any fixture content differences. Update `README.md` per the interface above.

- [ ] **Step 4: Run full verification:** `cargo test` (all existing 44 + new tests green), `cargo run -- run crates/luch/tests/fixtures/structs.luch` (stdout `347570`, exit 0), `cargo run -- run crates/luch/tests/fixtures/enums.luch` (stdout `92003-1`, exit 0), and `cargo fmt --check` (clean; run `cargo fmt` then re-test only if needed).

- [ ] **Step 5: Commit.** `git add -A && git commit -m "add M1 fixtures, CLI tests, and README update"`

---

## Plan Self-Review

- Spec coverage: named declarations/defaults/forward refs/duplicates/cycles (Tasks 1, 3), literals/field access/assignment/copy (Tasks 1, 3, 4), enum construction (Tasks 1, 3, 4), switch/if-is/patterns/exhaustiveness (Tasks 2, 3, 4), diagnostics/spans (Tasks 2, 3, 5), fixtures/CLI/README (Task 5).
- Type/interface consistency: `Type::Named`, `Stmt::Assign { target: LValue }`, `IfCond::Is`, `Pattern`/`SwitchArm`, `ConstValue`/`const_eval::eval`, and expected-type threading are used consistently across tasks.
- Review Focus items each map to explicit tests listed in the owning tasks.
- Deferred/out-of-scope features are listed in Global Constraints and will be stated in README.
