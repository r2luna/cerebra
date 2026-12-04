//! The `normalize_subscriber_email` action.

use crate::audience::normalize_email;
use crate::audience::procedures::subscribe::SubscribePayload;

/// Trims and lowercases the email: one subscriber per address, however it is typed. SQLite
/// compares text case-sensitively.
#[cerebra::action]
#[allow(clippy::unused_async, reason = "an action is an `async fn`")]
pub async fn normalize_subscriber_email(payload: &mut SubscribePayload) {
    payload.email = normalize_email(&payload.email);
}
