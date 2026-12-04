//! The `snapshot_subscribers` action.

use laravel::model::update;

use crate::audience::procedures::announce_new_post::{AnnounceNewPostPayload, BATCHES};
use crate::audience::queries::confirmed_subscribers::confirmed_subscribers;
use crate::config::audience::Audience;
use crate::models::Announcement;

/// Fixes who is emailed: the confirmed subscribers now. The list is recorded with the step, so
/// a retry or a replay emails the same people, and someone who subscribes meanwhile isn't
/// added halfway. Sets the batch size so `BATCHES` steps are enough.
///
/// # Errors
///
/// The database's error.
#[cerebra::action]
pub async fn snapshot_subscribers(payload: &mut AnnounceNewPostPayload) -> laravel::Result<()> {
    let ids: Vec<i64> = confirmed_subscribers()
        .await?
        .into_iter()
        .map(|subscriber| subscriber.id)
        .collect();
    let configured = usize::try_from(laravel::config().section::<Audience>().batch_size)
        .unwrap_or(usize::MAX)
        .max(1);
    payload.batch_size = configured.max(ids.len().div_ceil(BATCHES));
    let mut announcement = Announcement::find_or_fail(payload.announcement_id).await?;
    update!(announcement {
        subscribers: i64::try_from(ids.len()).unwrap_or(i64::MAX),
        batch_size: i64::try_from(payload.batch_size).unwrap_or(i64::MAX),
    })
    .await?;
    payload.subscriber_ids = ids;
    payload.cursor = 0;
    Ok(())
}
