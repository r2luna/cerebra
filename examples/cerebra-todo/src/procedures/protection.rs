use cerebra::prelude::*;
use laravel::{abort_with, db};
use serde::{Deserialize, Serialize};

use crate::chaos::{Action, Chaos};

#[derive(Debug, Clone, Serialize, Deserialize, laravel::validation::Validate, cerebra::Payload)]
pub struct ProtectionPayload {
    pub todo_id: i64,
    pub protected: bool,
}

#[cerebra::procedure(name = "todos.protect")]
pub struct ProtectTodo;

impl Procedure for ProtectTodo {
    type Payload = ProtectionPayload;

    fn steps() -> Steps<ProtectionPayload> {
        steps![set_protection]
    }
}

#[cerebra::action]
pub async fn set_protection(payload: &ProtectionPayload) -> laravel::Result<()> {
    Chaos::before(Action::SetProtection).await?;
    let ProtectionPayload { todo_id, protected } = *payload;
    let changed = db::query!("UPDATE todos SET protected = {protected} WHERE id = {todo_id}")
        .update()
        .await?;
    if changed == 0 {
        return Err(abort_with(404, "The to-do was deleted."));
    }
    Ok(())
}
