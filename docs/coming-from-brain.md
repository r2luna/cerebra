# Coming from Brain

Cerebra ports [Brain](https://github.com/r2luna/brain)'s model to
[Laravel Rust](https://laravel.com/rust/): procedures run actions on one payload, queries
read data, and secrets stay out of logs. It is a port of the *model*, not of the PHP code.
Rust's types replace Brain's magic properties, and Laravel Rust's queues and durable
workflows replace Laravel's jobs and chains.

**Brain's workflows are Cerebra's procedures.** Laravel Rust has its own, different durable
*workflows*, so Cerebra names the concept a procedure, which also comes full circle to
Brain's original name for it, `Process` (ADR 0011). A durable procedure runs on a Laravel
workflow: its generated adapter is `<Name>Workflow`.

This guide maps every Brain concept and API to Cerebra, then lists the differences that are
intentional. Each difference is recorded, with its reasons, in an ADR under
[`docs/adr/`](adr).

## At a glance

A Brain workflow:

```php
class RegisterUserWorkflow extends Workflow
{
    protected array $actions = [
        CreateUserAction::class,
        SendWelcomeEmailAction::class, // implements ShouldQueue
    ];
}

/**
 * @property-read string $email
 * @property int $userId
 */
#[Sensitive('password')]
class CreateUserAction extends Action
{
    protected function rules(): array
    {
        return ['email' => 'required|email'];
    }

    public function handle(): self
    {
        $this->userId = User::create(['email' => $this->email])->id;

        return $this;
    }
}

RegisterUserWorkflow::run(['email' => $email, 'password' => $password]);
```

The same in Cerebra:

```rust
use cerebra::SensitiveString;
use cerebra::prelude::*;
use serde::{Deserialize, Serialize};

/// The payload: a typed struct instead of magic properties.
#[derive(Debug, Clone, Serialize, Deserialize, laravel::validation::Validate, cerebra::Payload)]
pub struct RegisterUser {
    #[validate(required, email)]
    pub email: String,
    #[sensitive]
    pub password: SensitiveString,
    pub user_id: Option<i64>,
}

#[cerebra::action]
pub async fn create_user(payload: &mut RegisterUser) -> laravel::Result<()> {
    payload.user_id = Some(1);
    Ok(())
}

/// `implements ShouldQueue` becomes `queued`.
#[cerebra::action(queued)]
pub async fn send_welcome_email(_payload: &RegisterUser) {}

#[cerebra::procedure]
pub struct RegisterUserProcedure;

impl Procedure for RegisterUserProcedure {
    type Payload = RegisterUser;

    fn steps() -> Steps<RegisterUser> {
        steps![create_user, send_welcome_email]
    }
}

pub async fn register(email: String, password: String) -> laravel::Result<()> {
    RegisterUserProcedure::run(RegisterUser {
        email,
        password: password.into(),
        user_id: None,
    })
    .await?;
    Ok(())
}

fn main() {}
```

## Concepts

| Brain | Cerebra | Notes |
| --- | --- | --- |
| `Brain\Workflow` | a struct with `#[cerebra::procedure]` that implements `cerebra::Procedure` | `type Payload` and `fn steps()` replace `$actions` |
| `Brain\Action` | an `async fn` with `#[cerebra::action]` | A function, not a class |
| `Brain\Query` | a function with `#[cerebra::query]` | The function is unchanged; the attribute lists it in `cerebra:show` |
| `Brain\Process` (deprecated) | `#[cerebra::procedure]` | Brain's first name for a workflow, and Cerebra's (ADR 0011) |
| `Brain\Task` (deprecated) | `#[cerebra::action]` | Not ported as a separate name |
| The payload object (`$this->email`) | a struct deriving `cerebra::Payload` | Typed fields replace `__get` / `__set` |
| `@property-read` / `@property` docblocks | the payload struct's fields | The compiler checks them |
| A nested workflow in `$actions` | a procedure in `steps![..]` | Same payload type; in a durable procedure its actions are steps of their own (ADR 0010) |
| An action used by workflows with different payloads (`@property-read` on shared keys) | `#[cerebra::action(payloads = [A, B])]` on an action written against a trait, implemented with `#[payload(get = Trait)]` | ADR 0010 |
| `public function failed(Throwable $e)` on a queued action | `#[cerebra::action(queued, failed = hook)]`, `async fn hook(payload: &P, failure: &cerebra::JobFailure)` | The failure is redacted and typed |
| `$chain = true` | `#[cerebra::procedure(durable, name = "..")]` | A Laravel durable workflow (ADR 0005) |
| `ShouldQueue` on an action | `#[cerebra::action(queued)]` | ADR 0004 |
| `#[OnQueue('emails')]` | `queue = "emails"`, on the action or the procedure | |
| `#[Sensitive('password')]` | `#[sensitive]` on the field, typed `SensitiveString` or `Sensitive<T>` | ADR 0002 |
| `SensitiveValue` | `SensitiveString`, `Sensitive<T>` | |
| `Brain\Exceptions\InvalidPayload` | `cerebra::Error::InvalidPayload` | Status `422` |
| `config/brain.php` | `cerebra::CerebraConfig`, from `CEREBRA_*` variables | ADR 0006 |
| `BrainServiceProvider` | `cerebra::CerebraServiceProvider` | Added in `with_providers` |

## APIs

| Brain | Cerebra |
| --- | --- |
| `MyWorkflow::run($payload)` | `MyProcedure::run(payload).await` |
| `MyWorkflow::dispatch($payload)` | `MyProcedure::dispatch(payload).await`, with `#[cerebra::procedure(queued)]` |
| `MyWorkflow::dispatchSync($payload)` | `MyProcedure::run(payload).await` |
| `MyProcess::dispatchSync($payload)` (deprecated) | `MyProcedure::run(payload).await` |
| `$workflow->addAction(X::class)` | Not ported: steps are listed by `fn steps()` |
| `$workflow->getActions()` | `MyProcedure::steps()`, or `cerebra::registry::procedures()` |
| `$workflow->isChained()` | `ProcedureInfo::durable` in `cerebra::registry` |
| `$workflow->uuid` | `cerebra::current_run()` inside the run: its `run_id` |
| `MyAction::run($payload)` | `my_action::run(&mut payload).await` |
| `MyAction::dispatch($payload)` | `my_action::dispatch(payload).await`, for a `queued` action |
| `MyAction::dispatch($payload)->onConnection('redis')->onQueue('x')->delay(..)` | `my_action::dispatch_with(payload, \|d\| d.on_connection("redis").on_queue("x").delay(..)).await` |
| `MyTask::dispatchSync(...)` (deprecated) | `my_action::run(&mut payload).await` |
| `handle(): self` | the function's body; return `()`, `Flow` or a `Result` of them |
| `protected function rules()` | `#[validate(..)]` on the payload's fields |
| `protected function runIf(): bool` | `#[cerebra::action(run_if = predicate)]`, or `.run_if(..)` in `steps![..]` |
| `protected function runIn()` | `#[cerebra::action(queued, delay = 10.minutes())]` |
| `$tries`, `backoff()` | `tries = 3`, `backoff = [10.seconds()]` on the action |
| `$connection`, `$maxExceptions`, `retryUntil()` | `connection = "redis"`, `max_errors = 3`, `retry_for = 1.hours()` on a `queued` action (ADR 0008) |
| `$this->cancelWorkflow()` | `return Ok(Flow::Cancel)` |
| `$this->cancelProcess()` (deprecated) | `return Ok(Flow::Cancel)` |
| `Action::getSensitiveKeys()` | `Payload::sensitive_keys()` |
| `toArray()` | `Payload::snapshot()`: the redacted JSON of the whole payload, as events carry it. Brain kept only the keys its `@property-read` tags declared |
| `finalize()` | Nothing to call: the runner emits `ActionProcessed` when an action completes |
| `middleware()` | Not ported; jobs use Laravel Rust's job middleware |
| `MyQuery::run(...$args)` | call the function |

### Events

| Brain | Cerebra |
| --- | --- |
| `Workflows\Events\Processing` | `cerebra::events::ProcedureProcessing` |
| `Workflows\Events\Processed` | `cerebra::events::ProcedureProcessed` |
| `Workflows\Events\Error` | `cerebra::events::ProcedureError`, with `committed` |
| `Actions\Events\Processing` | `ActionProcessing`; `ActionQueued` for a queued action's dispatch |
| `Actions\Events\Processed` | `ActionProcessed` |
| `Actions\Events\Skipped` | `ActionSkipped` |
| `Actions\Events\Cancelled` | `ActionCancelled` |
| `Actions\Events\Error` | `ActionError` |
| `Processes\Events\*`, `Tasks\Events\*` (deprecated) | the `Procedure*` and `Action*` events above |
| `LogEventListener` | Cerebra's listeners, enabled with `CEREBRA_LOG_ENABLED=true` |

### Configuration

| Brain | Cerebra |
| --- | --- |
| `BRAIN_ROOT` (default `Brain`) | `CEREBRA_ROOT` (default unset: the flat layout) |
| `BRAIN_USE_DOMAINS` | `CEREBRA_USE_DOMAINS` |
| `BRAIN_USE_SUFFIX` | `CEREBRA_USE_SUFFIX` |
| `BRAIN_WORKFLOW_SUFFIX`, `BRAIN_ACTION_SUFFIX`, `BRAIN_QUERY_SUFFIX` | `CEREBRA_PROCEDURE_SUFFIX`, `CEREBRA_ACTION_SUFFIX`, `CEREBRA_QUERY_SUFFIX` |
| `BRAIN_PROCESS_SUFFIX`, `BRAIN_TASK_SUFFIX` (deprecated) | Not ported |
| `BRAIN_LOG_ENABLED` | `CEREBRA_LOG_ENABLED` |

### Commands

| Brain | Cerebra |
| --- | --- |
| `make:workflow`, `make:action`, `make:query` | `make:procedure`, `make:action`, `make:query` |
| `make:process`, `make:task` (deprecated) | Not ported |
| `make:query Name Model` | `make:query name --model Model` |
| `--test` / `--pest`, `brain:make:test` | `--test`, which writes a Rust test in `tests/` |
| `brain:show` (`-w`, `-a`, `-Q`, `--filter`, `--domain`, `-v`, `-vv`) | `cerebra:show`, same options |
| `brain:show --processes`, `--tasks` (deprecated) | Not ported |
| `brain:run`, `brain:run --rerun` | `cerebra:run`, `cerebra:run --rerun` |
| `brain:migrate`, `brain:eject` | Not ported |

## Intentional differences

### Payloads and validation (ADR 0003)

- **A payload is a typed struct, shared by a procedure and its actions.** Brain's payload is a
  dynamic object, and each action declares the keys it reads. In Cerebra the compiler checks
  every field.
- **Validation runs once, before the first step.** Brain validates each action's `rules()`
  when the action is built. With one payload type per procedure, validating up front means
  the same thing, and an invalid payload fails before any write or event.
- **A rule that couldn't run is not an invalid payload.** Its error is returned as it is, not
  as a `422`.
- **Over HTTP, an invalid payload is a `422` rendered like Laravel's own invalid input.** The
  old input of a failed browser form is the payload's non-sensitive fields, never the raw
  form (ADR 0006).

### Runs and events (ADR 0003)

- **Cancelling** emits `ActionCancelled` for the next step and doesn't evaluate its `run_if`,
  as in Brain. A nested procedure's cancel stops only that procedure.
- **`ProcedureError` says whether the data was committed.** `committed` is `true` when every
  step ran and only follow-up work (an `after_commit` callback, a `ProcedureProcessed`
  listener) failed.
- **Events carry a redacted snapshot of the payload**, and error events a redacted message.
- **A queued action fires `ActionQueued` when it is queued**, and `ActionProcessing` when a
  worker runs it. Brain fires `Processing` at dispatch (ADR 0004).
- **Queuing a standalone action that `run_if` skips emits `ActionSkipped`**, where Brain
  returns `null` silently (ADR 0004).
- **Errors log at `error`.** Brain logs every event at `info` (ADR 0006).

### Queues (ADR 0004)

- **A queued action takes `&Payload`**: it runs later, in a worker, on its own copy, so its
  changes don't reach the procedure's next steps.
- **A queued action's job is pushed after the procedure's transaction commits**, and dropped
  if it rolls back.
- **`my_action::run` runs a queued action now, in this process**, like Brain's `dispatchSync`.
- **Queuing a whole procedure is opt-in** (`#[cerebra::procedure(queued)]`), since its payload
  must then serialize.
- **Queued payloads are encrypted**, and the error a failed job stores is redacted.
- **The job is `my_action::Job`**, inside the action's companion module (ADR 0008).
- **Debouncing is Laravel Rust's own** (`debounce_for`, `max_wait`, `debounce_id`), which
  Laravel's PHP jobs don't have.

### Durable procedures replace chains (ADR 0005)

A durable procedure runs on a Laravel workflow: `#[cerebra::procedure(durable, name = "..")]`
generates `<Name>Workflow`, the Laravel workflow (`#[workflow]`) that runs the procedure's
steps.


- **`$chain = true` becomes a durable procedure with a stable `name`.** Each action is a
  recorded step: a run survives sleeps, retries and deploys without repeating its steps.
- **Queued actions inside a durable procedure are steps**, after their `delay`, not separate
  jobs.
- **Events describe tries.** A step that fails and is retried emits `ActionError`, then
  `ActionProcessing` and `ActionProcessed` on the next try.
- **Run data isn't purged by default**: payloads are encrypted, and a purged failed run can't
  be retried.
- **`steps()` must be the same list on every replay.** A debug build fails a replay whose list
  changed, naming the first step that differs (ADR 0008).

### Sensitive data (ADR 0002)

- **Sensitive keys belong to the payload type, and sensitivity comes from types.** A nested
  secret is a `SensitiveString` field of a nested struct, rather than a dot-notation key.
  Every procedure and action that uses the payload inherits it (Brain's F1, F6, F8 and F11).
- **Stored payloads are encrypted value by value** with `cerebra::Stored`.

### Console (ADR 0007)

- **The default layout is flat**: `src/procedures/`, `src/actions/` and `src/queries/`, Laravel
  Rust's own convention, where Brain defaults to `app/Brain/`. A root is opt-in. A root named
  like a crate the generated code imports, such as `cerebra`, would shadow that crate in
  `src/lib.rs`, so it is written as `<name>_app`.
- **Generated names follow Rust's case**: `snake_case` files and functions, `PascalCase`
  structs.
- **The generators declare the modules they create**, following `#[path]` and inline modules
  as rustc does, and refuse only a layout that depends on the build (ADR 0009).
- **`cerebra:show` groups by subdirectory** as Brain's printer does. A file named after its item
  isn't a group, so `actions/refunds/partial_refund.rs` is in `REFUNDS`, and so is an action of
  `actions/refunds.rs` that isn't named `refunds`.
- **A model property becomes `#[payload(model = User)]` on a key field.** `cerebra:run` searches
  the table, then offers the rows found, since Laravel Rust's console has no live search
  (ADR 0009).
- **`cerebra:show` marks durable procedures `durable`** where Brain says `chained`, and lists
  a procedure's fields once at `-vv`, since its steps share them.
- **`cerebra:run` decodes the payload before showing it**, and never writes a sensitive value
  to its history (`storage/cerebra/history.json`).
