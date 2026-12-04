//! The `normalize_email` action.

use crate::identity::procedures::authenticate::AuthenticatePayload;

/// Lowercases the email, for callers that build the payload in code: SQLite compares text
/// case-sensitively. A form's email is lowercased already, by `#[transform(lowercase)]`.
#[cerebra::action]
#[allow(clippy::unused_async, reason = "an action is an `async fn`")]
pub async fn normalize_email(payload: &mut AuthenticatePayload) {
    payload.email = payload.email.trim().to_lowercase();
}
