# Cerebra

Cerebra ports the PHP Laravel package Brain (Workflow → Actions, Queries, sensitive
data, lifecycle events, introspection commands) to [Laravel Rust](https://laravel.com/rust/).
It's a port of the *model*, not a line-by-line translation. **Brain's workflows are Cerebra's
procedures** (ADR 0011): in this codebase "workflow" means only Laravel Rust's durable
workflows, which a durable procedure runs on (its generated `<Name>Workflow` adapter).

- `PLAN.md` is the source of truth for scope and phases.
- `docs/adr/` records design decisions. Read `0001-design.md` before touching macros or the
  runtime: it records what Laravel Rust 0.1.4 does and doesn't allow.
  `0004-queues.md` records queued actions, `Procedure::dispatch` and their events.
  `0005-durable.md` records durable procedures (`#[cerebra::procedure(durable)]`): the Laravel
  `#[workflow]` adapter, step names, replay rules and redaction of stored workflow rows.
  `0006-config-provider.md` records `CerebraConfig`, the provider, the log listeners and the
  `422` rendering of `InvalidPayload`.
  `0007-console.md` records the generators, `cerebra:show` and `cerebra:run`.
  `0008-v2-runtime.md` records v2 batch 1: the remaining job options, `dispatch_with`, the job
  in the companion module (`<action>::Job`), the durable step-list check and `workflow:retry`
  re-announcing `ProcedureError`.
  `0009-v2-console-sensitive.md` records v2 batch 2: `cerebra:show` groups, the generators'
  module scanner (`console/modules.rs`) for `#[path]` and inline modules, the `cerebra:run`
  model picker (`#[payload(model = ..)]`), why `SensitiveString` keeps its bindings, and
  nested payload secrets.
  `0010-v2-durable-payloads.md` records v2 batch 3: flattened nested durable procedures (and how
  older runs keep their layout), `cerebra::fatal`/`retry_after` through redaction, the
  `cerebra:follow-ups` acknowledgement, payload reuse (`payloads = [..]`, `#[payload(get = ..)]`)
  and `cerebra::JobFailure`.
  `0011-rename-procedure.md` records the rename of Cerebra's workflows to procedures. ADRs
  0001–0010 keep the old name as history.
  `0012-security-quality-ai.md` records the security audit's fixes (envelopes opened only in
  `Stored`, panics caught, the redaction matcher and its caps), the property, data-quality and
  fuzz tests, supply-chain checks, `cerebra:show --json`, `cerebra:install` and the CRAP gate.
  `0013-config-matrix.md` records the configuration matrix, the name rules and their refusals,
  and introspection in every layout.
  `0003-core-runtime.md` records the sync runtime's decisions (validation, cancel, events,
  run context, `Inject<T>` parameters, coverage policy). `0002-sensitive.md` records
  sensitive data: the types, keys, redaction and the encrypted `Stored<T>` form.

## Layout

```
Cargo.toml                 workspace (pins laravel-rust = "=0.1.4")
crates/cerebra/            runtime crate users depend on (provider, config, runner, console)
crates/cerebra-macros/     proc macros, re-exported as #[cerebra::action|procedure|query]
crates/cerebra/stubs/      the generators' templates (make:procedure|action|query)
crates/cerebra/skills/     the `cerebra` skill for coding agents, which `cerebra:install` copies
crates/cerebra/tests/      integration tests; `properties.rs`, `data_quality.rs`, `audit.rs`,
                           `leak_sweep.rs` hold the security and data guarantees (ADR 0012)
examples/demo-app/         a Laravel Rust app using Cerebra end to end (workspace member, CI e2e)
docs/adr/                  architecture decision records
docs/ai/reference.md       the API cheat sheet for agents, and the `cerebra:show --json` schema
docs/crap.md               the CRAP gate
fuzz/                      cargo-fuzz targets (own workspace, nightly; fuzz/README.md)
tools/crap/                the CRAP gate's tool (workspace member, unpublished)
deny.toml                  cargo-deny: advisories, licenses, bans, sources
llms.txt                   the index for language models
examples/cerebra-todo/     a visual Inertia app (own workspace, `laravel dev`)
docs/coming-from-brain.md  the PHP → Rust migration guide
docs/upstream/             drafts of issues for Laravel Rust (not filed)
README.md                  the workspace's and the `cerebra` crate's readme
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
cargo llvm-cov nextest --workspace --lcov --output-path lcov.info --fail-under-lines 100 \
  --ignore-filename-regex 'cerebra-macros/src/lib\.rs|examples/|tools/'
cargo run -q -p cerebra-crap -- --fail        # the CRAP gate, on that lcov.info (docs/crap.md)
RUSTDOCFLAGS='-D warnings' cargo doc --no-deps -p cerebra-macros -p cerebra --features cerebra/sqlite
cargo deny check                               # advisories, licenses, bans, sources (deny.toml)
typos
```

Then run plain `cargo test --workspace` 20 times in a row (the flake loop, below). The fuzz
targets build and run with nightly: `cargo +nightly fuzz run envelope -- -max_total_time=60`
(fuzz/README.md).

- After changing a generator, a stub or `cerebra:show`, also build every configuration:
  `cargo test -p cerebra --test matrix -- --include-ignored` (tests/matrix.rs, CI job `matrix`,
  ADR 0013). The first run builds `laravel-rust` into `target/cerebra-matrix/` (minutes).
- A function over CRAP 30 fails the gate: split it, don't raise the threshold. Clippy's
  `cognitive_complexity` (20) and `too_many_lines` (100) are on (`clippy.toml`); allow them
  only on a test made of one assertion per case, with a reason.
- Every guarantee about secrets has a property test (`tests/properties.rs`) and a sweep over
  every sink (`tests/leak_sweep.rs`). Add to them when adding a place a secret can go.

Coverage notes (ADR 0003):

- `cerebra-macros/src/lib.rs` holds only the `proc_macro` entry points, which can't run
  outside the compiler. Put expansion logic in the other modules and unit-test it there.
- llvm-cov counts the **best single instantiation** of a generic function, not the union of
  all of them. Keep branching logic in non-generic helpers (see `runner::validated`).
- Code inside `inventory::submit!` statics isn't counted reliably. Don't put logic there.
- A non-generic function is compiled once for the lib's unit tests and once for the
  integration tests, and coverage takes the better copy, not their union. Cover all of a
  function's branches from one side (see `runner::tests`).
- `laravel::db::migrations!` may be expanded only once per test crate; wrap it in a helper
  (`tests/sensitive.rs`, `storage_migrations`).
- Check flakiness with plain `cargo test --workspace` in a loop too, not only nextest: nextest
  runs each test in its own process, while `cargo test` runs a binary's tests on parallel
  threads. Real-database tests use `tests/common/database.rs`: a
  `TempDatabase` named with an `AtomicU64` counter, owned by the application as a service
  instance and deleted on drop, so runs leave no file in the temp directory (`on_a_file`). Tests that
  install a `tracing` subscriber for a library span go in a test binary of their own
  (`tests/tracing.rs`, ADR 0003 D9).
- `tests/ui/*.stderr` (trybuild) depend on the compiler version. Regenerate them with
  `TRYBUILD=overwrite cargo test -p cerebra --test ui` and review the diff.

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
- Sensitive data (ADR 0002): use `SensitiveString` / `Sensitive<T>`, never a plain `String`
  for a secret. Anything Cerebra queues or stores durably (inputs **and** durable step
  outputs) must be serialized as `cerebra::Stored<P>` (encrypted); plain serialization
  redacts, and `snapshot()` is for diagnostics only. Errors handed to Laravel's queue or
  workflow engine must be redacted (ADR 0002 D7). Never log `Payload::__secrets()`. Don't
  reintroduce thread-wide serialization modes: sensitive values reveal themselves only
  through the walker's one-shot token (ADR 0002 D4).
- Queues (ADR 0004): a queued action's generated job holds `Stored<P>` and the dispatching
  run, and must hand Laravel a redacted error. Real-queue tests use a SQLite file with
  `QUEUE_CONNECTION=database`, run `migrate`, then `queue:work --stop-when-empty` (add
  `--queue=…` for non-default queues; see `tests/queue.rs`).
- Durable procedures (ADR 0005): the driver does no I/O outside `run.step` (events too), a
  step records the payload as `Stored<P>`, and every error handed back goes through
  `durable::handed`. Real-store tests use `WORKFLOW_STORE=database`; tests that span two
  applications share an `APP_KEY` and move the frozen clock with `travel`.
- Logging (ADR 0006): log listeners write only what events carry (redacted snapshots and
  messages), never a payload. Log tests use a capturing `tracing` layer in a test binary of
  their own (`tests/logging.rs`).
- Console (ADR 0007): generators render `crates/cerebra/stubs/*.stub`. After changing a
  stub, regenerate the golden files with `CEREBRA_BLESS=1 cargo test -p cerebra --test
  generated` and review the diff; the test compiles them. Console tests use a
  `TempDirectory` (`tests/common/directory.rs`) as the base path, owned by the application.
- Laravel's `#[job]`, `#[workflow]`, `Queueable` and `Newtype` reject generic types. Generate
  a concrete wrapper per action or procedure and call generic runtime functions from it
  (ADR 0001, Q4 and Q5).

## Docs

- The Rust examples of `README.md` and `docs/coming-from-brain.md` are doctests
  (`ReadmeDoctests`, `ComingFromBrainDoctests` in `crates/cerebra/src/lib.rs`). Keep them
  compiling, and keep them free of hidden `#` lines: GitHub and crates.io show those.
- `cerebra` alone needs a driver feature to build (`--features sqlite`), since Laravel Rust
  0.1.4 doesn't build with only `database` (`docs/upstream/laravel-rust-database-feature.md`).
- Only `cerebra` and `cerebra-macros` opt in to crates.io. The workspace default keeps other
  packages private (CONTRIBUTING.md, "Releasing").

Read the real docs instead of guessing. The version-matched Markdown guides ship inside the
crate: `$(ls -d ~/.cargo/registry/src/*/laravel-rust-0.1.4)/docs/`. They're also online at
`https://laravel.com/rust/docs/<page>.md`. Cite the page when a design choice depends on it.

## Naming

- Crates are `cerebra` and `cerebra-macros`. Macros are `#[cerebra::action]`,
  `#[cerebra::procedure]` and `#[cerebra::query]`.
- Commands are `cerebra:show`, `cerebra:run` and `make:procedure|action|query`. Env vars are
  `CEREBRA_*`.
- Never use the `laravel-` prefix or the name "brain" for anything new.

## Out of scope

Don't port PHP Brain's deprecated parts: `Process`, `Task`, `brain:migrate`, `brain:eject`.

## Working rules

- `.reference/brain` is read-only. Use it to understand behaviour and to port test cases,
  not to copy structure.
- Work on a branch. Don't push, publish crates or claim names without the maintainer's OK.
