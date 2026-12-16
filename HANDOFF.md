# Luch — Handoff / Context Passing Note

_Last updated: 2026-12-16._

This note exists so work can continue from a fresh OpenCode session on another machine. Read it first, then `docs/design.md`, `README.md`, and the latest milestone scope/plan.

## What this project is

Luch is a compact, compiled, statically typed, memory-safe programming language combining:

- **Rust-like** memory safety and performance/memory predictability,
- **C-like** syntax and feel,
- **Lua's** philosophy of a small core with flexible mechanisms,
- **Go-like** fast compilation and iteration.

The user's main interest is language design (feel, look, semantics). The full design is settled in `docs/design.md`; implementation so far is a Rust tree-walk interpreter (`luch` binary), not a native code generator yet. Decisions in `docs/design.md` were approved by the user and should not be changed silently.

## Current status (as of 2026-12-16)

- Repository: `https://github.com/alxinsky/luch.git` (remote `origin`), branch `main`.
- Working tree clean; latest commit is **Milestone 4 merged** (`0ce4054`, "Merge Milestone 4: error handling and propagation").
- Toolchain: Rust 1.98 / Cargo 1.98, edition 2021, standard library only, no external crates.
- Verification on `main`: `cargo test` → **135 unit tests + 30 CLI integration tests pass**; `cargo fmt --check` clean.

### Completed milestones (all on `main`)

| Milestone | Plan | What it delivered |
|---|---|---|
| M0 — Walking skeleton | `docs/superpowers/plans/2026-12-15-luch-m0-walking-skeleton.md` | Rust workspace/crate, lexer, parser, type checker, tree-walk interpreter, `luch check`/`luch run`, exact `path:line:col` diagnostics, scalar subset (`int`/`bool`/`string`/`void`), functions, `const`, `if`/`while`, arithmetic/comparisons, temporary print builtins. |
| M1 — Composite types & pattern matching | `docs/superpowers/plans/2026-12-15-luch-m1-composite-types.md` | Structs/enums, fields/defaults/literals, copy semantics, `switch` (destructuring, exhaustive, no fallthrough), `if ... is ...`, literal/comma patterns, multi-line/CRLF/UTF-8 diagnostics. |
| M2 — Ownership, parameters, deterministic destruction | `docs/superpowers/plans/2026-12-15-luch-m2-ownership.md` | `inout`/`take`/read-only-borrow parameter conventions (keywords signature-only), copyable vs move-only, moves/use-after-move checking, alias checks, user `drop` destructors and drop order, dot-call/UFCS, `take` pattern bindings/partial moves. |
| M3 — Generics, structural interfaces, operator overloading | `docs/superpowers/plans/2026-12-15-luch-m3-generics-interfaces.md` | Generic structs/enums/functions with inference, structural `interface` declarations and witness tables, constraints, `Copyable`, overloaded operators via interfaces, embedded prelude with `Option<T>`, `Result<T, E>`, `Equatable`, `Ordered`, arithmetic interfaces. |
| M4 — Error handling and propagation | `docs/superpowers/plans/2026-12-15-luch-m4-errors.md` | `try`, `try ... catch err { ... }`, catch-local fallback `return`, `fail`, bare-return `Result` sugar, exact error-type identity, cleanup/drops on error paths, tests/fixtures/README. |

`README.md` is the concise, current inventory of the implemented subset and the not-yet-implemented list. Scope sketches for M1–M4 are in `docs/milestones/m1-scope.md` … `m4-scope.md` (they show the format used to start each milestone).

## Repository map

- `docs/design.md` — complete language design (authoritative spec).
- `README.md` — project status, usage, current subset, "not yet implemented" list.
- `docs/milestones/` — scope sketches for milestones (`m1-scope.md` … `m4-scope.md`).
- `docs/superpowers/plans/` — full implementation plans for M0–M4.
- `crates/luch/` — the Rust crate (library + binary):
  - `src/lexer.rs`, `src/ast.rs`, `src/parser.rs` — front end.
  - `src/check.rs`, `src/const_eval.rs`, `src/prelude.rs`, `src/builtins.rs` — type/ownership/const checking and prelude.
  - `src/interp.rs` — tree-walk interpreter with ownership/drop semantics.
  - `src/span.rs`, `src/diag.rs`, `src/lib.rs`, `src/main.rs` — spans, diagnostics, library API, `luch` CLI.
  - `tests/cli.rs`, `tests/fixtures/*.luch` — CLI integration tests and sample programs.
- `.superpowers/` and `target/` are ignored scratch/build output; do not commit them.

## How to continue (fresh session workflow)

1. Read `HANDOFF.md`, `docs/design.md` (relevant sections), `README.md`, and the most recent scope/plan files.
2. Verify the baseline: `cargo test` and `cargo fmt --check`.
3. For the next milestone, first write a **scope sketch** `docs/milestones/mN-scope.md` (follow the style of M1–M4 sketches), get the user's nod if they are reviewing; then write the implementation plan at `docs/superpowers/plans/YYYY-MM-DD-luch-mN-<topic>.md`, following the structure and granularity of the M0–M4 plans.
4. Implement task by task with tests first (TDD), exact-span diagnostics, no Rust panics for user errors, all tests + `cargo fmt --check` green after each task, small commits on a milestone branch.
5. Finish with a whole-branch review, fix findings test-first, update `README.md`, then merge the milestone branch into `main` and delete the branch (the project convention has been local merge; `origin` is the personal GitHub remote).
6. After each milestone, update this handoff note (status, latest commit, test counts, next step) so the next session/machine has current context.

A suitable starter prompt for the next session:

> Read `HANDOFF.md`, `docs/design.md`, `README.md`, and the repo. Sketch and execute the next milestone (Milestone 5 — closures and function values) following the existing M0–M4 workflow.

## What's next

**Milestone 5 — Closures and Function Values** is the natural next step and does **not** have a scope sketch yet. Design references: `docs/design.md` §5.6 (function values/`take` params), §5.7 (arrow syntax, borrowing vs `move` closures, function types), plus interactions with M2 ownership/moves/drops and M3 generics/witnesses. Start by creating `docs/milestones/m5-scope.md`.

Rough remaining roadmap (the user was told about **~10–12 more milestones** after M4, ~15–16 total, excluding optional self-hosting in Luch):

1. Closures and function values.
2. Iteration and control flow: C three-clause `for`, `for ... in` via the `iterate` protocol, `range`, `break`/`continue`.
3. Arrays, slices, views, primitives: fixed arrays, slice views, returned-view lifetime inference, bounds checks, floats/`char`/`uint`, conversions, printing.
4. Containers and COW runtime: `List`/`Map`/`Set`/`string` surface, COW refcounts, `Option`/`Result` helpers, `Entry`/`Pair`, `Printable` formatting.
5. Modules and packages: directory packages, `import`/`export`, multi-file packages, prelude vs std modules, exported interfaces.
6. Comptime: bounded evaluator, caching, `const` composite values.
7. Globals and concurrency: `static`/`const`, `Once`, threads/`spawn`, channels, `Mutex`, atomics, `Shared`/`Weak`, thread-safe COW.
8. FFI and `unsafe`: `extern "C"`, raw handles, `unsafe { ... }`, C ABI export, safe wrappers.
9. Native backend: MIR lowering, Cranelift codegen, Rust runtime library, generics/witness/drop/closure layout, linking; optional LLVM release backend.
10. Toolchain and DX: `luch build`/`run`/`test`, manifest/lockfile, caching, formatter, docs, LSP, `.lucht` test files.

Several of these may split or merge depending on what the planning session finds (borrowed views/lifetimes, closure captures, COW + drops, and backend work are the riskiest).

## Working preferences worth carrying over

- The user trusts technical compiler/toolchain calls (e.g. Rust + Cranelift direction) as long as the original goals are met, but cares a lot about language feel/look and wants choices presented as concrete options with a recommendation.
- Keep the core small and keyword/syntax decisions in `docs/design.md`; don't reintroduce things explicitly rejected there (e.g. Rust-style `::`/`:=`, GC, manual allocators, macros, exceptions, async coloring).
- Work in small, tested milestones; keep diagnostics exact; update the README and this handoff note at the end of each milestone.
- New session per milestone has worked well; commit scope sketches and plans so context survives session changes.
