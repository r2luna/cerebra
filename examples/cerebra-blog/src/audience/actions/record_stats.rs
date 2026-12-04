//! The `record_stats` action.

use laravel::model::update;

use crate::audience::procedures::announce_new_post::AnnounceNewPostPayload;
use crate::models::announcement::ANNOUNCED;
use crate::models::delivery::{ANNOUNCEMENT, SENT};
use crate::models::{Announcement, Delivery};

/// Records what the run did: how many subscribers got the post, counted from the Outbox, which
/// holds every email exactly once.
///
/// # Errors
///
/// The database's error.
#[cerebra::action]
pub async fn record_stats(payload: &mut AnnounceNewPostPayload) -> laravel::Result<()> {
    let notified = Delivery::query()
        .filter(Delivery::post_id.eq(payload.post_id) & Delivery::kind.eq(ANNOUNCEMENT) & Delivery::status.eq(SENT))
        .count()
        .await?;
    let mut announcement = Announcement::find_or_fail(payload.announcement_id).await?;
    update!(announcement {
        outcome: Some(ANNOUNCED),
        notified: i64::try_from(notified).unwrap_or(i64::MAX),
        finished_at: Some(laravel::now().timestamp()),
    })
    .await?;
    Ok(())
}
