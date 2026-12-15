# Luch — Language Design

Working name: **Luch** (after the project folder). Working source extension: `.luch`.

Status: design captured from a brainstorming session. Decisions below are settled unless listed under "Open questions". Nothing is implemented yet.

---

## 1. Intent and why

Luch is a compact, compiled, statically typed, memory-safe programming language that combines four things people usually have to trade off against each other:

- **Rust's** memory safety and predictable performance/memory usage;
- **C's** simple, familiar syntax and direct feel;
- **Lua's** philosophy: a small core that ships few built-in structures and instead gives developers flexible, easy mechanisms to build their own;
- **Go's** fast compile times and quick iteration.

The project is primarily a **language-design exercise**: the fun is in shaping the feel, look and semantics of the language. Compiler implementation is a later concern, though every decision here was made with fast builds and straightforward checking in mind.

The design is a coherent whole: a C-shaped surface over a unique-owner, deterministic-memory core, with Lua-style extension mechanisms (dot-call functions, structural interfaces, a user-definable iteration protocol, comptime) and no GC, no exceptions, no pointer arithmetic, no lifetime annotations, and no macros.

---

## 2. Goals, non-goals, anti-goals

### Goals

- **C-like look and feel**: braces, semicolons, type-first declarations, `=` for binding and assignment, standard `if`/`while`/`for`/`switch`/`return`. Instantly readable to a C programmer.
- **Memory safety without a tracing GC**: no use-after-free, no double-free, no dangling references, no data races, no `null`, no undefined behavior.
- **Automatic memory management with deterministic destruction**: no `malloc`/`free`, no allocator parameters, no explicit arenas in ordinary code, no GC pauses.
- **Predictable performance and tight memory usage**: no hidden tracing runtime; refcounting only inside standard containers; unique ownership in ordinary code.
- **Great developer experience**: keywords instead of pointer sigils, no lifetime annotations, no `Fn`/`FnMut`/`FnOnce` zoo, no macros, clean error messages, fast feedback.
- **Small core, broad library**: anything that can be an ordinary function, protocol or library type is not built into the grammar.
- **Fast compilation**: separate package compilation, simple type system, generics checked once, comptime instead of macros, no preprocessor/headers.

### Non-goals

- Chasing maximum bare-metal control at the cost of the language's simplicity (no `unsafe` pointer language in the core; FFI is the boundary and is still to be designed).
- Supporting every programming paradigm or every system-programming corner case.
- Source-level compatibility with any existing language.
- A tracing GC, exception unwinding, or async/await as core language features.

### Anti-goals (would make the result a failure even if it worked)

- A Rust-like surface full of lifetime annotations, `::`, `:=`, `->`, `Box`/`Rc` noise, or borrow-checker fights in routine code.
- Manual memory management (`free`, allocator plumbing, arenas) as the normal way to write code.
- Hidden control flow (exceptions) or hidden runtime pauses (GC).
- A macro or preprocessor language that creates a second language and destroys compile speed.
- A large core full of special cases (built-in container syntax, switch expressions, classes, inheritance, vtables, async coloring).

---

## 3. Constraints

- Memory safety must not depend on a runtime tracing collector.
- Owned values must be destroyed deterministically, with cleanup inserted by the compiler.
- No `null`, no pointer arithmetic, no raw pointers in safe code, no user-written lifetime annotations.
- No undefined behavior: overflow, division by zero, and out-of-bounds indexing are defined (panic).
- Generics must be checkable once and compile separately; packages must cache cleanly and have acyclic dependencies.
- Compile-time execution must be sandboxed and bounded so builds stay predictable.
- No preprocessor, headers, or textual includes.
- No classes, inheritance, or vtables in the core.
- Source stays keyword-driven where C's symbols were confusing; symbols are kept only where they are familiar and unambiguous.

---

## 4. Approaches considered

Big forks were discussed explicitly; chosen directions and rejected alternatives:

| Area | Alternatives considered | Chosen | Why |
|---|---|---|---|
| Memory management | Tracing GC; Rust borrow checker + lifetimes; explicit allocators/arenas; scope ownership + moves | **Unique owner per value; lifetime = owner's scope; compiler inserts drops; no annotations** | GC has runtime/pauses/footprint; Rust's lifetime surface is the DX cost to avoid; explicit allocators are manual memory management in disguise. |
| Syntax style | Rust-like (`::`, `:=`, `->`, `^`); C-like type-first | **C-like type-first; keywords over symbols** | The user's core aesthetic; familiar skeleton, fewer sigils. |
| Copy semantics | Deep copy everything; strict move-only for owned data; copy for plain data + COW std containers + move-only resources | **Copyable-by-default data, COW std containers, move-only resources** | C-like copy behavior without hidden deep copies or partial-move friction; keeps zero-cost unique ownership where it matters. |
| Parameter conventions | C pointers/`*`/`&`; keyword modes | **`inout` / `take` keywords, read-only borrow by default; keywords in signatures only** | Learnable, no pointer folklore; calls stay clean. |
| Methods | Free functions only; methods inside `struct`; dot-call sugar over free functions | **Free functions + dot-call sugar (UFCS)** | No classes/vtables, yet ergonomic calls and user-extensible types. |
| Errors | C error codes + out-params; exceptions; `Result` + `?`; `Result` + `try`/`else` | **`Result<T, E>` + `try` propagation + `try expr catch err { ... }`; catch-local `return` supplies fallback** | Errors are typed values, impossible to ignore, keyword-based, no hidden control flow. |
| Generics | Unconstrained duck typing; macros; structural interfaces | **Angle-bracket generics with named structural interfaces as constraints** | Clean errors, documented requirements, single type-check, cache-friendly; TypeScript-familiar syntax. |
| Closures | Explicit capture lists; Rust-style inferred modes + `Fn` traits; owning closures by default | **Plain closure borrows captures; `move` closure owns them; `=>` arrow syntax** | Local callbacks stay borrow-based and mutate outer state; escaping closures are explicit self-contained values. |
| Modules | File-as-module; directory-as-package | **Directory = package; private by default; `export`; acyclic imports** | Shared package internals across files, parallel/cached compilation, no path spaghetti. |
| Loops | C `for` only; range operator syntax; Lua-style generic iteration | **C `for`/`while` plus `for x in expr` lowered to a user-definable `iterate` protocol; `range(start, end)` as std** | Keeps the C loop; iteration is a library mechanism, not grammar. |
| `switch` | C fallthrough; expression form with arrows | **Statement only, exhaustive, destructuring, no fallthrough; `if x is Pattern` for binding checks** | Lean, safe, no second switch syntax. |
| Compile-time metaprogramming | Hygienic macros; none; comptime | **Comptime evaluation of ordinary functions, bounded and cached; no AST access/macros** | One language, small parser, covers the practical uses, predictable build times. |
| Concurrency | async/await in core; green threads; OS threads + ownership | **OS threads, `move` closures, channels/mutex/`Shared`/`Weak` in std, no async in core** | No function coloring, no runtime/GC, data-race freedom from ownership; async I/O is a library concern. |
| Operators on user types | Primitive-only operators; C++-style overloading; interfaces | **Operators are sugar over std structural interfaces** | Generic code reads naturally (`a < b`) and each operator maps to one named function. |

---

## 5. Design decisions

### 5.1 Surface syntax and feel

- **C-shaped skeleton**: `{ }` blocks, `;` statement terminators, `if`/`else`, `while`, `for`, `switch`, `return`, `struct`, `enum`, `const`.
- **Type first, name second** everywhere: `int count = 0;`, `float distance(Point a, Point b) { ... }`, `Result<Doc, Error> parse(char[] src)`.
- **`=` does all binding and assignment.** No `:=`. A declaration is `Type name = value;`.
- **Mutable by default with explicit `const`**, C-style: `int count = 0; count = count + 1;`, `const int limit = 10;`.
- **Keywords over punctuation**: `inout`, `take`, `move`, `try`, `catch`, `fail`, `is`, `comptime`, `export`, `import`, `as`, `interface`, `static`, `unsafe`, `extern`; no `::`, `:=`, `->`, `^`, `&`/`*` pointer syntax, `#include`, or preprocessor.
- **Familiar symbols kept**: braces, semicolons, arithmetic/comparison/logical operators (C-style `&&`, `||`, `!`), `[]` for arrays/slices and indexing, `<...>` for generic type arguments (the user is also familiar with TypeScript), `=>` for closures.
- **No `null`.** Absence is `Option<T>` (`Some(x)` / `None`), a std enum. No `?` unwrap operator, no `!`, no `??`.
- **No undefined behavior**: integer overflow panics (checked; a wrapping escape hatch lives in std), division by zero panics, array/slice indexing is bounds-checked.
- **Struct definitions** declare a type name directly: `struct Point { int x; int y; }` — no `typedef`, no `struct Point p;` at use sites.
- **Struct literals** are C-like: positional `Point p = { 3, 4 };` or named `Point q = { y = 4, x = 3 };` (named fields use `=`, no dots or colons). Do not mix positional and named fields in one literal. A bare `{ ... }` takes its type from context (declaration, argument, return); the explicit `Point { ... }` form is always legal.
- **Field defaults**: fields may declare comptime-evaluable defaults (`struct Config { int port = 8080; string host; }`). Omitting a field with a default uses it; omitting one without a default is a compile error (`Point p = {};` is rejected, `Config c = { host = "x" };` is accepted). There are no uninitialized or silent zero values.
- **`enum` is a sum type** with payload-carrying variants: `enum Shape { Circle(float radius), Rect(float width, float height), Empty }`.
- **Enum variant qualification**: every variant has a fully qualified dotted path — `Enum.Variant` in the defining package, `package.Enum.Variant` across packages (`geometry.Shape.Circle(2.5)`); exporting an enum exports all its variants, and variants do not pollute the importing package's namespace. Wherever the expected type is known (variable declaration, parameter, return type, struct field initializer, switch/is scrutinee, container element type), a bare `Variant(...)` / `Variant` resolves against that enum's variants, which is why `Some("ada")`, `Circle(2.5)`, and `case Rect(w, h):` work without prefixes. When there is no expected type or a name is ambiguous, the qualified form is required/available.
- **No tuples or multiple returns**: functions return one type; several results use small structs (std supplies `Pair<A, B>`; map iteration yields `Entry<K, V>`); there is no `a, b = f()` form.
- **Lexical details**:
  - Comments: `//` line comments, `/* ... */` block comments (may nest), `///` doc comments attached to declarations for tooling/docs.
  - Numeric literals: decimal, `0x` hex, `0b` binary, `0o` octal, with `_` digit separators (`1_000_000`); floats use `.` or exponent (`3.14`, `1e9`); unary `-` is an operator, not part of the literal; no type suffixes — a literal takes its expected type and must fit, otherwise compile error; untyped defaults are `int` and `float`.
  - Strings and chars: double-quoted UTF-8 `string` literals with C-style escapes (`\n`, `\t`, `\r`, `\\`, `\"`, `\0`, `\xNN`, `\u{...}`); single-quoted `char` byte literals (`'a'`). `true`/`false`. No string interpolation or template literals: formatting is library calls with `%`-style placeholders (`io.println("x = %d", x)`).
  - Identifiers: ASCII letters, digits, underscore; keywords lowercase. Style guide (not compiler-enforced): `PascalCase` types, `snake_case` functions/variables/fields/constants, lowercase package names.
  - Punctuation: semicolons always required; trailing commas allowed in multi-line parameter, argument, enum, and struct-literal lists; braces required for `if`/`else`/`for`/`while` bodies (no brace-less single statements, no dangling `else`).
  - Working source extension: `.luch`; 4-space indentation is the formatting convention (formatter still to be built).

### 5.2 Types and values

- **Primitive types** have explicit widths, not platform-dependent sizes:

  ```
  bool
  char                             // one UTF-8 code unit (a byte)
  int8   int16   int32   int64      // int   = int64
  uint8  uint16  uint32  uint64     // uint  = uint64
  float32 float64                   // float = float64
  ```

- **No implicit numeric conversions.** Explicit conversion uses function-call syntax — no `as` keyword and no C casts:

  ```
  int n = int(f);          // float -> int, truncates toward zero
  float f = float(n);      // widening
  uint8 b = uint8(n);      // narrowing wraps two's complement (defined)
  ```

  Lossy conversions are defined, never UB: integer narrowing wraps (a checked variant lives in std), float-to-int truncates and panics if out of range, int-to-float rounds to nearest. `bool` never converts to or from numbers.
- **Strings**: `string` is UTF-8, immutable, with COW buffer.
- **Arrays and slices**: `int[10]` is a fixed-size owned array; `int[]` is a borrowed slice view (pointer + length with safe semantics, no arithmetic); `List<T>` is the growable std container.
- Other std containers: `Map<K, V>`, `Set<T>`, `string` builders as needed.
- **Operators on user types are sugar over std structural interfaces**:

  ```
  interface Ordered {
      bool less(Self a, Self b);
  }

  T max<T: Ordered + Copyable>(T a, T b) {
      if a < b { return b; }
      return a;
  }

  struct Point { int x; int y; }

  bool less(Point a, Point b) {
      if a.x != b.x { return a.x < b.x; }
      return a.y < b.y;
  }

  Point p = max(pt1, pt2);   // < works on Point because Point satisfies Ordered
  ```

  - `Equatable` (`equal`) gives `==` / `!=`.
  - `Ordered` (`less`) gives `<`, `<=`, `>`, `>=`.
  - Arithmetic interfaces (`add`, `sub`, ...) give `+`, `-`, etc.
  - Each operator is derived from one named function; no arbitrary operator tables.

### 5.3 Memory and ownership

- **Every value has one owner.** The lifetime of a value is the scope of whatever owns it. There is no separate lifetime concept to annotate or infer for owned values.
- **Moves**: returning a value, assigning it to a variable in an outer scope, passing it to a `take` parameter, or embedding it in another value transfers ownership. When the owner dies, the compiler emits destruction for the value and recursively for its fields. The value lives exactly as long as its current owner.
- **Automatic cleanup**: no `free`, no allocator parameters, no `arena_new`/`arena_free`, no required `defer`. Cleanup is inserted by the compiler at scope exit, on early return, and on overwrite.
- **Copyable vs move-only**:
  - Plain-data values (primitives, structs of them) copy like C.
  - A struct is copyable only if all its fields are copyable.
  - `string`, `List<T>`, `Map<K,V>`, `Set<T>` are copyable via **copy-on-write buffers**: copying is O(1) (buffer refcount increment); mutation clones the buffer when shared. Copies behave as fully independent values. COW refcounts are atomic so values can move between threads safely.
  - OS resources (e.g. `File`, sockets, locks) are **move-only** and leave containers via `pop`/`take`/`remove`-style APIs.
  - A plain local declaration follows the type rule: `Point q = p;` copies; `File g = f;` moves.
  - `take` always moves, even for copyable types.
- **No GC and no cycles in ordinary values**: ownership is a tree, so plain values cannot form reference cycles. For genuinely shared/cyclic data, std provides `Shared<T>` (refcounted, atomic, copyable handle) and `Weak<T>` (breaks cycles).
- **No stored borrows in user types / no lifetime annotations**: borrows are temporary, tied to a call or block, and cannot be stored in user-defined structs or fields. There are no user-written lifetimes, no generic lifetime parameters, no `'a`.
- **View values**: slices (`T[]`) and borrowing closures are built-in view values. A local variable may hold a view of a live owner (e.g. `char[] name = doc.title;`), and the borrow checker ties its validity to that owner. User-defined structs cannot hold views (store indices/spans instead); std view-like guard types are compiler-known.
- **Returned views**: a function may return a view derived from its parameters, e.g. `char[] trim(char[] s)`. The returned view borrows from the parameter(s) it derives from; the compiler infers this from the return expression (no annotations), and callers cannot let the result outlive those arguments. A returned view can never point at a local variable or temporary created inside the function.
- **No pointer arithmetic, no raw pointers, no null.**

#### Destructors and resources

- A type gets custom cleanup by defining `drop` in the package that defines the type: `void drop(inout File f) { ... }`. The compiler runs it when the value dies, then drops its fields. Destructors are resolved in the **defining package**, not by call-site structural lookup, so destruction behavior is identical everywhere regardless of imports.
- Any type with a `drop` is **move-only** (copying would clean up twice); structs containing it are move-only too. Std COW containers are the built-in exception: their buffer refcounts decide when the buffer's drop runs.
- Destructors run synchronously, in reverse creation order, on scope exit, early return, `fail`, and overwrite.
- Explicit early release is a consuming function: `void close(take File f) { ... }` — `f` is dropped at the end of `close`; `drop` implementations guard against double release (idempotent), making explicit close-then-drop safe.

  ```
  struct File {
      RawHandle handle;
  }

  void drop(inout File f) {
      if f.handle != INVALID_HANDLE {
          unsafe { os_close(f.handle); }
          f.handle = INVALID_HANDLE;
      }
  }
  ```

### 5.4 Functions, parameters, methods

- **Function definition**: return type first, then name and parameters: `float area(Shape shape) { ... }`.
- **Parameter conventions** (keywords appear only in the signature; call sites are plain):

  | Declaration | Meaning |
  |---|---|
  | `T x` | Read-only borrow. Default. No copy made just to pass an argument; works for copyable and move-only types. Callee cannot mutate or keep it. |
  | `inout T x` | Mutable borrow of the caller's value; caller keeps ownership. |
  | `take T x` | Ownership transfer; caller's variable is moved-from and unusable until reassigned. |

  ```
  int length(char[] s) { ... }                 // read-only borrow
  void scale(inout Point p, float k) { ... }   // mutates caller's p
  void close(take File f) { ... }              // consumes f

  scale(p, 2.0);     // p updated, no & or keyword at the call site
  close(f);          // f unusable afterwards
  ```

- Passing the same variable as two `inout` arguments is a compile error (no aliasing surprises at call boundaries). Return values are owned by the caller and are passed out by value/move.
- **Dot-call is pure sugar over free functions**: if `f`'s first parameter is the receiver type, `x.f(a)` is exactly `f(x, a)`. Receiver conventions follow parameter keywords: plain = read-only, `inout` = mutates `x`, `take` = consumes `x`. No methods live in structs, no classes, no inheritance, no vtables.
- `const` applies to bindings (`const int limit = 10;`); parameters are read-only by default.
- `defer` is not part of the design: cleanup comes from value ownership, and temporary-resource scopes are replaced by value lifetimes. (An explicit scope-exit action construct was not discussed further.)

### 5.5 Errors

- Bugs panic (out-of-bounds, bad index, overflow, explicit `panic`). Exceptions do not exist.
- Recoverable failures are typed values: `Result<T, E>` is a std enum (`Ok(value)` / `Error(e)` conceptually; a function returning `Result<T, E>` returns a `T` value on success and an `E` value on failure).
- **`try expr`** attempts the fallible expression; on failure it returns the error from the enclosing function (which must return a `Result`).
- **`try expr catch err { ... }`** handles failure locally. `err` is an ordinary typed error value in scope only inside the catch block.
- **Catch block semantics**:
  - The catch block's `return value;` supplies the **fallback value** of the whole try/catch expression. It never returns from the enclosing function.
  - If the try/catch value is used, every path through catch must `return` a value of that type; falling off the end or `return;` is a compile error in that position.
  - If the try/catch value is not used (statement position), catch may simply finish with no `return`; execution continues after the statement. `return;` acts as an explicit early exit from the catch block.
  - There is no implicit last-expression value in catch.

  ```
  Result<Doc, Error> parse(char[] src) {
      Token tok = try next_token(src);       // error goes to caller
      if tok.kind != Word {
          return Error.Unexpected(tok.line, "expected a word");
      }
      return Doc { count = tok.length };
  }

  int main() {
      return try run() catch err {
          io.println("failed: %s", err.message);
          return 1;                          // fallback value of the try/catch, returned by main
      };
  }
  ```

  In the top-level shape above, `run` returns `Result<int, Error>`; the catch `return 1` supplies the fallback `int` for the whole try/catch expression, and `main` returns that value. `try` without `catch` can only be used inside a function whose return type is a `Result`.
- **Leaving a function with a failure from inside catch**: because a catch block's `return` is its local fallback, the statement `fail expr;` exits the enclosing function with a failure. The enclosing function must return a `Result` with that error type. It is an ordinary early return of an error value (no exception unwinding); the caller's `try` sees a normal failed `Result`, and local values are destroyed as on any return.

  ```
  Result<Doc, Error> load(char[] path) {
      Doc doc = try parse(read(path)) catch err {
          io.println("parse failed: %s", err.message);
          fail err;                 // leave load() with the failure
      };
      return doc;
  }
  ```

- **Typing rules**:
  - `Result<T, E>` is an ordinary std enum: `enum Result<T, E> { Ok(T), Error(E) }`; it can be constructed explicitly (`Ok(x)`, `Error(e)`) and matched with `switch`/`is`.
  - In a function returning `Result<T, E>`, `return x` where `x: T` is a success and `return e` where `e: E` is a failure, resolved by expected type. If the expression could fit both (e.g. `T` and `E` are the same type, or nested `Result`), it is a compile error and `Ok(...)` / `Error(...)` must be written explicitly.
  - `try expr` requires `expr: Result<T, E>` and an enclosing function returning `Result<U, E>` with the **identical** error type `E`; there is no implicit error conversion. `try` produces `T`. To change the error type, handle it with `try ... catch err { ... fail mapped_error; }`.
  - The catch binder `err` has the error type `E`, moved into the catch block.
- Inside catch, use `switch` for multi-way error handling; error types are ordinary values.

### 5.6 Generics and interfaces

- **Angle brackets** for type arguments: `Result<Doc, Error>`, `List<Point>`, `Map<string, List<Point>>`.
- **Generic parameter goes after the function name** (C#-style): `T max<T>(T a, T b) { ... }`; constraints use a colon and `+`: `T max<T: Ordered + Copyable>(T a, T b)`.
- **Copyability in generics**: copying a value whose type is a type parameter requires `T: Copyable`. `Copyable` is a compiler-recognized marker constraint, satisfied automatically by every copyable type (5.3); it is not a structural interface. Generic code that only moves values needs no `Copyable`, and `take` parameters let a generic consume arguments without it: `T max<T: Ordered>(take T a, take T b)` works for every `T` but consumes the caller's arguments. `List<T>`, `Map<K,V>`, and `Set<T>` are copyable only when their element/key/value types are copyable; `string` is always copyable.
- **Inference at call sites and constructors**: `max(3, 7)` infers `T`; `List<Point> points = List();` infers from the target type.
- **Interfaces** are declarations of required functions, using `Self` for the implementing type:

  ```
  interface Ordered {
      bool less(Self a, Self b);
  }

  interface Printable {
      string to_string(Self self);
  }
  ```

- **Structural satisfaction**: a type satisfies an interface automatically if matching functions (with the same name/signature) are visible; there is no `implements` clause. Example: any `bool less(T, T)` makes `T: Ordered`.
- **Where satisfaction is resolved (no coherence/orphan rule)**: each call/instantiation site resolves the required functions from top-level functions visible there — declarations in the current package plus exported functions of imported packages. There is no global canonical implementation of an interface for a type: two packages may each define their own `less(Point, Point)`, and each generic instantiation uses the witness visible at its call site. Witness function tables (dictionaries) are passed as hidden arguments; cache keys for a generic instantiation include the type arguments and chosen witness functions. If two visible candidates match equally, it is a compile error (ambiguous), resolved by adjusting imports/aliases. Generic bodies are type-checked **once** against the interface, so an exported generic's interface only needs its constraints, not per-type code. Runtime polymorphism is not a core feature; boxed handles/closures can be std mechanisms later.
- Interfaces used in the design: `Ordered`, `Equatable`, arithmetic interfaces, `Copyable` (compiler marker), `Iterable`/`iterate`, `Printable`. Custom cleanup uses the `drop` function convention resolved in the defining package (5.3), not a call-site structural interface.
- **Iteration protocol contract**: `interface Iterable<T> { void iterate(Self self, (T) => bool yield); }`. `iterate` must invoke `yield` synchronously, sequentially, once per element, and must not retain `yield` beyond the call (the read-only callback cannot be stored or returned). `yield` returns `true` to continue and `false` to stop; `iterate` must return promptly after `false` and must not call `yield` again. Std supplies `iterate` for slices, lists, maps, strings, and `range`; users define it for their own types. `iterate` is resolved structurally like any interface.
- **Loop lowering**: `for x in xs { body }` becomes `xs.iterate((x) => { body; return true; })`; `break` returns `false` from the callback; `continue` skips the rest and returns `true`. A `return` (or `fail`) inside the loop body is not a return from the callback: the compiler lowers the loop with a hidden outcome value so `iterate` unwinds back to the enclosing function, which then returns normally; values owned by the loop/body are destroyed on the way out. Nested loops and layered adapters propagate the stop/return outcome.
- **Closures in adapters**: immediate adapters (`each`, eager `map`/`filter` that return containers, `sort`) only call the closure during the call, so plain borrowing closures work. Lazy adapters (`map`, `filter`, `take` iterator types) store their closure; their constructors take an owned function value (`take` closure parameter), so they are built from `move` closures or named functions and can themselves be stored or returned. Callback-style iteration means no iterator value holds an escaping borrowed closure.

### 5.7 Closures and function values

- **Arrow syntax** (TypeScript-familiar):

  ```
  numbers.each((int x) => { sum = sum + x; });
  List<int> doubled = numbers.map((int x) => x * 2);
  ```

  Parameter types are C-style (`int x`) and are omitted when inferred from context, yielding `(x) => x * 2`. Expression bodies and `{ ... }` block bodies both work. A function-value type is written `(int) => int`.
- **Plain closures borrow their captures** (read-only or `inout` as needed; a closure that mutates captured variables borrows them `inout` for the call). They are valid only within the current scope because they point at locals. They are the tool for `each`, eager `map`/`filter`, comparators, and local callbacks.
- **`move` closures own their captures**: `move (x) => x + n`. Copyable captures are copied (COW cheap); move-only captures are taken from the outer variable. `move` closures are self-contained values that can be returned, stored in structs, and sent to threads.
- **Function-value typing**: a function type is `(int) => int`. Plain closures, `move` closures, and references to named functions can all be used as `(int) => int`. A plain closure value carries hidden scope-bound borrows of its captures, so it may be called, passed to functions, and held in local variables or temporary adapters only within the captures' scope; returning it, storing it in a user struct, passing it to a `take` parameter (including `spawn`), or sending it to another thread is rejected by the ownership checker ("closure borrows locals; use a move closure"). An owned function value (`move` closure or named function reference) is an ordinary value: it can be stored, returned, copied when its captures are copyable, moved otherwise, and spawned.
- **Generic code checked once**: a read-only function-value parameter may be called during the call but not stored or returned; storing or returning it requires a `take` parameter. Calling a function value needs no `Copyable`.
- No `Fn`/`FnMut`/`FnOnce` traits, no capture lists, no lifetime annotations.

### 5.8 Control flow and pattern matching

- **`if`/`else if`/`else` and `while`** are C-shaped; conditions must be `bool` (no truthiness).
- **C-style three-clause `for` is kept**: `for (int i = 0; i < n; i++) { ... }`.
- **`for x in expr { ... }`** is protocol-based iteration (see 5.6). `range(start, end)` and `range(start, end, step)` are ordinary std functions returning iterables; there is no `..` or `to` range syntax.
- **`switch` is a statement** (no expression form, no arrow form):
  - No fallthrough; each case ends where the next begins; no `break` needed.
  - Cases may destructure enum variants by position: `case Circle(r):`, `case Rect(w, h):`, `case Empty:`; bindings are scoped to the case.
  - Exhaustive on enums: every variant must be covered or compile error; `default:` is allowed as a catch-all; a fully covered enum needs no `default`. Exhaustiveness is checked for enums only — other scrutinee types (ints, strings, bools) require a `default:`.
  - Literals (`case 0:`, `case "yes":`) and constants work as cases. There are no range patterns and no pattern guards (`case x if x > 0` is out); use `if` inside the case or an `if ... is ...` chain.
  - One case may list several payload-less alternatives separated by commas: `case 0, 1, -1:`, `case "yes", "y":`, `case Empty, Unknown:`. Bindings are not allowed inside a comma list.
  - **Pattern binding ownership**: by default a binding is a read-only borrow of the payload (copyable payloads are copied when assigned to a new owner). To take ownership of a payload, prefix the binding with `take`: `case Some(take f):`, `if opt is Some(take f)`. A `take` binding moves the payload out of the scrutinee, which must be an owned local or temporary; the scrutinee is then partially moved (that payload is gone, remaining fields still drop normally) and cannot be used as a whole afterwards. A match without `take` only borrows the scrutinee, leaving it usable. Destructors never run twice on moved-out payloads.
  - There is no value-producing switch; cases `return` from the function, as in C.
- **`if expr is Pattern { ... } else { ... }`** is the binding check for the common single-case situation:

  ```
  Option<string> name = find_user(id);

  if name is Some(n) {
      io.println("hello %s", n);
  } else {
      io.println("anonymous");
  }

  if shape is Circle(r) {
      io.println("radius = %f", r);
  }
  ```

  - `is` is only an `if` condition pattern, not a general boolean expression and not available on `while`.
  - Patterns: the same single patterns as a case — enum variant with positional bindings, payload-less variant (`None`), literal/constant (`if code is 404`), or `take` binding. No comma alternatives, ranges, or guards.
  - Bindings live only inside the matched block; `else if ... is ...` chains naturally. There is no exhaustiveness check and the `else` branch is optional.
  - Works for every enum; `Option` is not special.

### 5.9 Packages and modules

- **Directory = package**: all `.luch` files in one directory form a package, sharing one namespace and seeing each other's private top-level declarations regardless of file order.
- **Private by default; `export` publishes**: `export struct Point { ... }`, `export float distance(...) { ... }`. Exported structs expose their fields, C-style; private helpers are plain declarations without `export`.
- **Imports** use dotted paths: `import std.io;` exposes the exported names under the last path component (`io.println(...)`). `import geometry as geo;` aliases.
- **No cycles between packages**; within a package file order is irrelevant.
- **No headers, preprocessor, `#include`, or forward declarations**: the compiler reads the imported package's exported interface directly. Exported interfaces are the unit of separate compilation and caching.
- Example layout:

  ```
  geometry/point.luch     (package geometry)
  geometry/shape.luch     (same package)
  main.luch               (imports geometry, std.io)
  ```

### 5.10 Comptime

- **Comptime is compile-time evaluation of ordinary functions**; no AST access, no syntax extension, no macros, no separate macro language.
- `const` initializers are evaluated at compile time when possible; an explicit `comptime` keyword/expression forces a compile-time context where needed:

  ```
  const int[] primes = make_primes(1000);   // evaluated at compile time

  int fib(int n) {
      if n < 2 { return n; }
      return fib(n - 1) + fib(n - 2);
  }

  const int f20 = fib(20);                  // zero runtime cost
  ```

- **What comptime code can use**: the pure language subset — arithmetic, control flow, functions, recursion, generics, structs/enums, fixed arrays, slices, `string`, and std containers (`List`, `Map`, etc.) inside the evaluator. It cannot do I/O, call foreign functions, spawn threads, or read mutable globals; reading `const` globals that are already initialized at compile time is allowed.
- **`const` values**: a `const` declaration requires a compile-time-evaluable initializer and may have any supported type (primitives, strings, structs, enums, fixed arrays, slices, std containers). Compile-time composite values are serialized into the binary's read-only static data; a top-level `const` string or `const int[]` slice is a program-lifetime read-only static view (static promotion, not a temporary borrow).
- **`comptime`**: a `comptime` expression/block forces compile-time evaluation in value position; `const` initializers are implicitly comptime.
- **Budgets and caching**: execution is bounded (step/recursion/memory budget); exceeding it is a compile error pointing at the expression. Comptime results are cached, keyed by the function's identity (package + declaration + package interface version), any type arguments, and argument values; the key also includes the definitions of `const` globals reachable from that function, so changing a const invalidates dependents.
- Comptime handles constants, lookup tables, specialized code, and build-time configuration validation; it does not replace generics or interfaces. Const generic parameters are not part of the design now.

### 5.11 Concurrency

- **OS threads + ownership + message passing**; no `async`/`await` in the core, no green threads, no scheduler runtime.
- **Spawning** accepts only `move` closures: `Thread t = spawn(move () => work(doc));`. Borrowed captures are rejected by the compiler, so a thread can never hold a borrow into another thread's stack.
- Values move between threads like values move between functions. **Channels** (`send`/`receive`), **`Mutex<T>`**, atomics, **`Shared<T>`** (atomic refcount), and `Weak<T>` live in std. COW container buffers use atomic refcounts so copied containers can cross thread boundaries safely (mutation clones).
- **No `Send`/`Sync` marker traits** to learn: the rule is "no borrowed data crosses threads; shared mutation goes through sync primitives." Only `move` closures can be spawned.
- Async I/O / event loops, if wanted, are library mechanisms (thread pools, pollers) and not language features. No function coloring.

### 5.12 FFI and the unsafe boundary

- Lua's C boundary is how a language plugs into the world, so Luch has a small user-facing FFI boundary rather than std-only FFI.
- **`extern "C"` declarations** declare foreign functions; **`export extern "C"`** exposes Luch functions with the C ABI. The exact declaration syntax and ABI type mapping are to be finalized by the builder; they are the only place C types and raw handles appear.
- **Raw handle types** from std represent opaque foreign resources. Raw operations — calling foreign functions, touching raw memory, pointer arithmetic — require an **`unsafe { ... }` expression**. Pointer arithmetic exists only as unsafe intrinsics, never as safe operators.
- Everything outside `unsafe` is checked as usual. A safe wrapper type owns the raw handle, closes it in its `drop` (5.3), and exposes a safe C-like API. Code that never writes `extern`/`unsafe` cannot break memory safety or observe/construct raw pointers and handles.

### 5.13 Globals and program-lifetime values

- **`const` at package scope** is a comptime value: read-only, embedded in static data, no destructor, no runtime initialization.
- **`static` at package scope** is program-lifetime storage restricted to thread-safe owners: `Mutex<T>`, atomics, `Once<T>`, or immutable `Shared<T>`/COW values. A plain mutable global (`int counter = 0;`) is a compile error because any thread could mutate it, which would reopen the data-race hole that ownership closes everywhere else.
- **Initializers of top-level values must be comptime-evaluable**, so there is no static initialization order problem between packages. When global state needs runtime data, use `Once<T>` initialized on first use, or initialize in `main` and pass the value (or a `Shared` handle) down.
- **Statics are not destroyed at exit.** Process-lifetime state lives for the program; the OS reclaims the memory. Anything that must be flushed or explicitly closed is a local owned value in `main`, or has an explicit `shutdown()` in std. Ordinary owned values still drop on scope exit.
- Example:

  ```
  export const int max_connections = 100;          // comptime, read-only

  static Mutex<int> open_connections = Mutex(0);   // program-lifetime, sync-protected

  export void connect() {
      open_connections.lock();   // MutexGuard is a scoped borrow; unlock on drop
      ...
  }
  ```

### 5.14 Compiler architecture (direction)

This is tooling direction, not language semantics; the user delegated these technical choices on condition that they meet the original goals (memory safety, performance, fast builds, good DX).

- **Bootstrap implementation: Rust.** Chosen for memory safety, enums/pattern matching, performance, and compiler-building crates (Cranelift/LLVM bindings, incremental computation, diagnostics, LSP plumbing). Self-hosting Luch is the long-term goal after the language stabilizes.
- **Front end**: hand-written lexer + recursive-descent parser (Pratt for expressions) producing a spanned AST; no parser generator. Name resolution and type checking use bidirectional inference (expected types drive enum variants, struct literals, `List()`), structural interface witness resolution, `Copyable` checks, and generics checked once. The comptime interpreter runs on the typed IR, bounded and cached.
- **Ownership checker**: per-function place-based move/initialization analysis, drop insertion, closure-capture checks, view-lifetime checks, and `inout` aliasing checks; a local dataflow pass, not a global region solver. Lowering to a typed MIR makes everything explicit: witness tables passed, drops inserted, closures become capture structs + function pointers, `for ... in`/`try`/patterns/`take` bindings desugared, `unsafe` blocks marked.
- **Backend**: pluggable. Default fast builds use Cranelift (MIR → CLIF → object files, system linker) for compile speed. Optional `--release` uses LLVM for maximum codegen quality. No C compiler in the normal pipeline. A small Rust runtime library provides allocation/COW refcount intrinsics, panic/bounds/overflow handling, threads/channels/mutex basics, and syscalls; std is written in Luch over those intrinsics; FFI uses the C ABI.
- **Build model**: the compilation unit is the package, producing object code + serialized exported interface metadata; packages compile in parallel along the acyclic dependency DAG. Caches are keyed by source hash + dependency interface hash + compiler version + flags; unchanged packages are not recompiled. Generics are checked once and use hidden witness tables; codegen specializes per `(generic, type arguments)` into a cache so repeated instantiations are not recompiled (an indirect representation may be used first, with specialization added later).
- **Staged delivery intent**: validate the language with the front end + interpreter over a conformance test suite before the native Cranelift backend; then std, package tooling, LSP; self-hosting much later.

### 5.15 Toolchain and developer workflow

- **One `luch` binary** with subcommands: `luch new`, `luch run [file.luch]`, `luch build [--release]`, `luch check`, `luch test [filter]`, `luch fmt`, `luch doc`, `luch lsp`.
- **Package layout and manifest**: a package is a directory of `.luch` files (subdirectories are separate packages). An optional `luch.toml` at the package root holds metadata and dependencies:

  ```
  [package]
  name = "hello"
  version = "0.1.0"

  [dependencies]
  geometry = { path = "../geometry" }
  ```

  Path and git dependencies come first (a registry can come later); `luch.lock` pins exact revisions; builds are deterministic.
- **Builds**: walk the package DAG in parallel; a content-addressed cache keyed by source hash + dependency interface hash + compiler version + flags makes rebuilds of unchanged packages free. `luch build` uses the fast Cranelift path by default; `--release` opts into LLVM. `luch check` runs the front end only. `luch run file.luch` compiles and runs a standalone file.
- **Tests**: test files use the extension **`.lucht`** (e.g. `parse.lucht`) and are ignored by `build`/`run`/`doc`; `luch test` compiles all `.lucht` files of the package into a test binary.
  - Every top-level zero-parameter `void` function in a `.lucht` file is a test case — no `test_` prefix or annotation. Functions with parameters or non-void returns are ordinary helpers and are not run as tests.
  - Test files live in their own namespace, separate from the package's namespace, so a test may share a name with the function it tests (e.g. `void parse()` in `parse.lucht`). The containing package under test, including its package-private declarations, is in scope under its package name:

    ```
    // parser/parse.lucht
    import std.test;

    void parse() {                        // test case
        Doc d = parser.parse("42");       // parser = package under test
        assert_eq(d.count, 42);
    }
    ```

  - Tests run in parallel by default; failures report the test name, file/line, and expected vs actual. An optional filter selects tests by name. Assertions come from `std.test` (`assert`, `assert_eq`, ...); an assertion failure or panic fails the test.
- **Formatter**: `luch fmt` is canonical with no configuration knobs (Go-style): 4-space indentation, normalized spacing and trailing commas, comments preserved. Editors run the same formatter through the LSP.
- **Docs**: `luch doc` generates a static HTML site offline from `///` doc comments and exported interfaces.
- **Editor server**: `luch lsp` (stdio) reuses the front end: diagnostics, format-on-save, completion, go-to-definition, rename, hover showing signatures with `inout`/`take` conventions, and inlay hints for inferred types and implicit copies/moves. No separate index; parser error recovery keeps it responsive.

---

## 6. Standard library surface (as established)

- **Prelude (always in scope, no import)**: primitives, `string`, `char`, `Option<T>` (`Some`/`None`), `Result<T, E>` (`Ok`/`Error`), `List<T>`, `Map<K, V>`, `Set<T>`, `Shared<T>`, `Weak<T>`, `range`.
- **Imported explicitly**: `import std.io;` (`io.println`, ...) and the other std modules (io/thread/sync/fs/time/etc.); the exact module list and signatures are left to the builder.
- **Other types**: `Thread`, `Channel<T>`, `Mutex<T>`, atomics, `Once<T>`, `File`, `Pair<A, B>`, `Entry<K, V>`, raw handle types for FFI.
- **Interfaces**: `Ordered`, `Equatable`, arithmetic interfaces, `Printable` (`to_string`), `Iterable`/`iterate` protocol, `Copyable` marker.
- **Functions**: `range(start, end[, step])`, `spawn`, `channel`, `panic`, conversions (`int(x)`, `float(x)`, ...), `parse_int`-style helpers, `Option` helpers such as `unwrap_or(default)`, eager and lazy iterator adapters (`map`, `filter`, `take`), container methods via dot-call (`push`, `pop`, `remove`, `len`, etc.).
- **Errors are typed per operation**: each fallible std function has its own error enum implementing `Printable`; there is no universal exception/error base class. Callers `switch` on the error kind; wrapping maps with `try ... catch err { fail MyError.Wrapped(err); }`.
- **Formatting and printing** go through `Printable` and `%`-style placeholders in library calls (`io.println`); there is no macro-based formatting. Compile-time checking of placeholders via comptime is an implementation option, not required.
- Exact signatures, error types, and module layout are left to the builder.

---

## 7. Worked example

```
import std.io;

struct Point {
    int x;
    int y;
}

bool less(Point a, Point b) {
    if a.x != b.x { return a.x < b.x; }
    return a.y < b.y;
}

enum Shape {
    Circle(float radius),
    Rect(float width, float height),
}

float area(Shape shape) {
    switch shape {
    case Circle(r):
        return 3.14159 * r * r;
    case Rect(w, h):
        return w * h;
    }
}

int main() {
    Point p = { 3, 4 };
    Point q = { 0, 0 };
    io.println("p < q: %b", p < q);

    Shape s = Circle(2.5);
    io.println("area: %f", area(s));

    int sum = 0;
    for i in range(0, 10) {
        sum = sum + i;
    }

    Option<string> name = Some("ada");
    if name is Some(n) {
        io.println("hello %s", n);
    } else {
        io.println("anonymous");
    }
    return 0;
}
```

---

## 8. Open questions (left to the builder)

All language-design and toolchain-direction decisions are settled. What remains are implementation-level details explicitly left to the builder:

- Exact std module list and signatures, container method names, `Option`/`Result` helper surface, error enum names per module.
- Exact `extern "C"` declaration syntax, ABI type mapping, raw-handle type names, and unsafe intrinsics.
- Whether format placeholders are compile-time checked.
- Formatter output details, CLI flag names, cache directory locations, and exact diagnostic wording.

---

## 9. Calls made during the builder check

A reviewer read the document as a builder and raised gaps. These were settled in the sections above as **designer calls**, and the user approved them together with the rest of the document:

1. **Copyability in generics**: copying a type-parameter value requires `T: Copyable` (a compiler-recognized marker constraint); `take` parameters avoid the requirement. `List<T>`/`Map<K,V>`/`Set<T>` are copyable only when their element types are.
2. **Interface resolution**: structural satisfaction is resolved per call/instantiation site from visible functions (current package + imported exports); no coherence or orphan rule; witness tables are passed as hidden arguments; equally matching visible candidates are an ambiguity error.
3. **Closure values**: `(int) => int` covers plain closures, `move` closures, and named functions. Plain closures carry hidden scope-bound borrows and cannot be returned, stored in user structs, passed to `take` parameters, or sent to threads. Eager/immediate adapters accept plain closures; lazy adapters store closures, so they take owned function values (`move` closures or named functions). Generic bodies may call a read-only function parameter but may store/return only a `take` one.
4. **Returned views**: functions may return slices/views derived from parameters (provenance-based inference, no annotations); returned views can never point at locals; user structs cannot store views (use spans/indices); std guard types are compiler-known.
5. **Result typing and error propagation**: `Result<T, E>` is an ordinary enum with `Ok(T)`/`Error(E)`; bare `return` is resolved by expected type (ambiguous cases require explicit `Ok`/`Error`); `try` requires an identical error type; `fail expr;` leaves the enclosing Result-returning function with a failure — necessary inside catch, where `return` is the local fallback.
6. **Iteration contract/lowering**: `iterate` calls `yield` synchronously and must not retain it; `break`/`continue` map to the callback's false/true; `return`/`fail` inside a `for ... in` loop are lowered via a hidden outcome value so the enclosing function returns after unwinding, with normal destruction; nested loops/adapters propagate the outcome.
7. **Pattern binding ownership**: bindings borrow payloads by default; `take` patterns (`case Some(take f):`, `if opt is Some(take f)`) move payloads out and partially move the scrutinee; remaining fields still drop exactly once.
8. **Comptime scope**: compile-time code can use the pure language subset including strings, containers, and slices; `const` may have any supported type and is embedded as read-only static data (top-level const slices are program-lifetime static views); `comptime` forces evaluation in value position; budget overruns are compile errors; caches key on function identity, type arguments, argument values, and reachable `const` definitions.

---

## 10. Summary of what is settled vs. open

Settled: surface syntax and C-like feel; memory model (unique owner, scope lifetimes, moves, automatic drops, copyable/COW/move-only split, no GC, no allocator syntax, no lifetime annotations, returned views); destructors/resources (`drop` in the defining package, move-only types, consuming `close`); parameters (`inout`/`take`/borrow by default, signature-only); dot-call methods; errors (`Result` with `try`/`catch`, catch-local `return` fallback, `fail`); generics (angle brackets, structural interfaces, `Copyable`, operator sugar, call-site witness resolution); closures (arrow, borrow default, `move` capture, owned vs borrowing function values); control flow (C `for`/`while` + protocol `for ... in`/`range`; statement `switch` with exhaustive destructuring, no fallthrough, comma alternatives; `if ... is ...` binding; `take` pattern bindings; no ranges/guards); packages (directory, `export`, acyclic imports); enum variant qualification (expected-type resolution + `package.Enum.Variant`); comptime (bounded pure evaluation, no macros, static const data); concurrency (threads, move closures, channels, no async in core); globals (`const` comptime values + `static` sync-owning types only, comptime initializers, no static destruction); FFI (`extern "C"`, raw handles, `unsafe { ... }`, safe `drop`-owning wrappers); primitives and types (sized integers/floats, `char`, no implicit conversions, explicit function-call conversions, no null, `Option`); struct literals (positional or named with `=`, comptime field defaults, no tuples); lexical rules (comments, literals, strings without interpolation, identifiers, punctuation); prelude and std surface (prelude types, typed per-operation errors, `Printable` formatting).

Also settled: compiler architecture (Rust bootstrapped compiler, hand-written front end, per-function ownership checker, typed MIR, Cranelift default + optional LLVM release backend, package-level parallel caching) and toolchain (single `luch` binary, TOML manifest, `.lucht` test files with unprefixed test functions, canonical formatter, offline docs and LSP) — §5.14–5.15.

Open: only builder-level implementation details — exact std/runtime signatures, module list, error enum names, exact `extern "C"`/raw-handle syntax, formatter/CLI/diagnostic details (§8).
