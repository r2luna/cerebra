use cerebra::events::*;
use laravel::event::{Event, listener};

use crate::runs::{EventRecord, State};

macro_rules! record_action {
    ($listener:ident, $event:ident, $state:ident) => {
        #[listener]
        async fn $listener(event: Event<$event>) -> laravel::Result<()> {
            EventRecord {
                run_id: event.run_id.map(|id| id.to_string()),
                procedure: event.procedure.as_deref(),
                action: Some(event.action),
                payload: Some(&event.payload),
                ..EventRecord::new(State::$state)
            }
            .record()
            .await
        }
    };
}

record_action!(action_processing, ActionProcessing, Running);
record_action!(action_processed, ActionProcessed, Done);
record_action!(action_skipped, ActionSkipped, Skipped);
record_action!(action_cancelled, ActionCancelled, Cancelled);
record_action!(action_queued, ActionQueued, Queued);

#[listener]
async fn action_error(event: Event<ActionError>) -> laravel::Result<()> {
    EventRecord {
        run_id: event.run_id.map(|id| id.to_string()),
        procedure: event.procedure.as_deref(),
        action: Some(event.action),
        payload: Some(&event.payload),
        message: Some(&event.message),
        ..EventRecord::new(State::Failed)
    }
    .record()
    .await
}

#[listener]
async fn procedure_processing(event: Event<ProcedureProcessing>) -> laravel::Result<()> {
    EventRecord {
        run_id: Some(event.run_id.to_string()),
        parent_run_id: event.parent_run_id.map(|id| id.to_string()),
        procedure: Some(event.procedure),
        ..EventRecord::new(State::Running)
    }
    .record()
    .await
}

#[listener]
async fn procedure_processed(event: Event<ProcedureProcessed>) -> laravel::Result<()> {
    EventRecord {
        run_id: Some(event.run_id.to_string()),
        procedure: Some(event.procedure),
        ..EventRecord::new(State::Done)
    }
    .record()
    .await
}

#[listener]
async fn procedure_error(event: Event<ProcedureError>) -> laravel::Result<()> {
    EventRecord {
        run_id: Some(event.run_id.to_string()),
        procedure: Some(event.procedure),
        message: Some(&event.message),
        committed: Some(event.committed),
        ..EventRecord::new(State::Failed)
    }
    .record()
    .await
}
