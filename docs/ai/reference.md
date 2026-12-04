# Cerebra API reference (for agents)

Cerebra: procedures, actions and queries for Laravel Rust 0.1.4 (pinned `=0.1.4`). A port of
the PHP package Brain's model. A **procedure** runs **actions** in order on one typed payload in
one database transaction; a **query** reads data. "Workflow" means only Laravel Rust's durable
workflow, which a durable procedure runs on.

Full guide: [README](../../README.md). Agent skill:
[SKILL.md](../../crates/cerebra/skills/cerebra/SKILL.md). Macro options:
[macros.md](../../crates/cerebra/skills/cerebra/references/macros.md).

## Setup

```toml
[dependencies]
cerebra = { path = "../crates/cerebra" }  # unpublished: a path or git dependency
laravel-rust = "=0.1.4"  # required, with a database driver: Laravel's macros expand to ::laravel::..
```

```rust
laravel::Application::configure().with_providers(|providers| {
    providers.add(cerebra::CerebraServiceProvider);
})
```

The provider reads `CerebraConfig`, discovers Cerebra's commands and log listeners, and renders
`cerebra::Error::InvalidPayload` as a `422` (JSON `{message, errors}`, or redirect back with
errors for a browser session). Durable procedures also need `laravel::workflow::tables!()` in a
migration and a queue worker on a connection with delays.

## Macros

| Macro | On | Generates |
| --- | --- | --- |
| `#[derive(cerebra::Payload)]` | struct/enum | `impl Payload` (validate, redacted snapshot, sensitive keys), accessor trait impls |
| `#[cerebra::action(..)]` | `async fn(&mut P \| &P, Inject<T>..)` | companion module `<fn>`: `NAME`, `step()`, `run()`; queued: `dispatch()`, `dispatch_with()`, `Job` |
| `#[cerebra::procedure(..)]` | struct + `impl Procedure` | `NAME`, `run()`, `step()`; queued: `dispatch()`, `<Name>Job`; durable: `start()`, `start_with()`, `<Name>Workflow` |
| `#[cerebra::query]` | free fn | nothing (registers it for `cerebra:show`) |
| `steps![a, b.run_if(f), Nested]` | in `fn steps()` | `Vec<Step<P>>` |

Action options: `run_if`, `queued`, `queue`, `connection`, `name`, `delay`, `tries`, `backoff`,
`timeout`, `max_errors`, `retry_for`, `debounce_for`, `max_wait`, `debounce_id`, `failed`,
`payloads`. Procedure options: `name`, `queue`, `queued`, `durable`. Query: none. See
macros.md for types and constraints.

## Generated functions

| Call | Returns | Notes |
| --- | --- | --- |
| `MyProcedure::run(p).await` | `laravel::Result<P>` | Validates, runs every step in one transaction, returns the final payload |
| `MyProcedure::dispatch(p).await` | `Result<JobId>` | `procedure(queued)` only |
| `MyProcedure::start(p).await` | `Result<RunId>` | `procedure(durable)` only |
| `MyProcedure::start_with(p, \|s\| s.unique(k)).await` | `Result<T>` | Laravel `PendingStart` options: `unique`, `on_connection`, `on_queue`, `delay`, `purge_when_finished` |
| `MyProcedure::NAME` | `&'static str` | `name = ".."` or module path |
| `my_action::run(&mut p).await` | `Result<Flow>` | Standalone: validation, `run_if`, events |
| `my_action::dispatch(p).await` | `Result<Option<JobId>>` | queued only; `None` if `run_if` skipped |
| `my_action::dispatch_with(p, \|d\| d.on_connection("redis").on_queue("x").delay(0.seconds()))` | `Result<Option<JobId>>` | queued only |
| `my_action::NAME`, `my_action::step()` | | Name is the module path; also the durable step name |
| `my_action::Job` / `my_action::<Payload>Job` | job type | queued; fields `payload: Stored<P>`, `run: Option<CurrentRun>` |
| `<Name>Workflow { payload: Stored(p) }` | Laravel workflow | durable; use with `app.workflow(..)` in tests |

## Public items of `cerebra`

| Item | Kind | Purpose |
| --- | --- | --- |
| `Payload` | trait + derive | `validate()`, `snapshot()` (redacted JSON), `sensitive_keys()`. `impl Payload for T {}` is a valid no-rules payload |
| `Procedure` | trait | `type Payload: Payload; fn steps() -> Steps<Self::Payload>` (pure, deterministic) |
| `Flow` | enum | `Continue` (default), `Cancel` (stop current procedure before next step) |
| `IntoFlow` | trait | Accepted action returns: `()`, `Flow`, `Result<T: IntoFlow, E: Into<laravel::Error>>` |
| `Step<P>`, `Steps<P>`, `StepKind` | types | `Step::run_if(fn(&P)->bool)`, `name()`, `kind()`, `is_conditional()`; `StepKind::{Action, Queued, Procedure}` |
| `steps!` | macro | Build a step list |
| `SensitiveString` | type | `new`, `expose() -> &str`, `into_inner()`; redacted everywhere; validatable |
| `Sensitive<T>` | type | `new`, `expose() -> &T`, `into_inner()` |
| `Redacted` | sealed trait | Types allowed under `#[sensitive]` |
| `Stored<T>(pub T)` | type | Serializes with sensitive values encrypted (`APP_KEY`); for queues and durable storage |
| `redact(message, &payload)` | fn | Replace the payload's secrets in a message with `[redacted]` |
| `REDACTED`, `WITHHELD` | consts | `"[redacted]"`; the message used when secrets couldn't be collected |
| `current_run()` | fn | `Option<CurrentRun>` inside a run |
| `CurrentRun` | struct | `procedure: String`, `run_id: Uuid` (v7), `step_key: Option<String>` (durable step idempotency key) |
| `fatal(err)` | fn | Mark an error final: no further tries (durable step and queued job) |
| `retry_after(when, err)` | fn | Durable step: retry at `when` (span or time) instead of backoff |
| `JobFailure` | struct | `status: u16`, `message: String` (redacted), `type_name`, `fatal: bool`; `downcast_ref` from a failed job's error |
| `Error` | enum | `InvalidPayload { target, errors: InvalidInput, snapshot, .. }` (`#[non_exhaustive]`, match with `..`), status 422 |
| `DispatchOptions` | builder | `on_connection`, `on_queue`, `delay`, `connection()`, `queue()` |
| `JobId` | re-export | `laravel::queue::JobId` |
| `CerebraConfig` | `Section` | See configuration |
| `CerebraServiceProvider` | provider | Register in `with_providers` |
| `Resolve` | trait | Action parameter types (implemented for `Inject<T>`) |
| `events::*` | module | Lifecycle events |
| `listeners::TARGET` | const | `"cerebra"`, the log target |
| `registry::{procedures, actions, queries}()` | fns | `ProcedureInfo`, `ActionInfo`, `QueryInfo`, `StepInfo`, `FieldInfo`, `QueuedInfo` |
| `prelude` | module | `Flow, Payload, Procedure, Sensitive, SensitiveString, Step, Steps, steps` |

Find Cerebra's error in a `laravel::Error`: `error.downcast_ref::<cerebra::Error>()`. `run`
returns an action's original error unredacted; only events, logs and errors handed to Laravel's
queue/workflow engine are redacted.

## Events (`cerebra::events`)

All are `#[event(at_dispatch)]`: listeners run immediately, inside the transaction.

| Event | Fields | When |
| --- | --- | --- |
| `ProcedureProcessing` | `procedure`, `run_id`, `parent_run_id: Option<Uuid>` | A procedure starts |
| `ProcedureProcessed` | `procedure`, `run_id` | Finished its steps, or was cancelled |
| `ProcedureError` | `procedure`, `run_id`, `status: u16`, `message` (redacted), `committed: bool` | Failed; `committed` = data stayed (after-commit failure) |
| `ActionProcessing`, `ActionProcessed` | `action`, `procedure: Option<String>`, `run_id: Option<Uuid>`, `payload: Value` (redacted) | An action starts / finishes |
| `ActionSkipped` | same | `run_if` returned false |
| `ActionCancelled` | same | `Flow::Cancel` stopped the procedure before it |
| `ActionQueued` | same + `connection`, `queue: Option<String>` | A queued action was handed to the queue |
| `ActionError` | same + `status: u16`, `message` (redacted) | An action, nested procedure, or its listener failed |

## Configuration (`CerebraConfig`)

| Env var | Field | Default | Effect |
| --- | --- | --- | --- |
| `CEREBRA_ROOT` | `root: Option<String>` | unset | Directory under `src/` for generators (`logic` gives `src/logic/actions/`) |
| `CEREBRA_USE_DOMAINS` | `use_domains` | `false` | Generate into `src/[<root>/]<domain>/<kind>/` |
| `CEREBRA_USE_SUFFIX` | `use_suffix` | `false` | Add a suffix to generated names |
| `CEREBRA_PROCEDURE_SUFFIX` | `procedure_suffix` | `Procedure` | |
| `CEREBRA_ACTION_SUFFIX` | `action_suffix` | `Action` | |
| `CEREBRA_QUERY_SUFFIX` | `query_suffix` | `Query` | |
| `CEREBRA_LOG_ENABLED` | `log` | `false` | Log every event on target `cerebra` |

Override in code: `.with_config(|config, _| config.section_mut::<CerebraConfig>().log = true)`.

## Console commands

| Command | Arguments and flags |
| --- | --- |
| `make:procedure` | `[name] [domain] [--test]` |
| `make:action` | `[name] [domain] [--test]` |
| `make:query` | `[name] [domain] [--model <Model>] [--test]` |
| `cerebra:show` | `[-p/--procedures] [-a/--actions] [-Q/--queries] [--filter <text>] [--domain <text>] [-v] [-vv] [--json]` |
| `cerebra:run` | `[--rerun]` |
| `cerebra:install` | none: writes `.agents/skills/cerebra/` and a Cerebra section of `AGENTS.md` |

- Generators prompt for missing arguments (domain only with `CEREBRA_USE_DOMAINS`), declare
  modules in `src/lib.rs`/`mod.rs`, never overwrite, and roll back on failure.
- `cerebra:show -v` adds steps, `-vv` payload fields. `--json` prints the registry as JSON
  with `"schema": "cerebra.registry/1"`, for tools and agents.
- `cerebra:run` prompts for each payload field (sensitive ones without echo), runs now,
  queued or durable; history in `storage/cerebra/history.json` without secrets.
- `cerebra:install` is idempotent: the skill files are rewritten only when they differ, and the
  `AGENTS.md` section sits between `<!-- cerebra:start -->` and `<!-- cerebra:end -->`.
- Laravel's own: `workflow:show`, `workflow:retry` (replays a failed durable run; a second
  failure re-announces `ProcedureError`), `queue:work`, `migrate`.

### `cerebra:show --json`

The whole registry, sorted by path, ignoring the other flags. Schema `cerebra.registry/1`: a
field may be added within a version; a field removed, renamed or changed in meaning takes a
new version.

```json
{
  "schema": "cerebra.registry/1",
  "procedures": [{
    "name": "RegisterUser",                 // the struct
    "path": "users.register",               // the stable name: `name = ".."` or the module path
    "module": "app::procedures::register_user",
    "domain": "",                           // the domain, "" for none
    "group": null,                          // the subdirectory group, such as "refunds"
    "payload": "app::procedures::register_user::RegisterUserPayload",
    "sensitive": ["password"],              // `Payload::sensitive_keys`
    "fields": [{ "name": "email", "type": "String", "sensitive": false, "optional": false, "model": null }],
    "steps": [{ "name": "app::actions::create_user", "kind": "action", "conditional": false }],
    "durable": false, "queued": false, "job": null, "queue": null
  }],
  "actions": [{
    "name": "send_welcome_email", "path": "app::actions::send_welcome_email",
    "module": "app::actions", "domain": "", "group": null,
    "payload": "...", "sensitive": [], "fields": [], "conditional": false,
    "queued": { "job": "...", "connection": null, "queue": "emails" },   // null when not queued
    "services": ["Inject < Mailer >"]
  }],
  "queries": [{ "name": "find_user", "path": "...", "module": "...", "domain": "", "group": null, "arguments": [{ "name": "email", "type": "& str" }], "output": "..." }]
}
```

`kind` is `action`, `queued` or `procedure` (a nested procedure, named by its stable name).
`domain` and `group` are what `cerebra:show` groups by, read from `module` under the running
application's `CEREBRA_ROOT` (added within version 1, ADR 0013 D3).
`fields` is `null` for a payload that doesn't describe its fields. Types are as written in the
source, tokens separated by spaces.

## File layout conventions

```
src/procedures/register_user.rs   # payload struct + #[cerebra::procedure] struct
src/actions/create_user.rs        # #[cerebra::action] fn
src/queries/active_users.rs       # #[cerebra::query] fn
src/<domain>/{procedures,actions,queries}/..   # with CEREBRA_USE_DOMAINS
src/<root>/..                                  # with CEREBRA_ROOT
tests/                            # generator --test output
storage/cerebra/history.json      # cerebra:run history
```

Subdirectories of `procedures`/`actions`/`queries` become groups in `cerebra:show`.

## Testing helpers (Laravel Rust)

- `#[laravel::test(app = create)]` with an app on `DATABASE_URL=sqlite::memory:` that adds the
  provider.
- `laravel::event::fake()` then `assert_dispatched_where::<ActionSkipped>(|e| e.action == x::NAME)`.
- `laravel::queue::fake()` then `assert_pushed::<x::Job>()` / `assert_pushed_where`.
- `laravel::workflow::fake()` then `assert_started_times::<XWorkflow>(1)`.
- `app.workflow(XWorkflow { payload: cerebra::Stored(p) }).await` then `assert_completed()`,
  `info()?.output::<Stored<P>>()`; `app.travel(..)` and `run.advance()` across sleeps.

## Design records

| ADR | Topic |
| --- | --- |
| [0001](../adr/0001-design.md) | What Laravel Rust 0.1.4 allows; concrete wrappers per action/procedure |
| [0002](../adr/0002-sensitive.md) | Sensitive types, redaction, `Stored<T>` encryption |
| [0003](../adr/0003-core-runtime.md) | Sync runtime: validation, cancel, transactions, events, `Inject<T>` |
| [0004](../adr/0004-queues.md) | Queued actions, `Procedure::dispatch`, their events |
| [0005](../adr/0005-durable.md) | Durable procedures: adapter, step names, replay, keys |
| [0006](../adr/0006-config-provider.md) | Config, provider, log listeners, `422` rendering |
| [0007](../adr/0007-console.md) | Generators, `cerebra:show`, `cerebra:run` |
| [0008](../adr/0008-v2-runtime.md) | Job options, `dispatch_with`, `<action>::Job`, step-list check, `workflow:retry` |
| [0009](../adr/0009-v2-console-sensitive.md) | Show groups, module scanner, model picker, nested secrets |
| [0010](../adr/0010-v2-durable-payloads.md) | Flattened nested durable runs, `fatal`/`retry_after`, `payloads = [..]`, `JobFailure` |
| [0011](../adr/0011-rename-procedure.md) | Workflow renamed to procedure |

README sections: Payloads, Actions, Procedures, Queries, Queues, Durable procedures, Sensitive
data, Events and logging, Configuration, Console commands, Testing your procedures, Known
limitations. Brain users: [coming-from-brain.md](../coming-from-brain.md).
