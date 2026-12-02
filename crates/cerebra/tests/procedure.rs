//! Procedures, ported from PHP Brain's `tests/Feature/ProcedureTest.php`.
//!
//! Not ported here: chains (`$chain`) are Phase 4; queued actions and `#[OnQueue]` are
//! Phase 3; array/object payload normalisation doesn't exist with typed payloads.

#![allow(
    clippy::missing_errors_doc,
    clippy::missing_panics_doc,
    clippy::must_use_candidate,
    clippy::unused_async,
    reason = "fixtures stand in for user code; the lints under test are the expansion's"
)]

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};

use cerebra::events::{
    ActionCancelled, ActionError, ActionProcessed, ActionProcessing, ActionSkipped, ProcedureError, ProcedureProcessed,
    ProcedureProcessing,
};
use cerebra::prelude::*;
use cerebra::{Error, StepKind, current_run};
use laravel::container::Inject;
use laravel::event::{self, Event};
use laravel::testing::prelude::*;
use laravel::validation::{Validate, ValidationError};

// ------------------------------------------------------------------ fixtures

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, Validate, cerebra::Payload)]
pub struct Counter {
    pub value: i64,
    pub trail: String,
}

fn counter(value: i64) -> Counter {
    Counter {
        value,
        trail: String::new(),
    }
}

#[cerebra::action]
pub async fn increment(payload: &mut Counter) {
    payload.value += 1;
    payload.trail.push('i');
}

#[cerebra::action]
pub async fn append_a(payload: &mut Counter) {
    payload.trail.push('a');
}

#[cerebra::action]
pub async fn append_b(payload: &mut Counter) {
    payload.trail.push('b');
}

#[cerebra::action]
pub async fn cancel(payload: &mut Counter) -> Flow {
    payload.trail.push('c');
    Flow::Cancel
}

#[cerebra::action]
pub async fn fail(_payload: &mut Counter) -> laravel::Result<()> {
    Err(laravel::abort_with(500, "Action failed"))
}

#[cerebra::action]
pub async fn insert_user(payload: &mut Counter) -> laravel::Result<Flow> {
    let email = format!("user{}@example.com", payload.value);
    laravel::db::query!("INSERT INTO users (email) VALUES ({email})")
        .insert()
        .await?;
    Ok(Flow::Continue)
}

#[derive(Default)]
pub struct Tally(AtomicUsize);

#[cerebra::action]
pub async fn tally(payload: &mut Counter, tally: Inject<Tally>) {
    tally.0.fetch_add(1, Ordering::SeqCst);
    payload.trail.push('t');
}

pub struct Unregistered;

#[cerebra::action]
pub async fn needs_unregistered(_payload: &mut Counter, _service: Inject<Unregistered>) {}

fn never_called(_: &Counter) -> bool {
    panic!("run_if must not be evaluated once the procedure is cancelled")
}

#[cerebra::procedure]
pub struct Empty;

impl Procedure for Empty {
    type Payload = Counter;

    fn steps() -> Steps<Counter> {
        steps![]
    }
}

#[cerebra::procedure]
pub struct Increment;

impl Procedure for Increment {
    type Payload = Counter;

    fn steps() -> Steps<Counter> {
        steps![increment]
    }
}

#[cerebra::procedure]
pub struct Ordered;

impl Procedure for Ordered {
    type Payload = Counter;

    fn steps() -> Steps<Counter> {
        steps![append_a, append_b, append_a]
    }
}

#[cerebra::procedure]
pub struct Cancelling;

impl Procedure for Cancelling {
    type Payload = Counter;

    fn steps() -> Steps<Counter> {
        steps![cancel, increment]
    }
}

#[cerebra::procedure]
pub struct CancelBeforeRunIf;

impl Procedure for CancelBeforeRunIf {
    type Payload = Counter;

    fn steps() -> Steps<Counter> {
        steps![cancel, increment.run_if(never_called)]
    }
}

#[cerebra::procedure]
pub struct SubCancels;

impl Procedure for SubCancels {
    type Payload = Counter;

    fn steps() -> Steps<Counter> {
        steps![cancel]
    }
}

#[cerebra::procedure]
pub struct ParentOfCancelling;

impl Procedure for ParentOfCancelling {
    type Payload = Counter;

    fn steps() -> Steps<Counter> {
        steps![SubCancels, increment]
    }
}

#[cerebra::procedure]
pub struct Failing;

impl Procedure for Failing {
    type Payload = Counter;

    fn steps() -> Steps<Counter> {
        steps![insert_user, fail, increment]
    }
}

#[cerebra::procedure]
pub struct NestedFailing;

impl Procedure for NestedFailing {
    type Payload = Counter;

    fn steps() -> Steps<Counter> {
        steps![insert_user, self::Failing]
    }
}

#[cerebra::procedure]
pub struct Conditional;

impl Procedure for Conditional {
    type Payload = Counter;

    fn steps() -> Steps<Counter> {
        steps![increment.run_if(|counter| counter.value > 2), append_a]
    }
}

#[cerebra::procedure(name = "counter.tally")]
pub struct Tallying;

impl Procedure for Tallying {
    type Payload = Counter;

    fn steps() -> Steps<Counter> {
        steps![tally, tally]
    }
}

#[cerebra::procedure]
pub struct MissingService;

impl Procedure for MissingService {
    type Payload = Counter;

    fn steps() -> Steps<Counter> {
        steps![needs_unregistered]
    }
}

// A payload without data, like PHP Brain's `null` payload.

#[cerebra::action]
pub async fn noop(_payload: &mut ()) {}

#[cerebra::procedure]
pub struct Nothing;

impl Procedure for Nothing {
    type Payload = ();

    fn steps() -> Steps<()> {
        steps![noop]
    }
}

// A payload with rules.

#[derive(Debug, Clone, serde::Serialize, Validate, cerebra::Payload)]
pub struct Signup {
    #[validate(required, email)]
    pub email: String,
    pub created: bool,
}

#[cerebra::action]
pub async fn create(payload: &mut Signup) {
    payload.created = true;
}

#[cerebra::procedure]
pub struct Register;

impl Procedure for Register {
    type Payload = Signup;

    fn steps() -> Steps<Signup> {
        steps![create]
    }
}

// A payload whose validation can't run (not a rule violation).

#[derive(Debug)]
pub struct Unvalidatable;

impl cerebra::Payload for Unvalidatable {
    fn validate(&self) -> impl Future<Output = Result<(), ValidationError>> + Send {
        std::future::ready(Err(ValidationError::Failed(laravel::abort_with(
            503,
            "validator unavailable",
        ))))
    }
}

#[cerebra::action]
pub async fn unreachable_step(_payload: &mut Unvalidatable) {}

#[cerebra::procedure]
pub struct CannotValidate;

impl Procedure for CannotValidate {
    type Payload = Unvalidatable;

    fn steps() -> Steps<Unvalidatable> {
        steps![unreachable_step]
    }
}

// Run context: what each action sees.

#[derive(Debug, Default)]
pub struct Traced {
    pub seen: Vec<cerebra::CurrentRun>,
    pub spans: Vec<Option<&'static str>>,
}

impl cerebra::Payload for Traced {}

#[cerebra::action]
pub async fn record_run(payload: &mut Traced) -> laravel::Result<Flow> {
    payload.seen.push(current_run().expect("inside a run"));
    payload
        .spans
        .push(tracing::Span::current().metadata().map(tracing::Metadata::name));
    Ok(Flow::Continue)
}

#[cerebra::procedure]
pub struct InnerTraced;

impl Procedure for InnerTraced {
    type Payload = Traced;

    fn steps() -> Steps<Traced> {
        steps![record_run]
    }
}

#[cerebra::procedure]
pub struct OuterTraced;

impl Procedure for OuterTraced {
    type Payload = Traced;

    fn steps() -> Steps<Traced> {
        steps![record_run, InnerTraced, record_run]
    }
}

// ------------------------------------------------------------------ ProcedureTest.php

/// "procedure can be instantiated with payload": an empty procedure returns its payload.
#[laravel::test(app = common::create)]
async fn an_empty_procedure_returns_its_payload(_app: Application) -> laravel::Result<()> {
    assert!(Empty::steps().is_empty());
    assert_eq!(Empty::run(counter(7)).await?, counter(7));
    Ok(())
}

/// "procedure fires events when handled".
#[laravel::test(app = common::create)]
async fn a_procedure_fires_processing_and_processed(_app: Application) -> laravel::Result<()> {
    let events = event::fake();
    Increment::run(counter(0)).await?;
    events.assert_dispatched_times::<ProcedureProcessing>(1);
    events.assert_dispatched_times::<ProcedureProcessed>(1);
    events.assert_not_dispatched::<ProcedureError>();
    Ok(())
}

/// "procedure can run actions synchronously" and "should run synchronously using the static
/// run method".
#[laravel::test(app = common::create)]
async fn a_workflow_runs_its_actions(_app: Application) -> laravel::Result<()> {
    assert_eq!(Increment::run(counter(0)).await?.value, 1);
    Ok(())
}

/// "procedure can be cancelled during execution".
#[laravel::test(app = common::create)]
async fn a_cancelled_procedure_skips_the_remaining_steps(_app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let result = Cancelling::run(counter(0)).await?;
    assert_eq!(result.value, 0);
    assert_eq!(result.trail, "c");
    events.assert_dispatched_where::<ActionCancelled>(|event| event.action == increment::NAME);
    events.assert_dispatched_times::<ProcedureProcessed>(1);
    Ok(())
}

/// "procedure maintains action order".
#[laravel::test(app = common::create)]
async fn a_procedure_keeps_its_step_order(_app: Application) -> laravel::Result<()> {
    let names: Vec<_> = Ordered::steps().iter().map(Step::name).collect();
    assert_eq!(names, [append_a::NAME, append_b::NAME, append_a::NAME]);
    assert_eq!(Ordered::run(counter(0)).await?.trail, "aba");
    Ok(())
}

/// "procedure can handle null payload".
#[laravel::test(app = common::create)]
async fn a_procedure_can_run_without_a_payload(_app: Application) -> laravel::Result<()> {
    Nothing::run(()).await
}

/// "should be possible to cancelProcedure from the payload if the next _action_ is a procedure":
/// cancelling inside a nested procedure only stops the nested procedure.
#[laravel::test(app = common::create)]
async fn cancelling_a_nested_procedure_does_not_cancel_its_parent(_app: Application) -> laravel::Result<()> {
    let result = ParentOfCancelling::run(counter(0)).await?;
    assert_eq!(result.value, 1);
    assert_eq!(result.trail, "ci");
    Ok(())
}

/// "if we get an exception in a procedure we should rollback any change occurred in the
/// database".
#[laravel::test(app = common::create)]
async fn a_failing_step_rolls_the_transaction_back(_app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let error = Failing::run(counter(1)).await.expect_err("the procedure fails");
    assert!(error.to_string().contains("Action failed"), "{error}");
    assert_eq!(common::users().await?, 0);
    events.assert_dispatched_where::<ActionError>(|event| {
        event.action == fail::NAME && event.procedure.as_deref() == Some(Failing::NAME) && event.run_id.is_some()
    });
    events.assert_dispatched_where::<ProcedureError>(|event| event.procedure == Failing::NAME);
    events.assert_not_dispatched::<ProcedureProcessed>();
    events.assert_dispatched_times::<ActionProcessed>(1);
    Ok(())
}

/// A failing nested procedure rolls back the parent's writes too, and fails the parent.
#[laravel::test(app = common::create)]
async fn a_failing_nested_procedure_fails_its_parent(_app: Application) -> laravel::Result<()> {
    let events = event::fake();
    assert!(NestedFailing::run(counter(1)).await.is_err());
    assert_eq!(common::users().await?, 0);
    events.assert_dispatched_where::<ActionError>(|event| {
        event.action == Failing::NAME && event.procedure.as_deref() == Some(NestedFailing::NAME)
    });
    events.assert_dispatched_times::<ProcedureError>(2);
    Ok(())
}

/// Writes of a successful procedure are committed.
#[laravel::test(app = common::create)]
async fn a_successful_procedure_commits(_app: Application) -> laravel::Result<()> {
    #[cerebra::procedure]
    pub struct InsertOnly;

    impl Procedure for InsertOnly {
        type Payload = Counter;

        fn steps() -> Steps<Counter> {
            steps![insert_user]
        }
    }

    InsertOnly::run(counter(1)).await?;
    assert_eq!(common::users().await?, 1);
    Ok(())
}

/// "should return the original procedure class name": events name the procedure, by module
/// path or by `name = ".."`.
#[laravel::test(app = common::create)]
async fn events_name_the_procedure(_app: Application) -> laravel::Result<()> {
    assert_eq!(Increment::NAME, "procedure::Increment");
    assert_eq!(Tallying::NAME, "counter.tally");
    let events = event::fake();
    Increment::run(counter(0)).await?;
    events.assert_dispatched_where::<ProcedureProcessing>(|event| {
        event.procedure == "procedure::Increment" && event.parent_run_id.is_none()
    });
    events.assert_dispatched_where::<ActionProcessing>(|event| {
        event.action == "procedure::increment" && event.procedure.as_deref() == Some("procedure::Increment")
    });
    events.assert_dispatched_times::<ActionProcessed>(1);
    Ok(())
}

/// "does not instantiate the next action when the procedure was cancelled, even if it
/// declares runIf".
#[laravel::test(app = common::create)]
async fn a_cancelled_procedure_does_not_evaluate_the_next_run_if(_app: Application) -> laravel::Result<()> {
    let events = event::fake();
    CancelBeforeRunIf::run(counter(0)).await?;
    events.assert_dispatched_where::<ActionCancelled>(|event| event.action == increment::NAME);
    events.assert_not_dispatched::<ActionSkipped>();
    Ok(())
}

// ------------------------------------------------------------------ run_if, validation, context

/// ActionTest.php "should be possible to have a conditional run inside a procedure".
#[laravel::test(app = common::create)]
async fn run_if_skips_a_step(_app: Application) -> laravel::Result<()> {
    let events = event::fake();
    assert_eq!(Conditional::run(counter(1)).await?.trail, "a");
    events.assert_dispatched_where::<ActionSkipped>(|event| event.action == increment::NAME);
    assert_eq!(Conditional::run(counter(3)).await?.trail, "ia");
    Ok(())
}

#[laravel::test(app = common::create)]
async fn an_invalid_payload_is_rejected_before_the_first_step(_app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let error = Register::run(Signup {
        email: "not an email".into(),
        created: false,
    })
    .await
    .expect_err("the payload is invalid");
    let Some(Error::InvalidPayload { target, errors, .. }) = error.downcast_ref::<Error>() else {
        panic!("expected InvalidPayload, got {error}");
    };
    assert_eq!(*target, Register::NAME);
    assert!(errors.errors().contains_key("email"), "{errors:?}");
    assert_eq!(error.status().as_u16(), 422);
    assert!(format!("{:?}", error.downcast_ref::<Error>()).contains("InvalidPayload"));
    events.assert_nothing_dispatched();

    let valid = Register::run(Signup {
        email: "taylor@laravel.com".into(),
        created: false,
    })
    .await?;
    assert!(valid.created);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_validation_that_cannot_run_is_not_an_invalid_payload(_app: Application) {
    let error = CannotValidate::run(Unvalidatable).await.expect_err("validation fails");
    assert!(error.downcast_ref::<Error>().is_none());
    assert!(error.to_string().contains("validator unavailable"), "{error}");
}

#[laravel::test(app = common::create)]
async fn each_run_has_its_own_run_id_in_the_context(_app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let traced = OuterTraced::run(Traced::default()).await?;
    let [outer, inner, outer_again] = &traced.seen[..] else {
        panic!("expected three steps, got {:?}", traced.seen);
    };
    assert_eq!(outer.procedure, OuterTraced::NAME);
    assert_eq!(inner.procedure, InnerTraced::NAME);
    assert_eq!(outer, outer_again, "the outer run is restored after the nested one");
    assert_ne!(outer.run_id, inner.run_id);
    assert_eq!(outer.run_id.get_version_num(), 7);
    events.assert_dispatched_where::<ProcedureProcessing>(|event| {
        event.procedure == InnerTraced::NAME && event.parent_run_id == Some(outer.run_id)
    });
    assert!(current_run().is_none(), "the context is cleared after the run");
    Ok(())
}

// ------------------------------------------------------------------ services

fn with_tally() -> Application {
    common::configure()
        .with_services(|app| {
            app.instance(Tally::default());
        })
        .create()
}

#[laravel::test(app = with_tally)]
async fn actions_receive_injected_services(app: Application) -> laravel::Result<()> {
    assert_eq!(Tallying::run(counter(0)).await?.trail, "tt");
    assert_eq!(app.resolve::<Tally>().await.0.load(Ordering::SeqCst), 2);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_missing_service_fails_the_step(_app: Application) {
    let error = MissingService::run(counter(0))
        .await
        .expect_err("the service isn't registered");
    assert!(error.to_string().contains("Unregistered"), "{error}");
}

// ------------------------------------------------------------------ error event listeners

fn with_failing_error_listeners() -> Application {
    common::configure()
        .with_events(|events, _| {
            events.listen(async |_: Event<ProcedureError>| -> laravel::Result<()> {
                Err(laravel::abort_with(500, "procedure listener down"))
            });
            events.listen(async |_: Event<ActionError>| -> laravel::Result<()> {
                Err(laravel::abort_with(500, "action listener down"))
            });
        })
        .create()
}

/// A failing `Error` listener is reported; the step's own error is what the caller gets.
#[laravel::test(app = with_failing_error_listeners)]
async fn a_failing_error_listener_keeps_the_original_error(_app: Application) {
    let error = Failing::run(counter(1)).await.expect_err("the procedure fails");
    assert!(error.to_string().contains("Action failed"), "{error}");
}

// ------------------------------------------------------------------ steps and registry

fn duplicate<T: Clone>(value: &T) -> T {
    value.clone()
}

#[laravel::test]
fn steps_describe_themselves() {
    let step = increment::step();
    assert_eq!(step.name(), "procedure::increment");
    assert_eq!(step.kind(), StepKind::Action);
    assert!(!step.is_conditional());
    let copy = duplicate(&step);
    assert_eq!(
        format!("{:?}", copy.run_if(|_| true)),
        "Step { name: \"procedure::increment\", kind: Action, conditional: true, .. }"
    );
    assert_eq!(Increment::step().kind(), StepKind::Procedure);
}

#[laravel::test]
fn procedures_are_registered() {
    let procedures = cerebra::registry::procedures();
    let conditional = procedures
        .iter()
        .find(|info| info.path == Conditional::NAME)
        .expect("Conditional is registered");
    assert_eq!(conditional.name, "Conditional");
    assert_eq!((conditional.payload)(), "procedure::Counter");
    let steps = (conditional.steps)();
    assert_eq!(steps.len(), 2);
    assert_eq!(steps[0].name, increment::NAME);
    assert!(steps[0].conditional);
    assert_eq!(steps[1].kind, StepKind::Action);

    let parent = procedures
        .iter()
        .find(|info| info.path == ParentOfCancelling::NAME)
        .unwrap();
    assert_eq!((parent.steps)()[0].kind, StepKind::Procedure);
    assert!(
        procedures.windows(2).all(|pair| pair[0].path <= pair[1].path),
        "sorted by path"
    );
    assert!(procedures.iter().any(|info| info.path == "counter.tally"));

    let tally = cerebra::registry::actions()
        .into_iter()
        .find(|info| info.path == tally::NAME)
        .expect("tally is registered");
    assert_eq!(tally.services, ["Inject < Tally >"]);
    assert!(!tally.conditional);
}
