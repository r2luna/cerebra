# Changelog

All notable changes to Cerebra are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and Cerebra follows
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### 0.1.0

The first release: Brain's model, ported to Laravel Rust 0.1.4.

#### Added

- **Workflows, actions and queries:** `#[cerebra::workflow]`, `#[cerebra::action]`,
  `#[cerebra::query]` and `#[derive(cerebra::Payload)]`.
  - A workflow runs its steps in order, on one typed payload, in one database transaction.
  - It supports nested workflows, `run_if`, and `Flow::Cancel`.
  - The payload is validated before the first step; an invalid one is a `422`.
  - Services are injected into actions with `Inject<T>` (ADR 0003).
- **Lifecycle events:** `WorkflowProcessing`, `WorkflowProcessed`, `WorkflowError`,
  `ActionProcessing`, `ActionProcessed`, `ActionSkipped`, `ActionCancelled`, `ActionQueued`
  and `ActionError`, with redacted payload snapshots.
  - Each run has an ID, readable with `cerebra::current_run()`, and a `cerebra.workflow`
    tracing span (ADR 0003).
- **Sensitive data:** `SensitiveString`, `Sensitive<T>`, `#[sensitive]`, `cerebra::redact`
  and `cerebra::Stored<T>`.
  - Values are redacted in `Debug`, `Display`, JSON, events and errors.
  - Stored payloads are encrypted value by value (ADR 0002).
- **Queued actions** (`#[cerebra::action(queued)]`) with `queue`, `delay`, `tries`, `backoff`
  and `timeout`.
  - Jobs are pushed after the workflow commits.
  - Queued workflows use `#[cerebra::workflow(queued)]`.
  - Errors handed to Laravel are redacted (ADR 0004).
- **Durable workflows** (`#[cerebra::workflow(durable, name = "..")]`) on Laravel's workflow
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
  - `make:workflow`, `make:action` and `make:query`, with `--test`;
  - `cerebra:show`, Brain's map of workflows, actions and queries;
  - `cerebra:run`, which runs a workflow or an action interactively, with a history that
    never stores a sensitive value.
- **Database driver features:** `sqlite`, `postgres` and `mysql`, for building Cerebra on its
  own (docs.rs, `cargo publish` verification). Laravel Rust 0.1.4 doesn't build with only its
  `database` feature (`docs/upstream/laravel-rust-database-feature.md`).
- **Documentation:**
  - the README;
  - [Coming from Brain](docs/coming-from-brain.md), a migration guide;
  - `examples/demo-app`, an application that uses Cerebra end to end.

[Unreleased]: https://github.com/r2luna/cerebra
