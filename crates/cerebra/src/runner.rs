//! The sync runner: every step in one `db::transaction`.

use laravel::db::AfterCommitError;
use laravel::validation::{InvalidInput, ValidationError};

use std::future::Future;

use serde_json::Value;

use laravel::queue::JobId;

use crate::caught::unwound;
use crate::events::{
    ActionCancelled, ActionError, ActionProcessed, ActionProcessing, ActionQueued, ActionSkipped, ProcedureError,
    ProcedureProcessed, ProcedureProcessing,
};
use crate::run::{CurrentRun, Pending, Scope, keyed, remember, resume, seen};
use crate::sensitive::Secrets;
use crate::step::BoxFuture;
use crate::{DispatchOptions, Error, Flow, JobFailure, Payload, Procedure, Step, StepKind};

/// Run `W` now: validate the payload, then run every step in one database transaction.
pub(crate) async fn run_procedure<W: Procedure>(mut payload: W::Payload) -> laravel::Result<W::Payload> {
    validate(W::NAME, &payload).await?;
    scoped(W::NAME, W::QUEUE, &W::steps(), &mut payload)
        .await
        .map_err(Failure::original)?;
    Ok(payload)
}

/// `W` as a step of another procedure: its own run, a savepoint, and a local cancel scope.
pub(crate) fn nested<W: Procedure>(payload: &mut W::Payload) -> BoxFuture<'_, laravel::Result<Flow>> {
    Box::pin(async move {
        scoped(W::NAME, W::QUEUE, &W::steps(), payload)
            .await
            .map_err(Failure::original)?;
        Ok(Flow::Continue)
    })
}

/// `W` run by a queue worker, from `W::dispatch`: like [`run_procedure`], but the error handed
/// to Laravel is redacted with every secret the run saw, since Laravel stores it in
/// `failed_jobs` (ADR 0002 D7, ADR 0004).
pub(crate) async fn run_dispatched<W: Procedure>(
    mut payload: W::Payload,
    attempt: &laravel::queue::Attempt,
) -> laravel::Result<()> {
    // The job's failure is built from the original error, classified and named before it is
    // redacted, so a `cerebra::fatal` procedure isn't retried (ADR 0010 D5, review m1).
    if let Err(error) = validate(W::NAME, &payload).await {
        return Err(failed_job(&error, &payload.__secrets(), attempt));
    }
    scoped(W::NAME, W::QUEUE, &W::steps(), &mut payload)
        .await
        .map_err(|failure| failed_job(&failure.error, &failure.secrets, attempt))
}

/// Run `W` now, like [`run_procedure`], but with every error redacted with the secrets the run
/// saw: for callers that show or store the error, a worker or `cerebra:run` (ADR 0007).
pub(crate) async fn run_redacted<W: Procedure>(mut payload: W::Payload) -> laravel::Result<W::Payload> {
    // A rule that couldn't run (`Failed`) may quote the payload, so it is redacted too.
    validate(W::NAME, &payload)
        .await
        .map_err(|error| redacted(&error, &payload.__secrets()))?;
    scoped(W::NAME, W::QUEUE, &W::steps(), &mut payload)
        .await
        .map_err(Failure::redacted)?;
    Ok(payload)
}

/// Run one action now, like [`run_action`], with its error redacted with the payload's
/// secrets before and after it ran.
pub(crate) async fn run_action_redacted<P: Payload>(step: Step<P>, payload: &mut P) -> laravel::Result<Flow> {
    let mut secrets = payload.__secrets();
    let result = run_action(step, payload).await;
    secrets.merge(&payload.__secrets());
    result.map_err(|error| redacted(&error, &secrets))
}

/// Validate `payload` and queue `W` as one job, which `send` builds and sends.
pub(crate) async fn dispatch_procedure<W, F, Sent>(payload: W::Payload, send: F) -> laravel::Result<JobId>
where
    W: Procedure,
    F: FnOnce(W::Payload) -> Sent,
    Sent: Future<Output = laravel::Result<JobId>>,
{
    validate(W::NAME, &payload).await?;
    send(payload).await
}

/// Queue one action on its own, from `<action>::dispatch`: validation and `run_if` first, as
/// Brain's `Action::dispatch` does; `None` when `run_if` skipped it.
pub(crate) async fn dispatch_action<P: Payload, F: Future<Output = laravel::Result<JobId>>>(
    step: Step<P>,
    payload: &P,
    send: F,
) -> laravel::Result<Option<JobId>> {
    validate(step.name(), payload).await?;
    if step.should_skip(payload) {
        ActionSkipped::at(step.name(), payload).dispatch().await?;
        return Ok(None);
    }
    send.await.map(Some)
}

/// An action was handed to the queue (sent when the transaction commits, if one is open).
pub(crate) async fn queued<P: Payload>(
    action: &'static str,
    payload: &P,
    options: &DispatchOptions,
) -> laravel::Result<()> {
    ActionQueued::at(action, payload, options).dispatch().await
}

/// A queued action, run by a worker: as part of the run that dispatched it, with its
/// execution events, and with a redacted error for Laravel (ADR 0004). A `Flow::Cancel` is
/// ignored: the procedure that queued the action has already moved on.
pub(crate) async fn run_queued<P: Payload, F: Future<Output = laravel::Result<Flow>> + Send>(
    action: &'static str,
    payload: &P,
    origin: Option<CurrentRun>,
    attempt: &laravel::queue::Attempt,
    work: F,
) -> laravel::Result<()> {
    resume(origin, async {
        // A panic fails the job like an error: announced, and redacted (ADR 0012 D7).
        let result = executed(action, payload, unwound("the action", Box::pin(work))).await;
        settled(action, payload, result, attempt).await
    })
    .await
}

async fn executed<P: Payload, F: Future<Output = laravel::Result<Flow>>>(
    action: &'static str,
    payload: &P,
    work: F,
) -> laravel::Result<()> {
    ActionProcessing::at(action, payload).dispatch().await?;
    work.await?;
    ActionProcessed::at(action, payload).dispatch().await
}

async fn settled<P: Payload>(
    action: &'static str,
    payload: &P,
    result: laravel::Result<()>,
    attempt: &laravel::queue::Attempt,
) -> laravel::Result<()> {
    let Err(error) = result else {
        return Ok(());
    };
    let secrets = payload.__secrets();
    report(
        ActionError::at(action, &error, payload, &secrets).dispatch().await,
        &secrets,
    );
    Err(failed_job(&error, &secrets, attempt))
}

/// The typed, redacted error a failed job hands Laravel; a `fatal` one fails the job for good,
/// without its remaining tries (ADR 0010 D5).
fn failed_job(error: &laravel::Error, secrets: &Secrets, attempt: &laravel::queue::Attempt) -> laravel::Error {
    let failure = JobFailure::of(error, secrets);
    if failure.fatal {
        attempt.fail(failure.clone().into_error());
    }
    failure.into_error()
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

pub(crate) async fn validate<P: Payload>(target: &'static str, payload: &P) -> laravel::Result<()> {
    let result = payload.validate().await;
    let (secrets, snapshot) = if result.is_err() {
        (payload.__secrets(), payload.snapshot())
    } else {
        (Secrets::default(), Value::Null)
    };
    validated(target, result, &secrets, snapshot)
}

/// Not generic, so one copy handles every payload type.
///
/// A custom rule may quote the value it rejects, so every message of Cerebra's own 422 is
/// redacted with the payload's secrets (ADR 0002 D6). A rule that couldn't run (`Failed`)
/// returns its own error to the caller unchanged, like an action's.
fn validated(
    target: &'static str,
    result: Result<(), ValidationError>,
    secrets: &Secrets,
    snapshot: Value,
) -> laravel::Result<()> {
    match result {
        Ok(()) => Ok(()),
        Err(ValidationError::Invalid(errors)) => {
            let errors = scrubbed(&errors, secrets);
            Err(laravel::Error::new(
                422,
                Error::InvalidPayload {
                    target,
                    errors,
                    snapshot,
                },
            ))
        }
        Err(ValidationError::Failed(error)) => Err(error),
    }
}

/// `errors` with every message and every field name redacted: a map keyed by a secret names
/// its entries' errors after the key (audit L2). The form is kept.
fn scrubbed(errors: &InvalidInput, secrets: &Secrets) -> InvalidInput {
    let mut clean = InvalidInput::new();
    for (field, messages) in errors.errors() {
        let field = secrets.redact(field);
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

/// A run's error, with every secret the run saw, so a caller that hands it to Laravel can
/// redact it after the run has ended.
pub(crate) struct Failure {
    error: laravel::Error,
    secrets: Secrets,
}

impl Failure {
    #[allow(clippy::needless_pass_by_value, reason = "used as `map_err(Failure::original)`")]
    fn original(self) -> laravel::Error {
        self.error
    }

    #[allow(clippy::needless_pass_by_value, reason = "used as `map_err(Failure::redacted)`")]
    fn redacted(self) -> laravel::Error {
        redacted(&self.error, &self.secrets)
    }
}

async fn scoped<P: Payload>(
    procedure: &'static str,
    queue: Option<&'static str>,
    steps: &[Step<P>],
    payload: &mut P,
) -> Result<(), Failure> {
    let scope = Scope::new(procedure, queue);
    let initial = payload.__secrets();
    // Futures are lazy: the transaction starts when `drive` awaits it, after `ProcedureProcessing`.
    // Each step records the secrets it sees; the body records the final ones, so `ProcedureError`
    // is redacted with every value the payload held during the run.
    let scope_ref = &scope;
    let transaction = Box::pin(laravel::db::transaction(async |_| {
        let result = execute(steps, payload).await;
        remember(&payload.__secrets());
        result?;
        release(scope_ref.take_outbox()).await
    }));
    let run = async {
        drive(&scope, &initial, transaction)
            .await
            .map_err(|error| Failure { error, secrets: seen() })
    };
    scope.enter(run).await
}

/// The run's lifecycle around its transaction. Not generic, so one copy serves every payload
/// type (llvm-cov measures the best single instantiation of a generic function; AGENTS.md).
async fn drive(
    scope: &Scope,
    initial: &Secrets,
    transaction: BoxFuture<'_, laravel::Result<()>>,
) -> laravel::Result<()> {
    remember(initial);
    let processing = ProcedureProcessing {
        procedure: scope.procedure,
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

/// Every step ran and the transaction committed: emit `ProcedureProcessed`, then report a
/// follow-up failure (after-commit work, or a `ProcedureProcessed` listener) as committed.
async fn committed(scope: &Scope, follow_up: Option<laravel::Error>) -> laravel::Result<()> {
    let processed = ProcedureProcessed {
        procedure: scope.procedure,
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

/// Emit `ProcedureError` with a redacted message, and return the original error unchanged.
async fn fail(scope: &Scope, error: laravel::Error, committed: bool) -> laravel::Result<()> {
    let event = ProcedureError {
        procedure: scope.procedure,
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
pub(crate) async fn run_step<P: Payload>(step: &Step<P>, payload: &mut P) -> laravel::Result<Flow> {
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
    // An action in a durable step runs with its own idempotency key (ADR 0005 D7).
    // A panic is an error of the step, like any other: rolled back, announced and redacted
    // (ADR 0012 D7).
    let call = unwound("the step", step.call(payload));
    let flow = if action {
        resume(keyed(step.name()), call).await?
    } else {
        call.await?
    };
    if action {
        ActionProcessed::at(step.name(), payload).dispatch().await?;
    }
    Ok(flow)
}

/// A listener failed after the run already had an error to return: report that failure,
/// redacted with every secret the run has seen, and without its causes, which could hold more.
pub(crate) fn report(dispatched: laravel::Result<()>, secrets: &Secrets) {
    if let Err(error) = dispatched {
        let message = secrets.redact(&error.to_string());
        laravel::report(laravel::Error::new(error.status(), ListenerFailed(message)));
    }
}

/// Push the root run's queued jobs once its transaction commits, in one after-commit callback
/// that attempts every job: Laravel stops a transaction's callbacks at the first failure, so
/// one callback per job would let one failure discard the others (ADR 0004 D4). A rollback
/// drops the callback, and with it every job.
async fn release(jobs: Vec<Pending>) -> laravel::Result<()> {
    if jobs.is_empty() {
        return Ok(());
    }
    laravel::db::after_commit(move || flush(jobs)).await
}

async fn flush(jobs: Vec<Pending>) -> laravel::Result<()> {
    let mut failures = Vec::new();
    for job in jobs {
        if let Err(error) = job().await {
            failures.push(error);
        }
    }
    let Some(first) = failures.first() else {
        return Ok(());
    };
    let messages: Vec<String> = failures.iter().map(ToString::to_string).collect();
    Err(laravel::Error::new(
        first.status(),
        QueueFailures(format!(
            "{} of the queued jobs failed: {}",
            failures.len(),
            messages.join("; ")
        )),
    ))
}

/// The queued jobs of a run that couldn't be pushed or failed when run inline.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct QueueFailures(String);

/// `error` as Cerebra hands it to Laravel's queue or workflow engine, which store it: its
/// status and its message redacted with `secrets`, without its causes (ADR 0002 D7).
pub(crate) fn redacted(error: &laravel::Error, secrets: &Secrets) -> laravel::Error {
    laravel::Error::new(error.status(), Redacted(secrets.redact(&error.to_string())))
}

/// An error Cerebra hands to Laravel: its redacted message only.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub(crate) struct Redacted(pub(crate) String);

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
