use laravel::db;
use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::Value;

use crate::procedures::create::notify;

pub(crate) enum State {
    Running,
    Done,
    Skipped,
    Cancelled,
    Queued,
    Failed,
}

pub(crate) struct EventRecord<'a> {
    pub run_id: Option<String>,
    pub parent_run_id: Option<String>,
    pub procedure: Option<&'a str>,
    pub action: Option<&'a str>,
    pub payload: Option<&'a Value>,
    pub message: Option<&'a str>,
    pub committed: Option<bool>,
    pub state: State,
}

impl EventRecord<'_> {
    pub const fn new(state: State) -> Self {
        Self {
            run_id: None,
            parent_run_id: None,
            procedure: None,
            action: None,
            payload: None,
            message: None,
            committed: None,
            state,
        }
    }

    pub async fn record(self) -> laravel::Result<()> {
        let events = db::connection("events")?;
        let Self {
            run_id,
            parent_run_id,
            procedure,
            action,
            payload,
            message,
            committed,
            state,
        } = self;
        let state = match state {
            State::Running => "running",
            State::Done => "done",
            State::Skipped => "skipped",
            State::Cancelled => "cancelled",
            State::Queued => "queued",
            State::Failed => "failed",
        };
        let payload = payload.map(Value::to_string);
        let occurred_ms = laravel::now().timestamp().as_millisecond();

        db::query!(
            events,
            "INSERT INTO procedure_events
             (run_id, parent_run_id, procedure, action, state, occurred_ms, payload, message, committed)
             VALUES (
                 {run_id},
                 coalesce({parent_run_id}, (
                     SELECT parent_run_id FROM procedure_events
                     WHERE run_id = {run_id} AND action IS NULL AND state = 'running'
                     ORDER BY id LIMIT 1
                 )),
                 {procedure}, {action}, {state}, {occurred_ms}, {payload}, {message}, {committed}
             )"
        )
        .insert()
        .await?;
        Ok(())
    }
}

#[derive(Debug, db::FromRow, Serialize)]
pub struct RecordedEvent {
    pub id: i64,
    pub run_id: String,
    pub parent_run_id: Option<String>,
    pub procedure: String,
    pub action: Option<String>,
    pub state: String,
    pub occurred_ms: i64,
    #[db(json)]
    pub payload: Option<Value>,
    pub message: Option<String>,
    pub committed: Option<bool>,
}

pub async fn recent() -> laravel::Result<Vec<RecordedEvent>> {
    let events = db::connection("events")?;
    db::query!(
        events,
        "WITH RECURSIVE
         roots AS (
             SELECT run_id FROM procedure_events
             WHERE parent_run_id IS NULL AND action IS NULL AND state = 'running'
             ORDER BY id DESC LIMIT 12
         ),
         tree(run_id) AS (
             SELECT run_id FROM roots
             UNION
             SELECT event.run_id FROM procedure_events AS event
             JOIN tree ON event.parent_run_id = tree.run_id
             WHERE event.action IS NULL AND event.state = 'running'
         )
         SELECT event.* FROM procedure_events AS event
         JOIN tree ON event.run_id = tree.run_id ORDER BY event.id"
    )
    .select_as()
    .await
}

pub(crate) async fn notify_attempt() -> laravel::Result<i64> {
    let Some(run) = cerebra::current_run() else {
        return Ok(1);
    };
    let run_id = run.run_id.to_string();
    let action = notify::step().name();
    let events = db::connection("events")?;
    Ok(db::query!(
        events,
        "SELECT count(*) FROM procedure_events
         WHERE run_id = {run_id} AND action = {action} AND state = 'running'"
    )
    .select_one_as::<i64>()
    .await?
    .unwrap_or(0)
    .max(1))
}

#[derive(db::FromRow, Serialize)]
pub struct PendingJob {
    id: i64,
    name: Option<String>,
    queue: String,
    attempts: i64,
    reserved_at: Option<Timestamp>,
    available_at: Timestamp,
}

#[derive(db::FromRow, Serialize)]
pub struct FailedJob {
    id: i64,
    name: Option<String>,
    queue: String,
    failed_at: Timestamp,
}

#[derive(db::FromRow, Serialize)]
pub struct DurableRun {
    id: String,
    workflow: String,
    status: String,
    created_at: Timestamp,
    wake_at: Option<Timestamp>,
    purged: bool,
}

#[derive(db::FromRow, Serialize)]
pub struct DurableStep {
    id: i64,
    run_id: String,
    kind: String,
    name: String,
    status: String,
    tries: i64,
    started_at: Timestamp,
    finished_at: Option<Timestamp>,
}

#[derive(Serialize)]
pub struct WorkerState {
    pending: Vec<PendingJob>,
    failed: Vec<FailedJob>,
    durable: Vec<DurableRun>,
    durable_steps: Vec<DurableStep>,
}

pub async fn workers() -> laravel::Result<WorkerState> {
    let pending = db::query!(
        "SELECT id, queue, attempts, reserved_at, available_at,
                CASE WHEN json_valid(payload)
                     THEN coalesce(json_extract(payload, '$.display_name'), json_extract(payload, '$.job'))
                END AS name
         FROM jobs ORDER BY available_at, id LIMIT 12"
    )
    .select_as()
    .await?;
    let failed = db::query!(
        "SELECT id, queue, failed_at,
                CASE WHEN json_valid(payload)
                     THEN coalesce(json_extract(payload, '$.display_name'), json_extract(payload, '$.job'))
                END AS name
         FROM failed_jobs ORDER BY id DESC LIMIT 12"
    )
    .select_as()
    .await?;
    let durable = db::query!(
        "SELECT id, workflow, status, created_at, wake_at, purge_data AS purged
         FROM workflow_runs ORDER BY id DESC LIMIT 12"
    )
    .select_as()
    .await?;
    let durable_steps = db::query!(
        "SELECT id, run_id, kind, name, status, tries, started_at, finished_at
         FROM workflow_steps WHERE run_id IN (
             SELECT id FROM workflow_runs ORDER BY id DESC LIMIT 12
         )
         ORDER BY id"
    )
    .select_as()
    .await?;
    Ok(WorkerState {
        pending,
        failed,
        durable,
        durable_steps,
    })
}

#[derive(Serialize)]
pub struct ProcedurePlan {
    pub name: &'static str,
    pub label: &'static str,
    pub steps: Vec<&'static str>,
}

pub fn procedure_plans() -> Vec<ProcedurePlan> {
    cerebra::registry::procedures()
        .into_iter()
        .map(|procedure| ProcedurePlan {
            name: procedure.path,
            label: procedure.name,
            steps: (procedure.steps)().into_iter().map(|step| step.name).collect(),
        })
        .collect()
}
