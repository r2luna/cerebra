# Cerebra

Cerebra ports the PHP Laravel package Brain (Workflow → Actions, Queries, sensitive
data, lifecycle events, introspection commands) to [Laravel Rust](https://laravel.com/rust/).
It's a port of the *model*, not a line-by-line translation.

- `PLAN.md` is the source of truth for scope and phases.
- `docs/adr/` records design decisions. Read `0001-design.md` before touching macros or the
  runtime: it records what Laravel Rust 0.1.4 does and doesn't allow.

## Layout

```
Cargo.toml                 workspace (pins laravel-rust = "=0.1.4")
crates/cerebra/            runtime crate users depend on (provider, config, runner, console)
crates/cerebra-macros/     proc macros, re-exported as #[cerebra::action|workflow|query]
docs/adr/                  architecture decision records
.reference/brain/          read-only PHP Brain snapshot (git-ignored, never edit or commit)
spike/                     throwaway Phase 0 spike (git-ignored)
```

## Verification

Run all of these before handing off a change:

```shell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo nextest run --workspace --all-targets   # or: cargo test --workspace
cargo test --workspace --doc
cargo llvm-cov nextest --workspace --fail-under-lines 100
typos
```

The Rust toolchain version comes from `mise.toml`. Tests use in-memory SQLite
(`DATABASE_URL=sqlite::memory:`), so no database server is needed.

## Laravel Rust conventions (not PHP habits)

- `cerebra` is a lib crate on `laravel-rust` with `default-features = false`. Enable only the
  features it needs (`database`). Test-only features go in `[dev-dependencies]`.
- Integration goes through `impl ServiceProvider for CerebraServiceProvider`, with
  `config.discover(env!("CARGO_CRATE_NAME"), env)` and `app.discover(env!("CARGO_CRATE_NAME"))`.
- Config is `#[derive(Section)]` with `#[env("CEREBRA_…", default = …)]`.
- Commands are `#[command("…")] pub async fn`. Events use `#[derive(Event)]` and `#[listener]`.
  Jobs use `#[derive(Queueable)]` and `#[job]`. Transactions use `db::transaction`. Logging
  uses `tracing`. Tests use `#[laravel::test]`.
- Macro output refers to `::laravel::…` and `::cerebra::…` by absolute path. Laravel's own
  macros expand to `::laravel::…`, so user crates must have `laravel-rust` as a dependency.
- Laravel's `#[job]`, `#[workflow]`, `Queueable` and `Newtype` reject generic types. Generate
  a concrete wrapper per action or workflow and call generic runtime functions from it
  (ADR 0001, Q4 and Q5).

## Docs

Read the real docs instead of guessing. The version-matched Markdown guides ship inside the
crate: `$(ls -d ~/.cargo/registry/src/*/laravel-rust-0.1.4)/docs/`. They're also online at
`https://laravel.com/rust/docs/<page>.md`. Cite the page when a design choice depends on it.

## Naming

- Crates are `cerebra` and `cerebra-macros`. Macros are `#[cerebra::action]`,
  `#[cerebra::workflow]` and `#[cerebra::query]`.
- Commands are `cerebra:show`, `cerebra:run` and `make:workflow|action|query`. Env vars are
  `CEREBRA_*`.
- Never use the `laravel-` prefix or the name "brain" for anything new.

## Out of scope

Don't port PHP Brain's deprecated parts: `Process`, `Task`, `brain:migrate`, `brain:eject`.

## Working rules

- `.reference/brain` is read-only. Use it to understand behaviour and to port test cases,
  not to copy structure.
- Work on a branch. Don't push, publish crates or claim names without the maintainer's OK.
