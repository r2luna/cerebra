# The CRAP gate

Cerebra gates its library code on **CRAP** (Change Risk Anti-Patterns, from
[crap4j](https://www.artima.com/weblogs/viewpost.jsp?thread=210575)): a function that is both
complex and poorly tested is risky to change. 100% line coverage (ADR 0003) keeps every line
run; CRAP adds that the branching of a function must be small enough for those runs to mean
something. Decisions are recorded in ADR 0012 (D11).

```text
CRAP(f) = complexity(f)² × (1 − coverage(f))³ + complexity(f)
```

A gated function fails above **30**. A fully covered function scores its complexity, so the
gate also caps complexity at 30; an uncovered one fails from complexity 6.

## Running it

The gate reads the lcov file the coverage step already writes, so the suite runs once:

```shell
cargo llvm-cov nextest --workspace --lcov --output-path lcov.info --fail-under-lines 100 \
  --ignore-filename-regex 'cerebra-macros/src/lib\.rs|examples/|tools/'
cargo run -q -p cerebra-crap -- --fail
```

| Flag | Meaning |
| --- | --- |
| *(none)* | Print the 20 riskiest functions and exit 0 |
| `--top N` | Print the `N` riskiest |
| `--report` | Print every function and exit 0 |
| `--fail` | Print the gated functions over the threshold, and exit 1 if there are any |
| `--json` | Print a versioned JSON report (`"schema": "cerebra.crap/1"`) instead of a table |
| `--threshold N` | The threshold, `30` by default |
| `--include GLOB` | The files to score (repeatable); by default `crates/*/src/**/*.rs`, `examples/**/*.rs` and `tools/**/*.rs` |
| `--gate GLOB` | The files the gate applies to (repeatable); by default `crates/cerebra/src/**` and `crates/cerebra-macros/src/**` |
| `--lcov PATH`, `--root DIR` | Where the lcov file and the workspace are; `lcov.info` and `.` by default |

Examples, tools and tests are scored but never gated. Globs take `**` (any segments), `*` and
`?` (within a segment).

## Complexity

McCabe's cyclomatic complexity, counted over the `syn` AST (`tools/crap/src/complexity.rs`). A
**unit** is a free function, an impl or trait method with a body, or a function in a module. It
starts at 1 and adds one for each:

| Construct | Counts |
| --- | --- |
| `if`, `if let` (so each `else if`) | 1 |
| `let .. else` | 1 |
| `match` | its arms − 1 |
| `while`, `while let`, `for`, `loop` | 1 |
| `&&`, `\|\|` | 1 each |
| `?` | 1 |

- Closures, `async` blocks and nested blocks fold into their function.
- A function item nested in another is a unit of its own (`outer::inner`).
- Test code (`#[test]` functions, `#[cfg(test)]` modules) isn't scored.
- Macro bodies are opaque to `syn`: `matches!`, `assert!` and `quote!` count nothing. Expansion
  logic lives in plain functions anyway (ADR 0003), where it counts.

## Coverage

Per line, from `DA:` records of the lcov file, restricted to the function's lines (its first to
its last). A function without an instrumented line counts as covered: there is nothing to run.
A file the lcov doesn't have at all (not compiled into the tests: `cfg(fuzzing)` code, or the
proc-macro entry points the coverage excludes) is reported with coverage `n/a` and isn't gated.

## When a function fails

Split it, don't raise the threshold. Move a branch into a named helper that says what it decides,
and give it a test of its own; the split functions are listed in ADR 0012 (D11). Clippy's
`cognitive_complexity` and `too_many_lines` (`clippy.toml`) catch the same functions earlier,
while writing them.
