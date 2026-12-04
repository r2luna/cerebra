//! The `start_announcement` action.

use laravel::model::{create, update};
use laravel::time::Timestamp;
use laravel::workflow::RunId;

use crate::audience::procedures::announce_new_post::{AnnounceNewPost, AnnounceNewPostPayload};
use crate::models::{Announcement, Post};
use crate::publishing::procedures::publish_post::PublishPostPayload;

/// Starts `AnnounceNewPost`, the durable run that emails the subscribers, for when the post goes
/// live: now, or at its scheduled time, as a delayed start. Starting inside the procedure's
/// transaction, the run is stored only if the publish commits.
///
/// A post that was announced already isn't announced again: re-publishing it starts nothing.
/// `AnnounceNewPost` checks again when it runs, which covers two starts racing, and a run whose
/// post was unpublished or rescheduled meanwhile.
///
/// # Errors
///
/// The database's or the workflow store's error.
#[cerebra::action]
pub async fn start_announcement(payload: &mut PublishPostPayload) -> laravel::Result<()> {
    let post = Post::find_or_fail(payload.post_id.unwrap_or_default()).await?;
    let announced = Announcement::query()
        .filter(Announcement::claimed_post_id.eq(post.id))
        .first()
        .await?;
    if announced.is_some() {
        payload.announcement_id = None;
        return Ok(());
    }
    let now = laravel::now().timestamp();
    let starts_at = post.published_at.filter(|at| *at > now).unwrap_or(now);
    let mut announcement = create!(Announcement {
        post_id: post.id,
        run_id: None::<RunId>,
        starts_at,
        claimed_post_id: None::<i64>,
        outcome: None::<String>,
        subscribers: 0,
        batch_size: 0,
        batches_done: 0,
        notified: 0,
        finished_at: None::<Timestamp>,
    })
    .await?;
    let run = AnnounceNewPostPayload {
        announcement_id: announcement.id,
        post_id: post.id,
        ..AnnounceNewPostPayload::default()
    };
    let run_id = AnnounceNewPost::start_with(
        run,
        |start| {
            if starts_at > now { start.delay(starts_at) } else { start }
        },
    )
    .await?;
    update!(announcement { run_id: Some(run_id) }).await?;
    payload.announcement_id = Some(announcement.id);
    Ok(())
}
