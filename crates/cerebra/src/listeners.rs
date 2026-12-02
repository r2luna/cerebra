//! Log listeners for every lifecycle event: PHP Brain's `LogEventListener`s, through `tracing`.
//!
//! The provider discovers them (`app.events().discover`); each one checks
//! [`CerebraConfig::log`](crate::CerebraConfig) first, Brain's `brain.log` (ADR 0006 D3). They
//! log only what the events carry, which is already safe: redacted payload snapshots and
//! redacted error messages (ADR 0002). Error events log at `error`, every other event at
//! `info`, as Brain does.

use laravel::config::Section;
use laravel::event::{Event, listener};
use serde_json::Value;
use uuid::Uuid;

use crate::CerebraConfig;
use crate::events::{
    ActionCancelled, ActionError, ActionProcessed, ActionProcessing, ActionQueued, ActionSkipped, ProcedureError,
    ProcedureProcessed, ProcedureProcessing,
};

/// The `tracing` target of Cerebra's log lines.
pub const TARGET: &str = "cerebra";

/// One log line: Brain's message, `(id: <run id>) <Kind> Event: <event type>`, and its context.
#[derive(Default)]
struct Line<'a> {
    kind: &'static str,
    event: &'static str,
    run_id: Option<Uuid>,
    procedure: Option<&'a str>,
    action: Option<&'a str>,
    payload: Option<&'a Value>,
    parent_run_id: Option<Uuid>,
    status: Option<u16>,
    message: Option<&'a str>,
    committed: Option<bool>,
    connection: Option<&'a str>,
    queue: Option<&'a str>,
}

impl Line<'_> {
    fn procedure(event: &'static str) -> Self {
        Self {
            kind: "Procedure",
            event,
            ..Self::default()
        }
    }

    fn action(event: &'static str) -> Self {
        Self {
            kind: "Action",
            event,
            ..Self::default()
        }
    }

    /// Write the line at `info`, or at `error` for an error event. Fields that the event doesn't
    /// have are empty.
    fn write(&self, error: bool) {
        let text = |value: Option<&str>| value.unwrap_or_default().to_owned();
        let shown = |value: Option<String>| value.unwrap_or_default();
        let run_id = shown(self.run_id.map(|id| id.to_string()));
        let message = format!("(id: {run_id}) {} Event: {}", self.kind, self.event);
        let procedure = text(self.procedure);
        let action = text(self.action);
        let payload = shown(self.payload.map(ToString::to_string));
        let parent_run_id = shown(self.parent_run_id.map(|id| id.to_string()));
        let status = shown(self.status.map(|status| status.to_string()));
        let error_message = text(self.message);
        let committed = shown(self.committed.map(|committed| committed.to_string()));
        let connection = text(self.connection);
        let queue = text(self.queue);
        let timestamp = laravel::now().strftime("%Y-%m-%d %H:%M:%S").to_string();
        if error {
            tracing::error!(
                target: TARGET,
                run_id, procedure, action, payload, parent_run_id, status,
                error = error_message, committed, connection, queue, timestamp,
                "{message}"
            );
        } else {
            tracing::info!(
                target: TARGET,
                run_id, procedure, action, payload, parent_run_id, status,
                error = error_message, committed, connection, queue, timestamp,
                "{message}"
            );
        }
    }
}

macro_rules! action_line {
    ($event:ident, $type:ty) => {
        Line {
            run_id: $event.run_id,
            procedure: $event.procedure.as_deref(),
            action: Some($event.action),
            payload: Some(&$event.payload),
            ..Line::action(::std::any::type_name::<$type>())
        }
    };
}

/// Logs `ProcedureProcessing`.
#[listener]
pub async fn log_procedure_processing(event: Event<ProcedureProcessing>, config: Section<CerebraConfig>) {
    if config.log {
        Line {
            run_id: Some(event.run_id),
            procedure: Some(event.procedure),
            parent_run_id: event.parent_run_id,
            ..Line::procedure(std::any::type_name::<ProcedureProcessing>())
        }
        .write(false);
    }
}

/// Logs `ProcedureProcessed`.
#[listener]
pub async fn log_procedure_processed(event: Event<ProcedureProcessed>, config: Section<CerebraConfig>) {
    if config.log {
        Line {
            run_id: Some(event.run_id),
            procedure: Some(event.procedure),
            ..Line::procedure(std::any::type_name::<ProcedureProcessed>())
        }
        .write(false);
    }
}

/// Logs `ProcedureError`, at `error`.
#[listener]
pub async fn log_procedure_error(event: Event<ProcedureError>, config: Section<CerebraConfig>) {
    if config.log {
        Line {
            run_id: Some(event.run_id),
            procedure: Some(event.procedure),
            status: Some(event.status),
            message: Some(&event.message),
            committed: Some(event.committed),
            ..Line::procedure(std::any::type_name::<ProcedureError>())
        }
        .write(true);
    }
}

/// Logs `ActionProcessing`.
#[listener]
pub async fn log_action_processing(event: Event<ActionProcessing>, config: Section<CerebraConfig>) {
    if config.log {
        action_line!(event, ActionProcessing).write(false);
    }
}

/// Logs `ActionProcessed`.
#[listener]
pub async fn log_action_processed(event: Event<ActionProcessed>, config: Section<CerebraConfig>) {
    if config.log {
        action_line!(event, ActionProcessed).write(false);
    }
}

/// Logs `ActionSkipped`.
#[listener]
pub async fn log_action_skipped(event: Event<ActionSkipped>, config: Section<CerebraConfig>) {
    if config.log {
        action_line!(event, ActionSkipped).write(false);
    }
}

/// Logs `ActionCancelled`.
#[listener]
pub async fn log_action_cancelled(event: Event<ActionCancelled>, config: Section<CerebraConfig>) {
    if config.log {
        action_line!(event, ActionCancelled).write(false);
    }
}

/// Logs `ActionQueued`, with its connection and queue.
#[listener]
pub async fn log_action_queued(event: Event<ActionQueued>, config: Section<CerebraConfig>) {
    if config.log {
        Line {
            connection: event.connection.as_deref(),
            queue: event.queue.as_deref(),
            ..action_line!(event, ActionQueued)
        }
        .write(false);
    }
}

/// Logs `ActionError`, at `error`.
#[listener]
pub async fn log_action_error(event: Event<ActionError>, config: Section<CerebraConfig>) {
    if config.log {
        Line {
            status: Some(event.status),
            message: Some(&event.message),
            ..action_line!(event, ActionError)
        }
        .write(true);
    }
}
