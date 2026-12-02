//! Lifecycle events, PHP Brain's `Procedures\Events\*` and `Actions\Events\*`.
//!
//! Every event is `#[event(at_dispatch)]`: listeners run as soon as the event is dispatched,
//! even inside the procedure's database transaction, as they do in PHP. With Laravel Rust's
//! default (listeners after commit), the `Error` events of a failing run would be discarded
//! by its rollback (ADR 0001).
//!
//! Nothing in an event shows a secret (ADR 0002): action events carry the payload as a
//! redacted [`snapshot`](crate::Payload::snapshot), and error events carry the error's message
//! with every sensitive value of the payload replaced by `[redacted]`.

use laravel::event::Event;
use serde_json::Value;
use uuid::Uuid;

use crate::{DispatchOptions, Payload};

/// A procedure started.
#[derive(Debug, Clone, Event)]
#[event(at_dispatch)]
pub struct ProcedureProcessing {
    /// The procedure's name.
    pub procedure: &'static str,
    /// This run's ID (UUID v7).
    pub run_id: Uuid,
    /// The run of the procedure this one is nested in, if any.
    pub parent_run_id: Option<Uuid>,
}

/// A procedure finished every step it ran, or was cancelled.
#[derive(Debug, Clone, Event)]
#[event(at_dispatch)]
pub struct ProcedureProcessed {
    /// The procedure's name.
    pub procedure: &'static str,
    /// This run's ID.
    pub run_id: Uuid,
}

/// A procedure run returned an error.
///
/// The message is redacted with the payload's sensitive values (ADR 0002). The caller of `run`
/// gets the original, unredacted error.
#[derive(Debug, Clone, Event)]
#[event(at_dispatch)]
pub struct ProcedureError {
    /// The procedure's name.
    pub procedure: &'static str,
    /// This run's ID.
    pub run_id: Uuid,
    /// The error's HTTP status, such as `500`.
    pub status: u16,
    /// The error's message, with the payload's sensitive values replaced by `[redacted]`.
    pub message: String,
    /// Whether the procedure's transaction had committed before the failure.
    ///
    /// `false`: a step or the `ProcedureProcessing` listener failed and nothing was kept. `true`:
    /// every step ran and the data stayed, but follow-up work failed — an `after_commit`
    /// callback (the error is a `laravel::db::AfterCommitError`) or a `ProcedureProcessed`
    /// listener. Don't retry a committed run. Inside an enclosing transaction (a parent procedure,
    /// or the caller's own `db::transaction`), "committed" means released into that transaction,
    /// which can still roll back.
    pub committed: bool,
}

macro_rules! action_events {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {$(
        $(#[$doc])*
        #[derive(Debug, Clone, Event)]
        #[event(at_dispatch)]
        pub struct $name {
            /// The action's or nested procedure's name.
            pub action: &'static str,
            /// The procedure the step runs in, or `None` for a standalone action.
            pub procedure: Option<String>,
            /// That procedure's run ID.
            pub run_id: Option<Uuid>,
            /// The payload at that moment, with sensitive values shown as `[redacted]`.
            pub payload: Value,
        }

        impl $name {
            /// The event for `action` on `payload`, in the current run, if any.
            pub(crate) fn at<P: Payload>(action: &'static str, payload: &P) -> Self {
                let run = crate::current_run();
                Self {
                    action,
                    procedure: run.as_ref().map(|run| run.procedure.clone()),
                    run_id: run.map(|run| run.run_id),
                    payload: payload.snapshot(),
                }
            }
        }
    )*};
}

action_events! {
    /// An action is about to run.
    ActionProcessing,
    /// An action finished.
    ActionProcessed,
    /// A step's `run_if` returned `false`, so it didn't run.
    ActionSkipped,
    /// The procedure was cancelled before this step.
    ActionCancelled,
}

/// A queued action was handed to the queue (ADR 0004).
///
/// Inside a procedure's transaction the job is sent when the transaction commits and dropped if
/// it rolls back, so this event means "queued", not "sent". The action's `ActionProcessing`,
/// `ActionProcessed` or `ActionError` follow when a worker runs it, as part of the same run.
#[derive(Debug, Clone, Event)]
#[event(at_dispatch)]
pub struct ActionQueued {
    /// The action's name.
    pub action: &'static str,
    /// The procedure that queued it, or `None` for `<action>::dispatch` outside a procedure.
    pub procedure: Option<String>,
    /// That procedure's run ID.
    pub run_id: Option<Uuid>,
    /// The payload when it was queued, with sensitive values shown as `[redacted]`.
    pub payload: Value,
    /// The connection it was sent to, or `None` for the default connection.
    pub connection: Option<String>,
    /// The queue it was sent to, or `None` for the connection's default queue.
    pub queue: Option<String>,
}

impl ActionQueued {
    pub(crate) fn at<P: Payload>(action: &'static str, payload: &P, options: &DispatchOptions) -> Self {
        let ActionSkipped {
            action,
            procedure,
            run_id,
            payload,
        } = ActionSkipped::at(action, payload);
        Self {
            action,
            procedure,
            run_id,
            payload,
            connection: options.connection().map(str::to_owned),
            queue: options.queue().map(str::to_owned),
        }
    }
}

/// An action or nested procedure failed, or one of its event listeners did.
///
/// Like [`ProcedureError`], its message is redacted with the payload's sensitive values.
#[derive(Debug, Clone, Event)]
#[event(at_dispatch)]
pub struct ActionError {
    /// The action's or nested procedure's name.
    pub action: &'static str,
    /// The procedure the step runs in, or `None` for a standalone action.
    pub procedure: Option<String>,
    /// That procedure's run ID.
    pub run_id: Option<Uuid>,
    /// The payload at the failure, with sensitive values shown as `[redacted]`.
    pub payload: Value,
    /// The error's HTTP status, such as `500`.
    pub status: u16,
    /// The error's message, with the payload's sensitive values replaced by `[redacted]`.
    pub message: String,
}

impl ActionError {
    pub(crate) fn at<P: Payload>(
        action: &'static str,
        error: &laravel::Error,
        payload: &P,
        secrets: &crate::sensitive::Secrets,
    ) -> Self {
        let ActionSkipped {
            action,
            procedure,
            run_id,
            payload: snapshot,
        } = ActionSkipped::at(action, payload);
        Self {
            action,
            procedure,
            run_id,
            payload: snapshot,
            status: error.status().as_u16(),
            message: secrets.redact(&error.to_string()),
        }
    }
}
