# ADR 0008: v2 runtime and queue follow-ups (batch 1)

> **Renamed since:** Cerebra's *workflows* are now *procedures* ([ADR 0011](0011-rename-procedure.md)).
> This ADR keeps the old names as history: read `Workflow` as `Procedure`, `#[cerebra::workflow]`
> as `#[cerebra::procedure]`, and a durable workflow's `<Name>Durable` adapter as `<Name>Workflow`.

- **Status:** Proposed (v2 batch 1 output, revised after the independent review, waiting for
  maintainer review)
- **Date:** 2026-12-02
- **Laravel Rust version:** `=0.1.4`
- **Builds on:** [ADR 0004](0004-queues.md) (queued actions, job names),
  [ADR 0005](0005-durable.md) (D2 event steps, D3 step names, D11 `WorkflowError`),
  [ADR 0002](0002-sensitive.md) (D5 `Stored<P>`, D7 redaction at the Laravel boundary).

## Context

PLAN.md "Next steps / v2" listed four runtime and queue items that ADRs 0004 and 0005 left
open:

1. Laravel's remaining job options on queued actions, and per-dispatch overrides.
2. The generated `<PascalName>Job` struct can clash with a user type in the same module.
3. The debug assertion that a durable workflow's step list is stable between replays (PLAN §8).
4. `workflow:retry` doesn't re-announce a second failure as `WorkflowError`.

The Rust maintainer was away; every decision below was taken without them and is open to
review.

## Decisions

### D1. The rest of Laravel's job options, and `dispatch_with`

**What Laravel Rust 0.1.4 supports.** `#[job(..)]` accepts exactly `name`, `queue`, `tries`,
`max_errors`, `backoff`, `timeout`, `retry_for`, `debounce_for`, `max_wait` and
`fail_when_missing_models` (`laravel-rust-queue-macros-0.1.4/src/job.rs`, `NAMES` and
`OPTIONS`). A job's debounce ID is the `Job::debounce_id(&self)` method, which `#[job]` takes
from the impl only with `debounce_for` (same file, `debounce_id`). There is **no job-level
connection**: `JobOptions` has no connection field
(`laravel-rust-queue-0.1.4/src/queue/job.rs`), and the connection is chosen per dispatch with
`PendingDispatch::on_connection` (`queue/dispatch.rs`).

So `#[cerebra::action(queued, ..)]` now takes:

| Option | Goes to | Source |
| --- | --- | --- |
| `connection = ".."` | `PendingDispatch::on_connection`, at every dispatch | `queue/dispatch.rs` |
| `retry_for = ..` | `#[job(retry_for)]` | `queue-macros/src/job.rs` |
| `max_errors = n` | `#[job(max_errors)]` | same |
| `debounce_for = ..` | `#[job(debounce_for)]` | same |
| `max_wait = ..` | `#[job(max_wait)]` | same |
| `debounce_id = f` | `Job::debounce_id`, `f: Fn(&P) -> impl ToString` | `queue/job.rs`, `Job::debounce_id` |

- **Every new option needs `queued`**, like `queue`, `delay` and `name`; without it the macro
  says so (`QUEUED_ONLY`).
- **`fail_when_missing_models` isn't exposed.** Cerebra's job holds `Stored<P>`, not models,
  so the option has nothing to act on.
- **Expressions are evaluated next to the function.** Since D2 moves the job into the
  companion module, `#[job(..)]` would evaluate `backoff = [BACKOFF]` or
  `timeout = my_timeout()` there, where the user's names don't resolve. Each expression option
  becomes a generated helper next to the function (`__cerebra_<option>_<action>()`, with
  `ToSpan` in scope), and `#[job]` receives `super::helper()`. Literals (`name`, `queue`,
  `tries`, `max_errors`) are passed as they are.
- **`tries` and `max_errors` are checked by Cerebra** (a whole number of at least 1, as
  Laravel's `count` requires). Leaving it to `#[job]` reported the error, then a cascade of
  "`Job` is not implemented" errors for the job Laravel then didn't generate.
- **`max_wait` and `debounce_id` need `debounce_for`**, as Laravel's own `#[job]` requires
  (`tests/ui/queued_debounce_options.rs`).
- **`delay` with `debounce_for` is allowed** (reversed after the review, m1). Laravel's
  `debounce::claim` still claims the ID and the worker still removes superseded jobs; the
  dispatch's delay only replaces the wait: `delay.unwrap_or(if waited { 0 } else { debounce_for })`
  (`queue/debounce.rs`, `claim` and `superseded`). So with `delay = 3.seconds()`, a dispatch waits
  3 seconds instead of `debounce_for`, and only the latest of the dispatches with one ID runs
  (`a_delay_replaces_the_debounce_wait`). With `max_wait`, a dispatch made once the first
  waiting one has waited `max_wait` drops its ID and runs, but still after its own `delay`,
  not at once.
- **The debounce ID is a keyed digest** (reversed after the review, M3, and the maintainer's
  concern). Laravel keeps the ID in a cache key (`laravel:debounce:<job>:<id>`,
  `queue/debounce.rs`) and in the job's payload, in plain text (`queue/chain.rs`,
  `EncodedJob::from_ref`). The first version redacted the payload's secrets from the ID by
  substring. That had two faults: an ID that encoded a secret (reversed, base64) kept it
  recoverably, and IDs built from different secrets all became `[redacted]`, which debounced
  unrelated users' dispatches together. Now:
  - the ID Laravel receives is `HMAC-SHA256(APP_KEY, "cerebra:debounce:" + id)`, as hex. It
    never holds or encodes the value, however the ID was built, and distinct values keep
    distinct IDs. The key is the application's encryption key
    (`laravel::crypt::Encrypter::from_config`), which every process of a deployment shares, so
    a dispatch from a web process and one from a worker get the same digest; rotating
    `APP_KEY` splits the IDs of dispatches made across the rotation, which at worst runs one
    extra job;
  - an ID that shows a sensitive value masked (`[redacted]`, or `[withheld]`) is **refused at
    dispatch**, before `ActionQueued`, since it would merge unrelated payloads. Use `.expose()`
    in `debounce_id`: Cerebra stores only the digest;
  - the digest is computed at dispatch, where the route is known, and carried by the job in a
    `debounce` field, which `Job::debounce_id` returns. A job's stored data holds the digest
    only, as the payload's metadata already does;
  - refusing every sensitive ID at compile time was rejected: the macro can't see what a
    closure reads, and an ID from a secret is legitimate (debounce per API token).
  Laravel's own `HMAC` helper (`laravel::crypt::hmac`) is `#[doc(hidden)]`, so Cerebra uses
  the `hmac` and `sha2` crates, at the versions Laravel already depends on.
- **An inline dispatch gets an ID of its own** (review M2). Laravel claims the debounce key
  before it checks whether the connection runs the job inline
  (`queue/dispatch.rs`, `send`: `debounce::claim`, then `runs_inline`). A dispatch routed to a
  `sync` connection therefore made itself the latest dispatch for the ID, ran inline, and the
  worker then discarded the job waiting on the database queue as superseded. Laravel documents
  that the `sync` connection doesn't debounce. Cerebra decides the route the same way Laravel
  does (the `testing` environment sends every job to the default connection; a connection whose
  config is `Sync` runs inline: `queue.rs`, `target` and `runs_inline`, which Laravel doesn't
  export) from `laravel::config().queue`, and gives an inline dispatch a fresh
  `inline:<uuid v7>` ID. Its claim then supersedes nothing
  (`an_inline_dispatch_leaves_waiting_jobs_alone`, outside the `testing` environment so the
  `sync` override is real). The decision duplicates Laravel's private routing rule; if Laravel
  changes it, the regression test fails. It should move upstream: Laravel should check
  `runs_inline` before claiming.
- **Debouncing needs Laravel's default cache store** and the application key, and doesn't
  apply in a durable workflow, where a queued action is a step (ADR 0005 D5). `connection`,
  `retry_for` and `max_errors` don't apply to durable steps either; `tries`, `backoff` and
  `timeout` still do (ADR 0005 D6).
- **`delay` is a span or a time** (review m3). ADR 0004 D3 promised a `Timestamp` or a
  `ZonedDateTime`, but the macro converted every `delay` for the durable sleep too, which takes
  only spans, so `delay = some_timestamp` didn't compile. `delay` now converts into Cerebra's
  `Delay` (from `Span`, `SignedDuration`, `Duration`, `Timestamp`, `ZonedDateTime`), which
  holds Laravel's `Moment` for the job and the matching durable sleep: `Run::sleep` for a span,
  `Run::sleep_until` for a time (`an_absolute_delay_is_a_time`,
  `an_absolute_delay_sleeps_until_its_time`).

**Per-dispatch overrides.** `<action>::dispatch_with(payload, |dispatch| ..)` hands the
closure a `cerebra::DispatchOptions` (connection, queue, delay), built from the action's own
options: `connection`, its `queue` or else the running workflow's (ADR 0004 D2), and `delay`.
The closure returns the options to use, as in
`dispatch_with(order, |d| d.on_connection("redis").on_queue("urgent").delay(1.minutes()))`.
`dispatch(payload)` is `dispatch_with(payload, |d| d)`.

- **A Cerebra builder, not Laravel's `PendingDispatch`.** `ActionQueued` must report where the
  job goes, and it fires before the push (ADR 0004 D6). `PendingDispatch`'s fields are
  private, so Cerebra couldn't read the overrides back. `DispatchOptions` exposes
  `connection()`, `queue()` and `delay_until()`.
- **Validation and `run_if` come first.** The closure runs inside the send future, which
  `dispatch_action` awaits only after validating and checking `run_if`. An invalid or skipped
  payload never reaches it (`dispatch_with_keeps_validation_and_run_if`).
- **A route holding a secret is refused** (review blocker). The payload stays `Stored<P>`, but
  a connection or queue is a plain string, and an override can be built from the payload:
  `ActionQueued` (and its `Debug`) and its log line carry both, Laravel quotes an unknown
  connection in its error (`queue.rs`, `connection`: "queue connection `…` isn't defined") and
  stores the queue with the job. Before `ActionQueued` and before Laravel, the generated
  `prepare` calls `__private::check_route`, which refuses a connection or queue containing any
  sensitive value of the payload or of the running workflow (substring match, as redaction
  does), with a fixed error that quotes neither (`a_route_holding_a_secret_is_refused`). An
  override that *encodes* a secret can't be detected; routes are configuration, and the
  documentation says to build them from configuration, not from payload values.
- **The closure form matches `start_with`** for durable workflows (ADR 0005 D1). A returned
  builder with `IntoFuture` was considered, but it would make the generated `dispatch` a
  generic type per action, for no gain over the closure.
- **`ActionQueued` gains `connection: Option<String>`, and its `queue` becomes
  `Option<String>`**, since an override is a runtime string. The log line carries both. The
  registry's `QueuedInfo` gains `connection`.

### D2. The job lives in the companion module, as `<action>::Job`

A queued action's job used to be `<PascalName>Job`, next to the function, re-exported as
`<action>::Job`. A user type named `SendReceiptJob` (a Laravel job of their own, say) in the
same module didn't compile.

The job is now **defined in the companion module**, named `Job`:

```rust
pub mod send_receipt {
    pub const NAME: &str = module_path!();
    #[derive(laravel::queue::Queueable)]
    pub struct Job {
        pub payload: cerebra::Stored<super::__cerebra_payload_send_receipt>,
        pub run: Option<cerebra::CurrentRun>,
    }
    #[laravel::queue::job(..)]
    impl Job { async fn handle(self) -> laravel::Result<()> { super::__cerebra_handle_send_receipt(self).await } }
    pub use super::__cerebra_dispatch_send_receipt as dispatch;
    pub use super::__cerebra_dispatch_with_send_receipt as dispatch_with;
}
```

- **Nothing in the module names user code.** The payload type goes through a private alias
  declared next to the function, `handle` calls a generated function next to the function
  (which resolves the services and calls the action), and option expressions go through
  helpers (D1). So paths resolve exactly as the user wrote them, as ADR 0001 requires of every
  expansion.
- **`<action>::Job` keeps working.** It is now the type itself, not a re-export.
- **The default job name changes**, from `<module>::SendReceiptJob` to
  `<module>::send_receipt::Job` (Laravel's `module_path!() :: Job`). Jobs queued before the
  upgrade without `name = ".."` find no handler, as for any moved Laravel job; ADR 0004 D1
  already told users to set `name` before production. Nothing is published, so no deployment
  has such jobs.
- **A hygienic name** (`__CerebraSendReceiptJob`) was rejected: it fixes the clash too, but
  shows a meaningless name in `queue:work`, `queue:failed` and the `jobs` table.
- **Workflows keep `<Workflow>Job` and `<Workflow>Durable`.** A workflow is a struct, and a
  module of the same name would clash with it, so there is no companion module to nest into.
  The alternatives were trait projections (`<RegisterUser as cerebra::Queued>::Job`) in every
  test and `start_with` signature. The names derive from a workflow name the user already
  chose, so a clash means a type literally named `<Workflow>Job`, and it is a compile error
  pointing at it, not a silent misbehaviour. Recorded as a known limitation.

### D3. Durable runs record their step list and check it on replay

Laravel replays a durable run by step name. It checks that names are unique in one advance
(`laravel-rust-workflow-0.1.4/src/workflow/run.rs`, `Run::reach`), but never compares the
list of one advance with the list of another: the journal is a map from name to entry. A
`steps()` that returns a different list on a later advance (one that reads the clock, the
environment or a feature flag) would silently skip a recorded step, run steps in a new order,
or run an action where another one was recorded.

- **The record.** The `cerebra:processing` step already runs once per run, first. It now
  records the run's step list as its output: the step names in order, `#n` suffixes included
  (ADR 0005 D3). A replay gets the recorded list back from Laravel, so reading it is not I/O
  outside a step (ADR 0005 D2).
- **The check.** On every advance, the driver compares the recorded list with the one
  `steps()` gives now. A difference names the first step that differs:
  "the steps of the durable workflow `orders.place` changed while run … was in flight: step 2
  was `app::notify` when the run started and is `app::charge` now" (or "…, `x`, was added",
  "…, `x`, was removed").
- **Debug builds fail the run** with that error (`cfg!(debug_assertions)`), before any other
  step of the advance runs. It isn't a step failure, so there's no `WorkflowError`
  (ADR 0005 D11): Laravel's `RunFailed` and error report cover it, as for a broken replay.
  `workflow:retry` fails the same way until the list is restored.
- **Release builds log the same text as a warning** (target `cerebra`) and go on. Laravel's
  docs call some changes safe, such as adding a step ("Changing a workflow with runs in
  flight"), and failing every in-flight run of a production deploy that appended a step would
  be worse than the misbehaviour the check guards against. The debug check exists to catch a
  non-deterministic `steps()` in development and tests, where it is cheap to fix. The
  maintainer may prefer failing in release too; it is one `cfg!` to change.
- **Runs recorded before this change** have `null` as `cerebra:processing`'s output and
  aren't checked.
- **The check is a non-generic function** (`durable::stable`), taking `strict`, so both
  behaviours are unit-tested in a debug build and coverage sees them (AGENTS.md).

### D4. `workflow:retry` re-announces a second failure

**Why it didn't.** `cerebra:failed`, the step that emits `WorkflowError` (ADR 0005 D11),
completed. `workflow:retry` deletes only a run's **failed** entries
(`laravel-rust-workflow-0.1.4/src/workflow/store/database.rs` and `store/memory.rs`,
`retry`: "without its error and without its failed entries"). So a retried run that failed
again replayed the completed `cerebra:failed` step from the journal and never dispatched the
event.

**The fix.** The step that announces the failure now always ends in an error, after
dispatching the event. It has one try, so Laravel records it as `Failed` with Cerebra's fixed
message (`__private::ANNOUNCED`), and `workflow:retry` deletes it together with the step that
failed. A new failure runs it again, and `WorkflowError` is announced again.

**The step is renamed `cerebra:failure`** (review M2). A run that failed before this change
kept a *completed* `cerebra:failed` entry, which `workflow:retry` doesn't delete; reusing the
name would replay it and announce nothing, as before. Under a new name the old entry is never
reached and stays in the journal, untouched (`__private::FAILED_V1`). Rewriting old entries
from failed to completed was rejected: it would need I/O against Laravel's store outside a
step. `a_run_failed_before_v2_still_announces_its_next_failure` seeds the v1 entry in Laravel's
database store as v1 left it, retries, and sees the second `WorkflowError`.

- The run's own error is unchanged: the driver ignores the step's result and fails the run
  with the original error, redacted (ADR 0005 D9).
- A failing or panicking listener still fails this step; the outcome is the same.
- In `workflow:show`, `cerebra:failure` appears as a failed step whose error says it failed
  on purpose. That is the visible cost.
- Other ways considered: naming the step after the failed step (a second failure of the same
  step gets the same name), or after an attempt count (not readable without I/O outside a
  step). Laravel's own `retry` semantics give the right behaviour for free.
- An after-commit failure (ADR 0005 D4) retried with `workflow:retry` now also announces
  `WorkflowError { committed: true }` again each time it fails again.

## Consequences

- `ActionQueued::queue` is now `Option<String>` (it was `Option<&'static str>`); listeners
  comparing it to a literal use `.as_deref()`.
- The default name of a queued action's job changes (D2). Set `name = ".."`.
- A durable run's `cerebra:processing` output is the step list instead of `null`. A
  `with_step(STARTED, ..)` stub in a test replaces it.
- A changed step list fails in-flight runs in debug builds (D3). In development, finish or
  cancel runs in flight before changing a durable workflow's steps.

## Known limitations

- A queued workflow's job and a durable workflow's adapter keep their `<Workflow>Job` /
  `<Workflow>Durable` names next to the workflow (D2).
- A debounce ID is opaque in the cache and the jobs table (a digest), and rotating `APP_KEY`
  changes it (D1).
- Cerebra repeats Laravel's private rule for inline routing to avoid a debounce claim (D1); the
  fix belongs upstream.
- A route that encodes a secret, rather than containing it, isn't detected (D1).
- `cerebra:failure` shows as a failed step in Laravel's run view, and a run from before v2
  keeps a completed `cerebra:failed` entry (D4).
- Release builds only warn about a changed step list (D3).

## Tests

`crates/cerebra/tests/queue.rs` (17 new):

- `retry_for_and_max_errors_are_job_options`, `the_action_connection_applies_to_every_dispatch`
  (standalone and from a workflow, with `ActionQueued::connection`);
- `dispatch_with_overrides_one_dispatch`, `dispatch_with_keeps_validation_and_run_if`,
  `dispatch_with_keeps_the_payload_encrypted` (and an unknown connection's error holds no
  secret);
- `a_debounced_action_takes_its_id_from_the_payload`, `a_debounce_id_never_holds_a_secret`;
- `a_worker_runs_only_the_latest_debounced_dispatch`: a real SQLite file, the `database`
  queue, four dispatches (revisions 1–3 for one email, 9 for another), the clock travelled past
  `debounce_for`, then `queue:work`: only revision 3 and revision 9 run (review m2: the
  revisions tell which duplicate ran);
- `the_default_debounce_id_is_shared`, `a_delay_replaces_the_debounce_wait` (real worker);
- `a_masked_debounce_id_is_refused`, `an_inline_dispatch_gets_its_own_debounce_id`,
  `an_inline_dispatch_leaves_waiting_jobs_alone` (real worker, `APP_ENV=local`);
- `a_route_holding_a_secret_is_refused`, `an_absolute_delay_is_a_time`;
- `a_user_type_can_take_the_old_job_name`: `NotifyJob` and `SendReceiptJob` user types next to
  the `notify` and `send_receipt` actions compile, and the job's name is `queue::notify::Job`.

`crates/cerebra/tests/durable.rs`:

- `a_changed_step_list_fails_the_replay`: a run sleeps after `reserve`, `steps()` then swaps
  two steps, and the advance fails naming step 2, before `charge` runs, without
  `WorkflowError`;
- `the_recorded_step_list_is_checked_by_name`: `#2` names, an unrecorded (`null`) list, a
  removed step, an unchanged list;
- `a_failed_run_is_redacted` now asserts **two** `WorkflowError`s after `workflow:retry`, and
  the failed `cerebra:failure` entry with Cerebra's message;
- `a_run_failed_before_v2_still_announces_its_next_failure` (database store, seeded v1 entry);
- `an_absolute_delay_sleeps_until_its_time`.

Unit tests: `dispatch::tests` (defaults and overrides), `durable::tests` (the plan's names,
unchanged, unrecorded, changed, added, removed, and the release build's warning), and macro
tests for the expansion and every new error. trybuild: `queued_debounce_options` (`max_wait`
and `debounce_id` without `debounce_for`, `max_errors = 0`, an unquoted `connection`); `queued_unknown_option` now uses `max_exceptions`, PHP's name, since
`connection` is valid.

**Sabotage checks** (each applied, the tests run, then reverted):

| Mutation | Fails |
| --- | --- |
| `send` drops `on_connection` | `the_action_connection_applies_to_every_dispatch`, `dispatch_with_overrides_one_dispatch`, `dispatch_with_keeps_the_payload_encrypted` |
| `dispatch_with` calls the closure before validation | `dispatch_with_keeps_validation_and_run_if` |
| the job loses its `debounce_id` method | `a_worker_runs_only_the_latest_debounced_dispatch` (all four ran), and the two debounce ID tests |
| `debounce_id` isn't redacted | `a_debounce_id_never_holds_a_secret` |
| the macro also emits the old `NotifyJob` struct | `tests/queue.rs` doesn't compile (E0428) |
| `stable` never fails | `a_changed_step_list_fails_the_replay`, `the_recorded_step_list_is_checked_by_name` |
| `cerebra:failed` completes again | `a_failed_run_is_redacted` (one `WorkflowError`, not two) |
| no `check_route` in `prepare` | `a_route_holding_a_secret_is_refused` |
| the failure step keeps the v1 name `cerebra:failed` | `a_run_failed_before_v2_still_announces_its_next_failure` |
| no inline branch in `debounce_key` | `an_inline_dispatch_leaves_waiting_jobs_alone`, `an_inline_dispatch_gets_its_own_debounce_id` |
| the plain ID instead of its digest | `a_debounce_id_never_holds_a_secret`, `a_debounced_action_takes_its_id_from_the_payload` |
| masked IDs accepted | `a_masked_debounce_id_is_refused` |

## Review resolutions

The independent Codex review (`.reference/codex/review-phasev2b1.md`, verdict fix-first) raised
one blocker, three majors and three minors, each with a repro in
`.reference/codex/phasev2b1-repro/`. Each reproduced. None is rejected.

| Finding | Resolution |
| --- | --- |
| Blocker: queue and connection overrides copied raw into `ActionQueued`, its `Debug`, the log line and Laravel's error | **Fixed** (D1): routes holding a payload or run secret are refused before the event and before Laravel, with an error that quotes neither |
| Major: a run failed on v1 keeps a completed `cerebra:failed`, so retry still announced nothing | **Fixed** (D4): the step is now `cerebra:failure`; regression seeds the v1 entry in the database store |
| Major: a `sync` override claims the debounce key and the worker discards the waiting job | **Fixed** (D1): an inline dispatch gets a unique ID; Cerebra repeats Laravel's routing rule, to be fixed upstream |
| Major: substring redaction leaves an encoded secret in the debounce ID | **Fixed** (D1): the ID is an HMAC under `APP_KEY`; masked IDs are refused, so distinct values never merge (the maintainer's concern) |
| Minor: `delay` + `debounce_for` rejected though Laravel supports it | **Fixed** (D1): allowed, the wait rules documented, the compile-fail case replaced by a worker test |
| Minor: the worker test couldn't tell which duplicate ran | **Fixed**: dispatches carry revisions; the test asserts the last one ran |
| Minor: an absolute `delay` didn't compile | **Fixed** (D1): `Delay` keeps a time as a time; queue and durable tests |
