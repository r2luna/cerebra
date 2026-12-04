//! The `UnpublishPost` procedure.

use cerebra::prelude::*;
use serde::Serialize;

use crate::publishing::Targeted;
use crate::publishing::actions::{clear_published_at, find_post};

/// Which post to take back to draft.
#[laravel::input]
#[derive(Debug, Default, Clone, Serialize, cerebra::Payload)]
pub struct UnpublishPostPayload {
    #[serde(default)]
    #[payload(get = Targeted)]
    pub post_id: Option<i64>,
    #[serde(default)]
    #[payload(get_mut = Targeted)]
    pub slug: Option<String>,
}

/// Takes a post back to draft: it disappears from the public pages.
#[cerebra::procedure]
pub struct UnpublishPost;

impl Procedure for UnpublishPost {
    type Payload = UnpublishPostPayload;

    fn steps() -> Steps<UnpublishPostPayload> {
        steps![find_post::find_post, clear_published_at::clear_published_at]
    }
}
