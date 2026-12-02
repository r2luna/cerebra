use cerebra::prelude::*;
use laravel::{abort_with, db};
use serde::{Deserialize, Serialize};

use crate::chaos::{Action, Chaos};

#[derive(Debug, Clone, Serialize, Deserialize, laravel::validation::Validate, cerebra::Payload)]
pub struct DeletePayload {
    pub todo_id: i64,
    #[serde(default)]
    pub protected: Option<bool>,
}

#[cerebra::procedure(name = "todos.delete")]
pub struct DeleteTodo;

impl Procedure for DeleteTodo {
    type Payload = DeletePayload;

    fn steps() -> Steps<DeletePayload> {
        steps![check_protection, remove_todo]
    }
}

#[cerebra::action]
pub async fn check_protection(payload: &mut DeletePayload) -> laravel::Result<Flow> {
    Chaos::before(Action::CheckProtection).await?;
    let id = payload.todo_id;
    let outside = db::default_connection()?.outside_transaction();
    let protected = db::query!(outside, "SELECT protected FROM todos WHERE id = {id}")
        .select_one_as::<bool>()
        .await?
        .ok_or_else(|| abort_with(404, "The to-do was already deleted."))?;
    payload.protected = Some(protected);
    Ok(if protected { Flow::Cancel } else { Flow::Continue })
}

#[cerebra::action]
pub async fn remove_todo(payload: &DeletePayload) -> laravel::Result<()> {
    Chaos::before(Action::RemoveTodo).await?;
    let id = payload.todo_id;
    let deleted = db::query!("DELETE FROM todos WHERE id = {id} AND NOT protected")
        .delete()
        .await?;
    if deleted == 0 {
        return Err(abort_with(409, "The to-do was protected or deleted during this run."));
    }
    Ok(())
}
