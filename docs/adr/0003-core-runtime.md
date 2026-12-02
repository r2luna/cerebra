# ADR 0003: Core runtime (Phase 1, sync only)

> **Renamed since:** Cerebra's *workflows* are now *procedures* ([ADR 0011](0011-rename-procedure.md)).
> This ADR keeps the old names as history: read `Workflow` as `Procedure`, `#[cerebra::workflow]`
> as `#[cerebra::procedure]`, and a durable workflow's `<Name>Durable` adapter as `<Name>Workflow`.

- **Status:** Proposed (Phase 1 output, waiting for maintainer review)
- **Date:** 2026-12-01
- **Laravel Rust version:** `=0.1.4`
- **Revised:** 2026-12-01, after the independent review in `.reference/codex/review-phase1.md`
  (verdict "fix-first"). D4, D7, D8 and D9 changed; see "Review resolutions" at the end.
- **Builds on:** [ADR 0001](0001-design.md). ADR 0002 is reserved for `Sensitive` (Phase 2),
  as the maintainer asked, so this record takes the next free number.

## Context

Phase 1 of `PLAN.md` asks for the sync runtime: the `Workflow` trait, `Steps`/`steps!`,
`Flow`, the `#[cerebra::action]`, `#[cerebra::workflow]` and `#[cerebra::query]` macros, a
runner inside `db::transaction`, validation, lifecycle events, run context, the registry,
and `Inject<T>` parameters on actions. The maintainer was asleep and asked for reasonable
decisions to be recorded instead of asked. This ADR is that record. Each decision cites the
test that pins it (`crates/cerebra/tests/*.rs`, `crates/cerebra-macros/src/*.rs`).

## What users write

```rust
#[derive(Debug, Clone, Validate, cerebra::Payload)]
pub struct RegisterUser {
    #[validate(required, email)]
    pub email: String,
    pub user_id: Option<i64>,
}

#[cerebra::action]
pub async fn create_user(payload: &mut RegisterUser, users: Inject<Users>) -> laravel::Result<Flow> { … }

#[cerebra::workflow]                         // or (name = "users.register")
pub struct RegisterUserWorkflow;

impl Workflow for RegisterUserWorkflow {
    type Payload = RegisterUser;
    fn steps() -> Steps<RegisterUser> {
        steps![create_user, charge_card.run_if(|p| p.paid), billing::SendInvoices]
    }
}

let payload = RegisterUserWorkflow::run(payload).await?;  // one transaction
create_user::run(&mut payload).await?;                     // one action on its own
```

`crates/cerebra/src/lib.rs` has the same example as a compiled doctest.

## Decisions

### D1. Payloads: a `Payload` trait whose derive delegates to `Validate`

`cerebra::Payload` has one method, `validate()`, which accepts everything by default.
`#[derive(cerebra::Payload)]` implements it by calling `laravel::validation::Validate`, so
`#[validate(..)]` rules work as in the HTTP docs. A payload without rules writes
`impl cerebra::Payload for X {}` and doesn't need `Validate` at all. This matters because
`Validate` requires every field type to be a "form field type" (ADR 0001, Q3), which rules
out fields such as `Vec<CurrentRun>`. `()` is a payload, which ports Brain's `null`
payload.

`Serialize`/`Clone` are **not** required in Phase 1. Phases 3 and 4 will add those bounds
where queueing or durable runs need them.

Tests: `a_workflow_can_run_without_a_payload`, `an_invalid_payload_is_rejected_before_the_first_step`.

### D2. Validation runs once per run, before anything else

- **Workflows** validate when `run` starts, before `WorkflowProcessing`, so a rejected
  payload emits no events. Brain validates each action's own `rules()` when that action is
  built; with one payload type per workflow, validating once up front means the same thing
  and fails before any write.
- **Nested workflows** aren't validated again: they share the parent's payload, which was
  already checked.
- **A standalone `action::run`** validates too.
- **Mapping:** `ValidationError::Invalid` becomes `cerebra::Error::InvalidPayload { target, errors }`
  inside a `laravel::Error` with status **422**. `ValidationError::Failed` (a rule that
  couldn't run) is returned **unchanged**, so operational faults are never reported as
  "invalid".
- The status is attached with `laravel::Error::new(422, …)` rather than
  `#[derive(Status)]`. It's explicit at the only place Cerebra creates the error, and the
  derive's logic lives in an `inventory` static that coverage can't measure.

Over HTTP, the error renders like Laravel's own invalid input: see [ADR 0006](0006-config-provider.md) D4.

Tests: `an_invalid_payload_is_rejected_before_the_first_step` (422, `downcast_ref`, no
events), `a_validation_that_cannot_run_is_not_an_invalid_payload`,
`the_payload_is_validated_before_the_action`.

### D3. Action return types

An action returns `()`, `Flow`, `Result<(), E>` or `Result<Flow, E>`, for any
`E: Into<laravel::Error>`. The `IntoFlow` trait normalises these, and has a
`#[diagnostic::on_unimplemented]` message that lists the allowed types
(`tests/ui/action_bad_return.rs`).

### D4. Actions get a companion module

`#[cerebra::action]` keeps the function unchanged and emits `mod <name>` next to it (a
function and a module can share a name, ADR 0001). The module holds:

- `NAME`: the action's module path, such as `app::cerebra::create_user`. This is the step
  name, the event `action` field, and the registry key.
- `step()`: the action as a `Step<P>`.
- `run(&mut P)`: run the action on its own.

Everything that names user code (the payload type, parameter types, and the `run_if`
predicate) is generated **next to the function**, as hidden `__cerebra_call_<name>`,
`__cerebra_step_<name>` and `__cerebra_run_<name>` functions. Paths therefore resolve
exactly as the user wrote them, including `super::…`. The module only holds `NAME` plus
`use super::__cerebra_step_<name> as step` and `… as run`. Each re-export's visibility is the
function's, translated into the module's frame: private becomes `pub(super)`,
`pub(super)` becomes `pub(in super::super)`, and so on (unit test
`the_companion_module_re_exports_at_the_function_s_visibility`). An earlier version used
`use super::*` inside the module, which resolved relative paths one level too high (review
minor 1; `relative_paths_resolve_where_the_action_is_declared`). Generated parameter bindings are named `__cerebra_N`, so a user's `_service`
parameter doesn't trigger `clippy::used_underscore_binding`. The integration tests run
clippy pedantic with `-D warnings` on the expansion.

### D5. `steps!` and `run_if`

`steps![a, b.run_if(pred), path::to::Workflow]` expands each entry to `entry::step()`,
followed by `.run_if(pred)` when given.

- A predicate is a `fn(&P) -> bool`, so only non-capturing closures and functions fit. That
  nudges predicates towards being pure functions of the payload, which Phase 4's replay
  requires (ADR 0001, Q5).
- `#[cerebra::action(run_if = path)]` sets a default predicate on the action itself (the
  port of `runIf()` declared on an action class). If `steps!` also calls `.run_if(..)`, the
  `steps!` one wins.
- A skipped step emits `ActionSkipped` and the run continues.

Tests: `run_if_skips_a_step`, `run_if_applies_to_standalone_actions`.

### D6. Cancel semantics mirror Brain

When a step returns `Flow::Cancel`, the runner:

- emits `ActionCancelled` for the **next** step (Brain fires `Cancelled` with the next
  action's class);
- doesn't evaluate the next step's `run_if` (Brain's "does not instantiate the next
  action");
- stops the current workflow and finishes it normally with `WorkflowProcessed`.

If the last step cancels, no `ActionCancelled` is emitted. Cancelling inside a **nested**
workflow stops only that workflow, and the parent continues (Brain's `unset($payload->cancelWorkflow)`).

Tests: `a_cancelled_workflow_skips_the_remaining_steps`,
`a_cancelled_workflow_does_not_evaluate_the_next_run_if`,
`cancelling_a_nested_workflow_does_not_cancel_its_parent`.

### D7. Transactions and nesting

`Workflow::run` puts every step inside one `db::transaction`. A nested workflow runs in its
own `db::transaction`, which Laravel turns into a savepoint, with its own run ID. If any
step fails, the error propagates and the whole outer transaction rolls back, as in Brain,
where the exception escapes every level. A standalone action runs **without** a transaction
(Brain's `Action::run` doesn't open one either).

**After-commit work.** `db::transaction` returns `laravel::db::AfterCommitError` when it
committed, but work registered with `db::after_commit` failed afterwards. Laravel says "the
data stays committed" (`laravel-rust-database-0.1.4/src/db.rs`, `transaction` docs). The
runner treats this as a committed run:

- it emits `WorkflowProcessed`, then `WorkflowError { committed: true }`;
- the caller gets the `AfterCommitError` unchanged (`error.is::<AfterCommitError>()`).

A `WorkflowProcessed` listener that fails is the same kind of failure: committed, then a
follow-up broke. If both happen, the `AfterCommitError` is returned and the listener's error
is reported (D8).

**Root versus savepoint.** Under `refresh_database`, a workflow's transaction is a savepoint
inside the test's never-committed transaction
(`laravel-rust-0.1.4/src/foundation/mod.rs`, `refresh_database` docs). So the commit,
rollback and after-commit tests in `tests/regressions.rs` use a fresh SQLite **file** with
no `refresh_database`, which makes the transaction a real root transaction.

Tests: `a_failing_step_rolls_the_transaction_back`,
`a_failing_nested_workflow_fails_its_parent`, `a_successful_workflow_commits` (savepoint),
plus `a_successful_root_run_really_commits`, `a_failing_root_run_really_rolls_back`,
`an_after_commit_failure_is_reported_as_committed` and
`an_after_commit_failure_wins_over_a_failing_processed_listener` (real root
transaction).

### D8. Lifecycle events

The events are `WorkflowProcessing{workflow, run_id, parent_run_id}`,
`WorkflowProcessed`, `WorkflowError{status, committed}`, and `ActionProcessing`,
`ActionProcessed`, `ActionSkipped`, `ActionCancelled`, `ActionError{status}`. Every action event carries
`action`, `workflow: Option<String>` and `run_id: Option<Uuid>`, which are `None` for a
standalone action.

- **All are `#[event(at_dispatch)]`** (ADR 0001): listeners run inside the transaction, as
  in PHP, and an `Error` event isn't lost to the rollback.
- **Nested workflows** emit `ActionSkipped`, `ActionCancelled` and `ActionError` under their
  own name, but no `ActionProcessing`/`ActionProcessed`. That matches Brain, which only
  finalizes `Action` instances.
- **Superseded by ADR 0002, D6 (Phase 2).** Action events now also carry a redacted
  `payload` snapshot, and both error events carry a `message` redacted by value. The
  paragraph below records the Phase 1 interim rule.
- **Error events carry no message text.** `ActionError` and `WorkflowError` publish the
  error's HTTP `status` (plus `committed` on `WorkflowError`), never its message. Messages
  can contain credentials from the payload, and database errors can contain bound values
  (`laravel-rust-database-0.1.4/src/db/diagnostics.rs`). Brain redacts these messages
  (`SensitiveTest.php`), but value-aware redaction is Phase 2's job, so until then the text
  stays out of events. The caller of `run` gets the original error, message included
  (`error_events_never_carry_the_error_message`). Phase 2 may add a redacted message
  field.
- **Every failure after a run starts goes through an error event**, including listener
  failures (review minor 2):
  - a `WorkflowProcessing` listener failure emits `WorkflowError { committed: false }`, and
    no steps run;
  - an `ActionProcessing` or `ActionProcessed` listener failure emits `ActionError` for that
    step, rolls back, and emits `WorkflowError { committed: false }`;
  - a `WorkflowProcessed` listener failure emits `WorkflowError { committed: true }` (D7).

  The original listener error is what the caller gets. A failing listener on an `Error`
  event itself is reported with `laravel::report`, and the caller still gets the original
  error (`a_failing_error_listener_keeps_the_original_error`).
- **`committed`** is `true` only when every step ran and the workflow's transaction
  committed, so the failure came from follow-up work. A listener can therefore tell "don't
  retry, the data is there" apart from "nothing was kept". Inside an enclosing transaction
  (a parent workflow, or the caller's own `db::transaction`), it means "released into that
  transaction", which can still roll back.
- **Not ported yet:** Brain's event `payload` and `meta` timestamps. Payloads in events
  need Phase 2's redaction first, so they're deferred. Timestamps come from `tracing`.

### D9. Run context, run ID and span

Each run gets a **UUID v7** `run_id`.

- **Scoped to the run's future.** The current run lives in a Tokio `task_local!` that is set
  only while the run's own future is polled (`CURRENT.scope(run, future)`).
  `cerebra::current_run()` reads it, and returns `None`, without panicking, outside any run
  or application.
- **Why not Laravel's context.** The first version used Laravel's context
  (`laravel::context::add`). But context clones share one mutable value map for the whole
  request (`laravel-rust-core-0.1.4/src/context/mod.rs`, "Clones share one context").
  Cleanup ran after an `.await`, so a dropped or timed-out run left its ID behind, and a
  second run started while the first was suspended got a false parent (review major 1).
- **What the task-local guarantees.** It is set during polls of the run's future only.
  Sibling futures never see it, a dropped run takes it with it, and nested runs nest
  naturally.
- **Log correlation** goes through the `tracing` span `cerebra.workflow{workflow, run_id}`
  that wraps the run's future. Laravel's log lines inherit span fields
  ([/rust/docs/logging](https://laravel.com/rust/docs/logging)). Cerebra no longer writes a
  `cerebra` key into Laravel's context.

Tests: `each_run_has_its_own_run_id_in_the_context` (v7, parent/child IDs, restore,
cleanup), `dropping_a_suspended_run_leaves_no_current_run`, `a_sibling_run_has_no_parent`,
`current_run_is_none_outside_the_application`. `steps_run_inside_a_workflow_span`
installs a capturing subscriber and asserts that the step runs inside `cerebra.workflow`
with the exact `workflow` and `run_id` fields.

That test now lives alone in `tests/tracing.rs` (Phase 2). In `workflow.rs` it failed about
1 run in 20 under plain `cargo test`, never under nextest. The reason: tracing caches
"does any subscriber listen?" per callsite, for the whole process. Another test thread
could reach the span's callsite before the test's thread-local subscriber existed.
`rebuild_interest_cache()` alone still failed 3 times in 60. A test binary of its own has
no other threads, and passed 60 of 60.

### D10. `Inject<T>` parameters, resolved with `laravel::resolve`

Parameters after the payload are resolved for every call through `cerebra::Resolve`, which
is implemented for `Inject<T>` using `laravel::resolve::<T>()`. That function "works
anywhere your application runs"
([/rust/docs/container](https://laravel.com/rust/docs/container)).

`Section<T>` is **not** supported. 0.1.4 has no public way to construct one (only the
hidden `__Dependency`), so the compile error says to call
`laravel::config().section::<T>()` inside the action instead (`tests/ui/action_section_parameter.rs`).
A missing service fails the step with Laravel's own "not registered" error
(`a_missing_service_fails_the_step`). This closes ADR 0001's unproven item 5
(`actions_receive_injected_services`).

### D11. Workflow names

`#[cerebra::workflow]` implements a hidden `Named` supertrait of `Workflow`. Its name is
the module path plus the struct name, or `name = ".."`. The macro also emits an inherent
`NAME` const, so `MyWorkflow::NAME` works without importing a trait. Implementing
`Workflow` without the attribute gives "`X` is missing `#[cerebra::workflow]`"
(`tests/ui/workflow_missing_attribute.rs`).

### D12. Registry and queries

`cerebra::registry::{actions, workflows, queries}()` return the entries sorted by path:

- `ActionInfo{name, path, payload, conditional, services}`;
- `WorkflowInfo{name, path, payload, steps}`, where `steps` gives each step's name, kind
  and `run_if` flag;
- `QueryInfo{name, path, arguments, output}`.

`#[cerebra::query]` leaves the function untouched and only registers it. A Rust query is a
plain function call, which replaces Brain's `Query::run(...)`.

### D13. Macro errors

These are rejected with an actionable message, and pinned by `trybuild`
(`crates/cerebra/tests/ui/`): a non-`async` action, a generic action or workflow, a missing
or by-value payload, unknown options, an unresolvable parameter type, a bad return type,
`Workflow` without the attribute, the attribute on a function, a `steps!` entry with another
payload type (`expected Step<Order>, found Step<Invoice>`), and options on a query. The
`.stderr` files depend on the compiler version pinned in `mise.toml`.

### D14. Coverage policy

The gate is **100% of lines**, with one exclusion: `cerebra-macros/src/lib.rs`, which only
holds the `#[proc_macro*]` entry points. Those run inside the compiler and can't be
measured; their expansion logic lives in the other modules and is unit-tested there. Two
behaviours of llvm-cov shaped the code:

- It counts the best single instantiation of a generic function, not the union of all of
  them. Branching therefore lives in non-generic helpers (`runner::validated`).
- Code inside `inventory::submit!` statics isn't counted reliably, which is one more reason
  for D2's explicit status.

## Findings for later phases

- **`laravel-rust` 0.1.4 doesn't compile with `features = ["database"]` alone.** That's the
  set the package docs prescribe; the build needs a driver feature as well. `cargo build -p
  cerebra` fails with non-exhaustive matches on `AnyConnection` in `laravel-rust-database`.
  Apps always enable a driver and tests use `database-sqlite`, so nothing breaks today. But
  `cargo publish` verification and docs.rs build the crate alone. **Phase 7** needs a
  workaround (for example a docs.rs feature list), or an upstream fix. This should probably
  be reported to Laravel; that's the maintainer's call. **Resolved in Phase 7:** Cerebra's
  `sqlite`/`postgres`/`mysql` features and `[package.metadata.docs.rs] features = ["sqlite"]`;
  a draft upstream issue is in `docs/upstream/laravel-rust-database-feature.md`.
- **Deferred to Phase 3 (queues):** Brain's queued actions, `#[OnQueue]`, `runIn`, the
  workflow queue fallback, and the retry/middleware tests.
- **Deferred to Phase 4 (durable):** `$chain`.
- **Deferred to Phase 2:** payloads in events, `#[sensitive]` and redaction.
- **Deferred to Phase 5:** log listeners, `CEREBRA_LOG_ENABLED`, and an HTTP renderer for
  `InvalidPayload` that shows the field errors the way Laravel renders `InvalidInput`.

## Review resolutions

The independent review (`.reference/codex/review-phase1.md`) raised three majors and four
minors. Each one reproduced, and the cited `laravel-rust` 0.1.4 source supports each claim,
so all seven are fixed:

| Finding | Resolution |
|---|---|
| Major 1: run context escapes its future | **Fixed.** Task-local scoped to the run's future; span for log correlation (D9) |
| Major 2: after-commit failure reported as a rollback | **Fixed.** `WorkflowProcessed` + `WorkflowError { committed: true }`; the typed `AfterCommitError` reaches the caller; real root-commit tests on a SQLite file (D7) |
| Major 3: error events expose raw error text | **Fixed.** Events carry `status` (and `committed`), never the message; the caller keeps the original error (D8) |
| Minor: relative `run_if` path | **Fixed.** Payload, parameter types and `run_if` all resolve in the declaration scope (D4) |
| Minor: listener failures bypass error events | **Fixed.** Every failure after start emits the matching error event (D8) |
| Minor: `current_run()` panics outside the app | **Fixed.** Task-local `try_with` returns `None` |
| Minor: span test accepts missing instrumentation | **Fixed.** A capturing subscriber asserts the span's name and fields |

**One deliberate difference from the review's repro.**
`committed_workflow_does_not_emit_a_rollback_event` asserts that a committed run with a
failed after-commit callback emits **no** `WorkflowError` at all. Cerebra emits
`WorkflowError { committed: true }` instead, for two reasons:

- The review's own minor 2 asks that workflow failures "include the commit state".
- `run` does return an error, and a lifecycle stream in which a failing run has no error
  event would hide that failure from log and alert listeners.

What the review cares about holds: `WorkflowProcessed` is emitted, no rollback event
(`committed: false`) is emitted, the row stays, and the typed error reaches the caller. Run
against the fixed code, the review's repro crate passes 6 of 7. The seventh fails only on
that assertion.

## Test inventory

There are 58 tests: 46 integration tests, 11 macro unit tests and 1 trybuild test (10 UI
cases), plus 3 compiled doctests. Ported from Brain:

| Brain | Cerebra |
|---|---|
| `WorkflowTest` (22) | 11 ported ("run actions synchronously" and "static run method" share one test). Not ported: 9 chain/queue/`#[OnQueue]` cases (Phases 3 and 4), 2 array/object payload cases (not applicable with typed payloads) |
| `ActionTest` | Ported: rules validation, `cancelWorkflow`, `__get`/`__set` (typed fields), `runIf` in and out of a workflow, `runIf` default, `Processed` events, static `run`. Not ported: queue/`runIn`/`#[OnQueue]`/middleware (Phase 3), docblock keys and `toArray` (replaced by the type system) |
| `QueryTest` | Both cases |
