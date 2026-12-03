//! Durable procedures: every step of a `#[cerebra::procedure(durable)]` is a step of a Laravel
//! procedure run, recorded with the payload it left, so a resumed run replays it instead of
//! running it again (ADR 0005).
//!
//! Laravel replays `handle` from the top on every advance and fails a run that awaits anything
//! but an operation on its `Run` (`docs/workflows.md`, "Rules for `handle`"). So the driver
//! does no I/O of its own: events and actions run inside steps, and between steps it only
//! reads the payload, which the recorded steps restore the same way on every replay.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use laravel::db::AfterCommitError;

use laravel::workflow::{Run, StepFailed};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::caught::Caught;
use crate::dispatch::Sleep;
use crate::events::{
    ActionCancelled, ActionError, ActionSkipped, ProcedureError, ProcedureProcessed, ProcedureProcessing,
};
use crate::failure::handed;
use crate::run::{CurrentRun, keyed_step, within};
use crate::runner::{report, run_step, validate};
use crate::sensitive::Secrets;
use crate::step::{BoxFuture, Durable};
use crate::{Flow, Payload, Procedure, Step, Stored};

/// The step that emits `ProcedureProcessing`, before the first action.
pub const STARTED: &str = "cerebra:processing";
/// The step that emits `ProcedureProcessed`, after the last action.
pub const FINISHED: &str = "cerebra:processed";
/// The step that reports failed after-commit work, which `workflow:retry` acknowledges
/// (ADR 0010 D3).
pub const FOLLOW_UPS: &str = "cerebra:follow-ups";
/// The step that emits `ProcedureError`, once a step has failed for good. It is recorded as
/// failed, so `workflow:retry` deletes it (ADR 0008 D4).
pub const FAILED: &str = "cerebra:failure";
/// The name the step had before ADR 0008, when it completed: a run that failed then keeps a
/// completed entry under it, which `workflow:retry` doesn't delete. The step was renamed so that
/// such a run, retried, still announces its next failure.
pub const FAILED_V1: &str = "cerebra:failed";
/// What the `cerebra:failure` step records as its error: it fails on purpose, so that
/// `workflow:retry` deletes it with the step that failed (ADR 0008 D4).
pub const ANNOUNCED: &str = "the run failed and `ProcedureError` was announced; \
     this step is recorded as failed so that `workflow:retry` announces a later failure again";

/// Validate the payload, then start a run of the durable procedure's adapter with `start`.
pub(crate) async fn start<W, F, Started, T>(payload: W::Payload, start: F) -> laravel::Result<T>
where
    W: Procedure,
    F: FnOnce(Stored<W::Payload>) -> Started,
    Started: std::future::IntoFuture<Output = laravel::Result<T>>,
{
    validate(W::NAME, &payload).await?;
    start(Stored(payload)).await
}

/// Run `W` as a durable procedure, from its adapter's `handle`.
///
/// Returns the final payload, which Laravel keeps encrypted as the run's output. Every error
/// handed back is redacted with the secrets the run has seen, since Laravel stores it with
/// the failed step and the failed run (ADR 0002 D7).
pub(crate) async fn drive<W>(run: &Run, payload: W::Payload) -> laravel::Result<Stored<W::Payload>>
where
    W: Procedure,
    W::Payload: Serialize + DeserializeOwned,
{
    let mut durable = Driver::new(run, W::NAME, W::QUEUE, &payload.__secrets());
    match chain(&mut durable, &W::steps(), payload).await {
        Ok(payload) => durable.finish().await.map(|()| Stored(payload)),
        Err(error) => Err(durable.fail(error).await),
    }
}

/// Every step, in order, each recorded with the payload it left.
///
/// `cerebra:processing` records the run's step list (ADR 0008 D3). It also tells how the run
/// was started (ADR 0010 D1): a run recorded with the flattened list runs its nested procedures'
/// actions as steps of its own; a run recorded with the list of an earlier version (`null`, or
/// the list with each nested procedure as one step) keeps running them as one step each, as it
/// was started.
async fn chain<P>(durable: &mut Driver<'_>, steps: &[Step<P>], payload: P) -> laravel::Result<P>
where
    P: Payload + Serialize + DeserializeOwned,
{
    let level = durable.top();
    let legacy = plan(steps.iter().map(Step::name));
    // The steps that run one nested procedure each, which the flattened list replaces with that
    // procedure's actions; a procedure nested in itself isn't flattened.
    let nested: Vec<String> = steps
        .iter()
        .zip(&legacy)
        .filter(|(step, _)| step.nested().is_some() && !level.ancestors.contains(&step.name()))
        .map(|(_, name)| name.clone())
        .collect();
    let mut flat = Vec::new();
    flat_plan(
        steps,
        "",
        &mut Names::default(),
        &mut level.ancestors.clone(),
        &mut flat,
    );
    let recorded = durable
        .announce(STARTED, durable.processing(), Value::from(flat.clone()))
        .await?;
    let list = serde_json::from_value::<Vec<String>>(recorded.clone()).ok();
    let flatten = flattens(list.as_deref(), &nested);
    let planned = if flatten { &flat } else { &legacy };
    stable(
        durable.procedure,
        durable.run_id,
        &recorded,
        planned,
        cfg!(debug_assertions),
    )?;
    run_steps(durable, &level, steps, payload, flatten).await
}

/// Whether a run flattens its nested procedures, decided by the shape of the list it recorded
/// when it started, not by its equality with today's list, which a changed procedure would
/// break (ADR 0010 D1, review M1):
///
/// - no list (`null`): started before lists were recorded, so before flattening;
/// - an entry under a nested step's name, `<nested>/..`: started flattened;
/// - an entry that *is* a nested step's name: started before flattening, with the nested
///   procedure as one recorded step, which must replay instead of running its actions again;
/// - neither: nothing nested was recorded, and both layouts name the steps the same.
fn flattens(list: Option<&[String]>, nested: &[String]) -> bool {
    let Some(list) = list else {
        return false;
    };
    let under = |entry: &String| {
        nested.iter().any(|name| {
            entry
                .strip_prefix(name.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
        })
    };
    list.iter().any(under) || !list.iter().any(|entry| nested.contains(entry))
}

/// The step names of a flattened step list: a nested procedure's actions under its step name,
/// as `<step>/<action>`, to any depth. A procedure nested in itself isn't flattened again.
fn flat_plan<P>(
    steps: &[Step<P>],
    prefix: &str,
    names: &mut Names,
    ancestors: &mut Vec<&'static str>,
    out: &mut Vec<String>,
) {
    for step in steps {
        let name = names.next(prefix, step.name());
        match step.nested().filter(|_| !ancestors.contains(&step.name())) {
            Some(nested) => {
                ancestors.push(step.name());
                flat_plan(&(nested.steps)(), &name, names, ancestors, out);
                ancestors.pop();
            }
            None => out.push(name),
        }
    }
}

/// The steps of one procedure of the run, the run's own or a nested one, at `level`.
fn run_steps<'a, P>(
    durable: &'a mut Driver<'_>,
    level: &'a Level,
    steps: &'a [Step<P>],
    mut payload: P,
    flatten: bool,
) -> BoxFuture<'a, laravel::Result<P>>
where
    P: Payload + Serialize + DeserializeOwned,
{
    Box::pin(async move {
        for (index, step) in steps.iter().enumerate() {
            let name = durable.name(&level.prefix, step.name());
            // `run_if` is a pure function of the payload, which replays the same way (ADR 0001 Q5).
            if step.should_skip(&payload) {
                let skipped = async { ActionSkipped::at(step.name(), &payload).dispatch().await };
                let announced = durable.announce_in(level, &name, Box::pin(skipped), Value::Null);
                announced.await?;
                continue;
            }
            let nested = step
                .nested()
                .filter(|_| flatten && !level.ancestors.contains(&step.name()));
            if let Some(nested) = nested {
                payload = nested_run(durable, level, &name, step.name(), nested, payload).await?;
                continue;
            }
            let next = steps.get(index + 1).map(Step::name);
            let options = step.durable();
            let limit = options.timeout.map(|timeout| exact(timeout()));
            let work = act(durable.scope(level), step.inline(), payload, next, limit);
            let recorded = durable.step(name, options, Box::pin(work)).await?;
            payload = restore(recorded.payload)?;
            durable.saw(&payload.__secrets());
            durable.follow(recorded.follow_up);
            if recorded.cancelled {
                break;
            }
        }
        Ok(payload)
    })
}

/// A nested procedure, flattened: its events and actions as steps of the run under `name`, its
/// own run ID (recorded by its `cerebra:processing` step, so every replay has the same one), its
/// own queue, and a cancel that ends only its own steps (ADR 0010 D1).
async fn nested_run<P>(
    durable: &mut Driver<'_>,
    parent: &Level,
    name: &str,
    procedure: &'static str,
    nested: crate::step::Nested<P>,
    payload: P,
) -> laravel::Result<P>
where
    P: Payload + Serialize + DeserializeOwned,
{
    let started = Uuid::now_v7();
    let processing = ProcedureProcessing {
        procedure,
        run_id: started,
        parent_run_id: Some(parent.run_id),
    };
    let name_started = format!("{name}/{STARTED}");
    let announced = durable.announce_in(
        parent,
        &name_started,
        Box::pin(processing.dispatch()),
        Value::from(started.to_string()),
    );
    let recorded = announced.await?;
    let run_id = recorded.as_str().and_then(|id| id.parse().ok()).unwrap_or(started);
    let mut ancestors = parent.ancestors.clone();
    ancestors.push(procedure);
    let level = Level {
        procedure,
        run_id,
        queue: nested.queue,
        prefix: name.to_owned(),
        ancestors,
    };
    let finished = nested_steps(durable, &level, &(nested.steps)(), payload).await;
    if let Err(error) = &finished {
        // A failed action, or a failed `ProcedureProcessed` after every action committed
        // (`committed: true`, review m4): the nested procedure announces it too.
        durable.announce_failure(&level, error).await;
    }
    finished
}

/// A flattened nested procedure's actions, then its `ProcedureProcessed` step.
async fn nested_steps<P>(durable: &mut Driver<'_>, level: &Level, steps: &[Step<P>], payload: P) -> laravel::Result<P>
where
    P: Payload + Serialize + DeserializeOwned,
{
    let payload = run_steps(durable, level, steps, payload, true).await?;
    let processed = ProcedureProcessed {
        procedure: level.procedure,
        run_id: level.run_id,
    };
    let name_finished = level.step(FINISHED);
    let announced = durable.announce_in(level, &name_finished, Box::pin(processed.dispatch()), Value::Null);
    announced.await?;
    Ok(payload)
}

/// One action's work in its step: its own transaction, its events, and an error redacted
/// with every secret the run has seen before Laravel records it.
///
/// Every try emits `ActionProcessing`, then `ActionProcessed` or `ActionError`: a panic or a
/// timeout, which never reach `run_step`'s own `ActionError`, emit it here (ADR 0005 D2).
async fn act<P>(
    scope: Scope,
    step: Step<P>,
    mut payload: P,
    next: Option<&'static str>,
    limit: Option<Duration>,
) -> laravel::Result<Recorded>
where
    P: Payload + Serialize,
{
    let seen = Arc::clone(&scope.seen);
    let work = async {
        let transaction = laravel::db::transaction(async |_| {
            let flow = run_step(&step, &mut payload).await?;
            if flow == Flow::Cancel
                && let Some(next) = next
            {
                ActionCancelled::at(next, &payload).dispatch().await?;
            }
            Ok(flow)
        });
        let tried = limited(limit, Caught(Box::pin(transaction))).await;
        if let Tried::Interrupted(error) = &tried {
            let secrets = locked(&seen).clone();
            report(
                ActionError::at(step.name(), error, &payload, &secrets).dispatch().await,
                &secrets,
            );
        }
        tried
    };
    let tried = scope.enter(Box::pin(work)).await;
    let settled = settled(tried, &locked(&seen))?;
    Ok(Recorded {
        payload: serde_json::to_value(Stored(&payload))?,
        cancelled: settled.cancelled,
        follow_up: settled.follow_up,
    })
}

/// The step names of a step list, in order: each action's name, then `name#2`, `name#3`, … for
/// the same action further down (ADR 0005 D3). `cerebra:processing` records it when a run
/// starts (ADR 0008 D3).
fn plan(actions: impl Iterator<Item = &'static str>) -> Vec<String> {
    let mut names = Names::default();
    actions.map(|action| names.next("", action)).collect()
}

/// Check that `steps()` gave the list `cerebra:processing` recorded when the run started
/// (ADR 0008 D3). Laravel replays by step name and never compares the lists, so a list that
/// changed between advances would silently skip, repeat or reorder actions.
///
/// `strict` (debug builds) fails the run with an error naming the first step that differs; a
/// release build logs the same text as a warning and goes on, since Laravel itself treats some
/// changes, such as an added step, as safe. A run recorded before Cerebra recorded its list
/// (`null`) isn't checked.
fn stable(procedure: &str, run_id: Uuid, recorded: &Value, planned: &[String], strict: bool) -> laravel::Result<()> {
    let Ok(recorded) = serde_json::from_value::<Vec<String>>(recorded.clone()) else {
        return Ok(());
    };
    let Some(index) = (0..recorded.len().max(planned.len())).find(|&index| recorded.get(index) != planned.get(index))
    else {
        return Ok(());
    };
    let position = index + 1;
    let change = match (recorded.get(index), planned.get(index)) {
        (Some(was), Some(is)) => format!("step {position} was `{was}` when the run started and is `{is}` now"),
        (Some(was), None) => format!("step {position}, `{was}`, was removed"),
        (None, _) => format!("step {position}, `{}`, was added", planned[index]),
    };
    let message = format!(
        "the steps of the durable procedure `{procedure}` changed while run {run_id} was in flight: {change}. \
         `steps()` must return the same list on every replay; finish or cancel the runs in flight \
         before changing it (ADR 0005 D3)"
    );
    if strict {
        return Err(laravel::Error::msg(message));
    }
    tracing::warn!(target: crate::listeners::TARGET, procedure, run_id = %run_id, "{message}");
    Ok(())
}

/// A step's payload, restored from what it recorded.
fn restore<P: DeserializeOwned>(recorded: Value) -> laravel::Result<P> {
    Ok(serde_json::from_value::<Stored<P>>(recorded)?.0)
}

/// What a durable step records: the payload it left, encrypted, whether it cancelled the
/// procedure, and the redacted failure of its after-commit work, if any (ADR 0005 D4).
#[derive(Serialize, Deserialize)]
struct Recorded {
    payload: Value,
    #[serde(default)]
    cancelled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    follow_up: Option<FollowUp>,
}

/// A step's transaction committed, but its after-commit work failed: the step is recorded and
/// never runs again, and the run fails once every step has run, with `committed: true`, as a
/// plain run does (ADR 0005 D4).
#[derive(Debug, Clone, Serialize, Deserialize)]
struct FollowUp {
    status: u16,
    message: String,
}

/// The error a run fails with when after-commit work of its steps failed: its data is
/// committed.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct Committed(String);

/// How one try of an action ended: it returned, or it panicked or timed out, which `limited`
/// turns into an error.
enum Tried {
    Done(laravel::Result<Flow>),
    Interrupted(laravel::Error),
}

/// A try's outcome, as its step records it.
struct Settled {
    cancelled: bool,
    follow_up: Option<FollowUp>,
}

/// Run a try within the action's `timeout`. Cerebra applies the timeout itself, not Laravel,
/// so a try that times out still emits `ActionError` (ADR 0005 D6).
async fn limited(limit: Option<Duration>, work: Caught<'_>) -> Tried {
    let caught = match limit {
        Some(limit) => match tokio::time::timeout(limit, work).await {
            Ok(caught) => caught,
            Err(_) => {
                return Tried::Interrupted(laravel::Error::msg(format!(
                    "the step ran longer than its timeout of {}",
                    laravel::time::ExactDuration::from(limit)
                )));
            }
        },
        None => work.await,
    };
    match caught {
        Ok(result) => Tried::Done(result),
        Err(panic) => Tried::Interrupted(crate::caught::panicked("the step", &panic)),
    }
}

/// How long `span` is from now, as Laravel measures a step's timeout.
fn exact(span: laravel::time::ZonedDateTimeArithmetic) -> Duration {
    let now = laravel::now();
    now.checked_add(span)
        .ok()
        .and_then(|later| Duration::try_from(later.timestamp().duration_since(now.timestamp())).ok())
        .unwrap_or(Duration::MAX)
}

/// One advance of a durable run. Not generic, so one copy serves every payload type.
struct Driver<'r> {
    run: &'r Run,
    procedure: &'static str,
    queue: Option<&'static str>,
    run_id: Uuid,
    seen: Arc<Mutex<Secrets>>,
    names: Names,
    follow_ups: Vec<FollowUp>,
}

/// Step names, made unique as Laravel needs: an action's name, then `name#2`, `name#3`, … for
/// the same action further down the list (ADR 0005 D3).
#[derive(Default)]
struct Names(HashMap<String, u32>);

impl Names {
    /// The name of the next step for `action` under `prefix`: `action`, or `<prefix>/<action>`
    /// in a flattened nested procedure, then `#2`, `#3`, … for the same name further down.
    fn next(&mut self, prefix: &str, action: &str) -> String {
        let name = if prefix.is_empty() {
            action.to_owned()
        } else {
            format!("{prefix}/{action}")
        };
        let count = self.0.entry(name.clone()).or_insert(0);
        *count += 1;
        if *count == 1 { name } else { format!("{name}#{count}") }
    }
}

impl Level {
    /// The name of this procedure's own step `name`: `name`, or `<prefix>/<name>`.
    fn step(&self, name: &str) -> String {
        if self.prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{}/{name}", self.prefix)
        }
    }
}

/// One procedure of a durable run: the run's own, or a nested one it flattens (ADR 0010 D1).
struct Level {
    procedure: &'static str,
    run_id: Uuid,
    queue: Option<&'static str>,
    /// The step name its steps' names start with, `""` for the run's own procedure.
    prefix: String,
    /// The nested procedures it is inside, which aren't flattened again in it.
    ancestors: Vec<&'static str>,
}

impl<'r> Driver<'r> {
    fn new(run: &'r Run, procedure: &'static str, queue: Option<&'static str>, secrets: &Secrets) -> Self {
        Self {
            run,
            procedure,
            queue,
            run_id: run.id().to_string().parse().unwrap_or_default(),
            seen: Arc::new(Mutex::new(secrets.clone())),
            names: Names::default(),
            follow_ups: Vec::new(),
        }
    }

    /// Keep a recorded step's after-commit failure, to fail the run with once every step ran.
    fn follow(&mut self, follow_up: Option<FollowUp>) {
        self.follow_ups.extend(follow_up);
    }

    /// The step name of the next step for `action` at `prefix` (ADR 0005 D3, ADR 0010 D1).
    fn name(&mut self, prefix: &str, action: &str) -> String {
        self.names.next(prefix, action)
    }

    /// The run's own procedure, as a level.
    fn top(&self) -> Level {
        Level {
            procedure: self.procedure,
            run_id: self.run_id,
            queue: self.queue,
            prefix: String::new(),
            ancestors: vec![self.procedure],
        }
    }

    /// Add a replayed step's secrets to the run's.
    fn saw(&self, secrets: &Secrets) {
        locked(&self.seen).merge(secrets);
    }

    fn secrets(&self) -> Secrets {
        locked(&self.seen).clone()
    }

    /// What a step's work runs in: the run, its queue and its secrets. The step's key is read
    /// when the work starts, from inside Laravel's step.
    fn scope(&self, level: &Level) -> Scope {
        Scope {
            procedure: level.procedure,
            run_id: level.run_id,
            queue: level.queue,
            seen: Arc::clone(&self.seen),
        }
    }

    fn processing(&self) -> BoxFuture<'static, laravel::Result<()>> {
        let event = ProcedureProcessing {
            procedure: self.procedure,
            run_id: self.run_id,
            parent_run_id: None,
        };
        Box::pin(event.dispatch())
    }

    /// A step that only emits an event; replay doesn't emit it again. It has one try, so a
    /// failing listener fails the run at once, as in a plain run, instead of dispatching the
    /// event again to the listeners that succeeded. Its error, or panic, is redacted like an
    /// action's (ADR 0005 D2, D9). It records `record`, which a replay returns instead.
    async fn announce(
        &self,
        name: &str,
        event: BoxFuture<'_, laravel::Result<()>>,
        record: Value,
    ) -> laravel::Result<Value> {
        self.announce_in(&self.top(), name, event, record).await
    }

    /// [`announce`](Self::announce), as part of the procedure at `level`.
    async fn announce_in(
        &self,
        level: &Level,
        name: &str,
        event: BoxFuture<'_, laravel::Result<()>>,
        record: Value,
    ) -> laravel::Result<Value> {
        let seen = Arc::clone(&self.seen);
        let work = Box::pin(async move {
            let caught = Caught(Box::pin(async move { event.await.map(|()| Flow::Continue) })).await;
            announced(caught, &locked(&seen)).map(|()| record)
        });
        self.run.step(name, self.scope(level).enter(work)).tries(1).await
    }

    /// An action's step, with the action's retry and backoff, after a queued action's delay
    /// (ADR 0005 D5, D6). The timeout is applied by the work itself (`limited`).
    async fn step(
        &self,
        name: String,
        options: Durable,
        work: BoxFuture<'static, laravel::Result<Recorded>>,
    ) -> laravel::Result<Recorded> {
        if let Some(delay) = options.delay {
            let sleep = match delay().sleep() {
                Sleep::For(span) => self.run.sleep(span),
                Sleep::Until(time) => self.run.sleep_until(time),
            };
            sleep.named(format!("{name}:delay")).await?;
        }
        let mut step = self.run.step(name, work);
        if let Some(tries) = options.tries {
            step = step.tries(tries);
        }
        if let Some(backoff) = options.backoff {
            step = step.backoff(backoff());
        }
        step.await
    }

    /// Emit `ProcedureProcessed`, then fail the run if after-commit work of a step failed, as a
    /// plain run does once its transaction committed (ADR 0005 D4).
    async fn finish(&self) -> laravel::Result<()> {
        let event = ProcedureProcessed {
            procedure: self.procedure,
            run_id: self.run_id,
        };
        if let Err(error) = self.announce(FINISHED, Box::pin(event.dispatch()), Value::Null).await {
            return Err(self.fail(error).await);
        }
        match self.committed() {
            Ok(()) => Ok(()),
            Err(error) => self.follow_ups_failed(error).await,
        }
    }

    /// After-commit work of a step failed (ADR 0005 D4): the data is committed, but the work
    /// is lost with the process that registered it, so Cerebra can't redo it. The advance that
    /// first gets here records the `cerebra:follow-ups` step, which emits
    /// `ProcedureError { committed: true }`, and fails the run. A later advance replays that
    /// step from the journal instead of running it: the run, failed for this reason, was
    /// retried with `workflow:retry`, which acknowledges it, so the run completes (ADR 0010 D3).
    async fn follow_ups_failed(&self, error: laravel::Error) -> laravel::Result<()> {
        let secrets = self.secrets();
        let fresh = Arc::new(AtomicBool::new(false));
        let event = ProcedureError {
            procedure: self.procedure,
            run_id: self.run_id,
            status: error.status().as_u16(),
            message: secrets.redact(&error.to_string()),
            committed: true,
        };
        let (ran, reported) = (Arc::clone(&fresh), secrets.clone());
        let announced = async move {
            ran.store(true, Ordering::SeqCst);
            report(event.dispatch().await, &reported);
            Ok(())
        };
        self.announce(FOLLOW_UPS, Box::pin(announced), Value::Null).await?;
        if fresh.load(Ordering::SeqCst) {
            return Err(handed(error, &secrets));
        }
        tracing::info!(
            target: crate::listeners::TARGET,
            procedure = self.procedure,
            run_id = %self.run_id,
            "the failed after-commit work of the run was acknowledged by `workflow:retry`"
        );
        Ok(())
    }

    /// The after-commit failures of the steps, as one error, or none.
    fn committed(&self) -> laravel::Result<()> {
        let Some(first) = self.follow_ups.first() else {
            return Ok(());
        };
        let messages: Vec<&str> = self
            .follow_ups
            .iter()
            .map(|follow_up| follow_up.message.as_str())
            .collect();
        Err(laravel::Error::new(first.status, Committed(messages.join("; "))))
    }

    /// The run failed: emit `ProcedureError` in a step of its own when a step failed for good,
    /// and return the error redacted for Laravel's failed run.
    async fn fail(&self, error: laravel::Error) -> laravel::Error {
        self.announce_failure(&self.top(), &error).await;
        handed(error, &self.secrets())
    }

    /// Emit `ProcedureError` for the procedure at `level` when a step failed for good, in the
    /// step `<prefix>/cerebra:failure`, which is recorded as failed so that `workflow:retry`
    /// announces a later failure again (ADR 0008 D4).
    async fn announce_failure(&self, level: &Level, error: &laravel::Error) {
        let Some(failed_step) = error.downcast_ref::<StepFailed>().map(StepFailed::step) else {
            return;
        };
        let secrets = self.secrets();
        let event = ProcedureError {
            procedure: level.procedure,
            run_id: level.run_id,
            status: error.status().as_u16(),
            message: secrets.redact(&error.to_string()),
            // Every action of this procedure committed when the step that failed is its own
            // `cerebra:processed` (review m4).
            committed: failed_step == level.step(FINISHED),
        };
        let announced = async move {
            report(event.dispatch().await, &secrets);
            Err(laravel::Error::msg(ANNOUNCED))
        };
        let name = level.step(FAILED);
        // A failing listener is reported, as in a plain run; a panicking one fails this step,
        // redacted, and the run fails with its own error either way. The step itself always
        // fails, so Laravel records it as failed and `workflow:retry`, which deletes a run's
        // failed steps, lets the next failure announce itself again (ADR 0008 D4).
        let _ = self.announce_in(level, &name, Box::pin(announced), Value::Null).await;
    }
}

/// The context of one step's work.
struct Scope {
    procedure: &'static str,
    run_id: Uuid,
    queue: Option<&'static str>,
    seen: Arc<Mutex<Secrets>>,
}

impl Scope {
    /// Run `work` as part of the durable run, with the step's idempotency key (ADR 0005 D7).
    fn enter<'a, T: 'a>(self, work: BoxFuture<'a, T>) -> BoxFuture<'a, T> {
        Box::pin(async move {
            let key = laravel::workflow::current_step().key().to_owned();
            let run = CurrentRun {
                procedure: self.procedure.to_owned(),
                run_id: self.run_id,
                step_key: Some(key.clone()),
            };
            keyed_step(key, within(run, self.queue, self.seen, work)).await
        })
    }
}

/// An action's try as its step records it: whether it cancelled the procedure and whether its
/// after-commit work failed, or its error (or its panic, or its timeout) redacted for
/// Laravel's step record.
fn settled(tried: Tried, secrets: &Secrets) -> laravel::Result<Settled> {
    let error = match tried {
        Tried::Done(Ok(flow)) => {
            return Ok(Settled {
                cancelled: flow == Flow::Cancel,
                follow_up: None,
            });
        }
        // Committed: retrying would repeat the step's writes (ADR 0005 D4).
        Tried::Done(Err(error)) if error.is::<AfterCommitError>() => {
            return Ok(Settled {
                cancelled: false,
                follow_up: Some(FollowUp {
                    status: error.status().as_u16(),
                    message: secrets.redact(&format!("{error:#}")),
                }),
            });
        }
        Tried::Done(Err(error)) | Tried::Interrupted(error) => error,
    };
    Err(handed(error, secrets))
}

/// An event step's outcome, its error or panic redacted.
fn announced(caught: Result<laravel::Result<Flow>, String>, secrets: &Secrets) -> laravel::Result<()> {
    match caught {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(error)) => Err(handed(error, secrets)),
        Err(panic) => Err(handed(crate::caught::panicked("the step", &panic), secrets)),
    }
}

fn locked(seen: &Mutex<Secrets>) -> std::sync::MutexGuard<'_, Secrets> {
    seen.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A try finishes, runs past its timeout, or panics: all three from one test binary, since
    /// coverage counts the best single copy of a function (AGENTS.md, "Coverage notes").
    #[test]
    fn a_try_is_limited_and_caught() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("a runtime");
        runtime.block_on(async {
            let done = limited(None, Caught(Box::pin(async { Ok(Flow::Continue) }))).await;
            assert!(matches!(done, Tried::Done(Ok(Flow::Continue))));
            let slow = Caught(Box::pin(std::future::pending()));
            let slow = limited(Some(Duration::from_millis(1)), slow).await;
            assert!(matches!(&slow, Tried::Interrupted(error) if error.to_string().contains("timeout")));
            let panicking = Caught(Box::pin(async { panic!("a synthetic panic") }));
            let panicked = limited(Some(Duration::from_secs(60)), panicking).await;
            assert!(
                matches!(&panicked, Tried::Interrupted(error) if error.to_string() == "the step panicked: a synthetic panic")
            );
        });
    }

    fn checked(recorded: &Value, planned: &[&'static str], strict: bool) -> Result<(), String> {
        let planned = plan(planned.iter().copied());
        stable("orders.place", Uuid::nil(), recorded, &planned, strict).map_err(|error| error.to_string())
    }

    fn noop(_: &mut ()) -> crate::BoxFuture<'_, laravel::Result<Flow>> {
        Box::pin(std::future::ready(Ok(Flow::Continue)))
    }

    fn inner() -> crate::Steps<()> {
        vec![
            Step::__new("a", crate::StepKind::Action, noop),
            Step::__new("a", crate::StepKind::Action, noop),
        ]
    }

    /// A procedure nested in itself, as `steps![Looping]` would be.
    fn looping() -> crate::Steps<()> {
        vec![Step::__new("loop", crate::StepKind::Procedure, noop).__flatten(looping, None)]
    }

    #[test]
    fn nested_procedures_are_flattened_under_their_step_names() {
        let outer = vec![
            Step::__new("a", crate::StepKind::Action, noop),
            Step::__new("inner", crate::StepKind::Procedure, noop).__flatten(inner, None),
            Step::__new("inner", crate::StepKind::Procedure, noop).__flatten(inner, None),
        ];
        let mut flat = Vec::new();
        flat_plan(&outer, "", &mut Names::default(), &mut Vec::new(), &mut flat);
        assert_eq!(flat, ["a", "inner/a", "inner/a#2", "inner#2/a", "inner#2/a#2"]);
        let legacy = plan(outer.iter().map(Step::name));
        assert_eq!(legacy, ["a", "inner", "inner#2"]);

        drop(noop(&mut ()));
        // Review m2: the plan starts inside the run's own procedure, as the run does, so the
        // procedure `loop` nested in itself is one step, as it runs.
        let mut looped = Vec::new();
        flat_plan(&looping(), "", &mut Names::default(), &mut vec!["loop"], &mut looped);
        assert_eq!(looped, ["loop"], "a procedure isn't flattened inside itself");

        let nested = ["inner".to_owned(), "inner#2".to_owned()];
        let flattens = |list: &[&str]| {
            let list: Vec<String> = list.iter().map(|entry| (*entry).to_owned()).collect();
            flattens(Some(&list), &nested)
        };
        assert!(
            flattens(&["a", "inner/a", "inner/a#2", "inner#2/a"]),
            "started flattened"
        );
        assert!(!flattens(&["a", "inner", "inner#2"]), "started before flattening");
        // Review M1: an old run whose procedure changed since keeps its layout.
        assert!(!flattens(&["inner"]), "an old run, a step appended since");
        assert!(!flattens(&["x", "inner#2", "y"]), "an old run, steps changed around it");
        assert!(flattens(&["inner/a", "removed"]), "a flattened run that changed");
        assert!(
            !flattens(&["inner2/a", "inner"]),
            "a name merely starting like a nested one"
        );
        assert!(flattens(&["a", "b"]), "nothing nested was recorded");
        assert!(!super::flattens(None, &nested), "started before lists were recorded");
    }

    #[test]
    fn the_plan_names_repeated_actions_as_their_steps() {
        assert_eq!(plan(["a", "b", "a", "a"].into_iter()), ["a", "b", "a#2", "a#3"]);
    }

    #[test]
    fn an_unchanged_or_unrecorded_list_passes() {
        assert_eq!(checked(&json!(["a", "b", "a#2"]), &["a", "b", "a"], true), Ok(()));
        assert_eq!(checked(&Value::Null, &["a"], true), Ok(()), "recorded before v2");
    }

    #[test]
    fn a_changed_list_names_the_first_step_that_differs() {
        let error = checked(&json!(["a", "b", "c"]), &["a", "c", "b"], true).unwrap_err();
        assert!(error.contains("`orders.place` changed while run 00000000-0000-0000-0000-000000000000"));
        assert!(
            error.contains("step 2 was `b` when the run started and is `c` now"),
            "{error}"
        );
        let added = checked(&json!(["a"]), &["a", "b"], true).unwrap_err();
        assert!(added.contains("step 2, `b`, was added"), "{added}");
        let removed = checked(&json!(["a", "b"]), &["a"], true).unwrap_err();
        assert!(removed.contains("step 2, `b`, was removed"), "{removed}");
    }

    #[test]
    fn a_release_build_only_warns() {
        assert_eq!(checked(&json!(["a", "b"]), &["b", "a"], false), Ok(()));
    }
}
