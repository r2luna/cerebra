//! The `delete_post_row` action.

use crate::models::Post;
use crate::publishing::procedures::delete_post::DeletePostPayload;

/// Deletes the post's row.
///
/// # Errors
///
/// A `404` when the post is gone; the database's error.
#[cerebra::action]
pub async fn delete_post_row(payload: &mut DeletePostPayload) -> laravel::Result<()> {
    Post::find_or_fail(payload.post_id.unwrap_or_default())
        .await?
        .delete()
        .await?;
    Ok(())
}
