//! The `PublishPost` procedure.

use cerebra::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::publishing::Targeted;
use crate::publishing::actions::{find_post, notify_subscribers, set_published_at};

/// Which post to publish, and when: now, or `publish_at`, a time in the future, which schedules
/// it (the public pages show a post once its `published_at` has passed).
#[laravel::input]
#[derive(Debug, Default, Clone, Serialize, cerebra::Payload)]
pub struct PublishPostPayload {
    #[serde(default)]
    #[payload(get = Targeted)]
    pub post_id: Option<i64>,
    #[serde(default)]
    pub publish_at: Option<Timestamp>,
    /// Set by `find_post`.
    #[serde(default)]
    #[payload(get_mut = Targeted)]
    pub slug: Option<String>,
    /// Set by `set_published_at`.
    #[serde(default)]
    pub published_at: Option<Timestamp>,
}

/// Publishes a post, then queues the subscribers' notification: it is sent by a queue worker
/// once the procedure's transaction commits.
#[cerebra::procedure]
pub struct PublishPost;

impl Procedure for PublishPost {
    type Payload = PublishPostPayload;

    fn steps() -> Steps<PublishPostPayload> {
        steps![
            find_post::find_post,
            set_published_at::set_published_at,
            notify_subscribers::notify_subscribers
        ]
    }
}
