use std::path::PathBuf;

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

    // Laravel exposes retry as a command. Cerebra replays its journal to acknowledge follow-up failures.
    let status = tokio::process::Command::new(command_executable()?)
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

fn command_executable() -> std::io::Result<PathBuf> {
    // Cargo can replace the binary while the dev server is still running.
    if cfg!(target_os = "linux") && std::path::Path::new("/proc/self/exe").is_file() {
        return Ok(PathBuf::from("/proc/self/exe"));
    }
    std::env::current_exe()
}
