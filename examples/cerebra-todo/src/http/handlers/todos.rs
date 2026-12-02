use cerebra::SensitiveString;
use laravel::inertia::{self, Inertia, Page, props};
use laravel::prelude::*;

use crate::chaos::{Action, Chaos};
use crate::models::todo;
use crate::procedures::create::{CreatePayload, CreateTodo};
use crate::procedures::delete::{DeletePayload, DeleteTodo};
use crate::runs;

pub async fn index() -> Page {
    inertia::render(
        "Todos",
        props! {
            todos => inertia::lazy(todo::list),
            events => inertia::lazy(runs::recent),
            workers => inertia::lazy(runs::workers),
            now => inertia::lazy(async || laravel::now().timestamp().as_millisecond()),
            chaos => inertia::lazy(Chaos::load),
            plans => runs::procedure_plans(),
            actions => Action::ALL.map(Action::key),
        },
    )
}

#[laravel::input]
#[validate(anyone)]
pub struct CreateTodoInput {
    #[validate(required, max_length(120))]
    pub title: String,
    #[validate(max_length(120))]
    pub secret_note: Option<SensitiveString>,
    #[serde(default)]
    pub allow_duplicate: bool,
}

pub async fn store(inertia: Inertia, Valid(input): Valid<CreateTodoInput>) -> impl IntoResponse {
    let result = CreateTodo::run(CreatePayload {
        title: input.title,
        secret_note: input.secret_note,
        allow_duplicate: input.allow_duplicate,
        todo_id: None,
    })
    .await;
    if result.is_err() {
        inertia.flash("notice", "Creation failed. See the run for details.");
    }
    inertia.back()
}

pub async fn destroy(Params(id): Params<i64>, inertia: Inertia) -> impl IntoResponse {
    match DeleteTodo::run(DeletePayload {
        todo_id: id,
        protected: None,
    })
    .await
    {
        Ok(payload) if payload.protected == Some(true) => {
            inertia.flash("notice", "Deletion cancelled. This to-do is protected.");
        }
        Err(_) => {
            inertia.flash("notice", "Deletion failed. See the run for details.");
        }
        Ok(_) => {}
    }
    inertia.back()
}
