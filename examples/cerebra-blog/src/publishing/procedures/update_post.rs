//! The `UpdatePost` procedure.

use cerebra::prelude::*;
use serde::Serialize;

use crate::publishing::actions::{find_post, save_post, slugify_title};
use crate::publishing::{Sluggable, Targeted};

/// A post's new title and body. `post_id` comes from the route.
#[laravel::input]
#[derive(Debug, Default, Clone, Serialize, cerebra::Payload)]
pub struct UpdatePostPayload {
    #[serde(default)]
    #[payload(get = Sluggable, get = Targeted)]
    pub post_id: Option<i64>,
    #[validate(required, max_length(200))]
    #[payload(get = Sluggable)]
    pub title: String,
    #[validate(required, max_length(100_000))]
    pub body: String,
    /// The post's slug: kept while the title gives the same one, else a new unique one.
    #[serde(default)]
    #[payload(get_mut = Sluggable, get_mut = Targeted)]
    pub slug: Option<String>,
}

/// Edits a post: it must exist, its slug follows a new title, then the row is saved.
#[cerebra::procedure]
pub struct UpdatePost;

impl Procedure for UpdatePost {
    type Payload = UpdatePostPayload;

    fn steps() -> Steps<UpdatePostPayload> {
        steps![find_post::find_post, slugify_title::slugify_title, save_post::save_post]
    }
}
