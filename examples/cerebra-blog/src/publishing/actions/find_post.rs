//! The `find_post` action.

use crate::models::Post;
use crate::publishing::Targeted;
use crate::publishing::procedures::delete_post::DeletePostPayload;
use crate::publishing::procedures::publish_post::PublishPostPayload;
use crate::publishing::procedures::unpublish_post::UnpublishPostPayload;
use crate::publishing::procedures::update_post::UpdatePostPayload;

/// Checks that the post exists, a `404` otherwise, and keeps its slug for the next steps.
///
/// # Errors
///
/// A `404` when there's no such post; the database's error.
#[cerebra::action(payloads = [UpdatePostPayload, PublishPostPayload, UnpublishPostPayload, DeletePostPayload])]
pub async fn find_post(payload: &mut impl Targeted) -> laravel::Result<()> {
    let id = payload.post_id().ok_or_else(|| laravel::abort(404))?;
    let post = Post::find_or_fail(id).await?;
    *payload.slug_mut() = Some(post.slug);
    Ok(())
}
