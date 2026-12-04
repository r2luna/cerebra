//! The `find_published_by_slug` query.

use crate::models::Post;

/// The published post at `slug`, or `None`: a draft's or a scheduled post's slug finds
/// nothing, so its page is a `404`.
///
/// # Errors
///
/// The database's error.
#[cerebra::query]
pub async fn find_published_by_slug(slug: &str) -> laravel::Result<Option<Post>> {
    Post::query()
        .filter(Post::slug.eq(slug) & Post::published_at.is_not_null() & Post::published_at.is_past())
        .first()
        .await
}
