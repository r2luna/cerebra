# Changelog

All notable changes to Cerebra are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and Cerebra follows
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.1.0] - 2026-12-04

First public release of Cerebra for Laravel Rust 0.1.4.

### Examples

- [Cerebra To-do](examples/cerebra-todo) shows live runs, cancellations, redacted payloads,
  queued retries, and durable completion in an Inertia dashboard.
- [Cerebra Blog](examples/cerebra-blog) shows domain-based procedures, signed subscriptions,
  scheduled publishing, and a durable announcement that resumes from a failed batch.

### Every configuration tested (ADR 0013)

#### Added

- `tests/matrix.rs`: every combination of `CEREBRA_ROOT` (unset, a root, the renamed `cerebra`
  root), `CEREBRA_USE_DOMAINS` and `CEREBRA_USE_SUFFIX`, plus custom suffixes and a nested root,
  generated into one crate and compiled with Cargo in CI (job `matrix`).
- `cerebra:show --json` reports each item's `domain` and `group`, and the `module` of actions and
  queries.

#### Fixed

- `cerebra:show` took a domain named `<root>_app` for the root under any root; only a root that
  is renamed (`cerebra`, `laravel`, `serde`) is written as `<root>_app`.
- `CEREBRA_ROOT=./logic` and `logic/.` are `logic` (`./logic` was refused).
- A domain typed but empty in `snake_case`, such as `__`, is an invalid name, not a missing one.

#### Changed

- The generators refuse, saying what to write instead: Rust keywords (now every reserved one),
  a leading digit, non-ASCII names, nested domains, a procedure named like a prelude item it
  imports (`Procedure`, `Steps`, `Flow`, ..., which didn't compile), and a suffix setting that
  can't end a Rust name.

### Security, data quality and AI tooling (ADR 0012)

#### Security

- **Envelopes are only opened when Cerebra restores what it stored** (audit H1): a
  `$cerebra_sensitive` envelope in any other input, such as an HTTP body or `cerebra:run`, is
  refused and never decrypted, so the server can't be used to read or replay a ciphertext
  taken from a jobs or workflow table.
- **Restoring is strict** (L3): a plain value where a stored secret's envelope belongs is
  refused, and a job row's `step_key` is never read back.
- **Panics are errors** (M1): a panic in a step, a queued action, a dispatched procedure or a
  `failed` hook is caught, announced as `ActionError` and redacted, instead of reaching
  `failed_jobs` as it was. A sync `run` returns it as an error.
- **Redaction** (M2, M3, L1, L4) finds each secret as `{:?}` and JSON quote it, in other Unicode
  forms and in any case, and numbers widened, in exponent form and in hex. It hides every byte
  overlapping secrets cover, one marker per run, and never rescans its own markers, so it is
  idempotent. It uses one matcher per message set, and withholds the message past fixed caps
  (fail closed) instead of taking seconds.
- The field names of a `422` are redacted too (L2).
- Debounce digests use an HKDF subkey of `APP_KEY`; `SensitiveString::ct_eq` compares in
  constant time; `cerebra:run`'s history is written owner-only (0600) and atomically.

#### Added

- `cerebra:show --json`: the registry as JSON, `"schema": "cerebra.registry/1"`.
- `cerebra:install`: installs Cerebra's skill for coding agents in `.agents/skills/cerebra/` and
  a section of `AGENTS.md`.
- The `cerebra` skill, `llms.txt`, and `docs/ai/reference.md`.
- Property tests, data-quality tests, a cross-sink leak sweep, fuzz targets (`fuzz/`),
  `cargo deny`, and the CRAP gate (`tools/crap`, docs/crap.md) in CI.

#### Fixed

- The generators' module scanner read a leading shebang line (`#!...`) as code: a `/*` or a
  `"` in it hid every module after it (found by fuzzing).

#### Changed

- Adjacent secrets in a message are now one `[redacted]`, not two.
- `cerebra:run` asks again for a yes/no answer it can't read, instead of taking it as `false`.
- Compile errors of the macros say what to write.

### Workflows are now procedures (ADR 0011)

#### Changed

- **Cerebra's workflows are procedures**, so that "workflow" means only Laravel Rust's durable
  workflows: `cerebra::Procedure`, `#[cerebra::procedure]`, `registry::procedures()`,
  `ProcedureInfo`, `StepKind::Procedure`, and the `ProcedureProcessing`, `ProcedureProcessed`
  and `ProcedureError` events, whose `workflow` field is now `procedure`.
- **A durable procedure runs on a Laravel workflow**: its generated adapter is `<Name>Workflow`
  (it was `<Name>Durable`).
- The tracing span is `cerebra.procedure`, and log lines read `Procedure Event: ..`.
- The layout directory is `src/procedures/`; the generator is `make:procedure`;
  `cerebra:show --procedures` lists procedures, labelled `PROC` (Brain's label for its
  processes); the suffix setting is `CEREBRA_PROCEDURE_SUFFIX`, `Procedure` by default; and
  `cerebra:run`'s history records procedure runs as `procedure:<path>`.
- The first public API uses the procedure names throughout.

### v2, batch 3: durable runs and payloads (ADR 0010)

#### Added

- **One action for several payload types**: `#[cerebra::action(payloads = [Checkout, Renewal])]`
  on an action written against a trait (`&mut impl HasCard`), expanded once per payload, with
  a `Payloads` trait in the companion module and one job per payload (`<action>::CheckoutJob`).
- **Accessor traits from payload fields**: `#[payload(get = Trait)]` and
  `#[payload(get_mut = Trait)]` implement `fn <field>(&self)` and `fn <field>_mut(&mut self)`.
- **`cerebra::fatal` and `cerebra::retry_after`**: like Laravel's, but they survive the
  redaction of an error that quotes a secret. `cerebra::fatal` also fails a queued job at once.
- **`cerebra::JobFailure`**: the typed, redacted error a failed job hands Laravel, and a
  `failed = hook` option on queued actions that receives it.

#### Changed

- **Nested procedures in a durable run are flattened**: each nested action is a step of its own,
  `<nested>/<action>`, recorded, retried and keyed on its own; runs started before keep their
  one-step layout, decided from the step list they recorded, even if the procedure changed since.
  A nested procedure's **queued actions are now durable steps**, as the run's own queued actions
  are: their `queue`, `connection` and `failed` hook don't apply in a durable run, and a
  failure fails the run instead of leaving a `failed_jobs` row.
- **`workflow:retry` gets past a failed after-commit follow-up**: it acknowledges the lost work
  (recorded by the new `cerebra:follow-ups` step) and completes the run.
- Laravel's own `workflow::fatal` stays fatal when Cerebra redacts the error.
- A queued action's job takes `&Attempt` in its `handle`, and a dispatched procedure's job hands
  Laravel a `JobFailure`.

### v2, batch 2: console and sensitive data (ADR 0009)

#### Added

- **`cerebra:show` groups items by subdirectory**, as Brain's printer does: an item under
  `actions/refunds/` is listed under `REFUNDS`, after the domain's other items.
- **`cerebra:run` picks a model's key by searching its table**: mark the payload field
  `#[payload(model = User)]`. `FieldInfo::model` and `registry::ModelInfo` describe it. The
  search ignores case on every driver; a sensitive field can't use it (compile error).
- **Nested payloads' secrets are collected**: a struct nested in a payload (directly, or in a
  standard container) that derives `cerebra::Payload` has its sensitive fields collected,
  `#[serde(skip_serializing)]` ones included. The derive also implements the hidden
  `Collect` trait that does it.

#### Changed

- **The generators follow `#[path]` and inline modules** (with or without `#[path]`) instead
  of refusing them, and refuse only a module declared under `#[cfg]` variants, a `cfg_attr`
  path or one that isn't a string literal, or a destination that leaves the crate, symbolic
  links included. A declaration is never inserted inside an item's attributes.
- `registry::FieldInfo` has a new `model` field.

### v2, batch 1: runtime and queues (ADR 0008)

#### Added

- **Queued actions take the rest of Laravel's job options:** `connection`, `retry_for`,
  `max_errors`, and debouncing with `debounce_for`, `max_wait` and `debounce_id`, an ID read
  from the payload that Laravel stores only as a keyed digest (HMAC with `APP_KEY`). An ID that
  shows a masked value is refused, and a dispatch to a `sync` connection doesn't claim the ID
  of a waiting job.
- `delay` takes a time (`Timestamp`, `ZonedDateTime`) as well as a span; a durable procedure
  sleeps until it.
- **`<action>::dispatch_with(payload, |dispatch| ..)`** overrides one dispatch's connection,
  queue and delay (`cerebra::DispatchOptions`), after validation and `run_if`. A connection or
  queue holding a sensitive value of the payload is refused.
- **`ActionQueued::connection`**, and `QueuedInfo::connection` in the registry.
- **Durable runs record their step list** in `cerebra:processing`. In a debug build, a replay
  whose `steps()` gives another list fails with an error naming the first step that differs; a
  release build logs it as a warning.

#### Changed

- **A queued action's job is `<action>::Job`, defined in the companion module**, instead of a
  `<PascalName>Job` next to the function, which could clash with a user type. Its default job
  name is now `<module>::<action>::Job`: jobs queued without `name = ".."` before the upgrade
  are orphaned, as for any moved job.
- **`ActionQueued::queue` is an `Option<String>`**, since a dispatch can override it.
- **`workflow:retry` announces a second failure:** the step that emits `ProcedureError` is
  renamed `cerebra:failure` and recorded as failed, so a retry deletes it with the failed step
  and a new failure emits `ProcedureError` again, also for runs that failed before the rename.
- `tries` and `max_errors` on a queued action are checked by Cerebra (a whole number of at
  least 1), so the error points at the value.

### Core library

Brain's model, ported to Laravel Rust 0.1.4.

#### Added

- **Procedures, actions and queries:** `#[cerebra::procedure]`, `#[cerebra::action]`,
  `#[cerebra::query]` and `#[derive(cerebra::Payload)]`.
  - A procedure runs its steps in order, on one typed payload, in one database transaction.
  - It supports nested procedures, `run_if`, and `Flow::Cancel`.
  - The payload is validated before the first step; an invalid one is a `422`.
  - Services are injected into actions with `Inject<T>` (ADR 0003).
- **Lifecycle events:** `ProcedureProcessing`, `ProcedureProcessed`, `ProcedureError`,
  `ActionProcessing`, `ActionProcessed`, `ActionSkipped`, `ActionCancelled`, `ActionQueued`
  and `ActionError`, with redacted payload snapshots.
  - Each run has an ID, readable with `cerebra::current_run()`, and a `cerebra.procedure`
    tracing span (ADR 0003).
- **Sensitive data:** `SensitiveString`, `Sensitive<T>`, `#[sensitive]`, `cerebra::redact`
  and `cerebra::Stored<T>`.
  - Values are redacted in `Debug`, `Display`, JSON, events and errors.
  - Stored payloads are encrypted value by value (ADR 0002).
- **Queued actions** (`#[cerebra::action(queued)]`) with `queue`, `delay`, `tries`, `backoff`
  and `timeout`.
  - Jobs are pushed after the procedure commits.
  - Queued procedures use `#[cerebra::procedure(queued)]`.
  - Errors handed to Laravel are redacted (ADR 0004).
- **Durable procedures** (`#[cerebra::procedure(durable, name = "..")]`) on Laravel's workflow
  engine.
  - Each step records the payload it leaves, encrypted; replays never repeat a step or its
    events.
  - Steps get per-action retries and timeouts, and an idempotency key (`step_key`).
  - Errors stored by Laravel are redacted (ADR 0005).
- **Provider and configuration:** `CerebraServiceProvider` and `CerebraConfig`, read from
  `CEREBRA_*` variables.
  - Log listeners for every event (`CEREBRA_LOG_ENABLED`).
  - A `422` rendering of an invalid payload that matches Laravel's validation responses
    (ADR 0006).
- **Console commands** (ADR 0007):
  - `make:procedure`, `make:action` and `make:query`, with `--test`;
  - `cerebra:show`, Brain's map of procedures, actions and queries;
  - `cerebra:run`, which runs a procedure or an action interactively, with a history that
    never stores a sensitive value.
- **Database driver features:** `sqlite`, `postgres` and `mysql`, for building Cerebra on its
  own (docs.rs, `cargo publish` verification). Laravel Rust 0.1.4 doesn't build with only its
  `database` feature (`docs/upstream/laravel-rust-database-feature.md`).
- **Documentation:**
  - the README;
  - [Coming from Brain](docs/coming-from-brain.md), a migration guide;
  - `examples/demo-app`, an application that uses Cerebra end to end.

[Unreleased]: https://github.com/r2luna/cerebra/compare/v0.1.0...master
[0.1.0]: https://github.com/r2luna/cerebra/releases/tag/v0.1.0
