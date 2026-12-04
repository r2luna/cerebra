//! The `clear_published_at` action.

use laravel::model::update;
use laravel::time::Timestamp;

use crate::models::Post;
use crate::publishing::procedures::unpublish_post::UnpublishPostPayload;

/// Clears the post's `published_at`: it is a draft again.
///
/// # Errors
///
/// A `404` when the post is gone; the database's error.
#[cerebra::action]
pub async fn clear_published_at(payload: &mut UnpublishPostPayload) -> laravel::Result<()> {
    let mut post = Post::find_or_fail(payload.post_id.unwrap_or_default()).await?;
    update!(post {
        published_at: None::<Timestamp>
    })
    .await?;
    Ok(())
}
