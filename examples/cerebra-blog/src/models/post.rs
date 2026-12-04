use laravel::model::model;
use laravel::time::Timestamp;

/// A blog post. A draft has no `published_at`; a scheduled post has one in the future.
#[model]
pub struct Post {
    pub id: i64,
    pub title: String,
    pub slug: String,
    pub body: String,
    pub published_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl Post {
    /// Whether the public can read it now.
    #[must_use]
    pub fn is_published(&self) -> bool {
        self.published_at.is_some_and(|at| at <= laravel::now().timestamp())
    }
}
