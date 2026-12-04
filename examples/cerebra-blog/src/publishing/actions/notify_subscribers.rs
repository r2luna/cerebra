//! The `notify_subscribers` action.

use crate::publishing::procedures::publish_post::PublishPostPayload;

/// Tells the blog's subscribers about a published post. Queued: a worker runs it after the
/// procedure's transaction commits, so a rolled-back publish notifies no one. This demo logs
/// the notification instead of sending mail.
#[cerebra::action(queued, tries = 3)]
#[allow(
    clippy::unused_async,
    reason = "an action is an `async fn`; a real one would send mail"
)]
pub async fn notify_subscribers(payload: &PublishPostPayload) {
    tracing::info!(
        slug = payload.slug.as_deref().unwrap_or_default(),
        published_at = ?payload.published_at,
        "notifying subscribers of a new post"
    );
}
