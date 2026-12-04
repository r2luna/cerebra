# Cerebra

**Cerebra** organizes the business logic of a [Laravel Rust](https://laravel.com/rust/)
application into **procedures**, **actions** and **queries**: small, typed, testable steps that
run in a database transaction, log what they do, keep secrets out of logs and storage, and
can run now, in a queue worker, or as a durable procedure that survives restarts.

It is the Rust port of [Brain](https://github.com/r2luna/brain), the Laravel package. If you
know Brain, read [Coming from Brain](docs/coming-from-brain.md) first.

> [!NOTE]
> Cerebra 0.1 targets **Laravel Rust 0.1.4**, which is beta, and pins it exactly. It isn't
> published yet.

## Features

- 🔄 **Procedures** run a list of actions in order, on one typed payload, inside one database
  transaction, with lifecycle events and cancellation.
- ⚡ **Actions** are plain `async fn`s: reusable across procedures, runnable on their own, and
  queueable with one attribute.
- 🔍 **Queries** are plain functions that read data, listed with everything else.
- ⏳ **Durable procedures** record each step, so a run sleeps, retries and resumes after a
  deploy without repeating the steps it already ran.
- 🔒 **Sensitive data** is typed: `SensitiveString` is redacted in logs, events, debug output
  and the errors Cerebra hands to queues and the workflow engine, and encrypted wherever
  Cerebra stores a payload.
- 🧭 **Console commands** generate your procedures, actions and queries, map them in a tree, and
  run any of them interactively.

## Installation

Add the crate:

```shell
cargo add cerebra
```

Your application already enables a database driver on `laravel-rust`, which Cerebra uses too.

Register the provider in `src/app.rs`:

```rust
use cerebra::CerebraServiceProvider;
use laravel::foundation::ApplicationBuilder;

pub fn configure() -> ApplicationBuilder {
    laravel::Application::configure().with_providers(|providers| {
        providers.add(CerebraServiceProvider);
    })
}

fn main() {
    let _ = configure();
}
```

The provider reads Cerebra's [configuration](#configuration), registers its console commands
and log listeners, and renders an invalid payload as a `422`.

## Usage

### Payloads

A payload is the data a procedure's steps read and write: a struct that derives
`cerebra::Payload`. Request input structs make good payloads, since `#[laravel::input]` adds
deserialization and validation:

```rust
use cerebra::SensitiveString;
use serde::Serialize;

#[laravel::input]
#[derive(Debug, Clone, Serialize, cerebra::Payload)]
pub struct RegisterUser {
    #[validate(required, email)]
    pub email: String,
    #[validate(required, min_length(8))]
    pub password: SensitiveString,
    pub user_id: Option<i64>,
}

fn main() {}
```

The `#[validate(..)]` rules run before the first step. A payload that fails them is rejected
with `cerebra::Error::InvalidPayload`, a `422` that renders like Laravel's own validation
errors.

### Actions

An action is an `async fn` that takes the payload, then any services it needs:

```rust
use cerebra::prelude::*;
use laravel::container::Inject;
use serde::Serialize;

#[laravel::input]
#[derive(Debug, Clone, Serialize, cerebra::Payload)]
pub struct RegisterUser {
    pub email: String,
    pub user_id: Option<i64>,
}

/// A service of the application, resolved from its container.
pub struct Users;

impl Users {
    pub async fn create(&self, email: &str) -> laravel::Result<i64> {
        let _ = email;
        Ok(1)
    }
}

/// Creates the user and keeps its ID for the next steps.
#[cerebra::action]
pub async fn create_user(payload: &mut RegisterUser, users: Inject<Users>) -> laravel::Result<()> {
    payload.user_id = Some(users.create(&payload.email).await?);
    Ok(())
}

/// Stops the procedure when the user exists already: the next actions don't run.
#[cerebra::action]
pub async fn stop_if_registered(payload: &mut RegisterUser) -> Flow {
    if payload.user_id.is_some() { Flow::Cancel } else { Flow::Continue }
}

fn main() {}
```

An action returns `()`, `Flow`, `Result<(), E>` or `Result<Flow, E>`. It reads the payload as
`&P` or changes it through `&mut P`, and the next steps see the change. `#[cerebra::action]`
also generates a companion module, so `create_user::run(&mut payload)` runs the action on its
own, with validation and events.

#### One action, several payloads

An action can serve procedures with different payload types. Write it against a trait, let each
payload implement the trait from its fields with `#[payload(get = Trait)]` (a
`fn <field>(&self) -> &T`) or `#[payload(get_mut = Trait)]` (a `fn <field>_mut(&mut self) ->
&mut T`), and list the payloads the action serves:

```rust
use cerebra::prelude::*;
use cerebra::SensitiveString;
use serde::{Deserialize, Serialize};

pub trait HasCard {
    fn card(&self) -> &SensitiveString;
    fn charge_id_mut(&mut self) -> &mut Option<i64>;
}

#[derive(Debug, Clone, Serialize, Deserialize, laravel::validation::Validate, cerebra::Payload)]
pub struct Checkout {
    pub email: String,
    #[payload(get = HasCard)]
    pub card: SensitiveString,
    #[payload(get_mut = HasCard)]
    pub charge_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, laravel::validation::Validate, cerebra::Payload)]
pub struct Renewal {
    pub plan: String,
    #[payload(get = HasCard)]
    pub card: SensitiveString,
    #[payload(get_mut = HasCard)]
    pub charge_id: Option<i64>,
}

#[cerebra::action(payloads = [Checkout, Renewal])]
pub async fn charge_card(payload: &mut impl HasCard) -> laravel::Result<()> {
    let _ = payload.card().expose();
    *payload.charge_id_mut() = Some(42);
    Ok(())
}

#[cerebra::procedure]
pub struct CheckoutProcedure;

impl Procedure for CheckoutProcedure {
    type Payload = Checkout;

    fn steps() -> Steps<Checkout> {
        steps![charge_card]
    }
}

#[cerebra::procedure]
pub struct RenewProcedure;

impl Procedure for RenewProcedure {
    type Payload = Renewal;

    fn steps() -> Steps<Renewal> {
        steps![charge_card]
    }
}

fn main() {}
```

The macro expands the action once per listed payload, as Laravel's jobs and workflows need
concrete types: `charge_card::step()`, `charge_card::run(..)` and, for a queued action,
`charge_card::dispatch(..)` pick the payload's expansion, and each payload gets its own job,
`charge_card::CheckoutJob` and `charge_card::RenewalJob`. `cerebra:show` lists
`charge_card<Checkout>` and `charge_card<Renewal>`.

### Procedures

A procedure is a struct listing its steps:

```rust
use cerebra::prelude::*;
use serde::Serialize;

#[laravel::input]
#[derive(Debug, Clone, Serialize, cerebra::Payload)]
pub struct RegisterUser {
    pub email: String,
    pub paid: bool,
    pub user_id: Option<i64>,
}

#[cerebra::action]
pub async fn create_user(payload: &mut RegisterUser) {
    payload.user_id = Some(1);
}

#[cerebra::action]
pub async fn charge_card(_payload: &mut RegisterUser) {}

#[cerebra::procedure]
pub struct RegisterUserProcedure;

impl Procedure for RegisterUserProcedure {
    type Payload = RegisterUser;

    fn steps() -> Steps<RegisterUser> {
        steps![create_user, charge_card.run_if(|payload| payload.paid)]
    }
}

pub async fn register(payload: RegisterUser) -> laravel::Result<Option<i64>> {
    let payload = RegisterUserProcedure::run(payload).await?;
    Ok(payload.user_id)
}

fn main() {}
```

> [!IMPORTANT]
> Every step of a procedure runs inside **one database transaction**. An error in a step, or
> in a `ProcedureProcessing` listener, rolls back everything the procedure wrote, and returns
> the error to the caller.
>
> Work that runs **after the commit** can fail too: pushing a queued action's job, a
> `db::after_commit` callback, or a `ProcedureProcessed` listener. Then the procedure's data
> **stays committed**, `run` still returns an error (a `laravel::db::AfterCommitError` for
> after-commit work), and the `ProcedureError` event has `committed: true`.

- `run_if` skips a step when its predicate is false. It must be a pure function of the payload.
- A procedure can be a step of another procedure with the same payload type, as in
  `steps![create_user, BillingProcedure]`. It runs in a savepoint, and its `Flow::Cancel` stops
  only itself.
- Each run has an ID, a UUID v7. Inside a run, `cerebra::current_run()` returns the procedure's
  name and its run ID, and log lines carry them through a `cerebra.procedure` span.

### Queries

A query reads data and returns it. `#[cerebra::query]` leaves the function as it is and lists
it in `cerebra:show`:

```rust
#[cerebra::query]
pub async fn active_users(limit: i64) -> laravel::Result<Vec<String>> {
    let _ = limit;
    Ok(Vec::new())
}

fn main() {}
```

## Queues

### Queued actions

`queued` sends an action to the queue instead of running it in the procedure. It takes `&P`,
since it runs later, in a worker, on its own copy of the payload:

```rust
use cerebra::prelude::*;
use laravel::time::ToSpan;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, laravel::validation::Validate, cerebra::Payload)]
pub struct RegisterUser {
    pub email: String,
}

#[cerebra::action(queued, queue = "emails", delay = 10.minutes(), tries = 3, backoff = [10.seconds(), 1.minutes()])]
pub async fn send_welcome_email(payload: &RegisterUser) -> laravel::Result<()> {
    let _ = &payload.email;
    Ok(())
}

pub async fn welcome_again(payload: RegisterUser) -> laravel::Result<()> {
    // Queue it on its own; `None` when its `run_if` skipped it.
    let _job = send_welcome_email::dispatch(payload).await?;
    Ok(())
}

pub async fn welcome_now(payload: RegisterUser) -> laravel::Result<()> {
    // Override where and when this one dispatch goes; validation and `run_if` still come first.
    send_welcome_email::dispatch_with(payload, |dispatch| {
        dispatch.on_connection("redis").on_queue("urgent").delay(0.seconds())
    })
    .await?;
    Ok(())
}

fn main() {}
```

A queued action takes the rest of Laravel's job options:

| Option | Laravel | Notes |
| --- | --- | --- |
| `queue = ".."`, `name = ".."` | `#[job(queue, name)]` | Set `name` before production: a moved action keeps its jobs |
| `connection = ".."` | `PendingDispatch::on_connection` | Applied at every dispatch; Laravel's `#[job]` has no connection |
| `delay = ..` | `PendingDispatch::delay` | Brain's `runIn()`: a span, or a `Timestamp` / `ZonedDateTime` |
| `tries = 3`, `max_errors = 2` | `#[job(tries, max_errors)]` | Whole numbers of at least 1 |
| `backoff = [..]`, `timeout = ..`, `retry_for = ..` | `#[job(..)]` | Spans such as `1.minutes()` |
| `debounce_for = ..`, `max_wait = ..` | `#[job(debounce_for, max_wait)]` | A `delay` replaces the wait, and the dispatch is still debounced |
| `debounce_id = f` | `Job::debounce_id` | `f: Fn(&P) -> impl ToString`; Laravel stores only its keyed digest (HMAC with `APP_KEY`) |

```rust
use cerebra::prelude::*;
use laravel::time::ToSpan;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, laravel::validation::Validate, cerebra::Payload)]
pub struct Reindex {
    pub product_id: i64,
}

/// Of the dispatches for one product within 30 seconds, only the latest runs.
#[cerebra::action(
    queued,
    connection = "redis",
    debounce_for = 30.seconds(),
    max_wait = 5.minutes(),
    debounce_id = |payload: &Reindex| payload.product_id
)]
pub async fn reindex_product(_payload: &Reindex) {}

fn main() {}
```

- In a procedure, a queued action's job is pushed **after the procedure's transaction commits**,
  and dropped if it rolls back.
- Its queue is its own `queue`, else the procedure's `#[cerebra::procedure(queue = "..")]`, else
  the connection's default.
- A queued payload is stored with every sensitive value encrypted, and the error a failed job
  leaves in `failed_jobs` is redacted.
- A connection or queue that holds a sensitive value of the payload is refused: routes are
  stored and logged in plain text. A debounce ID may use `.expose()`, since only its digest is
  stored, but one that shows a value masked (`[redacted]`) is refused, as it would merge
  unrelated dispatches. A dispatch to a `sync` connection runs at once and doesn't debounce.
- The job is `<action>::Job`, in the action's companion module, so it never clashes with a type
  of yours. Its default name is its path, such as `app::actions::send_welcome_email::Job`.
- `#[cerebra::procedure(queued)]` queues a whole procedure with `MyProcedure::dispatch(payload)`.
- A failed job hands Laravel a `cerebra::JobFailure` (its status, redacted message, original
  type name, and whether it was `cerebra::fatal`), which listeners can `downcast_ref`. A
  `cerebra::fatal` error fails the job at once, without its remaining tries. `failed = hook`
  on a queued action calls `async fn hook(payload: &P, failure: &cerebra::JobFailure)` once
  the job fails for good.

### Durable procedures

**A durable procedure runs on a Laravel workflow.** `durable` generates `<Name>Workflow`, a
Laravel Rust durable workflow (`#[workflow]`) that runs the procedure's steps: each action is a
recorded step, so a run can sleep, retry and resume in another worker, after a deploy, without
repeating the steps it already ran. `MyProcedure::start(payload)` starts it; Laravel's own
tools (`workflow:show`, `workflow:retry`, `app.workflow(..)` in tests) see a workflow named
after the procedure's `name`.

Durable runs need Laravel's workflow setup
([Workflows](https://laravel.com/rust/docs/workflows.md)): a migration that holds the workflow
tables, and a queue worker on a connection that supports delayed jobs, such as `database` or
`redis` (not `sync`):

```rust
// database/migrations/2026_01_01_000000_create_workflow_tables.rs
laravel::workflow::tables!();

fn main() {}
```

```shell
laravel migrate
laravel queue:work
```

A durable procedure needs a stable `name`:

```rust
use cerebra::prelude::*;
use laravel::time::ToSpan;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, laravel::validation::Validate, cerebra::Payload)]
pub struct Onboarding {
    pub user_id: i64,
    pub charged: bool,
}

/// Retried up to five times, waiting a minute between tries.
#[cerebra::action(tries = 5, backoff = [1.minutes()], timeout = 30.seconds())]
pub async fn charge_card(payload: &mut Onboarding) -> laravel::Result<()> {
    // The same on every try of this step: an idempotency key for the payment gateway.
    let key = cerebra::current_run().and_then(|run| run.step_key);
    let _ = key;
    payload.charged = true;
    Ok(())
}

/// Runs three days after the previous step, without holding a worker.
#[cerebra::action(queued, delay = 3.days())]
pub async fn send_tips(_payload: &Onboarding) {}

#[cerebra::procedure(durable, name = "users.onboard")]
pub struct OnboardUser;

impl Procedure for OnboardUser {
    type Payload = Onboarding;

    fn steps() -> Steps<Onboarding> {
        steps![charge_card, send_tips]
    }
}

pub async fn onboard(user_id: i64) -> laravel::Result<()> {
    let payload = Onboarding { user_id, charged: false };
    // One active run per user: a second start returns the existing run.
    OnboardUser::start_with(payload, |start| start.unique(format!("onboard.{user_id}"))).await?;
    Ok(())
}

fn main() {}
```

- Each step records the payload it leaves, encrypted, and its lifecycle events, so a resumed
  run neither runs it nor reports it twice.
- Each step runs in its own transaction, and is retried with Laravel's step defaults unless the
  action sets `tries`, `backoff` and `timeout`.
- A queued action is a step of the durable procedure, after its `delay`.
- `start(payload)` starts a run with Laravel's defaults. `start_with` takes Laravel's start
  options (`unique`, `on_connection`, `on_queue`, `delay`), and validates the payload the same
  way.
- Errors that Laravel stores with a failed step or run are redacted.
- A step can run twice if a worker crashes between its commit and its record, so pass
  `step_key` to the external services you call.
- `steps()` must return the same list on every replay. A run records its list when it starts;
  in a debug build, a replay whose list differs fails with an error naming the first step that
  changed, and a release build logs it as a warning.
- `workflow:retry` replays a failed run; if it fails again, `ProcedureError` is announced again.
- A nested procedure's actions are steps of the durable run, named `<nested>/<action>`
  (`#2` for a repeat), so each one is recorded, retried and keyed on its own; the nested
  procedure keeps its own events, run ID and cancel. Its queued actions are steps too, as the
  run's own are. Runs started before this keep running a nested procedure as one step.
- Mark an error `cerebra::fatal(error)` to fail the step without another try, or
  `cerebra::retry_after(10.minutes(), error)` to choose when it is tried again. Both survive
  the redaction of an error that quotes a secret; Laravel's own `workflow::fatal` does too.
- When after-commit work of a step failed, the run fails at its end with
  `ProcedureError { committed: true }`. The work can't be redone by Cerebra: redo it by hand,
  then `workflow:retry` the run, which acknowledges it and completes the run without running
  any action again.

## Sensitive data

Type a secret as `SensitiveString`, or `Sensitive<T>` for any other type, and mark the field
`#[sensitive]`:

```rust
use cerebra::{Sensitive, SensitiveString};
use serde::Serialize;

#[derive(Serialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct Login {
    pub email: String,
    #[sensitive]
    pub password: SensitiveString,
    #[sensitive]
    pub pin: Sensitive<u32>,
}

fn main() {
    let login = Login {
        email: "john@example.com".into(),
        password: "secret123".into(),
        pin: Sensitive::new(4242),
    };

    assert_eq!(format!("{:?}", login.password), "[redacted]");
    assert_eq!(login.password.expose(), "secret123");
    assert_eq!(
        cerebra::redact("Invalid credentials: secret123", &login),
        "Invalid credentials: [redacted]"
    );
}
```

- A sensitive value shows as `[redacted]` in `Debug`, `Display`, JSON, events, logs, and the
  errors Cerebra hands to Laravel's queue and workflow engine. Read the real value with
  `expose()`.
- `run` returns the action's **original error** to its caller, unredacted, so your code can
  match on it. If an error message may quote a secret, redact it before you log or render
  it, as with `cerebra::redact` above.
- Wherever Cerebra stores a payload (a queued job, a durable step), it wraps it in
  `cerebra::Stored<P>`, which encrypts each sensitive value with your `APP_KEY`.
- The sensitive keys belong to the payload type, so every procedure and action that uses the
  payload treats them the same.
- A struct nested in a payload that derives `cerebra::Payload` too has its own sensitive fields
  collected for redaction, even one marked `#[serde(skip_serializing)]`; so are those inside the
  standard containers (`Option`, `Vec`, `Box`, arrays, sets, map values) (ADR 0009 D5).

## Events and logging

Cerebra dispatches an event at each step of a run, as Brain does:

| Event | When |
| --- | --- |
| `ProcedureProcessing`, `ProcedureProcessed` | A procedure starts, or finishes its steps |
| `ProcedureError` | A procedure fails; `committed` says whether its data stayed |
| `ActionProcessing`, `ActionProcessed` | An action starts, or finishes |
| `ActionSkipped`, `ActionCancelled` | `run_if` skipped an action, or `Flow::Cancel` stopped the procedure before it |
| `ActionQueued` | A queued action was handed to the queue |
| `ActionError` | An action failed |

Listen to them like any Laravel event. Their payloads are redacted snapshots:

```rust
use cerebra::events::ProcedureError;
use laravel::event::{Event, listener};

#[listener]
pub async fn alert_on_failure(event: Event<ProcedureError>) {
    tracing::warn!(procedure = event.procedure, error = %event.message, "a procedure failed");
}

fn main() {}
```

Set `CEREBRA_LOG_ENABLED=true` and Cerebra logs each event itself, on the `cerebra` target,
with Brain's messages: `(id: <run id>) Procedure Event: cerebra::events::ProcedureProcessing`.

## Configuration

Cerebra reads these environment variables:

| Variable | Default | Effect |
| --- | --- | --- |
| `CEREBRA_ROOT` | unset | A directory under `src/` for the generators, such as `logic` or `app/logic`; unset, empty or `.` is the flat layout, `src/procedures/`, `src/actions/`, `src/queries/` |
| `CEREBRA_USE_DOMAINS` | `false` | Group generated files by domain: `src/[<root>/]<domain>/procedures/` |
| `CEREBRA_USE_SUFFIX` | `false` | Add the type's suffix to generated names |
| `CEREBRA_PROCEDURE_SUFFIX` | `Procedure` | The procedures' suffix |
| `CEREBRA_ACTION_SUFFIX` | `Action` | The actions' suffix |
| `CEREBRA_QUERY_SUFFIX` | `Query` | The queries' suffix |
| `CEREBRA_LOG_ENABLED` | `false` | Log every lifecycle event |

The switches read `true`, `1`, `on`, `yes` and `false`, `0`, `off`, `no`, in any case; an empty
value is unset, so the default. Any other value stops the application at startup, naming the
variable. Every combination of these settings is generated and compiled in CI
(`tests/matrix.rs`, ADR 0013).

Change a setting in code in `src/app.rs`, after the provider has read it; code wins over the
environment:

```rust
use cerebra::{CerebraConfig, CerebraServiceProvider};

fn main() {
    let _app = laravel::Application::configure()
        .with_providers(|providers| {
            providers.add(CerebraServiceProvider);
        })
        .with_config(|config, _| {
            config.section_mut::<CerebraConfig>().log = true;
        });
}
```

## Console commands

### Generating procedures, actions and queries

```shell
laravel make:procedure RegisterUser --test
laravel make:action create_user
laravel make:query active_users --model User
```

Each generator writes the file, with names in Rust's case: `src/procedures/register_user.rs`
holds `RegisterUser`, `src/actions/create_user.rs` holds `create_user`.

- **Modules:** it declares every module on the way in `src/lib.rs` and the parent `mod.rs`
  files. It follows your layout as rustc does: a module at another `#[path = ".."]`, and an
  inline `mod x { .. }` (with or without `#[path]`), whose block gets the declaration. A new
  declaration never splits an item from its attributes. It refuses, saying why, only what it
  can't follow safely: a module declared twice under `#[cfg]`, a path set with `cfg_attr` or
  not written as a string literal, or a path that leaves the crate, symbolic links included.
- **Prompts:** it asks for a missing name, and for a missing domain with `CEREBRA_USE_DOMAINS`,
  offering the domains that exist.
- **Names:** a name or domain in any style (`BillingOps`, `billingOps`, `billing-ops`,
  `"billing ops"`) becomes `snake_case` (`billing_ops`). It refuses, saying what to write instead,
  a Rust keyword (`type`, `self`), a leading digit, non-ASCII letters, a nested domain
  (`billing/invoices`: set `CEREBRA_ROOT=billing` instead), a procedure named like a prelude item
  it imports (`Procedure`, `Flow`, `Steps`), and a suffix setting that can't end a name.
- **Safety:** it never overwrites a file. If anything fails, it leaves the crate as it was.
- **`--test`** adds a test in `tests/`.
- **Clashing roots:** a `CEREBRA_ROOT` named like a crate the generated code imports, such as
  `cerebra`, is written as `cerebra_app` instead, so it doesn't shadow the crate in
  `src/lib.rs`.

### Mapping your application

`cerebra:show` prints every procedure, action and query, by domain:

```shell
laravel cerebra:show                 # everything
laravel cerebra:show -v              # with each procedure's steps
laravel cerebra:show -vv             # with each payload's fields
laravel cerebra:show --procedures --filter=user --domain=billing
```

Items in a subdirectory of `procedures`, `actions` or `queries`, such as
`src/billing/actions/refunds/partial_refund.rs`, are grouped under it (`REFUNDS`), after the
domain's other items, as Brain's printer does.

### Running procedures and actions

`cerebra:run` asks what to run, prompts for each field of its payload (without echo for
sensitive fields), previews the payload with secrets masked, and runs it now, queued, or as a
durable run:

```shell
laravel cerebra:run
laravel cerebra:run --rerun          # pick a previous run; sensitive fields are asked again
```

A field that holds a model's key can be picked by searching the model's table, as Brain's
`brain:run` does for a model property. Mark it `#[payload(model = User)]`: `cerebra:run` asks
for a search term, shows up to ten rows matching the model's `name`, `title` or `email`
column (else its key), ignoring case on every database, and puts the chosen row's key in the
field. A sensitive field can't be a model picker: its term and the keys would be shown.

```rust
use serde::{Deserialize, Serialize};

#[laravel::model::model]
pub struct User {
    pub id: i64,
    pub email: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, laravel::validation::Validate, cerebra::Payload)]
pub struct AssignTicket {
    #[payload(model = User)]
    pub user_id: i64,
    pub subject: String,
}

fn main() {}
```

Runs are kept in `storage/cerebra/history.json`, without any sensitive value. Fields that
aren't plain text or numbers, such as a struct that may hold a `SensitiveString`, are entered
without echo too, and a payload that would still hold a secret isn't stored: its rerun asks
for it again.

## Testing your procedures

Procedures are plain Rust, so test them with Laravel's test helpers:

```rust
use cerebra::events::ActionSkipped;
use cerebra::prelude::*;
use laravel::testing::prelude::*;
use serde::Serialize;

#[laravel::input]
#[derive(Debug, Clone, Serialize, cerebra::Payload)]
pub struct RegisterUser {
    pub email: String,
    pub paid: bool,
}

#[cerebra::action]
pub async fn charge_card(_payload: &mut RegisterUser) {}

#[cerebra::procedure]
pub struct RegisterUserProcedure;

impl Procedure for RegisterUserProcedure {
    type Payload = RegisterUser;

    fn steps() -> Steps<RegisterUser> {
        steps![charge_card.run_if(|payload| payload.paid)]
    }
}

pub fn create() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("DB_CONNECTION", "sqlite"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(cerebra::CerebraServiceProvider);
        })
        .create()
}

#[laravel::test(app = create)]
async fn a_free_sign_up_skips_the_charge(_app: Application) -> laravel::Result<()> {
    let events = laravel::event::fake();
    RegisterUserProcedure::run(RegisterUser { email: "john@example.com".into(), paid: false }).await?;
    events.assert_dispatched_where::<ActionSkipped>(|event| event.action == charge_card::NAME);
    Ok(())
}

fn main() {}
```

- `laravel::queue::fake()` asserts the jobs a queued action pushed, such as
  `queue.assert_pushed::<send_welcome_email::Job>()`.
- `laravel::workflow::fake()` asserts the runs a durable procedure started.
- `app.workflow(OnboardUserWorkflow { payload: cerebra::Stored(payload) })` runs a durable
  procedure step by step, with `app.travel(..)` and `run.advance()` to move it through its
  sleeps.

See [`examples/demo-app`](examples/demo-app) for an application that uses all of it, with its
tests.

Use the [Cerebra To-do demo](examples/cerebra-todo) to watch procedures, queued jobs, and
durable retries in a live timeline.

## Known limitations

These are recorded, with their reasons, in [`docs/adr/`](docs/adr):

- **Laravel Rust 0.1.4 needs a database driver to build.** Cerebra can't be built on its own
  with only Laravel's `database` feature; an application always has a driver. Cerebra's
  `sqlite`, `postgres` and `mysql` features exist for building it alone
  ([upstream](docs/upstream/laravel-rust-database-feature.md)).
- **Sensitive values:**
  - a `SensitiveString` passed as a route parameter or a query binding uses its real value:
    Laravel's `Validate` only accepts it through `#[derive(Newtype)]`, which generates both
    (ADR 0009 D4);
  - a short secret, such as a `Sensitive<u8>`, redacts every occurrence of it in a message,
    in any case;
  - a message whose payload has more than 10,000 secrets is withheld rather than redacted
    (ADR 0012 D8);
  - a stored envelope isn't bound to its field: someone who can write the jobs or workflow
    tables can move one to another sensitive field (ADR 0012 D6);
  - Rust's default panic hook prints a panic's message to stderr before Cerebra catches it:
    set your own hook if stderr reaches shared logs (ADR 0012 D7);
  - the key `$cerebra_sensitive` is reserved in stored payloads (ADR 0002).
- **Queued actions:** a queued procedure's job is still `<Procedure>Job`, next to the procedure;
  rotating `APP_KEY` changes debounce IDs; to keep a `sync` dispatch from discarding waiting
  debounced jobs, Cerebra repeats Laravel's private routing rule (ADR 0008).
- **Durable procedures** (ADR 0005, ADR 0010):
  - Laravel's own `workflow::retry_after` on an error that quotes a secret loses its time
    (use `cerebra::retry_after`);
  - a flattened nested procedure's actions each commit on their own, not in one transaction;
  - `run_if` runs on every replay, so it must be pure.
- **Old input:** an invalid browser form gets the payload's non-sensitive fields as old input,
  not the raw form, and an application's `dont_flash` list doesn't apply to it (ADR 0006).
- **Console** (ADR 0007):
  - `cerebra:show` finds domains and groups from module paths (ADR 0009 D1);
  - `cerebra:run` asks for anything that isn't a scalar or a string as JSON, and only offers
    payloads that implement `Deserialize`;
  - the generators refuse a module declared under `#[cfg]` variants or a `cfg_attr` path
    (ADR 0009 D2).

## Coming from Brain

Brain's processes, tasks, procedures and actions all map to Cerebra; some behaviour differs on
purpose. [Coming from Brain](docs/coming-from-brain.md) lists every concept, API and
difference.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). The design decisions are in [`docs/adr/`](docs/adr),
and the roadmap is in [PLAN.md](PLAN.md).

## Security

If you discover a security vulnerability, please email Rafael Lunardelli instead of opening
an issue.

## Credits

- [Rafael Lunardelli](https://github.com/r2luna), the author of Brain
- [All contributors](https://github.com/r2luna/cerebra/contributors)

## License

The MIT License (MIT). See [LICENSE.md](LICENSE.md).
