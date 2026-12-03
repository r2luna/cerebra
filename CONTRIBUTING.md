# Contributing

Contributions are welcome, and are accepted via pull requests. Please review these
guidelines before submitting any pull requests.

## Process

1. Fork the project.
1. Create a new branch.
1. Code, test, commit and push.
1. Open a pull request detailing your changes.

## Guidelines

- Read [`AGENTS.md`](AGENTS.md): the layout, the conventions of Laravel Rust that Cerebra
  follows, and the checks every change passes.
- Read the ADR for the area you change in [`docs/adr/`](docs/adr). A change to a decision
  updates its ADR.
- Send a coherent commit history, making sure each commit in your pull request is meaningful.
- You may need to [rebase](https://git-scm.com/book/en/v2/Git-Branching-Rebasing) to avoid
  merge conflicts.
- Cerebra follows [SemVer](https://semver.org/). Record your change in
  [CHANGELOG.md](CHANGELOG.md), under `Unreleased`.
- Never put a secret in a plain `String`: use `SensitiveString` or `Sensitive<T>`
  (ADR 0002).

## Setup

Clone your fork. The Rust version comes from `mise.toml`:

```shell
mise install
cargo build --workspace
```

The tests use in-memory SQLite, so no database server is needed.

## Lint

Format and lint your code:

```shell
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
typos
```

## Tests

Run all tests:

```shell
cargo nextest run --workspace --all-targets
cargo test --workspace --doc
```

Check coverage, which must stay at 100% of lines:

```shell
cargo llvm-cov nextest --workspace --lcov --output-path lcov.info --fail-under-lines 100 \
  --ignore-filename-regex 'cerebra-macros/src/lib\.rs|examples/|tools/'
```

Then the CRAP gate, on that `lcov.info`: no function of `crates/` may score over 30
([docs/crap.md](docs/crap.md)). Split a function that does, rather than raising the threshold:

```shell
cargo run -q -p cerebra-crap -- --fail
```

Check the dependencies (advisories, licenses, bans, sources; `deny.toml`):

```shell
cargo deny check
```

The fuzz targets need nightly: see [fuzz/README.md](fuzz/README.md).

Build the documentation as docs.rs does:

```shell
RUSTDOCFLAGS='-D warnings' cargo doc --no-deps -p cerebra-macros -p cerebra --features cerebra/sqlite
```

The README's and the migration guide's Rust examples are doctests: keep them compiling.

## Releasing

Only the maintainer releases. A release:

1. moves the `Unreleased` entry of the changelog to its version;
1. sets `publish = true` in the workspace's `Cargo.toml` (it is `false`, so nothing is
   published by accident);
1. publishes `cerebra-macros`, then `cerebra`, with `--features sqlite` (Laravel Rust 0.1.4
   needs a driver to build: `docs/upstream/laravel-rust-database-feature.md`).
