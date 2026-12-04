//! The `insert_post` action.

use laravel::model::create;
use laravel::time::Timestamp;

use crate::models::Post;
use crate::publishing::procedures::create_post::CreatePostPayload;

/// Inserts the post as a draft, with the slug `slugify_title` chose.
///
/// # Errors
///
/// The database's error.
#[cerebra::action]
pub async fn insert_post(payload: &mut CreatePostPayload) -> laravel::Result<()> {
    let slug = payload.slug.clone().unwrap_or_default();
    let post = create!(Post {
        title: &payload.title,
        slug: &slug,
        body: &payload.body,
        published_at: None::<Timestamp>,
    })
    .await?;
    payload.post_id = Some(post.id);
    Ok(())
}
