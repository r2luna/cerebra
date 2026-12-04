//! The `recent_posts` query.

use crate::models::Post;

/// The `limit` most recently published posts, for the post page's sidebar.
///
/// # Errors
///
/// The database's error.
#[cerebra::query]
pub async fn recent_posts(limit: u64) -> laravel::Result<Vec<Post>> {
    Post::query()
        .filter(Post::published_at.is_not_null() & Post::published_at.is_past())
        .order_by(Post::published_at.desc())
        .limit(limit)
        .get()
        .await
}
