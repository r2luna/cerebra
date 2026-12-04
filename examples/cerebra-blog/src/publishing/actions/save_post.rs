//! The `save_post` action.

use laravel::model::update;

use crate::models::Post;
use crate::publishing::procedures::update_post::UpdatePostPayload;

/// Saves the new title, body and slug.
///
/// # Errors
///
/// A `404` when the post is gone; the database's error.
#[cerebra::action]
pub async fn save_post(payload: &mut UpdatePostPayload) -> laravel::Result<()> {
    let mut post = Post::find_or_fail(payload.post_id.unwrap_or_default()).await?;
    let slug = payload.slug.clone().unwrap_or_else(|| post.slug.clone());
    update!(post {
        title: &payload.title,
        body: &payload.body,
        slug: &slug,
    })
    .await?;
    Ok(())
}
