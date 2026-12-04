use laravel::model::model;
use laravel::time::Timestamp;

pub const PENDING: &str = "pending";
pub const CONFIRMED: &str = "confirmed";
pub const UNSUBSCRIBED: &str = "unsubscribed";

/// A reader who asked for an email when a post is published. Only a `confirmed` subscriber gets
/// one. The confirmation token is stored as a hash only.
#[model]
pub struct Subscriber {
    pub id: i64,
    pub email: String,
    pub status: String,
    #[serde(skip)]
    pub confirm_token_hash: Option<String>,
    pub confirm_expires_at: Option<Timestamp>,
    pub confirmed_at: Option<Timestamp>,
    pub unsubscribed_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl Subscriber {
    #[must_use]
    pub fn is_confirmed(&self) -> bool {
        self.status == CONFIRMED
    }
}
