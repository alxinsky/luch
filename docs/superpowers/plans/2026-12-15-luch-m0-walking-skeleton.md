# Luch Milestone 0 Walking Skeleton Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build a Rust `luch` binary that lexes, parses, type-checks and tree-walk interprets a small scalar subset of Luch from a `.luch` file, with `file:line:col` diagnostics and automated tests.

**Architecture:** A Cargo workspace with one crate, `crates/luch` (library + binary). Modules form a straight pipeline: `span`/`diag` → `lexer` → `ast` → `parser` → `check` → `interp`, wired by `lib.rs` and the `luch` CLI in `main.rs`. This plan is only the walking skeleton; Cranelift native code, ownership checking and the rest of the language come in later plans.

**Tech Stack:** Rust 1.98 (edition 2021), standard library only, Cargo tests; no external crates.

**Spec:** `docs/design.md` (language design). This plan implements only the Milestone 0 subset described below.

## Global Constraints

- Rust edition 2021; no external crates; `cargo test` green after every task; commit after every task.
- All source files are UTF-8. `Span` uses byte offsets; diagnostics print `path:line:col: error: message` with 1-based line and column. Column counts Unicode scalar values (not bytes). A newline is `\n`; `\r` is an ordinary character on the line except that `\r\n` must not double-count lines.
- M0 subset:
  - Types: `int` (64-bit signed), `bool`, `string`, `void` (return type only). Floats, `char`, numeric conversions and all other types are out of scope.
  - Top-level items: functions only. `RetType name(Type param, ...) { ... }`, e.g. `int add(int a, int b) { ... }`.
  - Statements: `Type name = expr;`, `const Type name = expr;`, `name = expr;`, `return expr;`, `return;`, `if (cond) { ... } else if (cond) { ... } else { ... }`, `while (cond) { ... }`, nested `{ ... }` blocks, call statements `f(args);`.
  - Expressions: int/bool/string literals, identifiers, unary `-` and `!`, binary `+ - * / %`, comparisons `< <= > >= == !=`, logical `&& ||` (short-circuit), parentheses, calls `name(args)`.
  - Comments: `//`, nested `/* ... */`; `///` is treated as a line comment. Integer literals: decimal, `0x`, `0b`, `0o`, `_` separators between digits; magnitude must fit `i64` (so `-9223372036854775808` written directly is a lex error; `i64::MIN` can still be computed as `-9223372036854775807 - 1`). String literals: double-quoted, escapes `\n \t \r \\ \" \0 \xNN \u{...}`, no raw newline. No char literals.
  - Temporary bootstrap builtins (no imports): `print_int(int) -> void`, `print_string(string) -> void`, `print_bool(bool) -> void`, `println() -> void`. They write to the interpreter's captured output.
- No undefined behavior: integer overflow (including `-i64::MIN`, `i64::MIN / -1`, `i64::MIN % -1`) and division/remainder by zero are reported runtime diagnostics, never a Rust panic. Conditions must be `bool`.
- `luch check <file>`: parse + type-check only; exit 0 with no output on success, exit 1 with diagnostics on failure. `luch run <file>`: check then run `int main()`; program output goes to stdout, exit code is `main`'s int truncated to `i32`; runtime or static errors exit 1; usage errors exit 2; unreadable file exits 1 with `luch: cannot read <file>: <reason>`.
- Out of scope for M0 (must not be required by any test): ownership/moves/`inout`/`take`, structs, enums, `switch`/`is`, generics, interfaces, `Copyable`, closures, `for`, `try`/`catch`/`fail`, `Result`/`Option`, packages/imports/`export`, comptime, `drop`, FFI/`unsafe`, threads, `luch` subcommands other than `check` and `run`.

## Review Focus

Failure modes the M0 subset implies even though no feature names them; each has a test in the task that owns the code:

1. `i64` boundary arithmetic: `i64::MIN / -1`, `i64::MIN % -1`, `-i64::MIN`, `max + 1`, and `9223372036854775808` as a literal — all must yield defined errors, never panic the Rust interpreter (Tasks 2, 5).
2. Short-circuit evaluation and precedence: `false && noisy()` / `true || noisy()` must not call `noisy`, and precedence of unary/arithmetic/comparison/logical operators must match C (Tasks 3, 5).
3. Scope and mutability: shadowing in nested blocks, restoring outer bindings after a block, assignment to `const` or to a parameter, duplicate names in the same scope, use before declaration (Tasks 4, 5).
4. Lexical robustness: nested block comments, unterminated comment/string, CRLF input, and multi-byte UTF-8 before an error must produce correct line/column diagnostics without panicking (Tasks 1, 2).
5. Call depth: unbounded recursion (`while`-free recursion such as `int loop(int n) { return loop(n + 1); }`) must return a runtime diagnostic at the call-depth limit (256), not overflow the Rust stack (Task 5).

---

### Task 1: Workspace scaffold, spans, diagnostics, CLI framing

**Files:**
- Create: `.gitignore` (contains `/target`)
- Create: `Cargo.toml` (workspace: `members = ["crates/luch"]`, `resolver = "2"`)
- Create: `crates/luch/Cargo.toml` (package `luch`, version `0.1.0`, edition `2021`; lib + bin both named `luch` at `src/lib.rs` / `src/main.rs`; no dependencies)
- Create: `crates/luch/src/lib.rs` (declares `pub mod span; pub mod diag;`)
- Create: `crates/luch/src/span.rs`
- Create: `crates/luch/src/diag.rs`
- Create: `crates/luch/src/main.rs`
- Test: unit tests in `span.rs` and `diag.rs`; integration test `crates/luch/tests/cli.rs`

**Interfaces:**
- `span.rs`:
  - `#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub struct Span { pub start: usize, pub end: usize }`
  - `impl Span { pub fn new(start: usize, end: usize) -> Self; pub fn merge(self, other: Span) -> Span; }` (`merge` makes `start = min`, `end = max`)
  - `pub fn line_col(source: &str, offset: usize) -> (usize, usize)` — 1-based line/column of byte offset; clamp `offset` to `source.len()`.
- `diag.rs`:
  - `#[derive(Clone, Debug, PartialEq, Eq)] pub struct Diagnostic { pub span: Span, pub message: String }`
  - `impl Diagnostic { pub fn new(span: Span, message: impl Into<String>) -> Self; pub fn render(&self, path: &str, source: &str) -> String; }` — `render` returns `"{path}:{line}:{col}: error: {message}"`.
- `main.rs` for this task: reads args; only `check <file>` and `run <file>` are valid; valid+readable file prints `luch: <cmd> is not implemented yet` to stderr and exits 1 (replaced in Task 6); usage on stderr exits 2; read failure prints `luch: cannot read <file>: <io error>` to stderr and exits 1.

- [ ] **Step 1: Write failing span/diag tests.** In `span.rs` tests assert:
  - `line_col("a\r\nbeta\nγx", 0) == (1, 1)`, `line_col("a\r\nbeta\nγx", 3) == (2, 1)` (the `b`), `line_col("ab\nαβ!", 7) == (2, 3)` (UTF-8 columns count scalar values; byte offset 7 is `!`), `line_col("x", 99) == (1, 2)` (clamped).
  - `Diagnostic::new(Span::new(7, 8), "boom").render("t.luch", "ab\nαβ!") == "t.luch:2:3: error: boom"`.
  - `Span::new(5, 6).merge(Span::new(2, 4)) == Span::new(2, 6)`.
- [ ] **Step 2: Write failing CLI framing tests** in `crates/luch/tests/cli.rs` using `std::process::Command::new(env!("CARGO_BIN_EXE_luch"))`:
  - no args → exit code `2`, stderr contains `usage: luch <check|run> <file>`.
  - `check /definitely/missing.luch` → exit code `1`, stderr starts with `luch: cannot read /definitely/missing.luch:`.
- [ ] **Step 3: Run `cargo test -p luch`; expect failure because modules/binary are missing or unimplemented.**
- [ ] **Step 4: Create workspace files, `span.rs`, `diag.rs`, minimal `main.rs` arg handling** per the interfaces above. ``line_col` walks bytes once, counts `\n` (not counting `\r\n` twice), and counts `char`s since the line start for the column. `git init` the repo in this step; commit all files.
- [ ] **Step 5: Run `cargo test -p luch`; expect all Task 1 tests to pass.**
- [ ] **Step 6: Commit.** `git add -A && git commit -m "scaffold luch workspace, spans, diagnostics, and CLI framing"`

---

### Task 2: Lexer

**Files:**
- Create: `crates/luch/src/lexer.rs`; add `pub mod lexer;` to `src/lib.rs`
- Test: unit tests in `lexer.rs`

**Interfaces:**
```rust
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Int(i64), Str(String), Ident(String),
    KwConst, KwIf, KwElse, KwWhile, KwReturn, KwTrue, KwFalse,
    KwInt, KwBool, KwString, KwVoid,
    LParen, RParen, LBrace, RBrace, Comma, Semicolon,
    Plus, Minus, Star, Slash, Percent,
    Eq, EqEq, Bang, BangEq, Lt, LtEq, Gt, GtEq, AndAnd, OrOr,
    Eof,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token { pub kind: TokenKind, pub span: Span }
pub fn lex(source: &str) -> Result<Vec<Token>, Diagnostic>;
```
- Output always ends with one `Eof` token whose span is `source.len()..source.len()`.
- Skip whitespace and comments; nest `/* */`; a `///` line is still a `//` comment. Invalid single `&`/`|` is an error. String escapes per Global Constraints; `\u{...}` accepts 1–6 hex digits and a valid Unicode scalar value. Integer literal digits may contain `_` only between digits; value parsed in base; value `> i64::MAX` is a diagnostic `integer literal out of range` at the literal's span. Keyword tokens are exact-identifier matches. Error messages: use `unterminated string literal`, `unterminated block comment`, `integer literal out of range` for those three cases.

- [ ] **Step 1: Write failing tests** in `lexer.rs` with a helper `fn kinds(src: &str) -> Vec<TokenKind>` (calls `lex().unwrap()` and returns kinds):
  - `kinds("const int x = 0x1f + 0b1010 + 0o17 + 1_000;")` equals `[KwConst, KwInt, Ident("x"), Eq, Int(31), Plus, Int(10), Plus, Int(15), Plus, Int(1000), Semicolon, Eof]`.
  - `kinds("1 /* a /* b */ c */ + 2")` contains only `Int(1), Plus, Int(2), Eof`.
  - `kinds("\"hi\\n\\x41\\u{3b1}\"")` equals `[Str("hi\nAα"), Eof]`.
  - `lex("1 @ 2").unwrap_err().span` covers the `@`; `lex("\"oops").unwrap_err().message == "unterminated string literal"`; `lex("/* a /* b */").unwrap_err().message == "unterminated block comment"`; `lex("9223372036854775808").unwrap_err().message == "integer literal out of range"`; `lex("1_").is_err()` and `lex("0x_1").is_err()`.
  - Token spans: for `"let"`-like text use `kinds` plus one assertion that in `"  abc"` the `Ident("abc")` span is `Span::new(2, 5)`.
- [ ] **Step 2: Run `cargo test -p luch lexer`; expect failure (module missing).**
- [ ] **Step 3: Implement `lexer.rs`** with a byte/char cursor over `source`; all token spans are exact byte ranges. No regex, no dependencies.
- [ ] **Step 4: Run `cargo test -p luch`; expect pass.**
- [ ] **Step 5: Commit.** `git add -A && git commit -m "add M0 lexer with spans and diagnostics"`

---

### Task 3: AST and parser

**Files:**
- Create: `crates/luch/src/ast.rs`, `crates/luch/src/parser.rs`; add `pub mod ast; pub mod parser;` to `src/lib.rs`
- Test: unit tests in `parser.rs`

**Interfaces:**
```rust
// ast.rs
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type { Int, Bool, String, Void }
#[derive(Clone, Debug, PartialEq)]
pub struct Program { pub functions: Vec<Function> }
#[derive(Clone, Debug, PartialEq)]
pub struct Function { pub name: String, pub params: Vec<Param>, pub ret: Type, pub body: Block, pub span: Span }
#[derive(Clone, Debug, PartialEq)]
pub struct Param { pub ty: Type, pub name: String, pub span: Span }
#[derive(Clone, Debug, PartialEq)]
pub struct Block { pub stmts: Vec<Stmt>, pub span: Span }
#[derive(Clone, Debug, PartialEq)]
pub struct IfStmt { pub cond: Expr, pub then_block: Block, pub else_branch: Option<ElseBranch>, pub span: Span }
#[derive(Clone, Debug, PartialEq)]
pub enum ElseBranch { Else(Block), ElseIf(Box<IfStmt>) }
#[derive(Clone, Debug, PartialEq)]
pub enum Stmt {
    Let { is_const: bool, ty: Type, name: String, init: Expr, span: Span },
    Assign { name: String, value: Expr, span: Span },
    Return { value: Option<Expr>, span: Span },
    If(IfStmt),
    While { cond: Expr, body: Block, span: Span },
    Block(Block),
    Expr(Expr),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp { Neg, Not }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryOp { Add, Sub, Mul, Div, Rem, Eq, Ne, Lt, Le, Gt, Ge, And, Or }
#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Int(i64), Bool(bool), Str(String), Ident(String),
    Unary { op: UnaryOp, expr: Box<Expr>, span: Span },
    Binary { op: BinaryOp, left: Box<Expr>, right: Box<Expr>, span: Span },
    Call { name: String, args: Vec<Expr>, span: Span },
}

// parser.rs
pub fn parse(tokens: &[Token]) -> Result<Program, Diagnostic>;
```
- Grammar: program = zero or more functions until `Eof`; function = type ident `(` params `)` block; params = `type ident` comma-separated (may be empty); type = `KwInt | KwBool | KwString | KwVoid` (semantic restrictions are the checker's job); block = `{` stmt* `}`; statement forms: optional `KwConst` + type + ident + `=` + expr + `;`; ident + `=` + expr + `;`; `return` (expr optional) `;`; `if ( expr ) block (else (if-stmt | block))?`; `while ( expr ) block`; `{ stmt* }`; otherwise expression `;` (the checker restricts statements to calls). Calls use `name(args)`. Braces are required after `if`/`while`/`else`.
- Precedence, lowest to highest: `||`; `&&`; `== !=`; `< <= > >=`; `+ -`; `* / %`; unary `- !`; primary (literal, ident, call, `( expr )`). Binary operators are left-associative. Assignment is not an expression.
- On a syntax error return the first `Diagnostic` with a span at the offending token; message style `expected ';', found '}'` or `expected expression`. Unknown top-level items produce `expected function definition`.
- Tests use helper `fn parse_src(src: &str) -> Result<Program, Diagnostic>` (lex then parse):
  - `parse_src("int add(int a, int b) { return a + b; }").unwrap().functions[0]` has name `"add"`, 2 params `(Int, "a")`, `(Int, "b")`, ret `Int`.
  - `"int f() { return 1 + 2 * 3 == 7 && true; }"` parses as `Binary(And, Binary(Eq, Binary(Add, Int(1), Binary(Mul, Int(2), Int(3))), Int(7)), Bool(true))`.
  - `"int f() { if (true) { return 1; } else if (false) { return 2; } else { return 3; } }"` produces `Stmt::If` with `else_branch: Some(ElseIf(..))` whose own else is `Some(Else(..))`.
  - `"int f() { const int x = 1; x = 2; while (x < 3) { x = x + 1; } return x; }"` yields Let(is_const=true), Assign, While, Return.
  - Error cases: `parse_src("int f() { return 1 }").unwrap_err().message` contains `expected ';'`; missing closing brace is an error at `Eof`; `parse_src("int f() { if true { return 1; } }")` errors at `true` (expected `'('`); top-level `int x = 1;` errors with `expected function definition`.
- [ ] **Step 1: Write the failing parser tests above.**
- [ ] **Step 2: Run `cargo test -p luch parser`; expect failure.**
- [ ] **Step 3: Implement `ast.rs` and recursive-descent + Pratt parser** in `parser.rs` producing the types above.
- [ ] **Step 4: Run `cargo test -p luch`; expect pass.**
- [ ] **Step 5: Commit.** `git add -A && git commit -m "add M0 AST and parser"`

---

### Task 4: Static type checker and builtin signatures

**Files:**
- Create: `crates/luch/src/builtins.rs`, `crates/luch/src/check.rs`; add `pub mod builtins; pub mod check;` to `src/lib.rs`
- Test: unit tests in `check.rs`

**Interfaces:**
```rust
// builtins.rs
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Builtin { PrintInt, PrintString, PrintBool, Println }
#[derive(Clone, Copy, Debug)]
pub struct BuiltinSig { pub builtin: Builtin, pub params: &'static [Type], pub ret: Type }
pub fn lookup(name: &str) -> Option<BuiltinSig>;

// check.rs
pub fn check(program: &Program) -> Result<(), Vec<Diagnostic>>;
```
- `lookup` returns `print_int: [Int] -> Void`, `print_string: [String] -> Void`, `print_bool: [Bool] -> Void`, `println: [] -> Void`.
- Checker rules: duplicate function names; duplicate parameters; parameter/local types cannot be `Void` (message `type 'void' is only allowed as a return type`); no duplicate local in the same scope (shadowing in a nested block is allowed and a variable is not in scope in its own initializer); undefined variables/functions; calls must match arity and parameter types (builtins included); expression typing per Global Constraints; conditions must be `bool`; `return expr` must match the function return type; `return;` is only valid in `Void` functions; every non-`Void` function must definitely return (`Return` always does; `Block` does if any statement in it definitely returns; `If` does if it has an else and both branches do; `While` never does); `Let` initializer type must equal declared type; assignment target must be a mutable local; only `Expr::Call` may appear as a statement.
- Diagnostics are collected in a `Vec<Diagnostic>`; after an error in an expression/statement the checker may skip that sub-expression/statement to avoid cascades, but it must still check the remaining functions. Exact messages asserted by tests (use these strings):
  - `duplicate function 'f'`, `duplicate parameter 'x'`, `duplicate variable 'x'`, `undefined variable 'x'`, `undefined function 'f'`
  - `cannot assign to const variable 'x'`, `cannot assign to read-only parameter 'x'`
  - `if condition must be bool, found int`, `while condition must be bool, found int`
  - `cannot apply '+' to int and bool`, `cannot apply '==' to int and string`, `operator '!' expects bool, found int`
  - `function 'f' expects 2 arguments, got 1`, `argument 1 of 'f' expects int, found bool`
  - `function 'f' returns int, found bool`, `missing value in return of function 'f'`, `missing return in function 'f'`
  - `only function calls can be used as statements`
- Tests use helper `fn errs(src: &str) -> Vec<String>` (lex, parse, check; return `vec![parse error]` for parse failure else check messages) and `fn ok(src: &str)`:
  - `ok` for `"int add(int a, int b) { return a + b; } void p() { print_int(add(1, 2)); println(); }"`.
  - Shadowing/scopes: `ok("int f(int x) { { int x = 2; print_int(x); } return x; }")`; `errs("int f() { int x = 1; int x = 2; return x; }") == ["duplicate variable 'x'"]`; `errs("int f() { print_int(y); return 0; }") == ["undefined variable 'y'"]`.
  - Mutability/params: `errs("int f() { const int x = 1; x = 2; return x; }") == ["cannot assign to const variable 'x'"]`; `errs("int f(int p) { p = 1; return p; }") == ["cannot assign to read-only parameter 'p'"]`.
  - Conditions/types: `errs("int f() { if (1) { return 0; } return 1; }") == ["if condition must be bool, found int"]`; `errs("int f() { return 1 + true; }") == ["cannot apply '+' to int and bool"]`; `errs("int f() { return !1; }") == ["operator '!' expects bool, found int"]`; `errs("int f() { return 1 < \"a\"; }")` gives `cannot apply '<' to int and string`.
  - Calls/returns: `errs("int f(int a) { return a; } int g() { return f(); }") == ["function 'f' expects 1 arguments, got 0"]`; `errs("int f(int a) { return a; } int g() { return f(true); }") == ["argument 1 of 'f' expects int, found bool"]`; `errs("int f(bool b) { if (b) { return 1; } }") == ["missing return in function 'f'"]`; `errs("int f() { return true; }") == ["function 'f' returns int, found bool"]`; `errs("int f() { return; }") == ["missing value in return of function 'f'"]`; `errs("void f() { return 1; }")` gives `function 'f' returns void, found int`.
  - Statement restriction: `errs("int f() { 1 + 2; return 0; }") == ["only function calls can be used as statements"]`.
- [ ] **Step 1: Write the failing checker tests above.**
- [ ] **Step 2: Run `cargo test -p luch check`; expect failure.**
- [ ] **Step 3: Implement `builtins.rs` and `check.rs`** with a scoped symbol table (`Vec<HashMap<...>>`) and a definite-return helper.
- [ ] **Step 4: Run `cargo test -p luch`; expect pass.**
- [ ] **Step 5: Commit.** `git add -A && git commit -m "add M0 type checker and builtin signatures"`

---

### Task 5: Tree-walk interpreter

**Files:**
- Create: `crates/luch/src/interp.rs`; add `pub mod interp;` to `src/lib.rs`
- Test: unit tests in `interp.rs`

**Interfaces:**
```rust
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunResult { pub output: String, pub exit_code: i32 }
pub fn run(program: &Program) -> Result<RunResult, Diagnostic>;
```
- `run` assumes `program` already passed `check` (tests call check first via helper). It looks up `main` and returns diagnostics with span `Span::new(0, 0)` and messages `missing main function`, `main must take no parameters`, `main must return int`.
- Values: `Int(i64)`, `Bool(bool)`, `Str(String)`, `Unit` (internal). Output from builtins is captured into a `String`; `print_int` writes decimal, `print_bool` writes `true`/`false`, `print_string` writes raw text, `println` writes `\n`.
- Runtime errors are `Diagnostic`s whose message starts with `runtime error: `: `runtime error: division by zero`, `runtime error: remainder by zero`, `runtime error: integer overflow`, `runtime error: stack overflow`. Checked arithmetic uses `checked_add/sub/mul/neg/div/rem`; `i64::MIN / -1` and `% -1` are overflow; `&&`/`||` short-circuit. `exit_code = main_result_int as i32`.
- Call depth limit: `const MAX_CALL_DEPTH: usize = 256;` counting all nested user-function calls (builtins excluded); exceeding it yields `runtime error: stack overflow`.
- Tests use helper `fn run_src(src: &str) -> Result<RunResult, String>` (lex, parse, check; return joined messages on static error; else `interp::run(...).map_err(|d| d.message)`):
  - Recursion: `int fact(int n) { if (n <= 1) { return 1; } return n * fact(n - 1); } int main() { print_int(fact(10)); return 0; }` → output `"3628800"`, exit_code `0`.
  - Loops/builtins: `int main() { int i = 0; int sum = 0; while (i < 10) { sum = sum + i; i = i + 1; } print_string("sum="); print_int(sum); print_bool(true); println(); return 7; }` → output `"sum=45true\n"`, exit_code `7`.
  - Short-circuit: `bool noisy() { print_string("called"); return true; } int main() { bool a = false && noisy(); bool b = true || noisy(); bool c = true && noisy(); return 0; }` → output `"called"`.
  - Precedence: `int main() { print_int(1 + 2 * 3); print_int((1 + 2) * 3); print_bool(!(1 < 2) == false); return 0; }` → output `"793true"` (`!(true) == false` is `true`).
  - Shadowing and block scope: `int main() { int x = 1; { int x = 2; print_int(x); } print_int(x); return 0; }` → `"21"`.
  - Runtime errors (assert message equality): `int main() { return 1 / 0; }` → `runtime error: division by zero`; `return 1 % 0;` → `runtime error: remainder by zero`; `int x = -9223372036854775807 - 1; return x / -1;` → `runtime error: integer overflow`; same with `x % -1`; `int x = -9223372036854775807 - 1; return -x;` → overflow; `int x = 9223372036854775807; return x + 1;` → overflow.
  - Recursion limit: `int loop(int n) { return loop(n + 1); } int main() { return loop(0); }` → `runtime error: stack overflow`.
  - Main validation: `run_src("void f() {}").unwrap_err() == "missing main function"`; `run_src("int main(int x) { return x; }").unwrap_err() == "main must take no parameters"`; `run_src("void main() {}").unwrap_err() == "main must return int"`.
- [ ] **Step 1: Write the failing interpreter tests above.**
- [ ] **Step 2: Run `cargo test -p luch interp`; expect failure.**
- [ ] **Step 3: Implement `interp.rs`** (value enum, scope stack, `Exec` with `Flow::Return`, builtins writing to `String`, checked ops). Do not use Rust panics for user errors.
- [ ] **Step 4: Run `cargo test -p luch`; expect pass.**
- [ ] **Step 5: Commit.** `git add -A && git commit -m "add M0 tree-walk interpreter"`

---

### Task 6: Library API, CLI wiring, fixtures, integration tests, README

**Files:**
- Modify: `crates/luch/src/lib.rs`, `crates/luch/src/main.rs`
- Create: `crates/luch/tests/fixtures/{hello.luch, fib.luch, exit7.luch, syntax_error.luch, type_error.luch, div_zero.luch}`
- Modify: `crates/luch/tests/cli.rs`
- Create: `README.md`

**Interfaces:**
- `lib.rs` (re-export `pub use interp::RunResult;` and add):
  - `pub fn parse_source(src: &str) -> Result<ast::Program, Diagnostic>` — lex then parse; lexer errors are returned as `Err(d)`.
  - `pub fn check_source(src: &str) -> Result<ast::Program, Vec<Diagnostic>>` — parse error becomes `vec![d]`; otherwise `check::check(&program)?` then `Ok(program)`.
  - `pub fn run_source(src: &str) -> Result<RunResult, Vec<Diagnostic>>` — `check_source` then `interp::run`; runtime diagnostic becomes `vec![d]`.
- `main.rs`: `check` prints each rendered diagnostic to stderr and exits 1 on error (exit 0 silently on success); `run` on success writes `result.output` to stdout with no added newline and exits with `result.exit_code`; errors print diagnostics (same rendering) to stderr and exit 1; read/usage behavior from Task 1 stays.
- Fixtures (exact contents):
  - `hello.luch`: `void greet(string name) { print_string("hello, "); print_string(name); println(); } int main() { greet("luch"); return 0; }`
  - `fib.luch`: `int fib(int n) { if (n < 2) { return n; } return fib(n - 1) + fib(n - 2); } int main() { print_int(fib(10)); return 0; }`
  - `exit7.luch`: `int main() { return 7; }`
  - `syntax_error.luch`: `int main() { return 1 }` (missing semicolon on line 1)
  - `type_error.luch`: `int main() { if (1) { return 0; } return 0; }`
  - `div_zero.luch`: `int main() { return 1 / 0; }`
- Integration tests in `tests/cli.rs` (use `fixture("name.luch")` = `Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)`):
  - `run hello.luch` → status code 0, stdout `"hello, luch\n"`, stderr empty.
  - `run fib.luch` → status code 0, stdout `"55"`.
  - `run exit7.luch` → status code 7, stdout empty.
  - `check hello.luch` → status code 0, stdout empty, stderr empty.
  - `check syntax_error.luch` → status code 1, stdout empty, stderr starts with the fixture path, contains `:1:` and `error: expected ';'`.
  - `check type_error.luch` (and `run type_error.luch`) → status code 1, stderr contains `error: if condition must be bool, found int`.
  - `run div_zero.luch` → status code 1, stderr contains `error: runtime error: division by zero`.
  - `run /definitely/missing.luch` → status code 1, stderr starts `luch: cannot read`.
- `README.md`: project name, short description, "Status: Milestone 0 walking skeleton", build (`cargo build`), test (`cargo test`), usage (`cargo run -- run crates/luch/tests/fixtures/hello.luch`), M0 supported subset and the temporary builtins, links to `docs/design.md` and the plan.
- [ ] **Step 1: Write the failing integration tests and add fixtures.**
- [ ] **Step 2: Run `cargo test -p luch --test cli`; expect failure.**
- [ ] **Step 3: Implement `parse_source`/`check_source`/`run_source` in `lib.rs`, wire `main.rs` to them, and write `README.md`.**
- [ ] **Step 4: Run `cargo test`; expect all tests pass. Run `cargo run -- run crates/luch/tests/fixtures/hello.luch`; expect `hello, luch` and exit code 0. Run `cargo fmt --check`; if it fails, run `cargo fmt` and re-run `cargo test`.**
- [ ] **Step 5: Commit.** `git add -A && git commit -m "wire luch M0 CLI end to end with integration tests"`
