use cerebra::SensitiveString;
use cerebra::prelude::*;
use laravel::{abort_with, db};
use serde::{Deserialize, Serialize};

use crate::chaos::{Action, Chaos};
use crate::runs;

#[derive(Debug, Clone, Serialize, Deserialize, laravel::validation::Validate, cerebra::Payload)]
pub struct CreatePayload {
    #[validate(required, max_length(120))]
    pub title: String,
    pub secret_note: Option<SensitiveString>,
    #[serde(default)]
    pub allow_duplicate: bool,
    #[serde(default)]
    pub todo_id: Option<i64>,
}

#[cerebra::procedure(name = "todos.create")]
pub struct CreateTodo;

impl Procedure for CreateTodo {
    type Payload = CreatePayload;

    fn steps() -> Steps<CreatePayload> {
        steps![PrepareTodo, insert_todo, notify]
    }
}

#[cerebra::procedure(name = "todos.prepare")]
pub struct PrepareTodo;

impl Procedure for PrepareTodo {
    type Payload = CreatePayload;

    fn steps() -> Steps<CreatePayload> {
        steps![
            normalize_title,
            check_duplicate.run_if(|payload| !payload.allow_duplicate)
        ]
    }
}

#[cerebra::action]
pub async fn normalize_title(payload: &mut CreatePayload) -> laravel::Result<()> {
    Chaos::before(Action::NormalizeTitle).await?;
    payload.title = payload.title.split_whitespace().collect::<Vec<_>>().join(" ");
    if payload.title.is_empty() {
        return Err(abort_with(422, "Enter a to-do title."));
    }
    Ok(())
}

#[cerebra::action]
pub async fn check_duplicate(payload: &CreatePayload) -> laravel::Result<()> {
    Chaos::before(Action::CheckDuplicate).await?;
    let title = &payload.title;
    let outside = db::default_connection()?.outside_transaction();
    let duplicate = db::query!(
        outside,
        "SELECT id FROM todos WHERE lower(title) = lower({title}) LIMIT 1"
    )
    .select_one_as::<i64>()
    .await?;
    if duplicate.is_some() {
        return Err(abort_with(409, "A to-do already has that title."));
    }
    Ok(())
}

#[cerebra::action]
pub async fn insert_todo(payload: &mut CreatePayload) -> laravel::Result<()> {
    Chaos::before(Action::InsertTodo).await?;
    let title = &payload.title;
    let allow_duplicate = payload.allow_duplicate;
    // The preflight check is visible as its own action. Recheck when inserting for concurrent creates.
    payload.todo_id = db::query!(
        "INSERT INTO todos (title) SELECT {title}
         WHERE {allow_duplicate} OR NOT EXISTS (SELECT 1 FROM todos WHERE lower(title) = lower({title}))
         RETURNING id"
    )
    .select_one_as()
    .await?;
    if payload.todo_id.is_none() {
        return Err(abort_with(409, "A to-do already has that title."));
    }
    Ok(())
}

#[cerebra::action(queued, delay = 4.seconds(), tries = 3, backoff = [3.seconds(), 6.seconds()])]
pub async fn notify(payload: &CreatePayload) -> laravel::Result<()> {
    let settings = Chaos::before(Action::Notify).await?;
    let id = payload
        .todo_id
        .ok_or_else(|| abort_with(422, "The notification requires a to-do ID."))?;
    if settings.notify_failures > 0 {
        let attempt = runs::notify_attempt().await?;
        if attempt <= i64::from(settings.notify_failures) {
            let note = payload.secret_note.as_ref().map_or("(empty)", SensitiveString::expose);
            return Err(abort_with(
                503,
                format!("Notification attempt {attempt} failed. Demo note: {note}"),
            ));
        }
    }
    db::query!("UPDATE todos SET notified = TRUE WHERE id = {id}")
        .update()
        .await?;
    Ok(())
}
