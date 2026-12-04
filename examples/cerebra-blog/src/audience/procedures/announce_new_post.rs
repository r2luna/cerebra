//! The `AnnounceNewPost` procedure.

use cerebra::prelude::*;
use serde::{Deserialize, Serialize};

use crate::audience::actions::{claim_post, record_stats, send_batch, snapshot_subscribers};

/// How many `send_batch` steps the procedure has. A durable procedure's steps are the same on
/// every replay, so the number of batches can't depend on the subscribers: each step sends the
/// next batch, or is skipped (`run_if`) when none is left, and the batches grow when there are
/// more subscribers than `BATCHES` × `ANNOUNCE_BATCH_SIZE`.
pub const BATCHES: usize = 5;

/// One announcement of one post. Each step records this payload, encrypted, in the workflow
/// store: a retry resumes from the failed step with what the steps before it left.
#[derive(Debug, Default, Clone, Serialize, Deserialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct AnnounceNewPostPayload {
    /// The `announcements` row of this run.
    pub announcement_id: i64,
    pub post_id: i64,
    /// Set by `claim_post`: what the email shows.
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub excerpt: String,
    #[serde(default)]
    pub url: String,
    /// Set by `snapshot_subscribers`: who is emailed, fixed when the run gets there.
    #[serde(default)]
    pub subscriber_ids: Vec<i64>,
    #[serde(default)]
    pub batch_size: usize,
    /// How many of `subscriber_ids` the batches have done.
    #[serde(default)]
    pub cursor: usize,
    #[serde(default)]
    pub batches_done: usize,
}

impl AnnounceNewPostPayload {
    /// Whether a batch is left for the next `send_batch` step.
    #[must_use]
    pub fn has_next_batch(&self) -> bool {
        self.cursor < self.subscriber_ids.len()
    }
}

/// Emails a newly published post to the confirmed subscribers, as a Laravel durable workflow:
/// each step below is a recorded step, so a failure is retried from where it happened and
/// what was sent is never sent again. Started by publishing (`start_announcement`), at once or
/// when a scheduled post goes live.
#[cerebra::procedure(durable, name = "audience.announce_new_post")]
pub struct AnnounceNewPost;

impl Procedure for AnnounceNewPost {
    type Payload = AnnounceNewPostPayload;

    fn steps() -> Steps<AnnounceNewPostPayload> {
        steps![
            claim_post::claim_post,
            snapshot_subscribers::snapshot_subscribers,
            send_batch::send_batch.run_if(AnnounceNewPostPayload::has_next_batch),
            send_batch::send_batch.run_if(AnnounceNewPostPayload::has_next_batch),
            send_batch::send_batch.run_if(AnnounceNewPostPayload::has_next_batch),
            send_batch::send_batch.run_if(AnnounceNewPostPayload::has_next_batch),
            send_batch::send_batch.run_if(AnnounceNewPostPayload::has_next_batch),
            record_stats::record_stats
        ]
    }
}
