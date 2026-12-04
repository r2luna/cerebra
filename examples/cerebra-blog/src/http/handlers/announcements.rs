//! The admin's Announcements page: each run of the durable `AnnounceNewPost`, read from the
//! `announcements` table and from Laravel's workflow store (status, steps, tries, errors), and
//! the Retry button of a failed run.

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::workflow::{self, RunId, Status};
use serde::Serialize;

use crate::models::{Announcement, Post};

#[derive(Serialize)]
pub struct Run {
    pub id: i64,
    pub post: Option<String>,
    pub run_id: Option<RunId>,
    /// The workflow run's status: `pending`, `running`, `waiting`, `completed`, `failed`,
    /// `cancelled`, or `unknown` once pruned.
    pub status: String,
    pub starts_at: Timestamp,
    pub outcome: Option<String>,
    pub subscribers: i64,
    pub batch_size: i64,
    pub notified: i64,
    pub batches_done: i64,
    pub error: Option<String>,
    pub steps: Vec<RunStep>,
    pub finished_at: Option<Timestamp>,
}

#[derive(Serialize)]
pub struct RunStep {
    pub name: String,
    pub status: String,
    pub tries: u32,
    pub error: Option<String>,
}

pub async fn index() -> laravel::Result<Page> {
    let announcements = Announcement::query()
        .order_by(Announcement::id.desc())
        .limit(50)
        .get()
        .await?;
    let mut runs = Vec::with_capacity(announcements.len());
    for announcement in announcements {
        runs.push(run(announcement).await?);
    }
    Ok(inertia::render("admin/Announcements", props! { runs }))
}

async fn run(announcement: Announcement) -> laravel::Result<Run> {
    let post = Post::find(announcement.post_id).await?.map(|post| post.title);
    let info = match announcement.run_id {
        Some(id) => workflow::find(id).await?,
        None => None,
    };
    let status = info
        .as_ref()
        .map_or_else(|| "unknown".to_owned(), |info| label(&info.status()));
    let steps: Vec<RunStep> = info
        .as_ref()
        .map(|info| {
            info.steps()
                .iter()
                .map(|step| RunStep {
                    name: step.name().to_owned(),
                    status: label(&step.status()),
                    tries: step.tries(),
                    error: step.error().map(str::to_owned),
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Run {
        id: announcement.id,
        post,
        run_id: announcement.run_id,
        status,
        starts_at: announcement.starts_at,
        outcome: announcement.outcome,
        subscribers: announcement.subscribers,
        batch_size: announcement.batch_size,
        notified: announcement.notified,
        batches_done: announcement.batches_done,
        error: info.and_then(|info| info.error().map(str::to_owned)),
        steps,
        finished_at: announcement.finished_at,
    })
}

/// A status as the store writes it, such as `completed`.
fn label(status: &impl Serialize) -> String {
    serde_json::to_value(status)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_else(|| "unknown".to_owned())
}

/// Retry a failed run with Laravel's `workflow:retry`: the store resets the failed step
/// (earlier steps stay recorded) and queues an advance, which a worker runs from that step.
/// Laravel Rust 0.1.4 offers retrying only as that command, so this runs it, as
/// `cerebra-todo` does.
pub async fn retry(Params(id): Params<i64>) -> laravel::Result<Redirect> {
    let announcement = Announcement::find_or_fail(id).await?;
    let run_id = announcement.run_id.ok_or_else(|| laravel::abort(404))?;
    let failed = workflow::find(run_id)
        .await?
        .is_some_and(|run| run.status() == Status::Failed);
    let retried = failed
        && tokio::process::Command::new(console()?)
            .args(["workflow:retry", &run_id.to_string()])
            .status()
            .await?
            .success();
    inertia::flash(
        "status",
        match (failed, retried) {
            (true, true) => "Retrying the announcement from the step that failed.",
            (true, false) => "The run couldn't be retried: see `workflow:show` for its state.",
            (false, _) => "Only a failed announcement can be retried.",
        },
    )?;
    Ok(Redirect::back())
}

/// The application's own binary, which runs its console commands.
fn console() -> std::io::Result<std::path::PathBuf> {
    // Cargo can replace the binary while `laravel dev` still runs it.
    let running = std::path::Path::new("/proc/self/exe");
    if running.is_file() {
        return Ok(running.to_path_buf());
    }
    std::env::current_exe()
}
