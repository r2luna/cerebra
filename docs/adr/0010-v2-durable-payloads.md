# ADR 0010: v2 durable and payload follow-ups (batch 3)

> **Renamed since:** Cerebra's *workflows* are now *procedures* ([ADR 0011](0011-rename-procedure.md)).
> This ADR keeps the old names as history: read `Workflow` as `Procedure`, `#[cerebra::workflow]`
> as `#[cerebra::procedure]`, and a durable workflow's `<Name>Durable` adapter as `<Name>Workflow`.

- **Status:** Proposed (v2 batch 3 output, revised after the independent review, waiting for
  maintainer review)
- **Date:** 2026-12-02
- **Laravel Rust version:** `=0.1.4`
- **Builds on:** [ADR 0004](0004-queues.md) (D7 redacted job errors),
  [ADR 0005](0005-durable.md) (D3 step names, D4 after-commit follow-ups, D7 keys, D8 nested
  workflows, D9 redaction), [ADR 0008](0008-v2-runtime.md) (D3 the recorded step list, D4
  `cerebra:failure`), PLAN §7.4 (payload reuse).

## Context

The last items of PLAN.md "Next steps / v2":

1. A nested workflow in a durable run is one step (ADR 0005 D8).
2. A step error that held a secret loses `fatal` / `retry_after` (ADR 0005 D9).
3. An after-commit failure fails the run at its end, and `workflow:retry` can't get past it
   (ADR 0005 D4).
4. One action can't serve workflows with different payload types (PLAN §7.4).
5. A queued job's `failed` hook sees the redacted error, not the original type (ADR 0004 D7).

The maintainer was away; every decision below was taken without them and is open to review.

## Decisions

### D1. A durable run flattens its nested workflows

A nested workflow's actions are steps of the outer durable run, named after the step that runs
the nested workflow: `<nested>/<action>`, `<nested>/<action>#2`, and `<nested>#2/<action>` for a
second copy of the nested workflow (the outer counter, ADR 0005 D3). Names are full paths, as
every step name is: `app::billing::Receipt/app::actions::notify`.

- **Each nested action replays and retries on its own**, with its own `tries`, `backoff`,
  `timeout` and `delay`, and its own transaction, like an outer action
  (`nested_actions_retry_on_their_own`).
- **Each nested action has its own idempotency key**: Laravel's key for its step,
  `"<run id>:<nested>/<action>"`, which is what ADR 0005 D7 already derived inside the step
  (`<step key>/<action>`), so the keys of existing callers don't change shape.
- **The nested workflow keeps its own run**: `WorkflowProcessing` and `WorkflowProcessed` for it
  are steps of their own (`<nested>/cerebra:processing`, `<nested>/cerebra:processed`), with its
  own run ID and the outer run as parent. The run ID is generated when its processing step first
  runs and recorded as that step's output, so every replay has the same one. Its actions' events
  carry the nested workflow and run ID, and run with its queue.
- **Cancel stays local**: `Flow::Cancel` in a nested action ends the nested workflow's steps,
  with `ActionCancelled` for its next one, and the outer run goes on.
- **A failing nested action** fails the run: `WorkflowError` is announced for the nested
  workflow (in `<nested>/cerebra:failure`) and for the run (`cerebra:failure`), both recorded as
  failed, so `workflow:retry` announces a later failure again (ADR 0008 D4).
- **A workflow nested in itself** isn't flattened inside itself (it would never end); that
  copy runs as one step, and the recorded list says so: the plan starts inside the run's own
  workflow, as the run does (review m2).
- **A failed nested `WorkflowProcessed`** (a listener) fails the run after every nested action
  committed: the nested workflow's `WorkflowError` says `committed: true`, as a plain nested
  run's does; the run's own says `false`, since its later steps didn't run (review m4).
- **A nested workflow's queued actions are durable steps**, exactly as the run's own queued
  actions are (ADR 0005 D5): they run in their own step, after their `delay`, recorded and
  retried, and the run waits for them. Their `queue` and `connection` don't apply (the run's
  queue does), their `failed = hook` doesn't run (the step's failure fails the run, with
  `WorkflowError`), and they leave no `failed_jobs` row. Before flattening, a nested workflow ran
  in one step as a plain run, so its queued actions were jobs pushed after that step's commit
  (ADR 0005 D8). A job can still be queued from a durable step: an action that calls
  `<action>::dispatch(..)`, or runs a plain workflow with `MyWorkflow::run(..)`, queues it as
  before (`a_queued_job_carries_no_step_key`).
- **What changes:** the nested workflow is no longer one transaction (a savepoint in the
  step): each of its actions commits on its own, as the outer run's do. `ActionError` isn't
  emitted for the nested workflow as a step, since it isn't one. Recorded as a known limitation.

**Runs started before this change keep the old layout.** Every run's `cerebra:processing` step
records its step list (ADR 0008 D3). The list is now the flattened one. When a run replays,
the driver decides the layout from **the shape of the recorded list**, not from its equality
with today's list, which a workflow changed since the run started would break (review M1):

| The recorded list | The run was started | Driver |
| --- | --- | --- |
| `null` | before step lists were recorded | one step per nested workflow, as before |
| has an entry under a nested step's name, `<nested>/..` | flattened | flattens |
| has an entry that *is* a nested step's name | before flattening | one step per nested workflow, as before |
| neither | with nothing nested | either: both name the steps the same; flattens |

Either way, the step-list check then compares the recorded list with today's list *in that
layout*, so a changed old run is reported too: in a debug build it fails, before anything runs;
in a release build it warns, and the old run replays its nested workflow's recorded step instead
of running its actions again as new steps. The first version compared the recorded list with
today's flattened and one-step lists, and flattened any other list: an old run whose workflow
had gained a step since was flattened in a release build, and a nested action that had run
(a card charge) ran again.

A workflow without nested workflows has the same list either way. Detecting old runs was
chosen over keeping both names: an in-flight run whose nested workflow is one recorded step
would otherwise run its actions again as new steps.
(`a_run_started_before_flattening_keeps_its_steps`, which also checks the old keys.)

### D2. `fatal` and `retry_after` survive redaction

Laravel's `workflow::fatal` and `workflow::retry_after` wrap an error in private types
(`laravel-rust-workflow-0.1.4/src/workflow/run.rs`, `Fatal`, `RetryAfter`). When an error quotes
a secret, Cerebra replaces it with its redacted text (ADR 0005 D9), which dropped the mark.

- **`cerebra::fatal(error)`** and **`cerebra::retry_after(when, error)`** mark an error with a
  Cerebra type that keeps the original error and, for `retry_after`, its `Moment`. When Cerebra
  hands an error to Laravel (`failure::handed`), it redacts it if needed, then marks the result
  with Laravel's own `fatal` or `retry_after`, so Laravel sees the classification either way.
- **Laravel's own `fatal`** is recognised without naming its private type: `laravel::Error`
  publishes `type_name()`, and Cerebra reads the name from a probe built with
  `workflow::fatal` once (`failure::classify`), rather than spelling it. A redacted Laravel
  `fatal` is marked fatal again.
- **Laravel's own `retry_after`** is recognised the same way, but its time is private, and
  `laravel::Error`'s `Debug` shows only the message. A redacted one is retried after the step's
  backoff. Recorded as a known limitation; the README tells users to use `cerebra::retry_after`.
- Without a secret, an error is handed over unchanged, as before, but Cerebra's marks become
  Laravel's.

(`a_redacted_fatal_error_stays_fatal`, `a_redacted_retry_after_keeps_its_time`, and
`failure::tests`.)

### D3. `workflow:retry` acknowledges a failed after-commit follow-up

After-commit work registered in a step (`db::after_commit`) runs after the step's transaction
commits, in the process that ran the step. When it fails, the step is recorded as completed
with a follow-up, the run goes on, and fails at its end (ADR 0005 D4). The work itself can't be
redone: its callbacks lived in that process's memory, and Laravel Rust 0.1.4 has no durable
after-commit queue. Retrying only the failed work is therefore impossible.

So the way past it is an **acknowledgement through `workflow:retry`**:

- The advance that first finds the follow-ups records a step, `cerebra:follow-ups`, whose work
  emits `WorkflowError { committed: true }` (once, inside the step), and then fails the run.
- `workflow:retry` deletes a run's failed steps only (`store/database.rs` and `store/memory.rs`,
  `retry`), so the completed `cerebra:follow-ups` step is replayed from the journal on the next
  advance instead of running: the run was retried after the failure was reported. The driver
  takes that as the acknowledgement, logs it, and completes the run. No action runs again, and
  nothing is announced twice.
- The intended use: redo the lost work by hand (resend the mail, dispatch the job), then
  `workflow:retry`.
- A crash between recording `cerebra:follow-ups` and failing the run would let the next
  advance complete the run; `WorkflowError` was emitted already, inside that step, so the
  failure is still reported.
- An explicit command (`cerebra:acknowledge <run>`) with a `wait_for` token was considered. It
  would leave the run *waiting* instead of failed, hidden from failure dashboards, and add a
  command for something `workflow:retry` already expresses.

(`an_after_commit_failure_records_the_step_and_fails_the_run_as_committed`, extended with the
retry.)

### D4. One action, several payload types

Laravel's `#[job]`, `Queueable` and `#[workflow]` reject generic types, and the registry needs
concrete payloads, so an action can't simply be generic (ADR 0001). The design keeps the
action generic for its author and the expansion concrete:

- **The action is written against a trait**, `pub async fn charge(payload: &mut impl HasCard)`
  or `pub async fn charge<P: HasCard>(payload: &mut P)`, and **lists the payloads it serves**:
  `#[cerebra::action(payloads = [Checkout, Renewal])]`. A generic action without the list is a
  compile error saying how.
- **The macro expands the action once per payload**: the same items a concrete action gets
  (call, step, inline step, `run`, runner, registry entry, and for a queued action its helpers
  and job), named `<action>_for_<payload>`. The function itself is called with the concrete
  payload, so its generic parameter is inferred.
- **A `Payloads` trait in the companion module picks the expansion**: it is implemented for
  each listed payload, and the module's `step::<P>()`, `run::<P>(..)`, `dispatch::<P>(..)` and
  `dispatch_with::<P>(..)` call it. `steps![charge]` in a `Steps<Checkout>` infers `P`, so
  workflows list the action as any other.
- **Each payload has its own job**, `<action>::<Payload>Job`, and a `name = ".."` becomes
  `"..<Payload>"`, since Laravel needs unique job names. The registry has one entry per
  payload, `charge<Checkout>`, with a unique path; `cerebra:show` and `cerebra:run` list them
  apart, and the step name, events and durable steps use the action's one `NAME`.
- **Accessors.** `#[derive(cerebra::Payload)]` implements accessor traits from fields:
  `#[payload(get = HasCard)]` adds `fn <field>(&self) -> &T` and `#[payload(get_mut = HasCard)]`
  adds `fn <field>_mut(&mut self) -> &mut T` to one `impl HasCard for <Payload>`. A getter is
  named exactly like its field, raw identifiers included (`fn r#type`); a mutable one adds
  `_mut` to the bare name (`type_mut`) (review m3). Only named fields of structs: on a tuple
  field or an enum's field, `get` and `get_mut` are compile errors. The trait's other methods,
  if any, are the user's to write (in which case writing the whole impl by hand is simpler).
- **Rejected:** a `macro_rules!` generated from an attribute on the trait (its path can't be
  re-exported next to a trait of the same name), and a declarative `accessors!` macro (it would
  repeat each field's type). The field attribute reuses the derive's existing `#[payload]`
  helper and knows each field's type.

The demo app's `track_progress` action serves `RegisterUser` and `OnboardUser` (a plain and a
durable workflow) through a `Tracked` trait.

### D5. A failed job hands Laravel a typed failure

A failed queued action's job returned a `Redacted` error: its status and redacted text only
(ADR 0004 D7). It now returns **`cerebra::JobFailure`**, a public error type a listener can
match on with `error.downcast_ref::<cerebra::JobFailure>()`:

- `status`: the original status;
- `message`: the original message, causes included, redacted with the payload's secrets;
- `type_name`: the original error's type name, from `laravel::Error::type_name` (for
  diagnostics: its spelling isn't stable between Rust versions);
- `fatal`: whether the action marked it `cerebra::fatal`.

`cerebra::fatal` also **fails the job for good**: the generated `handle` now takes `&Attempt`,
and a fatal failure calls `attempt.fail(..)`, which Laravel applies whatever the handler
returned (`laravel-rust-queue-0.1.4/src/queue/payload.rs`), so `tries = 3` runs once.

**`failed = hook`** on a queued action: the generated job's `failed` method (Laravel's hook,
called once the job failed for good) restores the payload and calls
`async fn hook(payload: &P, failure: &cerebra::JobFailure)`, which may return `()` or a
`Result`; its error is redacted with the payload's secrets before Laravel reports it. A
dispatched workflow's job returns a `JobFailure` too, built from the original error before
it is redacted, so it keeps `fatal` and the action's error type (review m1).

## Consequences

- Durable runs started from now on name nested actions' steps `<nested>/<action>`; tooling that
  reads step names (`workflow:show`) shows them.
- `cerebra:show` lists an action that serves several payloads once per payload.
- A queued action's job signature changed (`handle(self, &Attempt)`); jobs already queued
  decode as before.

## Known limitations

- A flattened nested workflow commits per action, not in one transaction, and no `ActionError`
  is emitted for it as a step (D1).
- A nested workflow's queued actions are durable steps, not jobs (D1).
- Laravel's own `workflow::retry_after` on an error that quotes a secret loses its time (D2).
- `workflow:retry` is the acknowledgement of lost follow-up work; nothing redoes it (D3).
- Accessors are generated for named struct fields only (D4).
- `JobFailure::type_name` is for diagnostics (D5).

## Tests

- **D1:** `a_nested_workflow_is_flattened` (steps, events, run IDs, cancel),
  `nested_actions_retry_on_their_own` (two copies, per-step tries, nothing run twice),
  `a_failing_nested_action_fails_both_workflows`, `a_run_started_before_flattening_keeps_its_steps`
  (an old list and `null`, and the old keys); `durable::tests`
  `nested_workflows_are_flattened_under_their_step_names` (names, the self-nesting guard, the
  layout detection); `step::tests`.
- **D2:** `a_redacted_fatal_error_stays_fatal` (Cerebra's and Laravel's),
  `a_redacted_retry_after_keeps_its_time` (ten minutes, not the 10-second backoff);
  `failure::tests`.
- **D3:** the after-commit test now retries the run and sees it complete, with one
  `WorkflowError` and nothing run again.
- **D4:** `tests/reuse.rs` (accessors, a plain and a durable workflow on one action, `run` and
  `dispatch` per payload, per-payload jobs and names, a generic `failed` hook, the registry and
  `cerebra:show`); macro tests for the expansion, the accessors and the errors; trybuild
  `action_failed_and_payloads`; the demo app.
- **D5:** `a_failed_job_hands_laravel_a_typed_failure`,
  `a_fatal_failure_skips_the_retries_and_reaches_the_hook` (a real worker: one attempt, one
  `failed_jobs` row, the hook's redacted, typed failure), `a_failing_hook_is_redacted`.

**Review regressions:** `an_old_run_with_a_changed_step_list_keeps_its_layout` (M1; and the
`flattens` unit cases, including an appended step), the self-nesting plan (m2),
`a_dispatched_workflow_keeps_fatal_and_the_type` (m1), the raw-identifier and enum accessor
cases (m3), `a_nested_finish_failure_is_committed_for_the_nested_workflow` (m4, which also
found that a failed nested `cerebra:processed` announced no `WorkflowError` for the nested
workflow at all; fixed), `two_levels_of_nesting_are_flattened`,
`a_deep_failure_is_announced_at_every_level`, `a_skipped_nested_workflow_is_one_skip`,
`a_generic_failed_hook_runs` (a real worker), and exact `type_name` assertions. The reviewer's
proofs in `.reference/claude-review/v2b3/scratch/` now fail where they asserted the bug:
`changed_legacy_run_runs_its_nested_actions_again` (built without debug assertions: `Billing`
replays, only `send_receipt` runs) and `a_dispatched_workflow_loses_fatal_and_the_type`;
`accessor_raw` compiles.

**Sabotage checks** (each applied, the tests run, then reverted):

| Mutation | Fails |
| --- | --- |
| a durable run never flattens | `a_nested_workflow_is_flattened`, `nested_actions_retry_on_their_own`, `a_failing_nested_action_fails_both_workflows`, and the step-list tests |
| old runs are flattened too | `a_run_started_before_flattening_keeps_its_steps` |
| `retry_after` dropped on redaction | `a_redacted_retry_after_keeps_its_time` |
| `fatal` dropped on redaction | `a_redacted_fatal_error_stays_fatal` |
| a replayed `cerebra:follow-ups` fails the run again | the after-commit test |
| every payload's job shares one name | four `tests/reuse.rs` tests (the application refuses duplicate job names) |
| a fatal job failure isn't `attempt.fail`ed | `a_fatal_failure_skips_the_retries_and_reaches_the_hook` |
| the job hands Laravel an untyped `Redacted` | `a_failed_job_hands_laravel_a_typed_failure` |
| the layout decided by equality again (`list == flat \|\| list != legacy`) | `an_old_run_with_a_changed_step_list_keeps_its_layout` |
| a dispatched workflow's failure built after redaction | `a_dispatched_workflow_keeps_fatal_and_the_type` |
| `committed` only for the run's own `cerebra:processed` | `a_nested_finish_failure_is_committed_for_the_nested_workflow` |
| a getter named after the bare field name | the macro unit test (`fn r#type`) |

## Review resolutions

The independent review (`.reference/claude-review/v2b3/review.md`, verdict fix-first) raised one
major, five minors and test gaps, with proofs in `scratch/tests/`. Each reproduced. None is
rejected.

| Finding | Resolution |
| --- | --- |
| M1: an old run with a changed step list is flattened in release, repeating nested work | **Fixed** (D1): the layout comes from the recorded list's shape; old-layout runs are checked against their own layout |
| m1: a dispatched workflow's `JobFailure` lost `fatal` and the type | **Fixed** (D5): built from the original error before redaction |
| m2: self-nesting recorded a wrong list | **Fixed** (D1): the plan starts inside the run's workflow; the unit test asserts the run's side |
| m3: accessors on `r#type` didn't parse; `get` on an enum ignored | **Fixed** (D4): getters keep the raw identifier; enums are a compile error |
| m4: a nested finish failure said `committed: false` | **Fixed** (D1), and the nested `WorkflowError` that was missing in that case is now emitted |
| m5: nested queued actions became steps, undocumented | **Documented** (D1, CHANGELOG, README): they behave as the run's own queued actions do, which are durable steps (ADR 0005 D5) |
| Test gaps | **Closed**: the tests listed above |
