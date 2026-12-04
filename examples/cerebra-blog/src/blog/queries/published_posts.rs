//! The `published_posts` query.

use crate::models::Post;

/// Every published post, newest first. Drafts and scheduled posts are left out.
///
/// # Errors
///
/// The database's error.
#[cerebra::query]
pub async fn published_posts() -> laravel::Result<Vec<Post>> {
    Post::query()
        .filter(Post::published_at.is_not_null() & Post::published_at.is_past())
        .order_by(Post::published_at.desc())
        .get()
        .await
}
