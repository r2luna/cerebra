//! The `CreatePost` procedure.

use cerebra::prelude::*;
use serde::Serialize;

use crate::publishing::Sluggable;
use crate::publishing::actions::{insert_post, slugify_title};

/// A new post, as the admin's form sends it. Cerebra validates it before the first step: an
/// invalid one is a `422` that Inertia shows on the form.
#[laravel::input]
#[derive(Debug, Default, Clone, Serialize, cerebra::Payload)]
pub struct CreatePostPayload {
    #[validate(required, max_length(200))]
    #[payload(get = Sluggable)]
    pub title: String,
    #[validate(required, max_length(100_000))]
    pub body: String,
    /// Set by `insert_post`.
    #[serde(default)]
    #[payload(get = Sluggable)]
    pub post_id: Option<i64>,
    /// Set by `slugify_title`: unique among all posts.
    #[serde(default)]
    #[payload(get_mut = Sluggable)]
    pub slug: Option<String>,
}

/// Creates a draft: a unique slug from the title, then the row.
#[cerebra::procedure]
pub struct CreatePost;

impl Procedure for CreatePost {
    type Payload = CreatePostPayload;

    fn steps() -> Steps<CreatePostPayload> {
        steps![slugify_title::slugify_title, insert_post::insert_post]
    }
}
