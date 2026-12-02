# ADR 0006: Config, provider, log listeners and the `422` (Phase 5)

> **Renamed since:** Cerebra's *workflows* are now *procedures* ([ADR 0011](0011-rename-procedure.md)).
> This ADR keeps the old names as history: read `Workflow` as `Procedure`, `#[cerebra::workflow]`
> as `#[cerebra::procedure]`, and a durable workflow's `<Name>Durable` adapter as `<Name>Workflow`.

- **Status:** Proposed (Phase 5 output, revised after the independent review, waiting for
  maintainer review)
- **Date:** 2026-12-02
- **Laravel Rust version:** `=0.1.4`
- **Builds on:** [ADR 0002](0002-sensitive.md) (redacted snapshots and messages),
  [ADR 0003](0003-core-runtime.md) (D2: `InvalidPayload`, D8: events).

## Context

PHP Brain ships three things this phase ports:

- `config/brain.php`: `root`, `use_domains`, `use_suffix`, `suffixes` and `log`;
- `BrainServiceProvider`, which registers the commands and, when `brain.log` is on, one
  `LogEventListener` per lifecycle event;
- the listeners themselves, which log `"(id: {runId}) Action Event: {class}"` (or
  `Workflow Event`) at `info`, with the run ID, the workflow or action, the payload, a
  timestamp and `meta`.

Phase 1 deferred rendering `cerebra::Error::InvalidPayload` over HTTP (ADR 0003 D2). Laravel
Rust's own invalid input renders as a `422` JSON body, or as a redirect back with errors and
old input (`docs/validation.md`, "When validation fails").

## Decisions

### D1. `CerebraConfig`, a derived `Section`

```rust
#[derive(Debug, Clone, PartialEq, Eq, Section)]
pub struct CerebraConfig {
    #[env("CEREBRA_ROOT")]                               pub root: Option<String>,
    #[env("CEREBRA_USE_DOMAINS", default = false)]       pub use_domains: bool,
    #[env("CEREBRA_USE_SUFFIX", default = false)]        pub use_suffix: bool,
    #[env("CEREBRA_WORKFLOW_SUFFIX", default = "Workflow")] pub workflow_suffix: String,
    #[env("CEREBRA_ACTION_SUFFIX", default = "Action")]  pub action_suffix: String,
    #[env("CEREBRA_QUERY_SUFFIX", default = "Query")]    pub query_suffix: String,
    #[env("CEREBRA_LOG_ENABLED", default = false)]       pub log: bool,
}
```

- **Brain's keys, minus the deprecated ones.** The `process` and `task` suffixes, and the
  `BRAIN_PROCESS_SUFFIX` / `BRAIN_TASK_SUFFIX` fallbacks, are dropped (AGENTS.md, "Out of
  scope"). The suffixes are kept as Brain spells them. Phase 6 applies them in Rust case: a
  `Workflow` suffix on a struct, and `_action` on a function.
- **`root` is optional, and the flat layout is the default** (changed in Phase 6, see ADR 0007
  D2). With no root, the generators write Laravel Rust's own layout: `src/workflows/`,
  `src/actions/` and `src/queries/`.
  - Brain's default root, `"cerebra"`, created `src/cerebra/`, whose `pub mod cerebra;`
    shadows the `cerebra` crate in the application's `src/lib.rs`.
  - `CEREBRA_ROOT=logic` opts into `src/logic/`. A root named like a crate the generated code
    imports (`cerebra`, `laravel`, `serde`) is written as `<name>_app`, with a warning.
  - **`CEREBRA_ROOT=.`, an empty value, or leaving it unset, are all the flat layout.**
    Laravel Rust's `Env` reads an empty variable, `null` and `empty` as *no value*
    (`laravel-rust-core-0.1.4/src/config/env.rs`, `get` and `is_null`). In code, `section_mut`
    may set `root` to `None`.
  - `CerebraConfig::root_dir()` returns `None` for all of these, after trimming slashes.
  - Tests: `a_dot_root_is_the_flat_layout`, `an_empty_root_variable_keeps_the_default`, the
    `root_dir` unit test.
- **Overrides:** the provider's `config` runs before the application's `with_config`
  (`docs/packages.md`, "Configuration"), so an application changes single settings with
  `config.section_mut::<CerebraConfig>()`. That is why the section derives `Clone`
  (`an_application_overrides_settings_with_section_mut`).

### D2. The provider only discovers, and adds the `422` renderer

```rust
fn config(&self, config: &mut Config, env: &Env) { config.discover(env!("CARGO_CRATE_NAME"), env); }

fn register(&self, app: &mut Registrar) {
    app.discover(env!("CARGO_CRATE_NAME"));
    app.events().discover(env!("CARGO_CRATE_NAME"));
    app.errors().render(crate::error::render);
}
```

- `app.discover` already discovers listeners (`laravel-rust-0.1.4/src/container/registrar.rs`,
  `discover`). The explicit `app.events().discover` follows `docs/events.md`, "Discovering
  tagged listeners". A crate is discovered once, so the second call does nothing.
- The `422` renderer is D4.
- **No `dont_flash` list** (review blocker 1). The first version added every payload's
  `sensitive_keys()` to `dont_flash`. Those are Rust field names, but a form submits wire
  names (`#[serde(rename = "apiToken")]`) and nested paths (`credentials.token`), so the
  secret was still flashed. The list was also application-wide. The renderer now builds the
  old input from the payload's redacted snapshot instead (D4), so it needs no name list.
- **Ported from `BrainServiceProviderTest.php`:**
  - "registers all make commands" and "registered commands are of correct instance type" are
    Phase 6 (console).
  - "if config brain log is (not) enabled …" is D3.
  - `the_section_is_discovered_by_the_provider` and `the_provider_registers_the_section` show
    that the configuration comes from the provider's discovery.

### D3. Log listeners: always registered, gated inside

One `#[listener]` per lifecycle event:

- the workflow events: `WorkflowProcessing`, `WorkflowProcessed`, `WorkflowError`;
- the action events: `ActionProcessing`, `ActionProcessed`, `ActionSkipped`,
  `ActionCancelled`, `ActionQueued`, `ActionError`.

Each one takes `Section<CerebraConfig>` and returns at once unless `log` is on.

- **Why not register them conditionally**, as Brain does? `#[listener]` functions are
  registered by discovery, which has no condition. Registering by hand with `events.listen`
  in `register` would bypass discovery, which this phase uses for everything. A check per
  event is cheap. Brain's "not enabled → nothing registered" tests become "not enabled →
  nothing logged".
- **Brain's message, `tracing`'s fields:**
  - the message is `"(id: {run_id}) Workflow Event: cerebra::events::WorkflowProcessing"`, or
    `Action Event`;
  - the fields are `run_id`, `workflow`, `action`, `payload`, `parent_run_id`, `status`,
    `error`, `committed`, `queue` and `timestamp`;
  - the target is `cerebra` (`cerebra::listeners::TARGET`);
  - a field that an event doesn't have is empty;
  - a standalone action has no run, so its line reads `(id: )`, as Brain's does with a `null`
    run ID.
  - Brain's `meta` isn't ported: Cerebra's events have none.
- **Levels:** `info` for everything, as Brain does, except `ActionError` and `WorkflowError`,
  which log at `error`.
- **Privacy:** a line holds only what the event carries, and that is already safe. Payloads
  are the redacted `snapshot()` and error messages are redacted with every secret the run
  saw (ADR 0002). Nothing is logged from the payload itself. The test checks every line,
  fields included, for the secret.
- **Durable workflows:** events fire inside steps (ADR 0005 D2), so the lines aren't
  repeated by a replay, and there is one line per try.
- **Tests:** `tests/logging.rs` is one test in a binary of its own, because of the
  callsite-interest cache (ADR 0003 D9). It covers:
  - every non-error event of a cancelled run at `info`, in order, with Brain's message and the
    run's ID and workflow;
  - both error events at `error`, with redacted messages;
  - `(id: )` for a standalone action;
  - no secret anywhere;
  - logging off: no line at all.

### D4. `InvalidPayload` renders like Laravel's invalid input

`error::render`, registered for `cerebra::Error`, mirrors Laravel's built-in renderer for
`InvalidInput` (`laravel-rust-http-0.1.4/src/validation/invalid_input.rs`, `render`). That
renderer is crate-private and matches only a bare `InvalidInput`; `laravel::Error::downcast_ref`
looks through anyhow context, not through `source()`. The shapes are:

- **Only a `422`.** Any other status returns `None`, so Laravel keeps its own rendering.
  An `InvalidPayload` that a handler re-raises as a `500` gets the generic production page,
  for JSON clients too, without its field errors (review major,
  `a_server_error_keeps_the_production_response`).
- **A request that expects JSON**, by its `Accept` header or because its route is in the `api`
  group (`laravel-rust-http-0.1.4/src/routing/request.rs`, `expects_json`): `422` and
  `{"message": .., "errors": {field: [..]}}`, as Laravel's (`a_json_request_gets_a_redacted_422`;
  `an_api_route_answers_json_without_an_accept_header` posts a plain form without `Accept`).
- **A browser or Inertia request with a session:** `Redirect::back().with_errors(errors)` and,
  as `_old_input`, `error::old_input(snapshot)`. The errors land in the session, or in the
  Inertia page's `errors` prop (`an_inertia_page_receives_the_errors` follows the redirect with
  the `inertia` feature on and reads the prop).
- **The old input never holds a raw request value** (review blockers 1 and 2).
  `InvalidPayload` now carries the payload's redacted `snapshot`, the one events show.
  - **It is what the payload holds, by wire name.** It is the snapshot without its redacted
    values: `[redacted]`, or `WITHHELD` when the secrets couldn't be collected. It also drops
    Laravel's three password field names (`password`, `password_confirmation`,
    `current_password`).
  - **Renamed and nested secrets are never flashed.** Serde names the snapshot's fields, so
    a renamed secret is redacted under its wire name, and a nested secret where it sits; a
    redacted list item becomes `null`.
  - **Request fields the payload doesn't hold are never flashed**, such as a
    `laravel::hash::Password` that the handler parsed for something else. Laravel's own
    renderer reads the context's scrubbed input for those, but that is crate-private
    (`Request::form_input`, `RequestState::form_input`). The request a renderer receives is
    rebuilt from a snapshot taken before the handler, so `Redirect::with_input(request)`
    flashed the plaintext PIN (`a_password_parsed_by_the_handler_is_never_flashed`).
  - A payload that doesn't serialize has no snapshot, so nothing is flashed. A
    `Password` field doesn't implement `Serialize`.
  - Tests: `a_renamed_secret_is_never_flashed`, and the `old_input` unit test (nested, lists,
    password names, `WITHHELD`).
- **Anything else** (no session, no JSON): `None`, so Laravel renders its `422` error page,
  which shows no field message (`a_request_without_a_session_gets_the_error_page`).
- **The messages are the redacted ones.** Cerebra redacts `InvalidPayload`'s messages when it
  builds the error (ADR 0002 D6). A custom rule that quotes the rejected token renders
  `invalid token: [redacted]`.
- **Why render, not convert?** Returning a bare `InvalidInput` would drop
  `cerebra::Error::InvalidPayload { target }`, which callers downcast (ADR 0003 D2). An
  application's own `with_errors` renderer for `cerebra::Error` still wins, since
  application renderers are tried first (`docs/packages.md`, "Errors").

The renderer was mutation-checked twice:

- with it removed, the JSON and redirect tests fail;
- with the first version's `with_input(request)` and without the `422` check, the review's
  three regressions fail (renamed secret, parsed `Password`, `500`).

## Consequences

- An application turns logging on with `CEREBRA_LOG_ENABLED=true` and filters it with
  `RUST_LOG=cerebra=info` like any target.
- A handler can return `Workflow::run(payload).await?` directly: an invalid payload becomes
  the response the user expects from a Laravel form or API.

## Known limitations

- **The old input is the payload, not the form** (D4). A form field that the payload doesn't
  hold isn't refilled, and a payload field the handler computed is flashed as well. Being
  safe wins: no raw request value is ever flashed.
- **An application's `dont_flash` list isn't applied to Cerebra's old input.** Laravel keeps it
  crate-private (`ErrorHandler::dont_flash`). Mark such a field `#[sensitive]`; it is then
  redacted in the snapshot and never flashed.
- **`InvalidPayload` gained `snapshot`.** Its variant is now `#[non_exhaustive]`, so callers
  match it with `..`, and future fields won't break them. Code outside Cerebra can no longer
  construct it, which it never needed to. `cerebra::Error` derives `Clone`.

## Review resolutions

The review was Codex's review of the staged Phase 5 (`.reference/codex/review-phase5.md`,
verdict fix-first). All three of its reproductions
(`.reference/codex/phase5-repro/tests/redirects.rs`) are ported to `tests/http.rs` and pass.

| Finding | Resolution |
| --- | --- |
| **Blocker** Renamed (and nested) sensitive fields are flashed | **Fixed** (D2, D4): the `dont_flash` name list is removed. Old input is the payload's redacted snapshot without redacted values, so wire names and nesting come from serde. `a_renamed_secret_is_never_flashed`, `old_input` unit test. |
| **Blocker** The redirect bypasses Laravel's typed `Password` scrubbing | **Fixed** (D4): no raw request input is flashed. A field the payload doesn't hold, such as a parsed `Password`, can't be (`a_password_parsed_by_the_handler_is_never_flashed`). Using Laravel's context-scrubbed input was not possible: it is crate-private. |
| **Major** JSON rendering overrides the production 5xx response | **Fixed** (D4): the renderer returns `None` for any status but `422` (`a_server_error_keeps_the_production_response`, with `APP_DEBUG=false`). |
| **Minor** API and Inertia tests miss the behaviour they name | **Fixed**: the API test posts a form without `Accept` to an `api` route. The Inertia test runs with the `inertia` feature (dev-dependency) and `HandleInertiaRequests`, follows the redirect and asserts the page's `errors` prop. |
| **Minor** The log test drops records before checking for plaintext | **Fixed**: `Capture::clear` checks every batch for the secret before clearing it, the last batch included. The test asserts the redacted `WorkflowError.error` and its `status`. |
| **Maintainer** `/tmp` filled with test databases | **Fixed**: `tests/common/database.rs` `TempDatabase` deletes its file, and SQLite's `-journal`/`-wal`/`-shm` siblings, on drop. The application owns it as a service instance, so the file goes when the test's application is dropped. Every real-database helper uses it: `regressions.rs`, `queue.rs`, `sensitive.rs`, `durable.rs` (the crash test's first process owns the file both processes share). Verified: a full `cargo test` and the nextest loop leave no new `cerebra-*.sqlite` in `/tmp`. |
