# ADR 0004: Queues (Phase 3)

> **Renamed since:** Cerebra's *workflows* are now *procedures* ([ADR 0011](0011-rename-procedure.md)).
> This ADR keeps the old names as history: read `Workflow` as `Procedure`, `#[cerebra::workflow]`
> as `#[cerebra::procedure]`, and a durable workflow's `<Name>Durable` adapter as `<Name>Workflow`.

- **Status:** Proposed (Phase 3 output, revised after the independent review, waiting for
  maintainer review)
- **Date:** 2026-12-01
- **Laravel Rust version:** `=0.1.4`
- **Builds on:** [ADR 0001](0001-design.md) (Q4: concrete job wrappers),
  [ADR 0002](0002-sensitive.md) (D5 `Stored<P>`, D7 redacted errors at the Laravel boundary),
  [ADR 0003](0003-core-runtime.md) (runner, events, run context).

## Context

PHP Brain queues an action when its class implements `ShouldQueue`:

- **Dispatch.** `Workflow::runActions` calls `dispatchQueued`, which uses the action's
  `#[OnQueue]`, or the workflow's when the action has none. `Action::dispatch` checks
  `runIf()` first and returns `null` if it fails. `runIn()` sets the job's delay. A whole
  workflow can be queued with `MyWorkflow::dispatch($payload)`.
- **Events.** The action's constructor fires `Processing`, so for a queued action it fires
  at dispatch. `FinalizeActionMiddleware` fires `Processed` when the job runs, or `Error`
  (redacted) and rethrows, so the worker honours `$tries` and `backoff()`. Laravel's
  `Context` carries the workflow name and run ID into the job.

## Decisions

### D1. A queued action is a concrete job

`#[cerebra::action(queued, queue = "…", delay = …, tries = …, backoff = …, name = "…")]`
keeps the function and adds:

- **The job.** `<PascalName>Job { payload: Stored<P>, run: Option<CurrentRun> }` derives
  `Queueable` and has a `#[::laravel::queue::job(name, queue, tries, backoff)]` impl. It's
  re-exported as `<action>::Job`. One concrete job per action is ADR 0001 Q4: `Queueable`
  and `#[job]` reject generics.
- **The payload travels as `Stored<P>`.** Every sensitive value is encrypted (ADR 0002 D5).
  So a queued action's payload must be `Clone + Serialize + DeserializeOwned`. It's cloned
  into the job when queued.
- **Queued actions take `&P`.** The action runs later, in a worker, on its own copy, and its
  changes couldn't flow back. `&mut P` with `queued` is a compile error
  (`tests/ui/queued_action_mut_payload.rs`).
- **`queue`, `delay`, `tries`, `backoff` and `name` need `queued`**; without it they're a
  compile error (`tests/ui/queued_option_without_queued.rs`). Unknown options list the
  valid ones (`tests/ui/queued_unknown_option.rs`).
- **Services.** `Inject<T>` parameters are resolved **inside** the action's run in the
  worker, through `cerebra::Resolve`, exactly as for sync actions; the job's `handle` takes
  none. An earlier version copied them onto `handle`, where Laravel's `#[job]` resolves them
  with `?` before the handler runs (`laravel-rust-queue-macros-0.1.4/src/queue.rs`). A
  failing service factory then reached Laravel unredacted and emitted no `ActionError`
  (review blocker 2). As in sync actions, `Section<T>` isn't supported (ADR 0003 D10).
- **Job names.** `#[job(name = …)]` only accepts a string literal, so a proc macro can't
  build one from `module_path!()` (ADR 0001 Q4). Without `name = "…"`, the job uses Laravel's
  default, the generated struct's module path, such as `app::actions::SendReceiptJob`.
  That's deterministic, but moving or renaming the action orphans jobs already queued,
  exactly as for Laravel's own jobs. **Set `name = "…"` before production**: it is passed
  through as the job's stable, explicit name. The registry shows each queued action's job
  name (`ActionInfo::queued`).

### D2. Which queue: Brain's `dispatchQueued` rule

A queued action goes to:

1. its own `queue = "…"`, if it has one;
2. otherwise the `queue = "…"` of the workflow **running it** (`#[cerebra::workflow(queue)]`);
3. otherwise the connection's default queue.

A nested workflow uses its own queue, or none; it doesn't inherit its parent's. That's
Brain's `resolveQueue()` of `static::class` (`a_nested_workflow_uses_its_own_queue`). The
running workflow's queue is a task-local scoped to its run, like the run itself (ADR 0003 D9).
Sync actions ignore it (`the_workflow_queue_does_not_affect_sync_actions`).

### D3. `runIn()` becomes `delay`

`delay = 10.minutes()` (any span, `Timestamp` or `ZonedDateTime`; `ToSpan` is in scope) is
applied with `PendingDispatch::delay` at every dispatch, from a workflow or standalone. The
`sync` connection ignores delays, as Laravel documents.

### D4. Dispatching

- **Inside a workflow**, the step for a queued action emits `ActionQueued`, builds the job,
  and puts it in the **root run's outbox**: a task-local shared with nested runs, like the
  run's secrets. When the root run's transaction body succeeds, Cerebra registers **one**
  `db::after_commit` callback that pushes every job in order. **Every** job is attempted, and
  the failures are reported together as one error, which becomes the transaction's
  `AfterCommitError` and a `WorkflowError { committed: true }`. A rollback drops the
  callback, and with it every job.
  - **Why one callback:** Laravel stops a transaction's callbacks at the first failure
    (`laravel-rust-core-0.1.4/src/db/callbacks.rs`, `run_committed`). With one callback per
    dispatch, a job failing inline on the `sync` connection, or a failed push, silently
    discarded every later job (review major 3; `one_failing_queued_job_does_not_discard_the_others`).
  - **Verified on a real root transaction** (a SQLite file without `refresh_database`):
    - a rollback leaves no `jobs` row (`queued_actions_are_sent_only_after_commit`);
    - the `jobs` table is still empty when the next step runs, and holds the job after
      commit (`nothing_is_sent_before_commit`).
  - **Not a durable outbox.** The jobs wait in memory until the commit, like Laravel's own
    after-commit work; a crash between the commit and the push loses them. Durable delivery
    is the durable-workflow path: there, queued actions are recorded steps, which closes
    this window ([ADR 0005](0005-durable.md) D5).
- **`run_if` is checked before dispatch**: Brain's `Action::dispatch` override. In a workflow
  the step is skipped with `ActionSkipped`; `<action>::dispatch` returns `Ok(None)` and also
  emits `ActionSkipped`. Brain's standalone dispatch returns `null` silently; the event is
  added so skips are always visible.
- **`<action>::dispatch(payload)`** validates the payload (Brain validates in the
  constructor, at dispatch), checks `run_if`, and queues the action. It returns the
  `JobId`.
- **`run()`** runs a queued action **now, in this process**, like Brain's `Action::run`
  (`dispatchSync`): validation, `run_if`, `ActionProcessing`/`ActionProcessed`, and nothing
  queued. An earlier version reused the workflow step, which queued the job instead (review
  major 1; `run_executes_a_queued_action_inline`).

### D5. `Workflow::dispatch`: opt-in

`#[cerebra::workflow(queued)]` adds `<Workflow>::dispatch(payload)` and a concrete
`<Workflow>Job { payload: Stored<P> }`:

- the job goes on the workflow's `queue`, and its name is the workflow's `name = "…"` when
  given;
- the payload is validated at dispatch and again when the worker runs it;
- the worker runs the workflow exactly like `run`: same transaction, events, queued actions.

It is opt-in, because queuing the payload requires `Serialize + DeserializeOwned`, and many
payloads (`()`-like markers, payloads holding references or services) don't need that.

### D6. Events: queued at dispatch, run in the worker

| When | Event | Brain |
|---|---|---|
| The action is queued (in the dispatching process) | **`ActionQueued { action, workflow, run_id, payload, queue }`** | `Processing` (fired by the constructor) |
| `run_if` skips it | `ActionSkipped` | `Skipped` (workflow); nothing (standalone) |
| The worker starts it | `ActionProcessing` | – |
| The worker finishes it | `ActionProcessed` | `Processed` (finalize middleware) |
| The worker's attempt fails | `ActionError`, redacted | `Error` (finalize middleware), redacted |

- **`ActionQueued` replaces Brain's dispatch-time `Processing`.** "Processing" should mean
  the action is about to run, which a listener can rely on; in Brain the same event meant two
  different things. Execution events then match sync actions exactly.
- **`ActionQueued` fires before the job is handed to Laravel**, as Brain fires its event in
  the constructor, before the job is submitted. Outside a transaction, the `sync` connection
  runs the job while it is being pushed. An earlier version emitted `ActionQueued` after the
  push, so `ActionProcessing` came first, and a failing `ActionQueued` listener turned an
  accepted dispatch into an error, inviting a duplicate retry (review major 2;
  `action_queued_precedes_the_run`). Now a failing listener stops the dispatch before
  anything is queued.
- **`ActionQueued` means queued, not sent.** It is `#[event(at_dispatch)]`, like every
  Cerebra event, so inside a transaction it fires immediately, even if the transaction later
  rolls back and the job is dropped. If the push itself fails afterwards, the failure is
  reported: by `<action>::dispatch`'s error, or, for a workflow, by the after-commit failure
  and `WorkflowError { committed: true }`. Brain's constructor event behaves the same way.
- **Execution events belong to the run that queued the action.** The job carries the
  dispatching run (`run: Option<CurrentRun>`), and the worker resumes it while the action
  runs. Its events carry that `workflow` and `run_id`, and `cerebra::current_run()` inside
  the action returns it. That's Brain's propagated `Context('workflow')`. A standalone
  dispatch carries `None`.
- **No `Workflow*` events in the worker** for a queued action: the workflow has finished.
  A `Flow::Cancel` returned by a queued action is ignored for the same reason.
- **Each failing attempt** emits `ActionError`, as Brain's middleware does per attempt.

### D7. Errors handed to Laravel are redacted

A queued action's job, and a dispatched workflow's job, never return the original error to
Laravel's worker. Laravel retries on any error, following `tries`/`backoff`, and on the last
attempt stores the error in `failed_jobs.error`. Cerebra returns a fresh error instead,
holding only:

- the original status;
- the message redacted with the payload's secrets (for a workflow, every secret the run saw;
  ADR 0002 D7).

Causes are dropped. The same applies to everything that fails in the worker before or
around the action:

- **Validation in a dispatched workflow's worker.** A rule that can't run
  (`ValidationError::Failed`) may quote the payload, so it is redacted with the payload's
  secrets, status kept. Laravel writes the error's text to `failed_jobs.error`
  (`laravel-rust-queue-0.1.4/src/queue/worker.rs`); this was review blocker 1
  (`a_worker_validation_failure_is_redacted`).
- **Services:** see D1 (`a_failing_service_is_redacted_and_reported`).
- **Restoring the payload.** `Stored<P>` decrypts first, so the payload's own deserializer
  can see, and quote, a real value. Laravel stores that decode error with the failed job,
  before any Cerebra code runs (`laravel-rust-queue-0.1.4/src/queue/payload.rs`,
  `unrestorable`). `Stored`'s error therefore never contains the deserializer's text. It
  names the type, plus Cerebra's own refusal reason when Cerebra refused a sensitive value
  (fixed texts, such as "couldn't be decrypted"). This was review blocker 3, checked in
  Laravel's harness and on a real `failed_jobs` row (`a_restore_error_never_quotes_the_payload`).

Verified on a real `failed_jobs` row: none of its columns (`job_id`,
`connection`, `queue`, `payload`, `error`) contains the secret, `payload` holds envelopes,
and `error` is the redacted message (`a_failed_job_row_holds_no_secret`). A mutation check
(returning the raw error) makes that test fail. The cost is that a job's `failed` hook sees
`Redacted`, not the original error type. *Since [ADR 0010](0010-v2-durable-payloads.md) D5,
it sees a typed `cerebra::JobFailure`.*

## Consequences

- Payloads used by queued actions or `queued` workflows need
  `Clone + Serialize + DeserializeOwned`. Missing bounds are reported by the compiler at the
  generated job.
- The generated `<PascalName>Job` and `<Workflow>Job` structs can clash with a user type of
  the same name in that module; rename one of them. *Superseded for actions by
  [ADR 0008](0008-v2-runtime.md) D2: the job is `<action>::Job`, in the companion module.*
- Not exposed in v1: `connection`, `timeout`, `retry_for`, `max_errors`, debouncing, and
  per-dispatch overrides (`on_connection`). They are passthroughs that can be added later.
  *Added in [ADR 0008](0008-v2-runtime.md) D1 (`timeout` came with ADR 0005 D6).*
- Chains (`$chain = true`) are durable workflows: Phase 4.

## Tests

`crates/cerebra/tests/queue.rs` has 32 tests (22, plus 10 added for the review):

- **Ports from Brain:**
  - "queued actions are dispatched separately" (`WorkflowTest`, `ProcessTest`);
  - workflow `#[OnQueue]` fallback, action override, and sync actions unaffected
    (`WorkflowTest`, `ProcessTest`);
  - `#[OnQueue]` set and not set on a standalone action (`ActionTest`, `TaskTest`);
  - `runIn` delay and no delay (`ActionTest`, `TaskTest`);
  - conditional run inside and outside a workflow (`ActionTest`);
  - "queued actions are finalized before going through next middleware" (`ActionTest`,
    `TaskTest`);
  - "does not fail the job itself when a queued action throws so the worker honors $tries
    and backoff" (`ActionTest`, `TaskTest`, on a real worker).
- **Cerebra's own:**
  - nested queue scope; invalid payloads never queued; the job's encrypted payload and
    run;
  - execution events and run IDs; services in the worker;
  - redacted errors for actions and dispatched workflows; `Workflow::dispatch` (fake and
    sync); the registry.
- **Real root transactions and real `queue:work`** on a SQLite file:
  - sent only after commit;
  - an action run end to end;
  - a retried attempt;
  - the `failed_jobs` row;
  - a dispatched workflow end to end.

Plus four macro unit tests and three `trybuild` cases. Not ported: `ProcessTest`/`WorkflowTest`
chain cases (Phase 4); `ShouldQueueAfterCommit` (in Laravel Rust every dispatch inside a
transaction waits for the commit).

## Review resolutions

The independent review (`.reference/codex/review-phase3.md`) raised three blockers, three
majors and one minor. Each one reproduced, and the cited `laravel-rust` 0.1.4 source
supports each claim. **None is rejected.** The review's repro crate passes 6 of 6 against the
fixed code.

| Finding | Resolution |
|---|---|
| Blocker: worker-side `ValidationError::Failed` stored a private value | **Fixed** (D7): redacted at the worker boundary, status kept |
| Blocker: `Inject` failures bypassed redaction and `ActionError` | **Fixed** (D1): services resolved inside the action's run |
| Blocker: payload restore errors exposed decrypted data | **Fixed** (D7): `Stored` never forwards the deserializer's text; real `failed_jobs` row checked |
| Major: a queued action's `run()` queued a job | **Fixed** (D4): `run()` runs inline |
| Major: `ActionQueued` after execution could start | **Fixed** (D6): emitted before the push; a failing listener stops the dispatch |
| Major: one after-commit failure discarded later queued steps | **Fixed** (D4): one outbox per root run, one callback, every job attempted, failures reported together |
| Minor: three guarantees unmeasured | **Fixed.** Each one was checked by a sabotage that made its test fail, then reverted (below) |

The three sabotages:

- A dispatched workflow handing Laravel the raw error fails
  `a_dispatched_workflow_hands_laravel_a_redacted_error`. Its fixture now fails with the
  token in its message, and the test asserts the error Laravel received.
- **The commit guarantee:**
  - Removing the single after-commit callback, so pushes happen during the transaction,
    fails `one_failing_queued_job_does_not_discard_the_others`.
  - A job row visible inside the transaction (injected at the fixture level, because
    Laravel's own deferral prevents Cerebra's code from producing that state) fails
    `nothing_is_sent_before_commit`. That test reads the `jobs` table from inside the
    transaction, on a real root transaction.
- Dropping `backoff` from the generated job fails `a_failed_attempt_waits_for_its_backoff`.
  Under a real worker, a 2-second backoff leaves the job waiting with no failed row, where
  Laravel's default (no backoff) would retry immediately until `tries` runs out. The test
  also checks one `ActionError` per attempt. Laravel's `app.job` runs a single attempt
  without retries, so the backoff can only be observed on a worker.
