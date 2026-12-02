//! The sync runner: every step in one `db::transaction`.

use laravel::db::AfterCommitError;
use laravel::validation::ValidationError;

use crate::events::{
    ActionCancelled, ActionError, ActionProcessed, ActionProcessing, ActionSkipped, WorkflowError, WorkflowProcessed,
    WorkflowProcessing,
};
use crate::run::Scope;
use crate::step::BoxFuture;
use crate::{Error, Flow, Payload, Step, StepKind, Workflow};

/// Run `W` now: validate the payload, then run every step in one database transaction.
pub(crate) async fn run_workflow<W: Workflow>(mut payload: W::Payload) -> laravel::Result<W::Payload> {
    validate(W::NAME, &payload).await?;
    scoped(W::NAME, &W::steps(), &mut payload).await?;
    Ok(payload)
}

/// `W` as a step of another workflow: its own run, a savepoint, and a local cancel scope.
pub(crate) fn nested<W: Workflow>(payload: &mut W::Payload) -> BoxFuture<'_, laravel::Result<Flow>> {
    Box::pin(async move {
        scoped(W::NAME, &W::steps(), payload).await?;
        Ok(Flow::Continue)
    })
}

/// Run one action on its own: validation, `run_if` and events, but no transaction.
pub(crate) async fn run_action<P: Payload>(step: Step<P>, payload: &mut P) -> laravel::Result<Flow> {
    validate(step.name(), payload).await?;
    if step.should_skip(payload) {
        ActionSkipped::at(step.name()).dispatch().await?;
        return Ok(Flow::Continue);
    }
    run_step(&step, payload).await
}

async fn validate<P: Payload>(target: &'static str, payload: &P) -> laravel::Result<()> {
    validated(target, payload.validate().await)
}

/// Not generic, so one copy handles every payload type.
fn validated(target: &'static str, result: Result<(), ValidationError>) -> laravel::Result<()> {
    match result {
        Ok(()) => Ok(()),
        Err(ValidationError::Invalid(errors)) => {
            Err(laravel::Error::new(422, Error::InvalidPayload { target, errors }))
        }
        Err(ValidationError::Failed(error)) => Err(error),
    }
}

async fn scoped<P: Payload>(workflow: &'static str, steps: &[Step<P>], payload: &mut P) -> laravel::Result<()> {
    let scope = Scope::new(workflow);
    // Futures are lazy: the transaction starts when `drive` awaits it, after `WorkflowProcessing`.
    let transaction = Box::pin(laravel::db::transaction(async |_| execute(steps, payload).await));
    scope.enter(drive(&scope, transaction)).await
}

/// The run's lifecycle around its transaction. Not generic, so one copy serves every payload
/// type (llvm-cov measures the best single instantiation of a generic function; AGENTS.md).
async fn drive(scope: &Scope, transaction: BoxFuture<'_, laravel::Result<()>>) -> laravel::Result<()> {
    let processing = WorkflowProcessing {
        workflow: scope.workflow,
        run_id: scope.run_id,
        parent_run_id: scope.parent,
    };
    if let Err(error) = processing.dispatch().await {
        return fail(scope, error, false).await;
    }

    match transaction.await {
        Ok(()) => committed(scope, None).await,
        // The data is committed; only work registered with `db::after_commit` failed.
        Err(error) if error.is::<AfterCommitError>() => committed(scope, Some(error)).await,
        Err(error) => fail(scope, error, false).await,
    }
}

/// Every step ran and the transaction committed: emit `WorkflowProcessed`, then report a
/// follow-up failure (after-commit work, or a `WorkflowProcessed` listener) as committed.
async fn committed(scope: &Scope, follow_up: Option<laravel::Error>) -> laravel::Result<()> {
    let processed = WorkflowProcessed {
        workflow: scope.workflow,
        run_id: scope.run_id,
    }
    .dispatch()
    .await;
    let error = match (follow_up, processed) {
        (None, Ok(())) => return Ok(()),
        (Some(error), Ok(())) | (None, Err(error)) => error,
        (Some(error), Err(listener)) => {
            laravel::report(listener);
            error
        }
    };
    fail(scope, error, true).await
}

/// Emit `WorkflowError` and return the original error unchanged.
async fn fail(scope: &Scope, error: laravel::Error, committed: bool) -> laravel::Result<()> {
    let event = WorkflowError {
        workflow: scope.workflow,
        run_id: scope.run_id,
        status: error.status().as_u16(),
        committed,
    };
    report(event.dispatch().await);
    Err(error)
}

async fn execute<P: Payload>(steps: &[Step<P>], payload: &mut P) -> laravel::Result<()> {
    for (index, step) in steps.iter().enumerate() {
        if step.should_skip(payload) {
            ActionSkipped::at(step.name()).dispatch().await?;
            continue;
        }
        if run_step(step, payload).await? == Flow::Cancel {
            if let Some(next) = steps.get(index + 1) {
                ActionCancelled::at(next.name()).dispatch().await?;
            }
            break;
        }
    }
    Ok(())
}

/// Run a step; any failure, including a failing `ActionProcessing`/`ActionProcessed`
/// listener, emits `ActionError` and is returned unchanged.
async fn run_step<P: Payload>(step: &Step<P>, payload: &mut P) -> laravel::Result<Flow> {
    let result = attempt(step, payload).await;
    if let Err(error) = &result {
        report(ActionError::at(step.name(), error).dispatch().await);
    }
    result
}

async fn attempt<P: Payload>(step: &Step<P>, payload: &mut P) -> laravel::Result<Flow> {
    let action = step.kind() == StepKind::Action;
    if action {
        ActionProcessing::at(step.name()).dispatch().await?;
    }
    let flow = step.call(payload).await?;
    if action {
        ActionProcessed::at(step.name()).dispatch().await?;
    }
    Ok(flow)
}

/// An `Error` event's listener failed: report that failure, keep the original error.
fn report(dispatched: laravel::Result<()>) {
    if let Err(error) = dispatched {
        laravel::report(error);
    }
}
