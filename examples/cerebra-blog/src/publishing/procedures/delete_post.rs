//! The `DeletePost` procedure.

use cerebra::prelude::*;
use serde::Serialize;

use crate::publishing::Targeted;
use crate::publishing::actions::{delete_post_row, find_post};

/// Which post to delete.
#[laravel::input]
#[derive(Debug, Default, Clone, Serialize, cerebra::Payload)]
pub struct DeletePostPayload {
    #[serde(default)]
    #[payload(get = Targeted)]
    pub post_id: Option<i64>,
    #[serde(default)]
    #[payload(get_mut = Targeted)]
    pub slug: Option<String>,
}

/// Deletes a post.
#[cerebra::procedure]
pub struct DeletePost;

impl Procedure for DeletePost {
    type Payload = DeletePostPayload;

    fn steps() -> Steps<DeletePostPayload> {
        steps![find_post::find_post, delete_post_row::delete_post_row]
    }
}
