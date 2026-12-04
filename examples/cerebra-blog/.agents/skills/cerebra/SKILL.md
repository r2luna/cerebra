---
name: cerebra
description: Builds business logic with Cerebra in a Laravel Rust app - procedures, actions and queries over typed payloads, sensitive data (SensitiveString, Sensitive<T>, Stored<T>), queued actions and durable procedures, lifecycle events, the cerebra:* and make:* commands, and their tests. Use when writing or changing anything with #[cerebra::procedure], #[cerebra::action], #[cerebra::query] or #[derive(cerebra::Payload)], or when fixing their compile errors.
---

# Cerebra

Cerebra organizes a Laravel Rust app's business logic into **procedures** (an ordered list of
steps over one typed payload, in one database transaction), **actions** (`async fn` steps) and
**queries** (functions that read). It targets Laravel Rust 0.1.4. The full reference is
`README.md`; exact macro options are in `references/macros.md`; the API cheat sheet is
`docs/ai/reference.md`.

Vocabulary: a Cerebra unit is a **procedure**. "Workflow" means only Laravel Rust's durable
workflow, which a durable procedure runs on (its generated `<Name>Workflow` adapter).

Discover what an app already has before adding to it: `laravel cerebra:show -vv` prints every
procedure (with steps), action, query and payload field. `laravel cerebra:show --json` emits the
same registry as JSON with a versioned schema (`"schema": "cerebra.registry/1"`): read it
instead of grepping when you need the app's procedures programmatically.

## Choosing the unit

- **Action**: one unit of work that reads or changes the payload. Reusable across procedures,
  runnable alone with `my_action::run(&mut payload)`. Default choice for new logic.
- **Procedure**: several actions that must run in order, on one payload, all-or-nothing in one
  transaction, with lifecycle events and `Flow::Cancel`. Callers use `MyProcedure::run(p)`.
- **Query**: reads and returns data, no payload, no events. `#[cerebra::query]` only lists it.
- **Queued action** (`queued`): side effects that may run later in a worker (emails,
  webhooks). Pushed after the procedure commits.
- **Queued procedure** (`procedure(queued)`): run the whole procedure in a worker, as one job.
- **Durable procedure** (`procedure(durable, name = "..")`): multi-step runs that must survive
  restarts, sleep for hours or days, or retry one step without repeating finished ones.

## Payloads

```rust
use cerebra::SensitiveString;
use serde::Serialize;

#[laravel::input] // Deserialize + Validate, for request input
#[derive(Debug, Clone, Serialize, cerebra::Payload)]
pub struct RegisterUser {
    #[validate(required, email)]
    pub email: String,
    #[validate(required, min_length(8))]
    pub password: SensitiveString, // sensitive by its type
    pub user_id: Option<i64>,      // written by a step
}
```

- The derive needs `Serialize`, and `laravel::validation::Validate` (from `#[laravel::input]`
  or `#[derive(Validate)]`) unless the struct has `#[payload(no_validate)]`.
- Rules run once, before the first step; failure is `cerebra::Error::InvalidPayload` (`422`).
- Queued and durable payloads must also be `Deserialize` (and `Clone` is expected).
- Field options: `#[sensitive]`, `#[payload(model = User)]` (`cerebra:run` picker),
  `#[payload(get = Trait)]` / `#[payload(get_mut = Trait)]` (accessor impls, below).

One action for several payload types: write it against a trait, have each payload implement
the trait from its fields, and list the payloads:

```rust
pub trait HasCard {
    fn card(&self) -> &SensitiveString;
    fn charge_id_mut(&mut self) -> &mut Option<i64>;
}

#[derive(Debug, Clone, Serialize, Deserialize, laravel::validation::Validate, cerebra::Payload)]
pub struct Checkout {
    #[payload(get = HasCard)]
    pub card: SensitiveString,
    #[payload(get_mut = HasCard)] // generates `fn charge_id_mut(&mut self)`
    pub charge_id: Option<i64>,
}

#[cerebra::action(payloads = [Checkout, Renewal])]
pub async fn charge_card(payload: &mut impl HasCard) -> laravel::Result<()> {
    *payload.charge_id_mut() = Some(42);
    Ok(())
}
```

## Actions

```rust
use cerebra::prelude::*;
use laravel::container::Inject;

#[cerebra::action]
pub async fn create_user(payload: &mut RegisterUser, users: Inject<Users>) -> laravel::Result<()> {
    payload.user_id = Some(users.create(&payload.email).await?);
    Ok(())
}

#[cerebra::action]
pub async fn stop_if_registered(payload: &mut RegisterUser) -> Flow {
    if payload.user_id.is_some() { Flow::Cancel } else { Flow::Continue }
}
```

- Must be `async fn`. First parameter is the payload, `&mut P` or `&P`; the rest are
  `Inject<T>` services. Returns `()`, `Flow`, `Result<(), E>` or `Result<Flow, E>`.
- Generates a companion module of the same name: `create_user::NAME` (module path),
  `::step()`, `::run(&mut p)`; for queued actions also `::dispatch(p)`, `::dispatch_with(p, f)`
  and `::Job` (`::<Payload>Job` per payload with `payloads = [..]`).
- `Flow::Cancel` stops the current procedure before the next step (`ActionCancelled`); steps
  already run are kept. In a nested procedure it stops only the nested one.

Options (full table in `references/macros.md`): `run_if = pred`, `queued`, and with `queued`
only: `queue`, `connection`, `name`, `delay`, `max_errors`, `retry_for`, `debounce_for`,
`max_wait`, `debounce_id`, `failed`. `tries`, `backoff`, `timeout` work on queued actions and on
any action's durable step. `payloads = [..]` for trait-generic actions.

```rust
use laravel::time::ToSpan;

#[cerebra::action(queued, queue = "emails", delay = 10.minutes(), tries = 3, backoff = [10.seconds(), 1.minutes()])]
pub async fn send_welcome_email(payload: &RegisterUser) -> laravel::Result<()> { Ok(()) }

#[cerebra::action(queued, debounce_for = 30.seconds(), max_wait = 5.minutes(),
    debounce_id = |payload: &Reindex| payload.product_id)]
pub async fn reindex_product(_payload: &Reindex) {}

#[cerebra::action(queued, failed = notify_ops)]
pub async fn sync_crm(_payload: &Order) -> laravel::Result<()> { Ok(()) }

pub async fn notify_ops(_payload: &Order, failure: &cerebra::JobFailure) {
    tracing::error!(status = failure.status, error = %failure.message, "CRM sync failed");
}
```

## Procedures

```rust
#[cerebra::procedure]
pub struct RegisterUserProcedure;

impl Procedure for RegisterUserProcedure {
    type Payload = RegisterUser;

    fn steps() -> Steps<RegisterUser> {
        steps![
            stop_if_registered,
            create_user,
            charge_card.run_if(|payload| payload.paid),
            billing::SendInvoices, // nested procedure, same payload type, runs in a savepoint
            send_welcome_email,    // queued: pushed after commit
        ]
    }
}

let payload = RegisterUserProcedure::run(payload).await?; // returns the final payload
```

- Options: `name = ".."` (stable name; required with `durable`), `queue = ".."` (default queue
  for its queued actions, its job or its workflow), `queued` (adds `::dispatch` and
  `<Name>Job`), `durable` (adds `::start`, `::start_with` and `<Name>Workflow`; see below).
  `queued` and `durable` are exclusive.
- `steps()` must be pure and deterministic; `run_if` predicates are `fn(&P) -> bool` and pure.
- An error rolls back every step. After-commit failures (queued push, `db::after_commit`,
  `ProcedureProcessed` listener) leave data committed and set `ProcedureError.committed`.
- Inside a run, `cerebra::current_run()` gives `procedure`, `run_id` (UUID v7), `step_key`.

## Sensitive data

- Type every secret `SensitiveString` or `Sensitive<T>`, never `String`. These types are
  sensitive automatically; `#[sensitive]` is needed only for another `Redacted` type or a
  renamed import, and is rejected on a type that would print its value.
- Read the value with `.expose()`; it shows as `[redacted]` in `Debug`, `Display`, JSON,
  events, logs and the errors Cerebra hands to queues and workflows.
- `run` returns the action's original, unredacted error. Before logging or rendering one that
  may quote a secret: `cerebra::redact(&error.to_string(), &payload)`.
- Anything you store or queue yourself goes in `cerebra::Stored<P>` (encrypted with `APP_KEY`).
  `Payload::snapshot()` is for diagnostics only. Never log `Payload::__secrets()`.
- A route (`connection`, `queue`) holding a payload secret is refused at dispatch.

## Queued vs durable

| Need | Use |
| --- | --- |
| Fire-and-forget side effect after commit | `#[cerebra::action(queued)]` in a procedure |
| Whole procedure off the request thread | `#[cerebra::procedure(queued)]` + `::dispatch(p)` |
| Steps over hours/days, resume after deploy, per-step retry | `#[cerebra::procedure(durable, name = "..")]` + `::start(p)` |

```rust
#[cerebra::action(tries = 5, backoff = [1.minutes()], timeout = 30.seconds())]
pub async fn charge_card(payload: &mut Onboarding) -> laravel::Result<()> {
    // The same on every try of this step: an idempotency key for the payment gateway.
    let key = cerebra::current_run().and_then(|run| run.step_key);
    let _ = key;
    payload.charged = true;
    Ok(())
}

#[cerebra::action(queued, delay = 3.days())] // a durable step after a 3-day sleep
pub async fn send_tips(_payload: &Onboarding) {}

#[cerebra::procedure(durable, name = "users.onboard")]
pub struct OnboardUser;
// impl Procedure for OnboardUser { .. steps![charge_card, send_tips] }

OnboardUser::start_with(payload, |start| start.unique(format!("onboard.{user_id}"))).await?;
```

- `durable` generates `OnboardUserWorkflow { payload: Stored<Onboarding> }`, a Laravel
  `#[workflow]` named after `name`. Keep `name` stable forever: runs in flight find their
  workflow by it.
- Each action is a recorded step named after the action's module path (`<nested>/<action>`
  for nested procedures, `#2` for repeats). A step can run twice after a crash: pass `step_key`
  to external services.
- Errors: `return Err(cerebra::fatal(laravel::Error::new(402, Declined)))` fails without
  retry; `cerebra::retry_after(10.minutes(), e)`
  sets the next try. Prefer them to `laravel::workflow::retry_after`, whose time is lost when
  Cerebra redacts the error.
- `laravel workflow:retry` replays a failed run; a second failure re-announces
  `ProcedureError`.
- Setup: `laravel::workflow::tables!()` migration, `WORKFLOW_STORE=database`, and a queue
  worker on a connection with delays (not `sync`).

## Events

`cerebra::events::{ProcedureProcessing, ProcedureProcessed, ProcedureError, ActionProcessing,
ActionProcessed, ActionSkipped, ActionCancelled, ActionQueued, ActionError}`. All dispatch
immediately (inside the transaction) and carry only redacted data.

```rust
use cerebra::events::ProcedureError;
use laravel::event::{Event, listener};

#[listener]
pub async fn alert_on_failure(event: Event<ProcedureError>) {
    tracing::warn!(procedure = event.procedure, error = %event.message, "a procedure failed");
}
```

`CEREBRA_LOG_ENABLED=true` logs every event on the `cerebra` tracing target.

## Console

```shell
laravel make:procedure RegisterUser --test   # src/procedures/register_user.rs (+ tests/)
laravel make:action create_user               # src/actions/create_user.rs
laravel make:query active_users --model User  # src/queries/active_users.rs
laravel cerebra:show [-v|-vv] [-p|-a|-Q] [--filter=user] [--domain=billing]
laravel cerebra:show --json                   # machine-readable, "schema": "cerebra.registry/1"
laravel cerebra:run [--rerun]                 # interactive: prompts, previews, runs/queues/starts
laravel cerebra:install                       # (re)install this skill and the AGENTS.md section
```

Generators declare the modules for you and never overwrite. Layout follows `CEREBRA_ROOT`
(`logic`, or nested `app/logic`), `CEREBRA_USE_DOMAINS` (the domain is the second argument,
`make:action charge billing`, or a prompt offering the existing ones) and the
`CEREBRA_*_SUFFIX` settings. Names in any style become `snake_case`. Refused, with what to write
instead: Rust keywords, a leading digit, non-ASCII names, nested domains (`billing/invoices`:
use `CEREBRA_ROOT=billing` and the domain `invoices`), and a procedure named `Procedure`,
`Steps`, `Flow` or another prelude item.

## Testing

```rust
use cerebra::events::ActionSkipped;
use laravel::testing::prelude::*;

#[laravel::test(app = create)]
async fn a_free_sign_up_skips_the_charge(_app: Application) -> laravel::Result<()> {
    let events = laravel::event::fake();
    RegisterUserProcedure::run(RegisterUser { email: "a@b.c".into(), paid: false }).await?;
    events.assert_dispatched_where::<ActionSkipped>(|event| event.action == charge_card::NAME);
    Ok(())
}

#[laravel::test(app = create)]
async fn welcome_email_is_queued(_app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    RegisterUserProcedure::run(payload()).await?;
    queue.assert_pushed::<send_welcome_email::Job>();
    Ok(())
}

#[laravel::test(app = create)]
async fn onboarding_completes(app: Application) -> laravel::Result<()> {
    let run = app.workflow(OnboardUserWorkflow { payload: cerebra::Stored(onboarding()) }).await;
    run.assert_completed();
    let output = run.info().expect("the run").output::<cerebra::Stored<Onboarding>>()?;
    assert!(output.expect("an output").0.charged);
    Ok(())
}
```

- `laravel::workflow::fake()` records starts only:
  `workflows.assert_started_times::<OnboardUserWorkflow>(1)`.
- Move a durable run through sleeps with `app.travel(..)` and `run.advance()`.
- The test app registers `cerebra::CerebraServiceProvider` and uses
  `DATABASE_URL=sqlite::memory:`. An invalid payload test: `error.status().as_u16() == 422`.

## Common compile errors and fixes

| Error text (abridged) | Fix |
| --- | --- |
| `an action is an \`async fn\`` | `pub async fn charge(payload: &mut Order)` |
| `an action takes its payload first, as \`payload: &mut Payload\` or \`payload: &Payload\`` | Make the first parameter the payload: `async fn charge(payload: &mut Order, amount: Inject<Prices>)` |
| `an action can't return \`i64\`` | Return `()`, `Flow`, `laravel::Result<()>` or `laravel::Result<Flow>`; write results into the payload |
| `an action can't take \`laravel::config::Section<Billing>\` as a parameter` | Only `Inject<T>` after the payload; read config inside: `laravel::config().section::<Billing>()` |
| `an action generic over its payload lists the payload types it serves` | `#[cerebra::action(payloads = [Checkout, Renewal])] async fn charge(p: &mut impl HasCard)` |
| `\`payloads\` lists the payload types, such as \`payloads = [Checkout, Renewal]\`` | Use brackets: `payloads = [Order]` |
| `a queued action takes its payload as \`&Payload\`` | `#[cerebra::action(queued)] async fn notify(order: &Order)` |
| `\`delay\` is an option of queued actions: add \`queued\`` (also `queue`, `connection`, `name`, `failed`, `max_errors`, `retry_for`, `debounce_*`, `max_wait`) | `#[cerebra::action(queued, delay = 10.minutes())]` |
| `\`max_wait\` limits how long a debounced dispatch waits: add \`debounce_for\`` / `\`debounce_id\` tells ... apart: add \`debounce_for\`` | `#[cerebra::action(queued, debounce_for = 30.seconds(), max_wait = 1.minutes())]` |
| `\`max_errors\` is a whole number of at least 1, such as \`max_errors = 3\`` | Integer literal >= 1: `max_errors = 3` (same for `tries`) |
| `expected a non-empty string, such as \`name = "users.register"\`` | Quote it: `connection = "redis"` (`name`, `queue` too) |
| `unknown \`#[cerebra::action]\` option: expected \`run_if\` or \`queued\` ...` | `queued` is a bare flag (not `queued = true`); Laravel's `max_exceptions` is `max_errors` |
| `` `failed` is an option of queued actions: add `queued` `` | `#[cerebra::action(queued, failed = on_failed)]` with `async fn on_failed(p: &Order, f: &cerebra::JobFailure)` |
| `a \`#[sensitive]\` field of type \`String\` would show its value` | `pub password: cerebra::SensitiveString` (or `Sensitive<T>`) |
| `a sensitive field can't use the model picker` | Drop `#[payload(model = ..)]` from the sensitive field |
| `\`Checkout\` is missing \`#[cerebra::procedure]\`` | Add `#[cerebra::procedure]` above `pub struct Checkout;` |
| `` `#[cerebra::procedure]` goes on a struct `` | `#[cerebra::procedure] pub struct Checkout;` + `impl Procedure for Checkout` |
| `a procedure can't be generic` | One concrete payload per procedure |
| `a durable procedure needs a stable name` | `#[cerebra::procedure(durable, name = "orders.place")]` |
| `a procedure is \`durable\` or \`queued\`, not both` | Drop `queued`: a durable run already advances in workers |
| `` `#[cerebra::query]` takes no options `` | `#[cerebra::query]` |
| `mismatched types ... expected \`Step<Order>\`, found \`Step<Invoice>\`` in `steps!` | Every step must take the procedure's `type Payload`; share via `payloads = [..]` and a trait |
| `unknown \`#[payload]\` option: expected \`no_validate\`` | Struct level takes only `#[payload(no_validate)]`; `model`/`get`/`get_mut` go on fields |

## Do / Don't

Do:
- Run `laravel cerebra:show -v` (or `--json`) first to reuse existing actions and payloads.
- Use the generators (`make:procedure|action|query`) so modules get declared.
- Keep actions small; pass data between steps through payload fields (`Option<T>` for outputs).
- Give queued actions a `name` and durable procedures a `name` before production.
- Use `step_key` for external calls in durable steps; `cerebra::fatal` for permanent errors.
- Test with `#[laravel::test]` and Laravel's fakes; assert on events by `my_action::NAME`.

Don't:
- Store a secret in a plain `String`, or log `.expose()`d values or `__secrets()`.
- Serialize a payload to a queue/store yourself without `cerebra::Stored<P>`.
- Take `&mut P` in a queued action, or rely on a queued action's payload changes.
- Do I/O or non-deterministic branching in `steps()` or `run_if`.
- Rename a durable procedure's `name`, or move/rename actions of a durable procedure, while runs
  are in flight: step names are the actions' module paths.
- Call a durable procedure's adapter a "procedure", or a Cerebra procedure a "workflow".
