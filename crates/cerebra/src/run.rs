use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use tracing::Instrument as _;
use uuid::Uuid;

tokio::task_local! {
    /// The run whose future is being polled. Scoped to that future, so it never leaks into
    /// sibling work in the same request, and disappears when the future is dropped. A queued
    /// action resumes the run that dispatched it (ADR 0004).
    static CURRENT: Option<CurrentRun>;

    /// The queue of the procedure running now: queued actions without a queue of their own
    /// use it, Brain's `dispatchQueued` rule (ADR 0004).
    static FALLBACK: Option<&'static str>;

    /// The jobs the root run's queued steps produced, pushed together once it commits, so one
    /// failing push can't discard the others (ADR 0004 D4). Shared with nested runs.
    static OUTBOX: Arc<Mutex<Vec<Pending>>>;

    /// Inside a durable step: the step's key and how many times each action has been keyed in
    /// it, so every action of a run nested in the step gets a key of its own (ADR 0005 D7).
    static KEYS: Arc<Mutex<StepKeys>>;

    /// Every sensitive value the run has seen so far, before and after each step, shared with
    /// nested runs: error messages are redacted with all of them (ADR 0002 D6).
    static SEEN: Arc<Mutex<Secrets>>;
}

use crate::sensitive::Secrets;
use crate::step::BoxFuture;

/// A job waiting for the root run's commit: pushing it returns its `JobId`.
#[doc(hidden)]
pub type Pending = Box<dyn FnOnce() -> BoxFuture<'static, laravel::Result<laravel::queue::JobId>> + Send>;

/// Put `job` in the root run's outbox. A queued step only runs inside a procedure, whose root
/// run created the outbox.
#[doc(hidden)]
pub fn defer(job: Pending) {
    OUTBOX.with(|outbox| outbox.lock().unwrap_or_else(PoisonError::into_inner).push(job));
}

/// Add `secrets` to the current run's, if a run is active.
pub(crate) fn remember(secrets: &Secrets) {
    let _ = SEEN.try_with(|seen| locked(seen).merge(secrets));
}

/// Every secret the current run has seen, or none outside a run.
pub(crate) fn seen() -> Secrets {
    SEEN.try_with(|seen| locked(seen).clone()).unwrap_or_default()
}

fn locked(seen: &Mutex<Secrets>) -> std::sync::MutexGuard<'_, Secrets> {
    seen.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The procedure run the current code executes in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CurrentRun {
    /// The procedure's name.
    pub procedure: String,
    /// The run's ID, a UUID v7. In a durable procedure, Laravel's `RunId`.
    pub run_id: Uuid,
    /// In a durable procedure's step, an idempotency key for the running action: the same on
    /// every try and replay of the step, and different for every other action, step and run.
    /// Pass it to a payment gateway or another API, so a try that runs again after a crash
    /// doesn't repeat the call (ADR 0005 D7).
    ///
    /// An action that is the step gets Laravel's key, `"<run id>:<step name>"`. An action of a
    /// procedure nested in the step gets `"<step key>/<action>"`, then `#2`, `#3` when the same
    /// action runs again in the step. `None` outside a durable step, and in a queued job, which
    /// runs outside it.
    ///
    /// Never read back from a job row: a key there was put by someone other than Cerebra, and
    /// a forged one could make a gateway treat a new call as a repeat (audit L3, ADR 0012 D6).
    #[serde(default, skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub step_key: Option<String>,
}

/// The procedure run the current code executes in, or `None` outside a procedure.
///
/// The value is scoped to the run's own future (a Tokio task-local), not stored in Laravel's
/// request-wide context: another run started by the same request doesn't see it, and it's
/// gone as soon as the run finishes or is dropped. Log lines written during a run carry the
/// procedure and run ID through the `cerebra.procedure` tracing span instead (ADR 0003, D9).
/// Returns `None`, without panicking, outside any application.
#[must_use]
pub fn current_run() -> Option<CurrentRun> {
    CURRENT.try_with(Clone::clone).ok().flatten()
}

/// The run a queued job resumes: the current run, without a step key, since the job runs
/// outside the step (ADR 0005 D7).
#[doc(hidden)]
#[must_use]
pub fn origin() -> Option<CurrentRun> {
    current_run().map(|run| CurrentRun { step_key: None, ..run })
}

/// The current run as the action `action` sees it: inside a durable step, with a key of its
/// own when it doesn't have the step's (ADR 0005 D7).
pub(crate) fn keyed(action: &'static str) -> Option<CurrentRun> {
    current_run().map(|mut run| {
        if run.step_key.is_none() {
            run.step_key = KEYS
                .try_with(|keys| keys.lock().unwrap_or_else(PoisonError::into_inner).next(action))
                .ok();
        }
        run
    })
}

/// A durable step's key, and the keys handed out to the actions of runs nested in it.
pub(crate) struct StepKeys {
    step: String,
    counts: HashMap<&'static str, u32>,
}

impl StepKeys {
    pub(crate) fn new(step: String) -> Self {
        Self {
            step,
            counts: HashMap::new(),
        }
    }

    fn next(&mut self, action: &'static str) -> String {
        let count = self.counts.entry(action).or_insert(0);
        *count += 1;
        if *count == 1 {
            format!("{}/{action}", self.step)
        } else {
            format!("{}/{action}#{count}", self.step)
        }
    }
}

/// Run `work` with the durable step's keys.
pub(crate) fn keyed_step<F: Future>(step: String, work: F) -> impl Future<Output = F::Output> {
    KEYS.scope(Arc::new(Mutex::new(StepKeys::new(step))), work)
}

/// The queue of the procedure running now, if it has one.
#[doc(hidden)]
#[must_use]
pub fn fallback_queue() -> Option<&'static str> {
    FALLBACK.try_with(|queue| *queue).ok().flatten()
}

/// Run `work` as part of `origin`, the run that dispatched it, if any.
pub(crate) async fn resume<F: Future>(origin: Option<CurrentRun>, work: F) -> F::Output {
    CURRENT.scope(origin, work).await
}

/// One run: its identity, and the run it is nested in, if any.
pub(crate) struct Scope {
    pub(crate) procedure: &'static str,
    pub(crate) run_id: Uuid,
    pub(crate) parent: Option<Uuid>,
    queue: Option<&'static str>,
    seen: Arc<Mutex<Secrets>>,
    /// The root run's outbox: its own for a root run, its root's for a nested one.
    outbox: Arc<Mutex<Vec<Pending>>>,
    /// Whether this run owns the outbox and flushes it after its commit.
    root: bool,
}

impl Scope {
    pub(crate) fn new(procedure: &'static str, queue: Option<&'static str>) -> Self {
        Self {
            procedure,
            queue,
            run_id: Uuid::now_v7(),
            parent: current_run().map(|parent| parent.run_id),
            seen: SEEN.try_with(Arc::clone).unwrap_or_default(),
            outbox: OUTBOX.try_with(Arc::clone).unwrap_or_default(),
            root: OUTBOX.try_with(|_| ()).is_err(),
        }
    }

    /// For a root run, the jobs its steps queued; nested runs leave them to the root.
    pub(crate) fn take_outbox(&self) -> Vec<Pending> {
        let mut outbox = self.outbox.lock().unwrap_or_else(PoisonError::into_inner);
        if self.root {
            std::mem::take(&mut *outbox)
        } else {
            Vec::new()
        }
    }

    /// Run `work` as this run: inside its span, with [`current_run`] set while `work` is polled.
    pub(crate) async fn enter<F: Future>(&self, work: F) -> F::Output {
        let run = CurrentRun {
            procedure: self.procedure.to_owned(),
            run_id: self.run_id,
            step_key: None,
        };
        let work = OUTBOX.scope(Arc::clone(&self.outbox), work);
        within(run, self.queue, Arc::clone(&self.seen), work).await
    }
}

/// Run `work` as part of `run`: inside its span, with [`current_run`], the procedure's queue,
/// and the secrets it has seen. A durable procedure's step calls it without an outbox, so a run
/// nested in the step is a root run of its own (ADR 0005 D8).
pub(crate) fn within<F: Future>(
    run: CurrentRun,
    queue: Option<&'static str>,
    seen: Arc<Mutex<Secrets>>,
    work: F,
) -> impl Future<Output = F::Output> {
    let span = tracing::info_span!("cerebra.procedure", procedure = run.procedure.as_str(), run_id = %run.run_id);
    let work = FALLBACK.scope(queue, SEEN.scope(seen, work.instrument(span)));
    CURRENT.scope(Some(run), work)
}
