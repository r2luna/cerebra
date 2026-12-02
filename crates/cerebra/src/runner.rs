//! The sync runner: every step in one `db::transaction`.

use laravel::db::AfterCommitError;
use laravel::validation::{InvalidInput, ValidationError};

use crate::events::{
    ActionCancelled, ActionError, ActionProcessed, ActionProcessing, ActionSkipped, WorkflowError, WorkflowProcessed,
    WorkflowProcessing,
};
use crate::run::{Scope, remember, seen};
use crate::sensitive::Secrets;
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
        ActionSkipped::at(step.name(), payload).dispatch().await?;
        return Ok(Flow::Continue);
    }
    run_step(&step, payload).await
}

async fn validate<P: Payload>(target: &'static str, payload: &P) -> laravel::Result<()> {
    let result = payload.validate().await;
    let secrets = if result.is_err() {
        payload.__secrets()
    } else {
        Secrets::default()
    };
    validated(target, result, &secrets)
}

/// Not generic, so one copy handles every payload type.
///
/// A custom rule may quote the value it rejects, so every message of Cerebra's own 422 is
/// redacted with the payload's secrets (ADR 0002 D6). A rule that couldn't run (`Failed`)
/// returns its own error to the caller unchanged, like an action's.
fn validated(target: &'static str, result: Result<(), ValidationError>, secrets: &Secrets) -> laravel::Result<()> {
    match result {
        Ok(()) => Ok(()),
        Err(ValidationError::Invalid(errors)) => {
            let errors = scrubbed(&errors, secrets);
            Err(laravel::Error::new(422, Error::InvalidPayload { target, errors }))
        }
        Err(ValidationError::Failed(error)) => Err(error),
    }
}

/// `errors` with every message redacted; field names and the form are kept.
fn scrubbed(errors: &InvalidInput, secrets: &Secrets) -> InvalidInput {
    let mut clean = InvalidInput::new();
    for (field, messages) in errors.errors() {
        for message in messages {
            clean.add(field.clone(), secrets.redact(message));
        }
    }
    if errors.form() == clean.form() {
        clean
    } else {
        clean.for_form(errors.form())
    }
}

async fn scoped<P: Payload>(workflow: &'static str, steps: &[Step<P>], payload: &mut P) -> laravel::Result<()> {
    let scope = Scope::new(workflow);
    let initial = payload.__secrets();
    // Futures are lazy: the transaction starts when `drive` awaits it, after `WorkflowProcessing`.
    // Each step records the secrets it sees; the body records the final ones, so `WorkflowError`
    // is redacted with every value the payload held during the run.
    let transaction = Box::pin(laravel::db::transaction(async |_| {
        let result = execute(steps, payload).await;
        remember(&payload.__secrets());
        result
    }));
    scope.enter(drive(&scope, &initial, transaction)).await
}

/// The run's lifecycle around its transaction. Not generic, so one copy serves every payload
/// type (llvm-cov measures the best single instantiation of a generic function; AGENTS.md).
async fn drive(
    scope: &Scope,
    initial: &Secrets,
    transaction: BoxFuture<'_, laravel::Result<()>>,
) -> laravel::Result<()> {
    remember(initial);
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
            report(Err(listener), &seen());
            error
        }
    };
    fail(scope, error, true).await
}

/// Emit `WorkflowError` with a redacted message, and return the original error unchanged.
async fn fail(scope: &Scope, error: laravel::Error, committed: bool) -> laravel::Result<()> {
    let event = WorkflowError {
        workflow: scope.workflow,
        run_id: scope.run_id,
        status: error.status().as_u16(),
        message: seen().redact(&error.to_string()),
        committed,
    };
    report(event.dispatch().await, &seen());
    Err(error)
}

async fn execute<P: Payload>(steps: &[Step<P>], payload: &mut P) -> laravel::Result<()> {
    for (index, step) in steps.iter().enumerate() {
        if step.should_skip(payload) {
            ActionSkipped::at(step.name(), payload).dispatch().await?;
            continue;
        }
        if run_step(step, payload).await? == Flow::Cancel {
            if let Some(next) = steps.get(index + 1) {
                ActionCancelled::at(next.name(), payload).dispatch().await?;
            }
            break;
        }
    }
    Ok(())
}

/// Run a step; any failure, including a failing `ActionProcessing`/`ActionProcessed`
/// listener, emits `ActionError` and is returned unchanged.
///
/// Its message is redacted with the payload's secrets before and after the step, and every
/// earlier one of the run: an action that replaces a token and then reports the old one is
/// still redacted (ADR 0002 D6).
async fn run_step<P: Payload>(step: &Step<P>, payload: &mut P) -> laravel::Result<Flow> {
    let before = payload.__secrets();
    remember(&before);
    let result = attempt(step, payload).await;
    let after = payload.__secrets();
    remember(&after);
    if let Err(error) = &result {
        let mut secrets = seen();
        secrets.merge(&before);
        secrets.merge(&after);
        report(
            ActionError::at(step.name(), error, payload, &secrets).dispatch().await,
            &secrets,
        );
    }
    result
}

async fn attempt<P: Payload>(step: &Step<P>, payload: &mut P) -> laravel::Result<Flow> {
    let action = step.kind() == StepKind::Action;
    if action {
        ActionProcessing::at(step.name(), payload).dispatch().await?;
    }
    let flow = step.call(payload).await?;
    if action {
        ActionProcessed::at(step.name(), payload).dispatch().await?;
    }
    Ok(flow)
}

/// A listener failed after the run already had an error to return: report that failure,
/// redacted with every secret the run has seen, and without its causes, which could hold more.
fn report(dispatched: laravel::Result<()>, secrets: &Secrets) {
    if let Err(error) = dispatched {
        let message = secrets.redact(&error.to_string());
        laravel::report(laravel::Error::new(error.status(), ListenerFailed(message)));
    }
}

/// A listener's error, as Cerebra reports it: its redacted message only.
#[derive(Debug, thiserror::Error)]
#[error("a Cerebra lifecycle listener failed: {0}")]
struct ListenerFailed(String);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrubbing_keeps_fields_and_a_named_form() {
        for form in ["default", "login"] {
            let errors = InvalidInput::new().with("token", "bad token").for_form(form);
            let clean = scrubbed(&errors, &Secrets::default());
            assert_eq!(clean.form(), form);
            assert_eq!(clean.errors()["token"], ["bad token"]);
        }
    }
}
