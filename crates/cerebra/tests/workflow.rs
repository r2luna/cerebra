//! Workflows, ported from PHP Brain's `tests/Feature/WorkflowTest.php`.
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
    ActionCancelled, ActionError, ActionProcessed, ActionProcessing, ActionSkipped, WorkflowError, WorkflowProcessed,
    WorkflowProcessing,
};
use cerebra::prelude::*;
use cerebra::{Error, StepKind, current_run};
use laravel::container::Inject;
use laravel::event::{self, Event};
use laravel::testing::prelude::*;
use laravel::validation::{Validate, ValidationError};

// ------------------------------------------------------------------ fixtures

#[derive(Debug, Clone, Default, PartialEq, Validate, cerebra::Payload)]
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
    panic!("run_if must not be evaluated once the workflow is cancelled")
}

#[cerebra::workflow]
pub struct Empty;

impl Workflow for Empty {
    type Payload = Counter;

    fn steps() -> Steps<Counter> {
        steps![]
    }
}

#[cerebra::workflow]
pub struct Increment;

impl Workflow for Increment {
    type Payload = Counter;

    fn steps() -> Steps<Counter> {
        steps![increment]
    }
}

#[cerebra::workflow]
pub struct Ordered;

impl Workflow for Ordered {
    type Payload = Counter;

    fn steps() -> Steps<Counter> {
        steps![append_a, append_b, append_a]
    }
}

#[cerebra::workflow]
pub struct Cancelling;

impl Workflow for Cancelling {
    type Payload = Counter;

    fn steps() -> Steps<Counter> {
        steps![cancel, increment]
    }
}

#[cerebra::workflow]
pub struct CancelBeforeRunIf;

impl Workflow for CancelBeforeRunIf {
    type Payload = Counter;

    fn steps() -> Steps<Counter> {
        steps![cancel, increment.run_if(never_called)]
    }
}

#[cerebra::workflow]
pub struct SubCancels;

impl Workflow for SubCancels {
    type Payload = Counter;

    fn steps() -> Steps<Counter> {
        steps![cancel]
    }
}

#[cerebra::workflow]
pub struct ParentOfCancelling;

impl Workflow for ParentOfCancelling {
    type Payload = Counter;

    fn steps() -> Steps<Counter> {
        steps![SubCancels, increment]
    }
}

#[cerebra::workflow]
pub struct Failing;

impl Workflow for Failing {
    type Payload = Counter;

    fn steps() -> Steps<Counter> {
        steps![insert_user, fail, increment]
    }
}

#[cerebra::workflow]
pub struct NestedFailing;

impl Workflow for NestedFailing {
    type Payload = Counter;

    fn steps() -> Steps<Counter> {
        steps![insert_user, self::Failing]
    }
}

#[cerebra::workflow]
pub struct Conditional;

impl Workflow for Conditional {
    type Payload = Counter;

    fn steps() -> Steps<Counter> {
        steps![increment.run_if(|counter| counter.value > 2), append_a]
    }
}

#[cerebra::workflow(name = "counter.tally")]
pub struct Tallying;

impl Workflow for Tallying {
    type Payload = Counter;

    fn steps() -> Steps<Counter> {
        steps![tally, tally]
    }
}

#[cerebra::workflow]
pub struct MissingService;

impl Workflow for MissingService {
    type Payload = Counter;

    fn steps() -> Steps<Counter> {
        steps![needs_unregistered]
    }
}

// A payload without data, like PHP Brain's `null` payload.

#[cerebra::action]
pub async fn noop(_payload: &mut ()) {}

#[cerebra::workflow]
pub struct Nothing;

impl Workflow for Nothing {
    type Payload = ();

    fn steps() -> Steps<()> {
        steps![noop]
    }
}

// A payload with rules.

#[derive(Debug, Clone, Validate, cerebra::Payload)]
pub struct Signup {
    #[validate(required, email)]
    pub email: String,
    pub created: bool,
}

#[cerebra::action]
pub async fn create(payload: &mut Signup) {
    payload.created = true;
}

#[cerebra::workflow]
pub struct Register;

impl Workflow for Register {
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

#[cerebra::workflow]
pub struct CannotValidate;

impl Workflow for CannotValidate {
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

#[cerebra::workflow]
pub struct InnerTraced;

impl Workflow for InnerTraced {
    type Payload = Traced;

    fn steps() -> Steps<Traced> {
        steps![record_run]
    }
}

#[cerebra::workflow]
pub struct OuterTraced;

impl Workflow for OuterTraced {
    type Payload = Traced;

    fn steps() -> Steps<Traced> {
        steps![record_run, InnerTraced, record_run]
    }
}

// ------------------------------------------------------------------ WorkflowTest.php

/// "workflow can be instantiated with payload": an empty workflow returns its payload.
#[laravel::test(app = common::create)]
async fn an_empty_workflow_returns_its_payload(_app: Application) -> laravel::Result<()> {
    assert!(Empty::steps().is_empty());
    assert_eq!(Empty::run(counter(7)).await?, counter(7));
    Ok(())
}

/// "workflow fires events when handled".
#[laravel::test(app = common::create)]
async fn a_workflow_fires_processing_and_processed(_app: Application) -> laravel::Result<()> {
    let events = event::fake();
    Increment::run(counter(0)).await?;
    events.assert_dispatched_times::<WorkflowProcessing>(1);
    events.assert_dispatched_times::<WorkflowProcessed>(1);
    events.assert_not_dispatched::<WorkflowError>();
    Ok(())
}

/// "workflow can run actions synchronously" and "should run synchronously using the static
/// run method".
#[laravel::test(app = common::create)]
async fn a_workflow_runs_its_actions(_app: Application) -> laravel::Result<()> {
    assert_eq!(Increment::run(counter(0)).await?.value, 1);
    Ok(())
}

/// "workflow can be cancelled during execution".
#[laravel::test(app = common::create)]
async fn a_cancelled_workflow_skips_the_remaining_steps(_app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let result = Cancelling::run(counter(0)).await?;
    assert_eq!(result.value, 0);
    assert_eq!(result.trail, "c");
    events.assert_dispatched_where::<ActionCancelled>(|event| event.action == increment::NAME);
    events.assert_dispatched_times::<WorkflowProcessed>(1);
    Ok(())
}

/// "workflow maintains action order".
#[laravel::test(app = common::create)]
async fn a_workflow_keeps_its_step_order(_app: Application) -> laravel::Result<()> {
    let names: Vec<_> = Ordered::steps().iter().map(Step::name).collect();
    assert_eq!(names, [append_a::NAME, append_b::NAME, append_a::NAME]);
    assert_eq!(Ordered::run(counter(0)).await?.trail, "aba");
    Ok(())
}

/// "workflow can handle null payload".
#[laravel::test(app = common::create)]
async fn a_workflow_can_run_without_a_payload(_app: Application) -> laravel::Result<()> {
    Nothing::run(()).await
}

/// "should be possible to cancelWorkflow from the payload if the next _action_ is a workflow":
/// cancelling inside a nested workflow only stops the nested workflow.
#[laravel::test(app = common::create)]
async fn cancelling_a_nested_workflow_does_not_cancel_its_parent(_app: Application) -> laravel::Result<()> {
    let result = ParentOfCancelling::run(counter(0)).await?;
    assert_eq!(result.value, 1);
    assert_eq!(result.trail, "ci");
    Ok(())
}

/// "if we get an exception in a workflow we should rollback any change occurred in the
/// database".
#[laravel::test(app = common::create)]
async fn a_failing_step_rolls_the_transaction_back(_app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let error = Failing::run(counter(1)).await.expect_err("the workflow fails");
    assert!(error.to_string().contains("Action failed"), "{error}");
    assert_eq!(common::users().await?, 0);
    events.assert_dispatched_where::<ActionError>(|event| {
        event.action == fail::NAME && event.workflow.as_deref() == Some(Failing::NAME) && event.run_id.is_some()
    });
    events.assert_dispatched_where::<WorkflowError>(|event| event.workflow == Failing::NAME);
    events.assert_not_dispatched::<WorkflowProcessed>();
    events.assert_dispatched_times::<ActionProcessed>(1);
    Ok(())
}

/// A failing nested workflow rolls back the parent's writes too, and fails the parent.
#[laravel::test(app = common::create)]
async fn a_failing_nested_workflow_fails_its_parent(_app: Application) -> laravel::Result<()> {
    let events = event::fake();
    assert!(NestedFailing::run(counter(1)).await.is_err());
    assert_eq!(common::users().await?, 0);
    events.assert_dispatched_where::<ActionError>(|event| {
        event.action == Failing::NAME && event.workflow.as_deref() == Some(NestedFailing::NAME)
    });
    events.assert_dispatched_times::<WorkflowError>(2);
    Ok(())
}

/// Writes of a successful workflow are committed.
#[laravel::test(app = common::create)]
async fn a_successful_workflow_commits(_app: Application) -> laravel::Result<()> {
    #[cerebra::workflow]
    pub struct InsertOnly;

    impl Workflow for InsertOnly {
        type Payload = Counter;

        fn steps() -> Steps<Counter> {
            steps![insert_user]
        }
    }

    InsertOnly::run(counter(1)).await?;
    assert_eq!(common::users().await?, 1);
    Ok(())
}

/// "should return the original workflow class name": events name the workflow, by module
/// path or by `name = ".."`.
#[laravel::test(app = common::create)]
async fn events_name_the_workflow(_app: Application) -> laravel::Result<()> {
    assert_eq!(Increment::NAME, "workflow::Increment");
    assert_eq!(Tallying::NAME, "counter.tally");
    let events = event::fake();
    Increment::run(counter(0)).await?;
    events.assert_dispatched_where::<WorkflowProcessing>(|event| {
        event.workflow == "workflow::Increment" && event.parent_run_id.is_none()
    });
    events.assert_dispatched_where::<ActionProcessing>(|event| {
        event.action == "workflow::increment" && event.workflow.as_deref() == Some("workflow::Increment")
    });
    events.assert_dispatched_times::<ActionProcessed>(1);
    Ok(())
}

/// "does not instantiate the next action when the workflow was cancelled, even if it
/// declares runIf".
#[laravel::test(app = common::create)]
async fn a_cancelled_workflow_does_not_evaluate_the_next_run_if(_app: Application) -> laravel::Result<()> {
    let events = event::fake();
    CancelBeforeRunIf::run(counter(0)).await?;
    events.assert_dispatched_where::<ActionCancelled>(|event| event.action == increment::NAME);
    events.assert_not_dispatched::<ActionSkipped>();
    Ok(())
}

// ------------------------------------------------------------------ run_if, validation, context

/// ActionTest.php "should be possible to have a conditional run inside a workflow".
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
    let Some(Error::InvalidPayload { target, errors }) = error.downcast_ref::<Error>() else {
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
    assert_eq!(outer.workflow, OuterTraced::NAME);
    assert_eq!(inner.workflow, InnerTraced::NAME);
    assert_eq!(outer, outer_again, "the outer run is restored after the nested one");
    assert_ne!(outer.run_id, inner.run_id);
    assert_eq!(outer.run_id.get_version_num(), 7);
    events.assert_dispatched_where::<WorkflowProcessing>(|event| {
        event.workflow == InnerTraced::NAME && event.parent_run_id == Some(outer.run_id)
    });
    assert!(current_run().is_none(), "the context is cleared after the run");
    Ok(())
}

/// Captures each new span's name and fields.
#[derive(Clone, Default)]
struct Spans(std::sync::Arc<std::sync::Mutex<Vec<(String, String)>>>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Spans {
    fn on_new_span(
        &self,
        attributes: &tracing::span::Attributes<'_>,
        _: &tracing::span::Id,
        _: tracing_subscriber::layer::Context<'_, S>,
    ) {
        struct Fields(String);
        impl tracing::field::Visit for Fields {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                use std::fmt::Write as _;
                write!(self.0, "{}={value:?} ", field.name()).expect("writing to a String");
            }
        }
        let mut fields = Fields(String::new());
        attributes.record(&mut fields);
        self.0
            .lock()
            .unwrap()
            .push((attributes.metadata().name().to_owned(), fields.0));
    }
}

#[laravel::test(app = common::create)]
async fn steps_run_inside_a_workflow_span(_app: Application) -> laravel::Result<()> {
    use tracing_subscriber::layer::SubscriberExt as _;

    let spans = Spans::default();
    let _subscriber = tracing::subscriber::set_default(tracing_subscriber::registry().with(spans.clone()));
    let traced = InnerTraced::run(Traced::default()).await?;
    assert_eq!(
        traced.spans,
        [Some("cerebra.workflow")],
        "the step runs inside the span"
    );
    let expected = format!("workflow=\"{}\" run_id={} ", InnerTraced::NAME, traced.seen[0].run_id);
    let recorded = spans.0.lock().unwrap();
    assert!(
        recorded
            .iter()
            .any(|(name, fields)| name == "cerebra.workflow" && *fields == expected),
        "{recorded:?}"
    );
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
            events.listen(async |_: Event<WorkflowError>| -> laravel::Result<()> {
                Err(laravel::abort_with(500, "workflow listener down"))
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
    let error = Failing::run(counter(1)).await.expect_err("the workflow fails");
    assert!(error.to_string().contains("Action failed"), "{error}");
}

// ------------------------------------------------------------------ steps and registry

fn duplicate<T: Clone>(value: &T) -> T {
    value.clone()
}

#[laravel::test]
fn steps_describe_themselves() {
    let step = increment::step();
    assert_eq!(step.name(), "workflow::increment");
    assert_eq!(step.kind(), StepKind::Action);
    assert!(!step.is_conditional());
    let copy = duplicate(&step);
    assert_eq!(
        format!("{:?}", copy.run_if(|_| true)),
        "Step { name: \"workflow::increment\", kind: Action, conditional: true, .. }"
    );
    assert_eq!(Increment::step().kind(), StepKind::Workflow);
}

#[laravel::test]
fn workflows_are_registered() {
    let workflows = cerebra::registry::workflows();
    let conditional = workflows
        .iter()
        .find(|info| info.path == Conditional::NAME)
        .expect("Conditional is registered");
    assert_eq!(conditional.name, "Conditional");
    assert_eq!((conditional.payload)(), "workflow::Counter");
    let steps = (conditional.steps)();
    assert_eq!(steps.len(), 2);
    assert_eq!(steps[0].name, increment::NAME);
    assert!(steps[0].conditional);
    assert_eq!(steps[1].kind, StepKind::Action);

    let parent = workflows
        .iter()
        .find(|info| info.path == ParentOfCancelling::NAME)
        .unwrap();
    assert_eq!((parent.steps)()[0].kind, StepKind::Workflow);
    assert!(
        workflows.windows(2).all(|pair| pair[0].path <= pair[1].path),
        "sorted by path"
    );
    assert!(workflows.iter().any(|info| info.path == "counter.tally"));

    let tally = cerebra::registry::actions()
        .into_iter()
        .find(|info| info.path == tally::NAME)
        .expect("tally is registered");
    assert_eq!(tally.services, ["Inject < Tally >"]);
    assert!(!tally.conditional);
}
