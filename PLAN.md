# Cerebra — Porting Brain to Laravel Rust

Port of [`r2luna/brain`](../brain) (PHP, Laravel 12/13) to a package for
[Laravel Rust](https://laravel.com/rust/) (0.x beta, Axum/Tokio, Rust 1.99+).

The goal is **not** a line-by-line translation. PHP Brain leans on runtime
reflection, docblocks, magic `__get`/`__set` and dynamic payload objects. None
of that exists in Rust, and Laravel Rust solves the same problems with
attributes, typed structs, discovery and the container. The port keeps Brain's
*model* (Procedure → Actions, Queries, sensitive data, lifecycle events,
introspection tooling) and expresses it the way Laravel Rust code is written.

---

## 1. Laravel Rust conventions we follow

Taken from the official docs (packages, console, container, events, queues,
procedures, validation, logging, testing, configuration, development):

| Convention | Source | How Cerebra applies it |
|---|---|---|
| A package is a plain lib crate depending on `laravel-rust` with `default-features = false`, enabling only needed features | `/docs/packages` | `cerebra` depends on `laravel-rust` with `["database"]` only |
| Integration via `impl ServiceProvider` (`config` / `register` / `boot`), registered by the app with `providers.add(...)` | `/docs/packages` | `cerebra::CerebraServiceProvider` |
| Package discovery with `app.discover(env!("CARGO_CRATE_NAME"))`, `config.discover(...)`, `app.events().discover(...)` | `/docs/packages` | Cerebra's own commands, listeners and config section are discovered this way |
| Config = `#[derive(Section)]` struct with `#[env("X", default = …)]`, read via `Section<T>`; app overrides with `section_mut` | `/docs/configuration`, `/docs/packages` | `CerebraConfig` replaces `config/brain.php` |
| Stateless logic is plain `pub async fn`, not empty structs; actions live in `src/actions/` | `/docs/container`, `/docs/development` | Cerebra Actions and Queries are **async functions** with attributes |
| Commands: `#[command("ns:action")] pub async fn`, clap-style args, `&mut Console` prompts | `/docs/console` | `make:*`, `cerebra:show`, `cerebra:run` |
| Events: `#[derive(Event)]` structs, `#[listener]` fns, `event::fake()` in tests. Inside `db::transaction` listeners wait for commit unless `#[event(at_dispatch)]` | `/docs/events` | Cerebra lifecycle events are `#[event(at_dispatch)]` (PHP semantics; an `Error` event must survive rollback) + log listener |
| Jobs: `#[derive(Queueable)]` + `#[job]`; dispatch inside `db::transaction` waits for commit | `/docs/queues` | Queued actions |
| Durable procedures: `#[workflow]` + `run.step(...)` | `/docs/workflows` | Backing for chained Cerebra procedures |
| Validation: `#[validate(...)]` field rules | `/docs/validation` | Replaces `rules()` and `@property-read` checks |
| Logging via `tracing`; spans carry fields onto every log line | `/docs/logging` | Replaces `Context::add('process', …)` and `Log::`. Run correlation is a span, not `laravel::context::add`, whose values are shared request-wide (ADR 0003 D9) |
| Tests: `#[laravel::test]`, `tests/package.rs` with `for_testing().with_providers(...)` | `/docs/testing`, `/docs/packages` | All tests, on in-memory SQLite (`DATABASE_URL=sqlite::memory:` + `refresh_database`); procedures use the `memory` store and queues the `sync` connection in tests |
| Quality: `cargo fmt`, `cargo clippy --all-targets`, `cargo test` | `/docs/development` | CI and pre-commit |
| Errors: `#[derive(thiserror::Error, Status)]` | `/docs/packages` | `cerebra::Error` (`InvalidPayload`, …) |

> Laravel Rust is pre-1.0 and the docs say breaking changes are expected.
> **Pinned: `laravel-rust = "=0.1.4"`** (exact version, set on 2026-12-01 in the workspace
> `Cargo.toml`). Five releases shipped between 2026-11-29 and 2026-12-01, so bump on purpose
> and re-run the suite. Phase 0 verified every mechanism below against 0.1.4:
> see [`docs/adr/0001-design.md`](docs/adr/0001-design.md).

---

## 2. Concept mapping (PHP → Rust)

| PHP Brain | Cerebra (Laravel Rust) | Notes |
|---|---|---|
| `abstract class Action` with `handle()` | `#[cerebra::action] pub async fn` | Function, as Laravel Rust prefers for stateless logic |
| Dynamic payload object + `__get` / `__set` | **Typed payload struct** per procedure, passed as `&mut P` | Actions write to payload fields instead of adding new properties |
| `@property-read` docblock key checks | Struct fields (enforced by the compiler) + `#[validate]` | "Expected keys" become compile-time guarantees |
| `rules()` → Laravel Validator | `#[derive(Validate, cerebra::Payload)]` on the payload, `#[validate(...)]` on fields | Runs once before the first step (and before a standalone action); `Invalid` → `cerebra::Error::InvalidPayload` (422), `Failed` passes through (ADR 0003 D2) |
| `runIf()` | `#[cerebra::action(run_if = fn_name)]` or `.run_if(...)` in the step list | `fn(&P) -> bool`; emits `ActionSkipped`; also honoured by standalone `run` (ADR 0003 D5) |
| `runIn()` | `#[cerebra::action(queued, delay = 10.minutes())]` | `PendingDispatch::delay` at every dispatch (ADR 0004 D3) |
| `implements ShouldQueue` | `#[cerebra::action(queued)]` | A concrete `<action>::Job { payload: Stored<P>, run }` per action, in its companion module; takes `&P`; `name = "…"` for a stable job name (ADR 0004 D1, ADR 0008 D2) |
| `#[OnQueue('x')]` | `queue = "x"` attribute argument on action/procedure | Action queue, else the running procedure's (nested: its own), else default (ADR 0004 D2) |
| `cancelProcedure()` | Return `Ok(Flow::Cancel)` (vs `Ok(Flow::Continue)`) | Explicit return value, no magic flag on the payload |
| `class Procedure` + `$actions` | `#[cerebra::procedure]` struct implementing `Procedure { type Payload; fn steps() }` | |
| `addAction()` | `Steps::push(...)` builder | |
| Sub-procedures in `$actions` | A procedure is itself a `Step<P>` | Cancel scope stays local, as in PHP |
| `DB::beginTransaction` / `rollBack` | `db::transaction(async \|tx\| …)` | Queued actions dispatched inside it go out only after commit (built into Laravel Rust) |
| `$chain = true` (Bus chain) | Run on a Laravel Rust **durable workflow** (`run.step(...)` per action) | Upgrade: retries, idempotency keys, resumability. `#[workflow]` can't be generic, so the macro emits a concrete `<Name>Workflow` wrapper (`<Name>Durable` before ADR 0011) that calls a generic driver; each step records the whole payload as `Stored<P>` (encrypted, restorable; ADR 0001 Q5, ADR 0002 D5) |
| `Procedure::run()` / `::dispatch()` | `RegisterUser::run(payload).await?` / `RegisterUser::dispatch(payload).await?` | `dispatch` needs `#[cerebra::procedure(queued)]` (ADR 0004 D5) |
| `abstract class Query` | `#[cerebra::query] pub async fn` | Leaves the function unchanged and registers it for `cerebra:show`; `Query::run(...)` is a plain call |
| `#[Sensitive('a','b')]` + `SensitiveValue` | `SensitiveString` (validatable) / `Sensitive<T>` + `#[sensitive]` field attribute | Redacting `Debug` / `Display` / `Serialize`; encrypted only inside `cerebra::Stored<T>`, which queued and durable payloads use. Keys live on the payload type, so actions and nested procedures inherit them (ADR 0002) |
| `SensitiveValue::redact($msg)` | `cerebra::redact(&message, &payload)`, used for the `message` of `ActionError`/`ProcedureError` | Longest secret first; action events carry a redacted payload `snapshot` (ADR 0002 D4, D6) |
| `Context::add('process', [name, uuid])` | `tracing` span `cerebra.procedure{procedure, run_id}` + a task-local scoped to the run's future | UUID v7; nested runs see their own run and their parent; `cerebra::current_run()` returns `None` outside a run |
| Events `Processing / Processed / Error / Skipped / Cancelled` | `#[derive(Event)]` structs under `cerebra::events` | Same names, two families: `Procedure*` and `Action*` |
| `LogEventListener` (gated by `brain.log`) | `#[listener]` fns using `tracing::info!`, gated on `Section<CerebraConfig>` | |
| `FinalizeTaskMiddleware` | Not needed | Lifecycle is emitted by the generated wrapper, not job middleware |
| `config/brain.php` | `#[derive(Section)] CerebraConfig` (`CEREBRA_ROOT`, `CEREBRA_USE_DOMAINS`, `CEREBRA_USE_SUFFIX`, `CEREBRA_LOG_ENABLED`, …) | |
| `make:procedure / make:action / make:query / make:test` | `#[command("make:…")]` generators | Must also add `mod` lines (undeclared modules are silently skipped) |
| `brain:show` (reflection + `BrainMap` + `Printer`) | `cerebra:show` reading a **compile-time registry** | Macros submit to Cerebra's own `inventory` registry (the mechanism Laravel's discovery uses); no runtime file scanning |
| `brain:run` (interactive, history) | `cerebra:run` using `console.choice/ask/password/confirm` | Payload schema comes from the registry; build payload via `serde_json` |
| `brain:eject` | **Dropped** (could be re-added later) | Copying a crate into an app is not a Rust procedure; `cargo vendor` / a git dep covers it |
| `brain:migrate`, `Process`, `Task`, `Processes/`, `Tasks/` | **Dropped** | Deprecated PHP-only aliases. Cerebra starts with Procedure/Action/Query only |

---

## 3. Target API (what users will write)

```rust
// src/procedures/register_user.rs
use cerebra::prelude::*;

#[derive(Debug, Clone, Serialize, Deserialize, Validate, cerebra::Payload)]
pub struct RegisterUser {
    #[validate(required, email)]
    pub email: String,
    #[validate(required, min_length(8))] // runs against the real value (ADR 0002 D1)
    pub password: SensitiveString,       // a sensitive key by type; `#[sensitive]` is optional
    pub plan: Plan,
    // Filled in by actions:
    #[serde(default)]
    pub user_id: Option<i64>,
}

#[cerebra::procedure(queue = "default")]
pub struct RegisterUserProcedure;

impl Procedure for RegisterUserProcedure {
    type Payload = RegisterUser;

    fn steps() -> Steps<RegisterUser> {
        steps![
            create_user,
            charge_card.run_if(|p| p.plan.is_paid()),
            send_welcome_email, // queued action, sent after commit
        ]
    }
}

// Run synchronously inside a transaction
let payload = RegisterUserProcedure::run(payload).await?;

// Or durably: the macro generated a concrete `RegisterUserProcedureWorkflow` that derives
// `Queueable` and has a `#[laravel::workflow::workflow]` impl.
let run_id = RegisterUserProcedure::start(payload).await?;
```

```rust
// src/actions/create_user.rs
#[cerebra::action]
pub async fn create_user(payload: &mut RegisterUser, users: Inject<Users>) -> laravel::Result<Flow> {
    let user = users.create(&payload.email, payload.password.expose()).await?;
    payload.user_id = Some(user.id);
    Ok(Flow::Continue)
}

#[cerebra::action(queued, queue = "mail", tries = 3)]
pub async fn send_welcome_email(payload: &RegisterUser, mail: Inject<Mailer>) -> laravel::Result<Flow> { … }
```

```rust
// src/queries/find_active_users.rs
#[cerebra::query]
pub async fn find_active_users(team_id: i64) -> laravel::Result<Vec<User>> { … }
```

Design notes:
- **Payload sharing across actions.** PHP actions take any object and read
  whatever keys they need. In Rust an action is generic over its payload, so
  reusing one action in several procedures works in one of two ways. The action
  takes a trait (`P: HasUserId`), or the user writes a small `From`/`AsMut`
  adapter. v1 ships concrete payload types. Accessor-trait derives are a
  possible v2 feature.
- **Standalone actions.** `create_user::run(&mut payload).await?` runs one
  action with validation, `run_if` and events, matching `MyAction::run($payload)`.
  `#[cerebra::action]` emits a companion module with `NAME`, `step()` and `run()`.
- **Action parameters.** After the payload, an action takes `Inject<T>` services,
  resolved per call with `laravel::resolve`. Config sections are read inside the
  action with `laravel::config().section::<T>()`, because 0.1.4 has no public
  `Section<T>` constructor.
- **Return types.** `()`, `Flow`, `Result<(), E>` or `Result<Flow, E>`.
- **Durable replay.** Laravel replays `handle` from the top and skips recorded steps, so
  a `&mut P` mutation inside a completed step would be lost. Cerebra's generated step
  clones the payload in, runs the action, and **returns the payload as `Stored<P>` as the
  step's output**, and the driver reassigns it on first run and on replay. (Not
  `Payload::snapshot()`: a snapshot is redacted, for lifecycle diagnostics only, and can't
  be restored.) Action authors keep `&mut P`.
  Step names are the action names, with `#2`, `#3` for repeats (Laravel fails a run that
  reuses a step name). Lifecycle events and logs are emitted inside the step. `run_if`
  predicates are pure. Proven across a real suspend/advance in ADR 0001 Q5.
- **Queued actions** take `&P`: they get their own copy of the payload, so mutations
  wouldn't flow back. The macro generates a concrete `<Name>Job` (`Queueable` + `#[job]`)
  and `<name>::dispatch(payload)`.
- **Queued payloads** must be `Serialize + DeserializeOwned`. Rename and
  versioning rules follow the queue docs (`#[serde(default)]`, `#[serde(alias)]`).
  Laravel's queue envelope is plain `serde_json` with no encryption, and durable runs
  store their input and every step output. `Sensitive<T>`/`SensitiveString` always
  serialize as `"[redacted]"`; only inside **`Stored<P>`** is each one an encrypted,
  versioned envelope. So every queued job and durable input or step output holds
  `Stored<P>`, never `P` and never a snapshot (ADR 0002 D5). Plain values still
  deserialize, which is the PHP fix in `314e947`.
- **Raw errors at the Laravel boundary.** The caller of `run` gets an action's original
  error. Phases 3 and 4 adapters must hand Laravel a **redacted** error (for
  `failed_jobs.exception` and the procedure run's error), not that original
  (ADR 0002 D7).

---

## 4. Crate layout

Cargo workspace (proc macros have to be a separate crate):

```
brain-rust/
├── Cargo.toml                 # [workspace]
├── crates/
│   ├── cerebra/               # runtime, published as the user-facing crate
│   │   ├── src/
│   │   │   ├── lib.rs         # re-exports, prelude, __private (macro support)
│   │   │   ├── provider.rs    # CerebraServiceProvider
│   │   │   ├── config.rs      # #[derive(Section)] CerebraConfig (Phase 5)
│   │   │   ├── procedure.rs    # Procedure trait (+ hidden Named)
│   │   │   ├── step.rs        # Step, StepKind, Steps, steps!
│   │   │   ├── flow.rs        # Flow, IntoFlow
│   │   │   ├── payload.rs     # Payload trait
│   │   │   ├── resolve.rs     # Resolve (Inject<T> action parameters)
│   │   │   ├── runner.rs      # sync runner: validation, transaction, events, cancel, run_if
│   │   │   ├── run.rs         # task-local current run, current_run(), span
│   │   │   ├── durable.rs     # generic drive::<W>() behind the generated #[workflow] wrapper (Phase 4)
│   │   │   ├── sensitive.rs   # SensitiveString, Sensitive<T>, redact() (Phase 2)
│   │   │   ├── events.rs      # Procedure*/Action* events, #[event(at_dispatch)]
│   │   │   ├── listeners.rs   # log listeners (Phase 5)
│   │   │   ├── registry.rs    # compile-time registry (inventory, re-exported as __private)
│   │   │   ├── error.rs       # cerebra::Error (InvalidPayload, returned with status 422)
│   │   │   └── console/
│   │   │       ├── mod.rs
│   │   │       ├── make.rs    # make:procedure/action/query/test
│   │   │       ├── show.rs    # cerebra:show (tree printer)
│   │   │       └── run.rs     # cerebra:run (+ history in storage/)
│   │   ├── stubs/             # include_str! templates for make:*
│   │   └── tests/package.rs   # for_testing().with_providers(..) on in-memory SQLite
│   └── cerebra-macros/        # #[cerebra::action], #[cerebra::procedure], #[cerebra::query], derive(Payload)
├── examples/demo-app/         # real Laravel Rust app used as an end-to-end fixture
├── AGENTS.md / CLAUDE.md      # mirrors the Laravel Rust generated-app convention
└── .github/workflows/         # fmt, clippy, test, coverage, typos
```

Installing in an app:

```rust
// src/app.rs
Application::configure()
    .with_providers(|providers| {
        providers.add(cerebra::CerebraServiceProvider);
    })
```

---

## 5. Phases

### Phase 0: Spike and verification (½–1 day) — **done, see [ADR 0001](docs/adr/0001-design.md)**
- Run `laravel new spike --rust` and add a path-dependency package with a
  provider, one `#[command]`, one `#[listener]` and one `Section`. Confirm the
  discovery calls behave as the docs describe.
- **Check before committing to the design:**
  1. Can a third-party crate's attribute macros take part in Laravel's
     discovery, or does Cerebra need its own registry (`inventory`/`linkme`)?
     The current assumption is its own registry.
  2. Does Laravel Rust ship a `make:*` generator API or stub convention? If it
     does, Cerebra's generators use it.
  3. Is `#[derive(Validate)]` usable outside HTTP input, as the validation
     docs' "standalone" section suggests?
  4. Does wrapping a generic function in a generated `#[job]` struct work with
     the queue's job naming and serialization?
  5. Does a durable `#[workflow]` work when generated from a macro and
     generic over the payload?
- Output: a short ADR in `docs/adr/0001-design.md` that confirms or adjusts §3.
- **Result (2026-12-01):**
  1. Both. Cerebra's macros emit Laravel attributes, which are discovered normally. Its
     own kinds need its own `inventory` registry.
  2. No public generator API. Cerebra ships its own.
  3. Yes. `#[validate]` can't sit on a generic newtype.
  4. Yes, as a concrete generated wrapper.
  5. Not generic itself. A concrete wrapper calls a generic driver, and replay is proven.

  §3, §4 and the phases below were updated to match.

### Phase 1: Core runtime, sync only (MVP) — **done, see [ADR 0003](docs/adr/0003-core-runtime.md)**
- `Procedure` trait, `Steps`, `Flow`, the `#[cerebra::action]` and
  `#[cerebra::procedure]` macros.
- Sync runner inside `db::transaction`, with cancellation, `run_if` skip and
  nested procedures (local cancel scope).
- Validation before the first step, and `cerebra::Error::InvalidPayload`.
- Lifecycle events and tracing span/context with `run_id` (UUID v7).
- Tests: port `ProcedureTest`, `ActionTest`, `QueryTest`, minus the
  deprecated-alias tests.
- **Result (2026-12-01):** 45 tests (34 integration on in-memory SQLite, 10 macro
  unit tests, 1 trybuild test with 10 UI cases) plus 3 compiled doctests. 100% line
  coverage. Also added: `#[cerebra::query]`, `#[derive(cerebra::Payload)]`, the registry,
  and `Inject<T>` action parameters through `laravel::resolve`. Decisions, deferred items,
  and an upstream finding (`laravel-rust` 0.1.4 doesn't build with only `database`) are
  in [ADR 0003](docs/adr/0003-core-runtime.md).
- **Review (2026-12-01):** the independent review asked for fixes first; all seven findings
  are now fixed and pinned by `tests/regressions.rs` (ADR 0003, "Review resolutions"). There
  are now 58 tests.

### Phase 2: Sensitive data — **done, see [ADR 0002](docs/adr/0002-sensitive.md)**
- **Result (2026-12-01):**
  - `SensitiveString` (validatable, `Newtype`) and `Sensitive<T>`, both redacting
    `Debug`/`Display`/`Serialize`.
  - `#[sensitive]` and type-detected keys on `#[derive(cerebra::Payload)]`, plus
    `#[payload(no_validate)]`.
  - `cerebra::redact`, redacted payload snapshots in action events, and redacted `message`
    on error events.
  - `Stored<T>`: encrypted with `APP_KEY` via `laravel::crypt`, checked against the real
    `jobs` and `workflow_runs` rows.
  - 29 ported tests, plus a `trybuild` case. Payloads deriving `cerebra::Payload` now need
    `Serialize`.
  - **Review (2026-12-01):** the independent review asked for fixes first; both blockers,
    all majors and all minors are resolved. The core moved to an explicit-handshake
    serializer with per-walk frames and versioned per-wrapper envelopes. Enum payloads are
    checked, and `Redacted` is sealed. Fixes are pinned by `tests/sensitive_review.rs`.
    Documented limitations are in ADR 0002.
- Decided: option A, a validatable concrete `SensitiveString` (`#[derive(Newtype)]`) plus a
  generic `Sensitive<T>` for unvalidated values (ADR 0001 Q3, ADR 0002 D1).
- Encrypted serde representation through `Stored<T>` (queue and workflow store, ADR 0002 D5).
- `Sensitive<T>`, `#[sensitive]`, `redact()`, procedure → action inheritance.
- Tests: port **all** of `SensitiveTest`, including the leak regressions from
  `f2871b4` and `314e947`. Add a test that `{:?}` of every event never
  contains the secret.

### Phase 3: Queues — **done, see [ADR 0004](docs/adr/0004-queues.md)**
- Generated jobs hold `Stored<P>` and redact the error they return to Laravel's worker
  (ADR 0002 D5, D7).
- `#[cerebra::action(queued, queue, delay, tries, backoff)]` generates a
  `Queueable` job.
- Procedure `queue = "…"` acts as the fallback queue, matching the PHP
  `dispatchQueued` rule.
- `RegisterUserProcedure::dispatch(payload)` sends the whole procedure as a job.
- Tests use `queue::fake()`. They assert that dispatch happens after commit and
  that nothing is dispatched on rollback.
- **Result (2026-12-01):**
  - Queued actions become concrete jobs carrying `Stored<P>` and the dispatching run.
    `queue`, `delay`, `tries`, `backoff` and `name` options; the procedure-queue fallback;
    `run_if` and validation before dispatch.
  - `#[cerebra::procedure(queued)]` adds `dispatch`. `ActionQueued` fires at dispatch, and
    execution events fire in the worker. Errors handed to Laravel are redacted.
  - Verified on real root transactions, real `queue:work`, and a real `failed_jobs` row.
    22 tests plus 3 `trybuild` cases.
  - **Review (2026-12-01):** the independent review asked for fixes first; all three
    blockers, three majors and the minor are fixed, with none rejected:
    - worker-side validation, service and restore errors are redacted;
    - `run()` runs a queued action inline, and `ActionQueued` fires before the push;
    - a single after-commit outbox per root run attempts every job.

    Every fixed guarantee is shown by a sabotage that makes its test fail. 32 queue tests.

### Phase 4: Chained and durable procedures — **done, see [ADR 0005](docs/adr/0005-durable.md)**
- `#[cerebra::procedure(durable, name = "…")]` (replaces `$chain = true`) generates a concrete
  Laravel `#[workflow]` adapter, `<Procedure>Workflow { payload: Stored<P> }` (named `<Workflow>Durable` before ADR 0011), and
  `<Procedure>::start(payload)`. The generic driver `durable::drive::<W>` sits behind it.
- Each action is `run.step("<action name>", …)`, and repeats are `name#2`, `name#3`. Events
  are emitted inside steps (`cerebra:processing`, `cerebra:processed`, `cerebra:failed`, renamed
  `cerebra:failure` by ADR 0008 D4).
  `run_if` is pure, and the replay rule is that I/O happens only inside actions.
- Step outputs are the payload as `Stored<P>` (never `snapshot()`). Errors handed to Laravel
  are redacted (ADR 0002 D7), and this is asserted on the real workflow rows.
- Queued actions become steps (their `delay` is a sleep). This closes ADR 0004's crash window.
- `tries`, `backoff` and `timeout` are per-action step options. `CurrentRun::step_key` is an
  idempotency key per action. `start_with` takes Laravel's start options after validation.
- **Changed from the original plan:** no default `.purge_when_finished()`. Payloads are
  already encrypted, and purged failed runs can't be retried (ADR 0005 D10).
- Tests use `workflow::fake()` / `app.workflow(..)`. One crash-and-resume test uses a real
  worker.

### Phase 5: Config and provider — **done, see [ADR 0006](docs/adr/0006-config-provider.md)**
- `CerebraConfig` section (`CEREBRA_ROOT`, `CEREBRA_USE_DOMAINS`, `CEREBRA_USE_SUFFIX`, the
  three suffixes, `CEREBRA_LOG_ENABLED`) and `CerebraServiceProvider`
  (`config.discover`, `app.discover`, `app.events().discover`). With no root (the default
  since Phase 6), the generators use the flat layout.
- Log listeners for every lifecycle event, gated on `CEREBRA_LOG_ENABLED`, with Brain's
  messages; errors log at `error`, and only redacted data is logged.
- `InvalidPayload` renders as Laravel's own invalid input, and only for a `422`: a JSON body, or
  a redirect back with errors. The old input is the payload's redacted snapshot, never a raw
  request value.

### Phase 6: Console — **done, see [ADR 0007](docs/adr/0007-console.md)**
- `make:procedure`, `make:action`, `make:query` and `--test`, honoring
  `root`, `use_domains` and `use_suffix` (Rust naming: `snake_case` files and
  fns, `PascalCase` structs). Each generator also inserts the `mod` lines.
- `cerebra:show [--procedures|--actions|--queries] [--filter=] [--domain=]` renders
  the tree from the registry, ported from `Printer`.
- `cerebra:run [--rerun]`: target picker → payload prompts per field type,
  using `password` for sensitive fields → sync or queued → result. History goes
  in `storage/cerebra/history.json` with sensitive values never stored.
  Port Brain `f2871b4`'s console fixes (ADR 0002, port coverage): hidden prompts for
  sensitive keys, redacted result tables (F7), procedure-level sensitive flags (F8), masked
  rerun previews (F9), and redacted run errors (F10).
- Tests use `app.command("cerebra:show --filter=User")` with output assertions.
- Revised after review: generations are all-or-nothing (preflight, `create_new`, rollback);
  inline and `#[path]` modules are refused; `cerebra:run` decodes before its preview, keeps
  recorded sensitive fields, and identifies targets by kind and path. **The default layout
  is flat** (`src/procedures/`, `src/actions/`, `src/queries/`); `CEREBRA_ROOT` is opt-in, and a
  root named like an imported crate becomes `<name>_app`.
- Done as planned, plus: `--model` for `make:query`; a golden test that compiles the
  generated code (`tests/generated.rs`); a field schema from `#[derive(Payload)]` and a
  type-erased runner in the registry. Each generated action has its own payload struct.
  No separate `make:test`: `--test` covers it.

### Phase 7: Docs and release readiness — **done** (no ADR; see [CHANGELOG.md](CHANGELOG.md))
- `README.md` in Brain's README's voice, for the workspace and as the `cerebra` crate's readme.
  Its Rust examples are doctests (`ReadmeDoctests`, `cfg(doctest)`).
- [Coming from Brain](docs/coming-from-brain.md): every Brain concept and API, including the
  deprecated `Process`/`Task`, mapped to Cerebra, and the intentional differences from the
  ADRs. Its Rust examples are doctests too.
- `examples/demo-app`: a Laravel Rust application with a register-user procedure (a sync
  action, a queued action, a sensitive password), a durable procedure and a query, with its
  tests. It is a workspace member, and CI's `demo-app` job builds it and runs its tests.
- Packaging:
  - complete metadata for both crates, at 0.1.0;
  - `cargo package --list`;
  - `cargo publish --dry-run` for `cerebra-macros`, then both together with
    `--features cerebra/sqlite`. Both pass, and the uploads were aborted.
  - **Nothing is published:** `publish = false` stays until the maintainer releases
    (CONTRIBUTING.md).
- Laravel Rust 0.1.4 doesn't build with `database` and no driver (ADR 0003, "Findings for
  later phases"). Cerebra gained `sqlite`/`postgres`/`mysql` features and
  `[package.metadata.docs.rs] features = ["sqlite"]`. A draft upstream issue, not filed, is in
  `docs/upstream/laravel-rust-database-feature.md`.
- `CHANGELOG.md` (unreleased 0.1.0), `LICENSE.md` (MIT), `CONTRIBUTING.md`.
- CI gained `demo-app`, `docs` (`RUSTDOCFLAGS=-D warnings`) and `package` jobs.

### Next steps / v2

Everything deferred or recorded as a known limitation in ADRs 0001–0010, and the decisions
still open.

**Done in v2, batch 1 (ADR 0008)**

- ~~Expose Laravel's remaining job options on queued actions~~: `connection` (applied per
  dispatch: Laravel Rust 0.1.4's `#[job]` has no connection), `retry_for`, `max_errors`,
  `debounce_for`, `max_wait` and a payload `debounce_id`; per-dispatch overrides through
  `<action>::dispatch_with(payload, |d| d.on_connection(..).on_queue(..).delay(..))`; routes
  holding a payload secret are refused; debounce IDs are stored as an HMAC under `APP_KEY`;
  `delay` takes a span or a time (D1).
- ~~The generated `<Name>Job` structs can clash with a user type~~: a queued action's job is
  `<action>::Job`, defined in the companion module (D2). Procedures keep `<Procedure>Job` and
  `<Procedure>Durable`: a struct has no companion module (D2, known limitation).
- ~~The debug assertion that the step list is stable between replays (§8)~~: `cerebra:processing`
  records the list; a debug build fails a replay whose list differs, naming the first
  differing step; a release build warns (D3).
- ~~`workflow:retry` doesn't re-announce a second failure as `ProcedureError`~~: `cerebra:failure` (renamed from `cerebra:failed`)
  is recorded as failed, so a retry deletes it (D4).

**Done: security, data quality and AI tooling (ADR 0012)**

- The security audit's fixes: envelopes opened only in `Stored` (H1), strict restore and the
  step key (L3), panics caught (M1), one redaction matcher with renderings, overlaps,
  idempotence and caps (M2, M3, L1, L4), redacted 422 field names (L2), and the informational
  items (HKDF debounce subkey, `ct_eq`, owner-only history).
- Property tests, data-quality tests, the cross-sink leak sweep, generator path tests, fuzz
  targets, cargo-deny, `#![forbid(unsafe_code)]`.
- The `cerebra` skill, `cerebra:install`, `cerebra:show --json`, `llms.txt`,
  `docs/ai/reference.md`, clearer macro errors.
- The CRAP gate (`tools/crap`, docs/crap.md) and Clippy's complexity lints.
- Open: binding envelopes to their field (ADR 0012 D6).

**Done: the rename to procedures (ADR 0011)**

- Cerebra's `Workflow` is now a **procedure**: `cerebra::Procedure`, `#[cerebra::procedure]`,
  `Procedure*` events, the `cerebra.procedure` span, `src/procedures/`, `make:procedure`,
  `cerebra:show --procedures`, `CEREBRA_PROCEDURE_SUFFIX`, and a durable procedure's Laravel
  adapter is `<Name>Workflow`. "Workflow" now means Laravel's durable workflows only.

**Done in v2, batch 3 (ADR 0010)**

- ~~Flatten nested procedures into the outer run's steps (ADR 0005 D8)~~: a durable run's nested
  procedure actions are steps named `<nested>/<action>`, each recorded, retried and keyed on its
  own, with the nested procedure's events, run ID and cancel kept; runs started before keep the
  one-step layout, detected from their recorded step list (D1).
- ~~A step error that held a secret loses `fatal` / `retry_after`~~: `cerebra::fatal` and
  `cerebra::retry_after` survive redaction, and so does Laravel's own `fatal` (recognised by its
  type name); Laravel's own `retry_after` keeps only "retry" (D2).
- ~~An after-commit failure ... `workflow:retry` can't get past it~~: `workflow:retry` acknowledges
  the lost follow-up work, recorded by the `cerebra:follow-ups` step, and completes the run (D3).
- ~~Payload reuse across procedures (§7.4)~~: `#[payload(get = Trait)]` / `#[payload(get_mut = Trait)]`
  accessors, and `#[cerebra::action(payloads = [A, B])]` on an action generic over its payload,
  expanded per payload with a `Payloads` trait in the companion module (D4).
- ~~A queued job's `failed` hook sees the redacted error, not the original type~~: a typed
  `cerebra::JobFailure` (status, redacted message, type name, fatal), a `failed = hook` action
  option, and `cerebra::fatal` failing a job without its remaining tries (D5).

**Done in v2, batch 2 (ADR 0009)**

- ~~`cerebra:show` doesn't port Brain's grouping by subdirectory~~: items under a subdirectory
  of `procedures`/`actions`/`queries` are grouped, with Brain's `PrinterTest` layout; the
  domain filter is unchanged (D1).
- ~~The generators refuse custom `#[path]` and inline module layouts~~: they follow both as
  rustc resolves them; only `#[cfg]` duplicates, `cfg_attr` paths and paths leaving the crate
  are refused, saying why (D2).
- ~~`cerebra:run` doesn't port Brain's model search~~: `#[payload(model = User)]` on a key
  field; `cerebra:run` searches the table and offers the rows found (D3).
- `SensitiveString` route parameters and query bindings: **not possible** without Laravel's
  `validation::__private::Project`; re-examined, documented and pinned by tests (D4).
- ~~`#[serde(skip_serializing)]` on a sensitive field of a nested struct isn't seen~~: a nested
  struct that derives `cerebra::Payload` is collected through its `__secrets` (D5).

**Release (maintainer only)**

- Check the name (GitHub, domain, trademark) and decide whether to rename the repository from
  `brain-rust` to `cerebra` (§7.1). Replace the placeholder `repository` URL.
- File, or drop, the upstream issue in `docs/upstream/laravel-rust-database-feature.md`. Once
  Laravel fixes it, the `sqlite`/`postgres`/`mysql` features can go.
- Set `publish = true`, then publish `cerebra-macros`, then `cerebra --features sqlite`.

**Runtime and queues**

- A queued procedure's `<Procedure>Job` and a durable procedure's `<Procedure>Durable` can still
  clash with a user type of that name (ADR 0008 D2).
- Cerebra repeats Laravel's private routing rule so a `sync` dispatch doesn't claim a waiting
  debounced job's ID (ADR 0008 D1); report upstream that `send` should check `runs_inline`
  before `debounce::claim`.
- Brain's event `meta` timestamps aren't ported; timestamps come from `tracing` (ADR 0003).
- Actions as structs with `impl Action`, closer to Brain's classes (§7.2).

**Durable procedures (ADR 0005)**

- Laravel's own `workflow::retry_after` on an error that quotes a secret loses its time
  (ADR 0010 D2); a public accessor upstream would fix it.
- A flattened nested procedure commits per action, not in one transaction (ADR 0010 D1).
- `run_if` runs on every replay, so it must stay pure and cheap.
- A changed step list only warns in release builds (ADR 0008 D3); decide whether it should
  fail there too.
- `purge_when_finished` is opt-in (`start_with`), not the default (D10).

**Sensitive data (ADR 0002)**

- A `SensitiveString` passed as a route parameter or a query binding uses its real value;
  only a public `Project` (or a `Newtype` option without bindings) upstream would fix it
  (ADR 0009 D4).
- Map keys inside a secret are secrets too; non-string keys are refused by storage.
- A short secret redacts every occurrence of its value in a message.
- `$cerebra_sensitive` is a reserved key.
- A nested struct that doesn't derive `cerebra::Payload` is collected only through
  serialization (ADR 0009 D5).
- `u128`/`i128` beyond 64 bits rely on `serde_json`'s `arbitrary_precision`.

**HTTP (ADR 0006)**

- The old input of a failed form is the payload's non-sensitive fields, not the raw form.
- An application's `dont_flash` list isn't applied to Cerebra's old input: Laravel keeps it
  crate-private.

**Console (ADR 0007)**

- `cerebra:show` finds domains and groups from module paths, not files (ADR 0009 D1).
- `cerebra:run` asks for anything but scalars and strings as JSON. It enters a payload without
  a schema hidden and offers only payloads that implement `Deserialize`. Its model search is a
  term then a choice, not a live search (ADR 0009 D3).
- The generators refuse modules declared under `#[cfg]` variants or a `cfg_attr` path
  (ADR 0009 D2).
- `cerebra:eject`, a Rust take on `brain:eject` (§7.5).

**Quality (§6, §8)**

- A Postgres (and MySQL) compatibility job in CI; the tests run on SQLite (ADR 0001).
- `cargo public-api` checks, `lefthook` pre-commit hooks and a `clippy::cognitive_complexity`
  threshold, listed in §6 but not set up.

---

## 6. Quality gates (Rust equivalents of the PHP toolchain)

| PHP | Rust |
|---|---|
| Pint | `cargo fmt --check` |
| PHPStan | `cargo clippy --all-targets -- -D warnings` (+ `clippy::pedantic` on `cerebra`) |
| Rector | — (compiler and clippy) |
| Peck | `typos` |
| Pest + 100% coverage | `cargo nextest run` + `cargo llvm-cov --fail-under-lines 100` |
| `test:crap` / complexity | `clippy::cognitive_complexity` threshold |
| laradumps `dd/dump` check | `clippy::dbg_macro`, `clippy::print_stdout` denied in lib code |
| CaptainHook | `lefthook` (pre-commit: fmt, clippy, typos) |
| Arch tests | `trybuild` UI tests for macro errors, plus a public-API check (`cargo public-api`) |

Macro ergonomics get `trybuild` compile-fail tests, for example "action with
wrong payload type in `steps![]` gives a readable error".

---

## 7. Open decisions

1. **Name.** Decided: **Cerebra**. The crates are `cerebra` (runtime) and
   `cerebra-macros` (proc macros), so user code writes `use cerebra::prelude::*`
   and `#[cerebra::action]`. Commands use the `cerebra:` prefix and env vars use
   `CEREBRA_*`. The name nods to Brain without reusing it. `brain`, `brain-rs`
   and the `laravel-` prefix were all ruled out. Checked on 2026-12-01: both
   crate names were free on crates.io. Still to do: check GitHub, domain and
   trademarks, and decide whether to rename this repo from `brain-rust` to
   `cerebra`.
2. **Actions as functions or structs.** The plan uses functions to match the
   Laravel Rust docs. Structs with `impl Action` would read closer to PHP
   Brain.
3. ~~**Name clash with Laravel's `#[workflow]`.**~~ Decided by the maintainer:
   Cerebra's concept is a **procedure** (`#[cerebra::procedure]`, `cerebra::Procedure`,
   `src/procedures/`), and a durable procedure runs on a Laravel workflow, its generated
   `<Name>Workflow` adapter (ADR 0011).
4. **Payload reuse across procedures.** Should v1 include accessor-trait
   derives, or ship concrete types only?
5. **`cerebra:eject`.** Drop it, or add a Rust version of PHP's `brain:eject` that copies the crate
   source into the app?

---

## 8. Risks

- **Laravel Rust 0.x churn.** Pin the version and keep the `examples/demo-app`
  end-to-end test so breakage shows up right away.
- **Macro complexity.** Proc-macro errors can be awful. Mitigate with
  `trybuild` tests and by keeping macros thin, with the logic in the runtime
  crate.
- **Durable procedure semantics differ from Bus chains.** Replay means `steps()`
  has to be deterministic. Document it and add a debug assertion that the
  step list is stable between replays. *Done: ADR 0008 D3.*
- ~~Testing needs PostgreSQL.~~ Resolved in Phase 0: `refresh_database` supports
  in-memory SQLite, so CI runs without a database service. A Postgres compatibility job
  can be added later.
- **Reliance on framework behaviour without a public contract.** Generic-rejection rules and
  the hidden `Project` bound on `Validate` fields can change in any 0.x release. Cerebra
  never calls `__`-prefixed APIs.
