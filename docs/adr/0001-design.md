# ADR 0001: Cerebra design, checked against Laravel Rust 0.1.4

> **Renamed since:** Cerebra's *workflows* are now *procedures* ([ADR 0011](0011-rename-procedure.md)).
> This ADR keeps the old names as history: read `Workflow` as `Procedure`, `#[cerebra::workflow]`
> as `#[cerebra::procedure]`, and a durable workflow's `<Name>Durable` adapter as `<Name>Workflow`.

- **Status:** Proposed (Phase 0 output, waiting for maintainer approval)
- **Date:** 2026-12-01
- **Laravel Rust version:** `laravel-rust = "=0.1.4"` (published 2026-12-01; 0.1.0 came out
  2026-11-29, so expect frequent releases)
- **Toolchain:** Rust 1.99.1 (from `mise.toml`)

## Context

`PLAN.md` §5 Phase 0 lists five questions to answer with compiled evidence before
committing to §3 (Target API) and §4 (Crate layout). This ADR records the answers, the
smallest code that proved each one, and the plan changes that follow.

### Method

The `laravel` installer isn't available in the jail, so the spike app was built by hand
from [/rust/docs/installation](https://laravel.com/rust/docs/installation) and
[/rust/docs/structure](https://laravel.com/rust/docs/structure). It has `Cargo.toml`
(lib name `app`), `build.rs`, `src/{main,lib,app,testing}.rs`, `src/console/`,
`database/migrations/`, and `tests/`. It lives in the git-ignored `spike/` directory as a
three-crate workspace:

| Crate | Role |
|---|---|
| `spike` (lib `app`) | The application, plus "user code": actions, workflows and probes |
| `spike-pkg` | Path-dependency package: provider, `Section`, `#[command]`, `#[derive(Event)]` + `#[listener]`, `#[job]`, durable `#[workflow]`, plus a Cerebra-shaped runtime (own registry, `Flow`, sync runner, generic durable driver) |
| `spike-pkg-macros` | Proc macros that act like `#[cerebra::action]` and `#[cerebra::workflow]` |

Evidence comes from four places:

1. `cargo test -p spike`: **22 passing tests**, each named after the question it answers.
2. `cargo build --features probe-…`: two negative probes that must fail to compile.
3. `cargo run -p spike -- spike:show` and `-- list` on the real binary.
4. **An independent audit by Codex**: `.reference/codex/FINDINGS.md`, with probe code in
   `.reference/codex/probe` (git-ignored, not committed). It answered the same five
   questions from the 0.1.4 source, with compiled probes and its own passing tests. This ADR
   cites it as "Codex §n" and doesn't repeat its line-by-line source audit. The two
   investigations agree on all five answers. The one difference (how `&mut P` actions
   behave under durable replay) is resolved in Q5 by a test that crosses an advance
   boundary.

The Laravel sources quoted below are from the published crates (`laravel-rust-*-0.1.4` in
`~/.cargo/registry/src`). No PostgreSQL was reachable, so database tests use in-memory
SQLite, which the framework supports for `refresh_database`: "An in-memory SQLite database
starts empty, so each test migrates its own." (`foundation/mod.rs`, doc comment on
`refresh_database`).

## Answers

### Q1. Can third-party attribute macros join Laravel's discovery, or does Cerebra need `inventory`/`linkme`?

**Answer: both, for different things.** Cerebra's macros can *emit Laravel attributes*
(`#[::laravel::queue::job]`, `#[::laravel::workflow::workflow]`, and the same works for
`#[listener]` and `#[command]`), and what they generate is discovered like hand-written
code. Cerebra **can't add its own kinds** (action, workflow, query) to Laravel's registry,
so `cerebra:show` and `cerebra:run` need Cerebra's own **`inventory`** registry. That's the
mechanism Laravel itself uses, so it isn't an extra risk.

How Laravel discovery works in 0.1.4 (source):

- Every attribute macro expands to `::laravel::__inventory::submit! { …::__Registration … }`.
  `__inventory` is a re-export of the `inventory` crate.
- Crate-scoped kinds (commands, listeners, services, sections, schedule) record
  `crate_name: ::core::env!("CARGO_CRATE_NAME")`. `discover(crate_name)` filters
  `inventory::iter::<__Registration>` by that name (`container/registrar.rs:675`,
  `console/mod.rs:380`, `config/section.rs:134`). `env!` expands in the crate where the
  attribute is *used*, so items a Cerebra macro generates inside the user's `app` crate
  belong to `app`, which is discovered automatically.
- Jobs and workflows register **globally**, keyed by `NAME` with no crate filter
  (`queue-macros/src/job.rs:235`, `workflow.rs:141`). Duplicate names stop the app from
  booting.
- Each kind has its own `#[doc(hidden)] __Registration` type with a fixed shape, so there is
  no extension point for new kinds.

Spike evidence:

| Test | Shows |
|---|---|
| `q1_package_command_and_section_are_discovered` | Package `#[command("spike:show")]` runs and reads package `Section` defaults through `config.discover` / `app.discover` |
| `q1_package_section_reads_env` | `SPIKE_ROOT` env overrides the section |
| `q1_package_listener_is_discovered` | Package `#[listener]` is called through `app.discover` |
| `q1_app_crate_command_is_discovered` | App-crate `#[command]` is auto-discovered next to the provider |
| `q1_own_registry_sees_items_macro_generated_in_the_app_crate` | A **package** command iterates an `inventory` registry filled by macros expanded in the **app** crate, through a re-export (`::spike_pkg::__private::inventory::submit!`). The app doesn't depend on `inventory` itself |

The real binary shows the same thing:

```
$ cargo run -p spike -- spike:show
root=src/cerebra
action app::actions::register::create_user payload=RegisterUser queued=false
action app::actions::register::send_welcome payload=RegisterUser queued=true
workflow app::workflows::register_user::RegisterUserWorkflow payload=RegisterUser
…
```

Minimal code:

```rust
// package: own registry, re-exported so user crates need no `inventory` dependency
pub struct ActionInfo { pub name: &'static str, pub module: &'static str, pub payload: &'static str, pub queued: bool }
inventory::collect!(ActionInfo);
#[doc(hidden)] pub mod __private { pub use inventory; }

// emitted by #[action] in the user's crate
::spike_pkg::__private::inventory::submit! {
    ::spike_pkg::ActionInfo { name: "create_user", module: ::core::module_path!(),
                              payload: ::core::stringify!(RegisterUser), queued: false }
}
```

Agrees with Codex §1, which also proves a separate proc-macro crate emitting `#[command]`,
`#[listener]` and `#[derive(Section)]` that the consuming crate discovers. Codex notes that the
hidden `__Registration` types are public for macro expansion, so direct submission is
*possible* but is a compatibility risk. Cerebra won't do it.

**Constraint:** Laravel's macros expand to absolute `::laravel::…` paths. Any crate that uses
a Cerebra macro must therefore have `laravel-rust` as a direct dependency under its default
lib name `laravel`. Every Laravel Rust app already does.

### Q2. Is there a `make:*` generator API?

**Answer: no.** The only generator in 0.1.4 is `make:migration`. It's a private
`#[derive(clap::Parser)] struct Make` with its stub as an inline `format!` string
(`laravel-rust-0.1.4/src/db/commands.rs:33`). There's no public stub or generator trait, and
the docs don't mention one (searched every `/rust/docs/*.md` page and the bundled `docs/`).
`spike -- list` shows `make:migration` as the only `make:` command.

Agrees with Codex §2.

**Consequence:** Cerebra writes its own generators as `#[command("make:action")]` etc. They
use `include_str!("../stubs/…")` templates, write under `laravel::config().app.base_path`
(as `make:migration` does), and use `laravel::str::Str` for casing (`.snake()`). Inserting
`mod` lines is also Cerebra's job, which the plan already says.

### Q3. Does standalone `#[derive(Validate)]` work outside HTTP?

**Answer: yes**, as [/rust/docs/validation#validating-outside-a-request](https://laravel.com/rust/docs/validation#validating-outside-a-request)
says. It works with and without a booted application, and alongside
`Serialize`/`Deserialize`.

| Test | Shows |
|---|---|
| `q3_validate_works_outside_http` | `payload.validate().await` returns `ValidationError::Invalid` with `email` and `password` errors inside a test app |
| `q3_validate_works_without_an_application` | The same works with no `Application` argument |
| `q3_newtype_secret_is_redacted_in_debug` | A redacting newtype doesn't leak through the payload's `Debug` |

Agrees with Codex §3, which adds that the return type is `Result<(), ValidationError>` with
`Invalid(InvalidInput)` and `Failed(laravel::Error)`. Database rules need their services, and
request-only rules (`current_password`) can return `Failed` outside HTTP. Cerebra maps
`Invalid` to `cerebra::Error::InvalidPayload` and propagates `Failed` unchanged, so
operational faults stay distinguishable from rule violations.

**Restriction found** (not covered by Codex): a validated field must implement the hidden trait
`laravel::validation::__private::Project`. Plain newtypes fail with
"`Secret` can't be a field of a validated struct". `#[derive(laravel::Newtype)]` fixes that
for a concrete type, but `Newtype` rejects generics with
"`Newtype` doesn't support generic types". So §3's
`#[validate(required)] password: Sensitive<String>` can't compile as written.

**Consequence (§3 change):** v1 ships `Sensitive<T>` for redaction, but `#[validate]` rules
go on the *plain* field types. Two options for Phase 2 to choose between:

- (a) A concrete `SensitiveString` that derives `Newtype` and can be validated.
- (b) Validate before wrapping: the payload field is `String`, and the `#[sensitive]`
  attribute on the payload derive handles redaction.

Implementing the `__private` trait is ruled out.

### Q4. Can a macro-generated wrapper act as a job?

**Answer: yes, as a concrete (non-generic) struct.** `#[derive(Queueable)]` rejects generics
("a `Queueable` struct can't be generic: the worker restores it by its type",
`queue-macros/src/queueable.rs:74`). `#[job]` rejects generic impls ("`job` requires an
inherent impl without generic parameters", `macro-support/src/lib.rs:190`). A concrete
wrapper whose field is the payload works: the payload goes through `SerdeField` (any
`Serialize + DeserializeOwned`).

What `#[action(queued, queue = "mail")]` generated in the spike:

```rust
#[derive(::laravel::queue::Queueable)]
pub struct SendWelcomeJob { pub payload: RegisterUser }

#[::laravel::queue::job(queue = "mail")]
impl SendWelcomeJob {
    // Extra parameters are copied from the action's signature. Laravel's #[job]
    // then resolves Inject<T> / Section<T> as usual.
    async fn handle(self, config: Section<SpikeConfig>) -> ::laravel::Result<()> {
        let mut __payload = self.payload;
        send_welcome(&__payload, config).await?;
        Ok(())
    }
}
// plus a companion module: `send_welcome::dispatch(payload)`
```

| Test | Shows |
|---|---|
| `q4_generated_job_name_is_the_module_path` | Default job `NAME` is `app::actions::register::SendWelcomeJob` (module path of the generated struct) |
| `q4_generated_job_is_pushed_with_queue_and_payload` | `queue::fake()` sees it on queue `mail`, and the payload survives the fake's serialization round trip |
| `q4_generated_job_runs_with_injected_section` | `app.job(..)` runs it, with `Section<T>` injected |
| `q4_package_job_is_pushed` | A package's hand-written `#[job(queue = "spike")]` works from an app |
| `q4_sync_run_in_transaction_pushes_queued_action_after_commit` | Sync workflow inside `db::transaction` that dispatches the queued action: the row is written and the job is pushed (on commit) |
| `q4_cancel_stops_before_the_queued_step` | `Flow::Cancel` stops the run and nothing is pushed |
| `q4_rollback_discards_rows_and_queued_jobs` | An error rolls back the row **and** drops the queued job |

Agrees with Codex §4, which also pins the wire format. The envelope is `{job: NAME, data}`
as plain `serde_json`, and there is **no queue encryption**. So `Sensitive<T>` needs its own
encrypted wire representation (Phase 2), separate from its redacting `Debug`/`Display`.
Codex didn't verify transactional dispatch or rollback against a real database. The three
SQLite tests above cover that.

Notes for Phase 3:

- `#[job(name = …)]` only accepts a string literal (`syntax::string`), so a proc macro
  can't build it from `module_path!()`. The default name (generated struct's module path)
  is fine. A `name = "…"` option on `#[cerebra::action]` should pass through for stability.
- A queued action receives its own copy of the payload. Its mutations don't flow back, so a
  queued action should take `&P`, not `&mut P`. The macro can enforce that.

### Q5. Can a macro generate a durable workflow that is generic over the payload?

**Answer: no if the `#[workflow]` type itself is generic; yes with a generated concrete
wrapper calling a generic driver.** Probe `probe-generic-workflow`
(`#[workflow] impl<P> Wrap<P>`) fails with "`workflow` requires an inherent impl without
generic parameters". `Queueable` on `struct Payloaded<P>` fails the same way. Generic
*runtime code* is fine, though. `Run::step` only needs the work to be `Send + 'r`, not
`'static` (`workflow/run.rs:556`), so one generic `drive::<W: Workflow>(run, payload)`
serves every workflow.

What `#[cerebra_workflow(payload = RegisterUser, name = "spike.register_user")]` generated:

```rust
#[derive(::laravel::queue::Queueable)]
pub struct RegisterUserWorkflowDurable { pub payload: RegisterUser }

#[::laravel::workflow::workflow(name = "spike.register_user")]
impl RegisterUserWorkflowDurable {
    async fn handle(self, run: &::laravel::workflow::Run) -> ::laravel::Result<RegisterUser> {
        ::spike_pkg::drive::<RegisterUserWorkflow>(run, self.payload).await
    }
}
impl RegisterUserWorkflow {
    pub async fn run(payload: RegisterUser) -> laravel::Result<RegisterUser> { run_sync::<Self>(payload).await }
    pub fn start(payload: RegisterUser) -> PendingStart<RegisterUserWorkflowDurable> { … }
}
```

The generic driver: one `run.step` per action. The **step output is the payload snapshot**
after the action, plus the cancel flag:

```rust
pub async fn drive<W: Workflow>(run: &Run, mut payload: W::Payload) -> laravel::Result<W::Payload> {
    let mut seen = HashMap::<&str, usize>::new();
    for step in W::steps() {
        let n = seen.entry(step.name).and_modify(|n| *n += 1).or_insert(1);
        let name = if *n == 1 { step.name.to_owned() } else { format!("{}#{n}", step.name) };
        let before = payload.clone();
        let (after, cancel) = run.step(name, async move {
            let mut p = before;
            let flow = (step.call)(&mut p).await?;
            Ok((p, flow == Flow::Cancel))
        }).await?;
        payload = after;
        if cancel { break; }
    }
    Ok(payload)
}
```

| Test | Shows |
|---|---|
| `q5_package_plain_workflow_runs` | A package's hand-written `#[workflow]` runs in an app (memory store, sync queue) |
| `q5_generated_durable_workflow_runs_each_action_as_a_step` | Generated wrapper completes with the expected payload, and steps `mark`, `charge_card`, `mark#2` ran |
| `q5_generated_durable_workflow_honours_cancel` | `Flow::Cancel` completes the run early, and `mark#2` didn't run |
| `q5_steps_can_be_stubbed_by_action_name` | `with_step("mark", …)` stubs an action by its step name |
| `q5_generated_durable_workflow_can_be_started_and_faked` | `RegisterUserWorkflow::start(p)` is seen by `workflow::fake()` |
| `q5_generated_durable_workflow_has_the_given_name` | `NAME == "spike.register_user"` |

| `q5_mut_payload_actions_survive_replay_across_advances` | **Replay across advances:** `replay_mark` → `flaky` (fails once, so the run suspends on backoff) → `replay_mark#2`. After `app.travel(11s)` + `run.advance()`, the run completes with both mutations, `replay_mark` ran exactly once (it was replayed from its record, not re-executed), and `flaky` took 2 tries |

**Reconciliation with Codex §5.** Codex shows that a completed step isn't polled on replay,
so "a mutation of an outer `&mut P` inside a completed step would be skipped on replay". It
recommends that steps return the new payload or a delta. That's right, and it's exactly
what the driver above does: the **step's recorded output is the payload snapshot**. The
`&mut P` is local to the step future, and the driver reassigns the outer payload from the
step's result, both on first run and on replay. The last test proves this across a real
suspend/advance. So the requirement applies to the *step* that Cerebra generates, not to
the *action* the user writes, and §3's `async fn create_user(payload: &mut P)` signature
stays. The rules this imposes on the runtime:

- Anything with side effects that the driver itself does must happen **inside** the step
  future, or it repeats on every advance. That covers `Action*` lifecycle events and
  `tracing` "processed" logs. `Workflow*` start events need a step of their own, or must be
  emitted only on first advance.
- `run_if` predicates must be pure functions of the payload, which on replay is rebuilt
  from recorded snapshots. Anything else must be evaluated inside a step.
- Step outputs are part of the stored format. Changing a payload type with runs in flight
  follows the `#[serde(default)]`/`#[serde(alias)]` rules
  ([/rust/docs/workflows#changing-a-workflow-with-runs-in-flight](https://laravel.com/rust/docs/workflows#changing-a-workflow-with-runs-in-flight)).

**Bug found and fixed in the spike:** the first version used the bare action name as the step
name, and the run failed with "the step `mark` runs twice: give each step its own name".
Laravel enforces unique step names
([/rust/docs/workflows#rules-for-handle](https://laravel.com/rust/docs/workflows#rules-for-handle)),
but Brain lets a workflow repeat an action. Deterministic `#n` suffixes fix it.

### Still unverified, by both investigations

- Real external queue workers (`queue:work`) and a real `database`/`redis` connection. Only
  `sync` and fakes were exercised.
- PostgreSQL. Database tests ran on in-memory SQLite.
- Encrypted `Sensitive<T>` wire format (Phase 2 design work; nothing to verify yet).
- Resolving `Inject<T>` parameters in **sync** steps through `laravel::resolve` (finding 5
  below).
- Crash recovery between a step's side effect and its journal write. The docs say steps may
  re-run, so actions with external effects should use `workflow::current_step().key()` as an
  idempotency key (Codex §5).

## Other findings that change the plan

1. **Events dispatched inside `db::transaction` are deferred until commit** and dropped on
   rollback ([/rust/docs/events#database-transactions](https://laravel.com/rust/docs/events#database-transactions)).
   Brain fires `Processing/Processed/Skipped/Cancelled/Error` with `event()` inside
   `DB::beginTransaction()` (`.reference/brain/src/Workflow.php:208-247`), and PHP runs those
   listeners immediately. Under the Rust default, the `Error` event of a failing run would be
   **discarded by the rollback**. Decision: Cerebra lifecycle events derive
   `#[event(at_dispatch)]`. The spike's `ActionProcessed` compiles and dispatches with it.
2. **Durable payloads are stored.** The workflow store keeps the run input and every step
   output (`workflow_runs.input`, `workflow_steps.output`), and Cerebra's step output *is* the
   payload. Two consequences:
   - `Sensitive<T>` must serialize **encrypted** (not just "only through the queue
     serializer"), because the same serde path feeds the workflow store.
   - `#[cerebra::workflow(durable)]` should default to `.purge_when_finished()`
     ([/rust/docs/workflows#deleting-a-runs-data](https://laravel.com/rust/docs/workflows#deleting-a-runs-data)).
   Durable payloads also need `Clone`.
3. **Durable step names must be unique**, so the driver uses `action`, `action#2`, …
   (Q5 above). This also gives `cerebra:show` and tests stable names.
4. **Companion modules work.** A function and a module can share a name (value vs type
   namespace), so `#[action]` can emit `mod create_user { pub fn step(); pub fn dispatch(); }`
   next to `fn create_user`. The spike uses `create_user::step()` and
   `send_welcome::dispatch(p)`, which supports §3's `create_user::run(&mut payload)`.
5. **Sync steps with `Inject<T>` parameters.** Queued wrappers get DI from Laravel's `#[job]`
   (proven). Sync steps aren't proven yet: the plan is to resolve extra parameters with
   `laravel::resolve::<T>()`, which "works anywhere your application runs"
   ([/rust/docs/container#anywhere-else](https://laravel.com/rust/docs/container)). This is
   a Phase 1 task, and it gets its own test.
6. **Tests don't need PostgreSQL.** `for_testing()` + `DB_CONNECTION=sqlite` +
   `DATABASE_URL=sqlite::memory:` + `refresh_database()` gives each test its own migrated
   database, and `db::transaction`, after-commit queueing and rollback all behave as on
   Postgres for what we test. Workflows use the `memory` store and queues the `sync`
   connection by default in tests
   ([/rust/docs/workflows#testing](https://laravel.com/rust/docs/workflows#testing),
   [/rust/docs/queues#testing](https://laravel.com/rust/docs/queues#testing)). CI runs
   without a database service. A Postgres job can be added later as a compatibility check.
7. **Name collisions to avoid in `cerebra::prelude`.** `laravel::prelude` exports `Query`
   (the HTTP extractor), and Laravel has `#[laravel::query]`, `laravel::workflow::Workflow`
   and `laravel::workflow::workflow`. Cerebra's attributes are always path-qualified, and
   `cerebra::prelude` must not export a bare `Query`. `Workflow` is only exported from
   `cerebra::prelude`, so it doesn't clash with `laravel::prelude`.
8. **`stringify!(PayloadType)` gives the type as written** (`RegisterUser`), not its full
   path. `cerebra:show` should use `std::any::type_name::<P>()` through a fn pointer in the
   registry entry.

## Decision

Keep the plan's model and §7 defaults (actions are functions, keep the `Workflow` name
path-qualified, concrete payloads only in v1, no eject). Adopt these changes:

### Changes to §3 (Target API)

- Payloads: `#[derive(Debug, Clone, Serialize, Deserialize, Validate, cerebra::Payload)]`.
  `Clone` is required by the durable runner. `#[validate]` rules go on plain field types,
  not on `Sensitive<T>` (Q3).
- `#[cerebra::workflow]` generates a hidden concrete `<Name>Durable` struct that derives
  `Queueable` and has a `#[::laravel::workflow::workflow]` impl. `RegisterUserWorkflow::start(p)`
  is the durable entry point. `::run(p)` stays the sync entry point and runs in
  `db::transaction`. `name = "…"` is passed through to `#[workflow(name)]` and should be set
  before production, because in-flight runs are resolved by name.
- Queued actions take `&P` (their copy of the payload is independent) and generate
  `<Name>Job` plus `<name>::dispatch(payload)`. `name = "…"` is passed through to `#[job]`.
- Each action gets a companion module `<name>::{run, step, dispatch}`.
- `steps![…]` builds a `Vec<Step<P>>` of type-erased fn pointers. Durable step names are the
  action names, with `#n` for repeats.
- Lifecycle events are `#[event(at_dispatch)]`.
- Actions keep `&mut P` (sync) or `&P` (queued). In durable mode, each generated step
  returns the payload snapshot, and `Action*` events and logs are emitted inside the step
  future, so replay never repeats them (Q5 reconciliation).
- `run_if` predicates are pure `fn(&P) -> bool`.
- Validation: `Invalid` maps to `cerebra::Error::InvalidPayload`, and `Failed` is propagated
  unchanged.

### Changes to §4 (Crate layout)

- The install snippet's `with_providers` closure must return `()`, so it needs a block:
  `.with_providers(|providers| { providers.add(cerebra::CerebraServiceProvider); })`
  (Codex §"Probe verification". `crates/cerebra/tests/package.rs` uses that form).

- `registry.rs` uses **`inventory`**, not `linkme`, for parity with Laravel. It's re-exported
  as `cerebra::__private::inventory` so user crates don't need the dependency.
- Add `durable.rs` for the generic `drive::<W>()` driver, separate from the sync runner in
  `workflow.rs`.
- `[dev-dependencies]` enables `laravel-rust/database-sqlite` for tests.

### Pinning

`laravel-rust = "=0.1.4"` in `[workspace.dependencies]`. Bump on purpose and re-run the
suite. The spike also depends on these `#[doc(hidden)]` behaviours, which can change in any
release: generic rejection messages, `__Registration` shapes, and the hidden `Project` trait
behind `Validate` fields. Cerebra must not call `__`-prefixed APIs. It only emits public
attributes and derives.

## Consequences

- No blocker for Phase 1. Every mechanism Cerebra needs compiled and passed tests against
  0.1.4.
- Risk: the framework moves fast (five releases in three days). The exact pin, the boot test
  in `crates/cerebra/tests/package.rs`, and CI are the guardrails.
- The spike isn't committed (`spike/` is git-ignored, as asked). The code above is the part
  that matters. It can be promoted to `examples/demo-app` in a later phase.
