use laravel::model::model;
use laravel::time::Timestamp;
use laravel::workflow::RunId;

pub const ANNOUNCED: &str = "announced";

/// One start of `AnnounceNewPost` for a post: its durable run, and what it did. The run that
/// announces the post sets `claimed_post_id`, which is unique: a post is announced once.
#[model]
pub struct Announcement {
    pub id: i64,
    pub post_id: i64,
    pub run_id: Option<RunId>,
    pub starts_at: Timestamp,
    pub claimed_post_id: Option<i64>,
    pub outcome: Option<String>,
    pub subscribers: i64,
    pub batch_size: i64,
    pub batches_done: i64,
    pub notified: i64,
    pub finished_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
