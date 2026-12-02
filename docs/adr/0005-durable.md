# ADR 0005: Durable workflows (Phase 4)

> **Renamed since:** Cerebra's *workflows* are now *procedures* ([ADR 0011](0011-rename-procedure.md)).
> This ADR keeps the old names as history: read `Workflow` as `Procedure`, `#[cerebra::workflow]`
> as `#[cerebra::procedure]`, and a durable workflow's `<Name>Durable` adapter as `<Name>Workflow`.

- **Status:** Proposed (Phase 4 output, revised after the independent review, waiting for
  maintainer review)
- **Date:** 2026-12-02
- **Laravel Rust version:** `=0.1.4`
- **Builds on:** [ADR 0001](0001-design.md) (§5 and Q5: steps record `Stored<P>`, `run_if` is pure),
  [ADR 0002](0002-sensitive.md) (D5 `Stored<P>`, D7 redacted errors at the Laravel boundary),
  [ADR 0003](0003-core-runtime.md) (runner, events, run context),
  [ADR 0004](0004-queues.md) (queued actions, the after-commit crash window).

## Context

PHP Brain's `$chain = true` turns a workflow's actions into a `Bus::chain`: each action is a
job, and the next one is queued when the previous one finishes. Laravel Rust has no job
chains. It has something stronger: durable workflows (`docs/workflows.md`). A
`#[workflow]` struct's `handle(self, run: &Run)` is replayed from the top on every advance.
`run.step(name, work)` runs `work` once and records its output under `name`. Later advances
return the recorded output instead of running it again.

The engine's rules shape every decision below (`docs/workflows.md`, "Rules for `handle`";
`laravel-rust-workflow-0.1.4/src/workflow/advance.rs`, `drive`):

- All I/O happens inside steps. A `handle` that awaits anything but an operation on `&Run`
  fails with "awaited something outside a step".
- Branch only on the input and on recorded results.
- Step names are unique within a run. Reusing one fails the run.
- A step's error is stored as `format!("{error:#}")`, causes included, in
  `workflow_steps.error`. The run's error goes to `workflow_runs.error` and to the error
  reporter (`run.rs`, `Step::run`; `advance.rs`, `fail`).
- A failing step is retried 3 times by default, with backoffs of 10 s and then 1 min. Every
  retry is a new advance that replays from the top.

## Decisions

### D1. `#[cerebra::workflow(durable, name = "…")]` generates a concrete adapter

`#[workflow]` and `Queueable` reject generic types (ADR 0001 Q4). So for each durable
workflow the macro generates:

```rust
#[derive(laravel::queue::Queueable)]
pub struct RegisterUserDurable { pub payload: cerebra::Stored<RegisterUser> }

#[laravel::workflow::workflow(name = "users.register", queue = "…")]
impl RegisterUserDurable {
    async fn handle(self, run: &Run) -> laravel::Result<Stored<RegisterUser>> {
        cerebra::__private::drive_durable::<RegisterUserWorkflow>(run, self.payload.0).await
    }
}
```

`drive_durable` is the generic Cerebra driver behind it (D2).

- **`name` is required.** Laravel finds an in-flight run's workflow by name
  (`registration.rs`, `__Registration::find`). The default name would be the module path, so
  moving the type would orphan sleeping runs (`docs/workflows.md`, "Defining workflows").
  Without `name` the macro fails: "a durable workflow needs a stable name…". The same name is
  Cerebra's `NAME` and Laravel's workflow name.
- **`durable` with `queued` is rejected.** A durable run already advances in queue workers;
  two ways to queue one workflow would only confuse (trybuild `workflow_durable_and_queued`).
- **`queue = "…"` is the run's queue** (`#[workflow(queue = …)]`, `Workflow::queue()`).
  Brain's `#[OnQueue]` on a chained workflow applied to the chained jobs. Here, every advance
  of the run, and so every action, runs on that queue (`the_workflow_queue_is_the_run_s_queue`).
- **`<Workflow>::start(payload) -> laravel::Result<RunId>`** validates the payload, then
  starts the adapter. Validation happens once, before the run exists. It isn't repeated on
  replay, because a rule may do I/O, which `handle` can't.
- **`<Workflow>::start_with(payload, |start| …)`** validates the same way, then hands
  Laravel's `PendingStart` to the closure for `unique`, `delay`, `on_queue`, `attribute`,
  `claim` and `purge_when_finished`. It returns what the configured start returns
  (`Started` after `unique`). Rule messages are redacted as `start`'s are, which a direct
  `payload.validate()` would not do (review m4, `start_with_validates_then_takes_start_options`).
  Starting the adapter itself (`…Durable { payload: Stored(p) }.start()`) skips validation.
- **`run()` and `step()` are unchanged.** `run()` still runs the workflow now, in one
  transaction, as a plain workflow does. This is useful in tests and for `cerebra:run`.
  `step()` nests it in another workflow synchronously (D8).
- **The registry records `durable: bool`** (Brain's `isChained()`, ported as
  `the_registry_marks_durable_workflows`).
- **The payload must be `Serialize + DeserializeOwned`.** It is the run's input, every
  step's output and the run's output. Without these traits the macro output fails to
  compile, pointing at the attribute.

### D2. The driver does no I/O outside steps

`durable::drive` reads the payload between steps and nothing else. Every effect sits inside a
`run.step`:

| Step name | Work | Output |
| --- | --- | --- |
| `cerebra:processing` | `WorkflowProcessing` | `()` |
| `<action>` | the action, or `ActionSkipped` when `run_if` is `false` | `Recorded` / `()` |
| `<action>:delay` (a sleep) | a queued action's delay (D5) | — |
| `cerebra:processed` | `WorkflowProcessed` | `()` |
| `cerebra:failed` (`cerebra:failure` since ADR 0008 D4) | `WorkflowError`, once a step failed for good | `()` |

- **Replay never emits an event again.** Events sit inside steps, so a replay returns the
  recorded output and doesn't dispatch them. `resumed_runs_replay_completed_actions_without_running_them`
  counts every event after a suspend and a resume. `cancel_survives_a_replay` and
  `a_failed_run_is_redacted` force real replays with `workflow:retry`.
- **Action events describe tries, not steps** (review m2). Each try of an action's step emits
  `ActionProcessing`, then exactly one of `ActionProcessed` or `ActionError`. A try that
  panics or times out emits `ActionError` too, since Cerebra catches the panic and applies the
  timeout itself (D6). So a transient failure that a retry fixes shows one `ActionError`
  followed by `ActionProcessing` and `ActionProcessed`, and no `WorkflowError`. Only
  `WorkflowError` means the run failed. A listener that needs the try number reads
  `laravel::workflow::current_step().attempt()`: action events are dispatched inside the
  step's work. Emitting `ActionError` only on the last try was rejected: a timeout or a
  panic would still need its own path, and per-try failures are what Laravel itself logs.
- **Event steps have one try.** `cerebra:processing`, `cerebra:processed`, skip steps and
  `cerebra:failed` run with `.tries(1)`. A failing listener fails the run at once, as in a
  plain run, instead of dispatching the event again to the listeners that had succeeded
  (review m1). Their work goes through the same panic catching and redaction as an action's
  (D9).
- **Logs follow the events.** Cerebra's log listeners (Phase 5) listen to these events, so
  replay doesn't repeat them either, and they log one line per try.
- **`run_if` is evaluated outside steps, on every replay.** This is safe because it is a pure
  function of the payload (ADR 0001 Q5), and the payload is the one the recorded steps
  restored. A skip is recorded as a step under the action's name, so its `ActionSkipped`
  isn't repeated either.
- **Secrets accumulate across replays.** The driver merges each restored payload's
  `__secrets()` (pure) into the run's secrets. Every error is then redacted with every
  sensitive value the run has held, as in a plain run (ADR 0002 D6).

### D3. Step names: the action's name, then `name#2`, `name#3`, …

A step's name is the action's (or nested workflow's) stable `NAME`, its module path. Laravel
needs unique names, so the same action further down the list becomes `name#2`, `name#3`, and
so on (`a_durable_workflow_chains_its_actions` runs `reserve, charge, reserve`).

- **Consequence:** Laravel's in-flight rules apply (`docs/workflows.md`, "Changing a workflow
  with runs in flight").
  - Adding a step is safe.
  - Renaming an action's module path renames its step, so the step runs again.
  - Inserting a second copy of an action before an existing one shifts the `#n` suffixes.
  - Treat the step list of a workflow with runs in flight like a migration.

### D4. A step records the payload it left, encrypted

An action's step outputs `Recorded { payload, cancelled }`:

- `payload` is `serde_json::to_value(Stored(&payload))`: the whole payload, every sensitive
  value encrypted (ADR 0002 D5). The next step, and every replay, restores it with
  `Stored<P>`'s deserializer. That is how a `&mut P` action's changes survive replay (ADR 0001 §5).
- `cancelled` is whether the action returned `Flow::Cancel`.

The output type isn't generic, so the code that applies step options (D6) is compiled once
(AGENTS.md coverage notes). A recorded payload that no longer restores fails the run with
`Stored`'s safe message ("a stored `T` couldn't be restored"), which quotes nothing it read
(`a_recorded_payload_that_no_longer_restores_fails_the_run`).

**Each action step runs in its own `db::transaction`.** A failed try rolls back, so its
retry starts from clean data. A durable run has no single transaction: Laravel records
steps separately (`docs/workflows.md`, "How a run advances"). So the steps before a failure
stay committed (D11).

**After-commit failures are committed, not retried** (review M1). `db::transaction` returns
`AfterCommitError` once the transaction has committed and only its `db::after_commit` work
failed (`laravel-rust-database db.rs`). This work includes the job flush of a plain workflow
nested in the step. Handing that error to Laravel would retry the step on top of its
committed rows. Instead:

- the step is recorded as completed, with its payload and a redacted `follow_up`;
- the run goes on through every remaining step and `cerebra:processed`;
- the run then fails with the follow-ups' error and `WorkflowError { committed: true }`.

This is how the plain runner treats the same error: every step committed, `WorkflowProcessed`,
then a committed failure (ADR 0003). Failing the run in the middle of the chain was rejected:
the remaining actions would never run, and `workflow:retry` couldn't get past the recorded
step. (`an_after_commit_failure_records_the_step_and_fails_the_run_as_committed`.)

### D5. Queued actions in a durable workflow become steps

A `#[cerebra::action(queued)]` in a durable workflow runs **inside its own step**, as an
action with its events. It is not pushed as a job.

- **Why:** a job pushed from a step would escape replay. Its result would never be recorded,
  and the next steps couldn't wait for it. Brain's chain also ran its queued actions one
  after the other. A step is Laravel's version of that: it runs in a queue worker, is retried
  and recorded, and the run waits for it.
- **`delay` becomes a named sleep** `<action>:delay` before the step. The run suspends, and
  no worker waits (`resumed_runs_replay_completed_actions_without_running_them` travels an
  hour, then advances).
- **`queue` is ignored:** every step runs in the run's advance, on the run's queue (D1).
- **`tries`, `backoff` and `timeout` apply to the step** (D6). For a queued action they also
  still configure its job, which `dispatch` and plain workflows use.
- `Step` now carries both calls (`Step::__queued(name, enqueue, inline)`). `Step::inline()`
  turns a queued step into an action step for the durable driver.

**The ADR 0004 crash window is closed for durable workflows.** ADR 0004 D4 keeps a plain
workflow's queued jobs in memory until the commit, so a crash between the commit and the
push loses them. A durable workflow has no such push: the queued action is a step, which
Laravel's store records. What remains is Laravel's own at-least-once window:

- **A step can run twice.** A crash after a step's transaction commits, but before Laravel
  records the step, runs the step again on the next advance (`docs/workflows.md`, "Retries
  and timeouts"). Pass the step's idempotency key (D7) to external APIs.
- **A wake-up job can be lost.** Laravel schedules wake-ups as delayed jobs, and a crash or a
  cleared queue can lose one. Schedule `workflow:recover` (`docs/workflows.md`, "Commands").
  `a_run_resumes_in_a_new_process_after_its_job_is_lost` shows this on a real SQLite file
  with the database queue and store:
  - a worker runs the first advance;
  - the test deletes the wake-up job;
  - a second application on the same file (a new process) runs `workflow:recover` and
    `queue:work`;
  - the run completes, and the steps recorded before the "crash" didn't run again.

  A `kill -9` in the middle of a step isn't simulated: that is the at-least-once case above.
  Laravel's lease expiry (`advance.rs`, `LEASE`) and `workflow:recover` hand the run to the
  next worker.

### D6. Laravel's retry, backoff and timeout options, per action

`tries`, `backoff` and the new `timeout` are now valid on **every** action, not only queued
ones. In a durable workflow `tries` and `backoff` become the step's `.tries(n)` and
`.backoff([..])`. **Cerebra applies `timeout` itself**, with `tokio::time::timeout` around the
try, and not through Laravel's `.timeout(..)`. That way a try that times out still emits
`ActionError` (D2), and its transaction is dropped and rolled back, as Laravel's timeout
would do. The error reads like Laravel's: "the step ran longer than its timeout of …".
Values are expressions evaluated when the step runs, with `laravel::time::ToSpan` in scope,
as in a job's attribute:

```rust
#[cerebra::action(tries = 5, backoff = [10.seconds(), 1.minutes()], timeout = 30.seconds())]
pub async fn charge_card(order: &mut Order, gateway: Inject<Gateway>) -> laravel::Result<()> { … }
```

- Without options, an action's step uses Laravel's step defaults: 3 tries, with backoffs of
  10 s and then 1 min. This differs from a job's default of 1 try. Retrying a failed step is
  the point of a durable run, so Cerebra keeps Laravel's default instead of forcing 1.
- `queue`, `delay` and `name` stay options of queued actions only.
- Tests: `a_retried_step_sees_the_recorded_payload` (tries and backoff, with the clock
  travelled one minute) and `the_action_timeout_is_the_step_s`.

### D7. The idempotency key: `CurrentRun::step_key`, one per action

Inside a durable step, `cerebra::current_run()` returns:

- `run_id`: Laravel's `RunId`, so Cerebra's events and Laravel's `workflow:show` name the
  same run;
- `step_key: Some(key)`: a key for the running action. It is the same on every try and replay
  of the step, and different for every other action, step and run.
  - The action that **is** the step gets Laravel's `current_step().key()`,
    `"<run id>:<step name>"`.
  - An action of a workflow nested in the step (D8) gets `"<step key>/<action>"`. The same
    action again within the step gets `…#2`, `…#3`. Nested runs run their steps in a
    deterministic order (the payload, `run_if` and cancel replay the same way), so every try
    of the step hands out the same keys (review M2, `nested_actions_get_keys_of_their_own`).
- **A queued job carries no key.** The `CurrentRun` a job stores (ADR 0004) is built with
  `__private::origin()`, which drops `step_key`. The job runs later, outside the step, so the
  step's key isn't its key (`a_queued_job_carries_no_step_key`).

Outside a durable step, `step_key` is `None`. The field is
`#[serde(default, skip_serializing_if = "Option::is_none")]`, so queued jobs that carry a
`CurrentRun` still decode. `laravel::workflow::current_step()` also works directly inside an
action, for `attempt()` (the `flaky` fixture uses it).

### D8. Nested workflows are one step

A workflow nested in a durable workflow (`steps![…, Inner, …]`) runs **synchronously inside
one step**:

- It keeps its own transaction (a savepoint in the step's), its own `run_id` and its own
  cancel scope. Its `parent_run_id` is the durable run's ID.
- Its `Flow::Cancel` ends only the nested run; the outer run goes on.
- The payload it leaves is recorded with the step.

(`a_nested_workflow_is_one_step`.) The nested run's own queued actions are still jobs
(ADR 0004). The nested run is a root run with its own outbox, flushed when its transaction
commits, so ADR 0004's window applies to them. A durable workflow nested in another one also
runs synchronously in one step: its steps aren't recorded one by one. Flattening nested
steps into the outer run is a possible later extension.

### D9. Errors handed to Laravel are redacted (ADR 0002 D7)

Every error a step or the run hands back goes through `durable::handed`, including the event
steps' (review m1):

- **If `format!("{error:#}")`, which is what Laravel stores, holds no secret**, the error is
  returned unchanged. Laravel then still sees `workflow::fatal` (no more tries),
  `workflow::retry_after` and `StepFailed`. Those types are private, so wrapping them would
  lose them (`fatal_errors_stay_fatal`).
- **If it holds a secret**, it is replaced by its redacted text and its status. That loses
  `fatal` and `retry_after`: the step is retried with its normal backoff. Being safe wins
  over the hint.
- **A panic in an action or in an event listener is caught** (`Caught`, a non-generic
  `catch_unwind` future) and becomes the error `the step panicked: <redacted message>`
  (`a_panic_is_redacted`, `a_panicking_event_listener_is_redacted_and_not_retried`). Laravel would otherwise record
  the raw panic text (`a_panic_is_redacted`). The process's panic hook still prints the
  message to stderr; Cerebra doesn't replace the global hook.
- **The input and the output** are `Stored<P>` (encrypted). The run's output is the final
  payload, read back with `RunInfo::output::<Stored<P>>()`.
- **Verified on the real rows** of Laravel's `database` workflow store
  (`stored_workflow_rows_hold_no_secret`):
  - `workflow_runs.input`, `.output` and `.error`, and `workflow_steps.output` and `.error`,
    for a failed run and a completed one, never contain the secret;
  - they contain `$cerebra_sensitive` envelopes;
  - the failure reads `token [redacted] was rejected`.

### D10. No default `purge_when_finished` (reverses PLAN.md)

PLAN.md proposed `.purge_when_finished()` by default "because payloads are stored". It is
left out:

- `Stored<P>` already encrypts every sensitive value. The plain fields are what Laravel stores
  for any workflow.
- "A purged run that failed cannot be retried", and its `output()` is `None`
  (`docs/workflows.md`, "Deleting a run's data"). Losing `workflow:retry` on every failed
  Cerebra run is a worse default than keeping encrypted data until `workflow:prune`.
- It stays one call away: start the adapter with `.purge_when_finished()` (D1).

### D11. `WorkflowError` in a durable run

When a step fails for good (`StepFailed`), the driver emits `WorkflowError` in a
`cerebra:failed` step (with 1 try), then returns the redacted error, which fails the run.

- `committed` is `true` when the failing step was `cerebra:processed`, or when after-commit
  work of a step failed (D4). Then every action had run and committed.
- Otherwise it is `false`: the failing step rolled back. Earlier steps stay committed (D4).
- A failing `WorkflowError` listener is reported, as in a plain run (ADR 0003), and the step
  still completes.
- Other errors don't emit `WorkflowError`. These are a lost lease, a
  broken replay, or a recorded payload that no longer restores. Laravel's own `RunFailed`
  event and error report cover them.

## Consequences

- **What Brain users need to know:**
  - `$chain = true` becomes `durable` plus a `name`;
  - `MyWorkflow::run` still runs now, and `MyWorkflow::start` runs durably;
  - queued actions run inside the chain rather than as separate jobs.
- **Step side effects are at least once, not exactly once.** Exactly-once *recording* is
  Laravel's: a recorded step never runs again. A crash between a step's commit and its
  record runs it again, so actions with outside effects should pass `step_key` to the APIs
  they call (D7).
- **The run's queue applies to every step.** Per-action queues can't be honoured inside one
  run.

## Known limitations

- ~~**`workflow:retry` after a failure doesn't announce a second failure.**~~ Fixed by
  [ADR 0008](0008-v2-runtime.md) D4: the step, renamed `cerebra:failure`, is recorded as a failed step, which
  `workflow:retry` deletes.
- ~~**A redacted step error loses `fatal` / `retry_after`** (D9).~~ Kept by
  [ADR 0010](0010-v2-durable-payloads.md) D2, but for Laravel's own `retry_after`.
- **An after-commit failure fails the run only at its end** (D4). Its committed data stays.
  The follow-up work must be redone by hand, as after a plain run's `AfterCommitError`; since
  [ADR 0010](0010-v2-durable-payloads.md) D3, `workflow:retry` then acknowledges it and the run
  completes.
- ~~**Nested workflows aren't flattened** (D8).~~ Flattened by [ADR 0010](0010-v2-durable-payloads.md) D1.
- **`run_if` runs on every replay.** It must stay pure and cheap (ADR 0001 Q5). The step
  list itself is checked on replay since [ADR 0008](0008-v2-runtime.md) D3.

## Tests

`crates/cerebra/tests/durable.rs`:

- **Brain's chain cases**, ported from `WorkflowTest.php` and `ProcessTest.php`:
  - "workflow can chain actions" / "process can chain tasks":
    `a_durable_workflow_chains_its_actions`;
  - "should be possible to set the workflow as chain": `the_registry_marks_durable_workflows`;
  - "when workflow is set as chain we need to dispatch a chained bus": `start_starts_a_laravel_run`
    (`workflow::fake()`, `assert_started_where` on the encrypted input);
  - "should apply workflow #[OnQueue] to chained actions":
    `the_workflow_queue_is_the_run_s_queue`. On a real SQLite file with the database queue,
    the run's advance job is on `strava`, and a worker reading only `strava` completes the run.
- **Replay and the step context** (`app.workflow(..)`, `app.travel`, `advance`):
  - `resumed_runs_replay_completed_actions_without_running_them`;
  - `a_retried_step_sees_the_recorded_payload`;
  - `a_step_can_be_stubbed` (`with_step`);
  - `a_recorded_payload_that_no_longer_restores_fails_the_run`.
- **Cancel and nesting across a forced replay:** `cancel_survives_a_replay` (a
  `WorkflowProcessed` listener fails once, then `workflow:retry`), `cancel_in_the_last_step`,
  `a_nested_workflow_is_one_step`.
- **Review regressions:**
  - `an_after_commit_failure_records_the_step_and_fails_the_run_as_committed` (M1);
  - `nested_actions_get_keys_of_their_own`, `a_queued_job_carries_no_step_key` (M2);
  - `a_panicking_event_listener_is_redacted_and_not_retried` (m1);
  - per-try events in `a_retried_step_sees_the_recorded_payload`, `a_panic_is_redacted` and
    `the_action_timeout_is_the_step_s` (m2);
  - `a_repeated_delayed_action_sleeps_under_its_own_name` (m3);
  - `start_with_validates_then_takes_start_options` (m4).
- **Failures:** `a_failed_run_is_redacted`, `fatal_errors_stay_fatal`, `a_panic_is_redacted`,
  `the_action_timeout_is_the_step_s`.
- **Starting:** `start_validates_the_payload`, `run_still_runs_a_durable_workflow_now`.
- **Real rows and a real worker:**
  - `stored_workflow_rows_hold_no_secret`: the database workflow store;
  - `a_run_resumes_in_a_new_process_after_its_job_is_lost`: a SQLite file named with the
    `AtomicU64` counter, any leftover file removed, `QUEUE_CONNECTION=database`,
    `WORKFLOW_STORE=database`, and a shared `APP_KEY`, since both processes of a deployment
    decrypt the same payloads. The test clock is frozen, so the second application travels
    past the delay instead of sleeping.
- **trybuild:** `workflow_durable_without_name`, `workflow_durable_and_queued`.
- **Macro unit tests:**
  - `a_durable_workflow_gets_an_adapter_and_start`;
  - `a_plain_action_takes_durable_step_options`;
  - the queued-action test, now with `timeout`.

## Review resolutions

The review was an independent Claude review of the staged diff
(`.reference/claude-review/review-phase4.md`, verdict fix-first). Its repros in
`.reference/claude-review/scratch/tests/` assert the buggy behaviour:

- `durable_run_reruns_committed_work` and `nested_actions_share_one_idempotency_key` now
  fail, as intended;
- `a_transient_retry_emits_action_error` still passes, because per-try events are the chosen
  semantics (m2).

| Finding | Resolution |
| --- | --- |
| **M1** An after-commit failure retries a committed step | Fixed (D4): the step is recorded with a redacted `follow_up`, the run goes on, then fails with `WorkflowError { committed: true }`, as the plain runner does. Failing the run mid-chain was rejected (D4). |
| **M2** Nested actions and queued jobs share the step's key | Fixed (D7): the action that is the step gets Laravel's key, and each action of a nested run gets `<step key>/<action>[#n]`. Jobs store their run through `__private::origin()`, with no key. |
| **m1** Event steps bypass `handed` and `Caught`, and are retried 3 times | Fixed (D2, D9): `announce` wraps every event step in `Caught` + `handed`, with `.tries(1)`. This includes `cerebra:failed`, and `finish`'s failure now goes through `fail` too. |
| **m2** Event counts across retries | Decided: events are per try (D2). Every try ends in `ActionProcessed` or `ActionError`, including panics and timeouts: Cerebra now applies the timeout itself (D6), and `act` emits `ActionError` for an interrupted try. "Only on the last try" was rejected (D2). |
| **m3** Vacuous tests, missing cases | Fixed: replays are forced with `workflow:retry` (`cancel_survives_a_replay`, `a_failed_run_is_redacted`). The queue test checks the real advance job's queue and a worker on `strava`. Added: committed `WorkflowError`, a panicking event listener, an after-commit failure, nested keys, a keyless job, and `name#2:delay`. |
| **m4** No safe path to the start options | Fixed (D1): the generated `start_with(payload, \|start\| …)` validates with redaction, then applies Laravel's options. |
