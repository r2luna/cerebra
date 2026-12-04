use laravel::model::model;
use laravel::time::Timestamp;

pub const CONFIRMATION: &str = "confirmation";
pub const ANNOUNCEMENT: &str = "announcement";
pub const SENT: &str = "sent";
pub const FAILED: &str = "failed";

/// One email in the Outbox: what was handed to the mailer, as rendered, with its links' tokens
/// replaced by `[redacted]`.
#[model]
pub struct Delivery {
    pub id: i64,
    pub subscriber_id: i64,
    pub post_id: Option<i64>,
    pub kind: String,
    pub status: String,
    pub recipient: String,
    pub subject: String,
    pub html: String,
    pub text: String,
    pub idempotency_key: Option<String>,
    #[serde(skip)]
    pub unsubscribe_token_hash: Option<String>,
    pub error: Option<String>,
    pub sent_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
