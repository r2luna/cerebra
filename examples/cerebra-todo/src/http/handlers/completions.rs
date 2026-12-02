use laravel::inertia::Inertia;
use laravel::prelude::*;
use laravel::workflow::{self, RunId};

use crate::procedures::complete::{CompletePayload, CompleteTodo, CompleteTodoWorkflow};

pub async fn store(Params(id): Params<i64>, inertia: Inertia) -> laravel::Result<impl IntoResponse> {
    CompleteTodo::start_with(
        CompletePayload {
            todo_id: id,
            title: None,
        },
        |start| start.unique(format!("todos.complete.{id}")),
    )
    .await?;
    Ok(inertia.back())
}

pub async fn retry(Params(id): Params<RunId>, inertia: Inertia) -> laravel::Result<impl IntoResponse> {
    use laravel::workflow::Workflow as _;

    let run = workflow::find(id)
        .await?
        .filter(|run| run.workflow() == CompleteTodoWorkflow::NAME)
        .ok_or_else(|| laravel::abort(404))?;
    if run.status() != workflow::Status::Failed || run.purged() {
        inertia.flash("notice", "This run is no longer available to retry.");
        return Ok(inertia.back());
    }

    // Laravel exposes retry as a command. It also clears Cerebra's failed follow-up marker.
    let status = tokio::process::Command::new(std::env::current_exe()?)
        .args(["workflow:retry", &id.to_string()])
        .status()
        .await?;
    if status.success() {
        inertia.flash("notice", "Retry queued from the failed workflow step.");
    } else {
        inertia.flash(
            "notice",
            "The run could not be retried. Check its current workflow state.",
        );
    }
    Ok(inertia.back())
}
