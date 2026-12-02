use cerebra::prelude::*;
use laravel::{abort_with, db};
use serde::{Deserialize, Serialize};

use crate::chaos::{Action, Chaos};

#[derive(Debug, Clone, Serialize, Deserialize, laravel::validation::Validate, cerebra::Payload)]
pub struct CompletePayload {
    pub todo_id: i64,
    #[serde(default)]
    pub title: Option<String>,
}

#[cerebra::procedure(durable, name = "todos.complete")]
pub struct CompleteTodo;

impl Procedure for CompleteTodo {
    type Payload = CompletePayload;

    fn steps() -> Steps<CompletePayload> {
        steps![prepare_completion, mark_complete]
    }
}

#[cerebra::action(tries = 1)]
pub async fn prepare_completion(payload: &mut CompletePayload) -> laravel::Result<()> {
    Chaos::before(Action::PrepareCompletion).await?;
    let id = payload.todo_id;
    payload.title = Some(
        db::query!("SELECT title FROM todos WHERE id = {id}")
            .select_one_as::<String>()
            .await?
            .ok_or_else(|| abort_with(404, "The to-do was deleted."))?,
    );
    Ok(())
}

// Cerebra turns the queued step's delay into a recorded workflow sleep.
#[cerebra::action(queued, delay = 6.seconds(), tries = 1)]
pub async fn mark_complete(payload: &CompletePayload) -> laravel::Result<()> {
    let settings = Chaos::before(Action::MarkComplete).await?;
    let id = payload.todo_id;
    let changed = db::query!("UPDATE todos SET completed = TRUE WHERE id = {id}")
        .update()
        .await?;
    if changed == 0 {
        return Err(abort_with(404, "The to-do was deleted."));
    }
    if settings.fail_after_commit {
        db::after_commit(|| async { Err(abort_with(503, "The completion follow-up failed after commit.")) }).await?;
    }
    Ok(())
}
