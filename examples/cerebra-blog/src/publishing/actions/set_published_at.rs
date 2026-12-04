//! The `set_published_at` action.

use laravel::model::update;

use crate::models::Post;
use crate::publishing::procedures::publish_post::PublishPostPayload;

/// Sets the post's `published_at`: now, or the requested time, which schedules it.
///
/// # Errors
///
/// A `404` when the post is gone; the database's error.
#[cerebra::action]
pub async fn set_published_at(payload: &mut PublishPostPayload) -> laravel::Result<()> {
    let mut post = Post::find_or_fail(payload.post_id.unwrap_or_default()).await?;
    let at = payload.publish_at.unwrap_or_else(|| laravel::now().timestamp());
    update!(post { published_at: Some(at) }).await?;
    payload.published_at = Some(at);
    Ok(())
}
