//! The `mark_unsubscribed` action.

use laravel::model::update;
use laravel::time::Timestamp;

use crate::audience::procedures::unsubscribe::{ALREADY_UNSUBSCRIBED, UNSUBSCRIBED, UnsubscribePayload};
use crate::models::Subscriber;
use crate::models::subscriber;

/// Unsubscribes the reader, and forgets any pending confirmation: they get no more email.
///
/// # Errors
///
/// The database's error.
#[cerebra::action]
pub async fn mark_unsubscribed(payload: &mut UnsubscribePayload) -> laravel::Result<()> {
    let mut subscriber = Subscriber::find_or_fail(payload.subscriber_id.unwrap_or_default()).await?;
    if subscriber.status == subscriber::UNSUBSCRIBED {
        payload.outcome = Some(ALREADY_UNSUBSCRIBED.to_owned());
        return Ok(());
    }
    update!(subscriber {
        status: subscriber::UNSUBSCRIBED,
        unsubscribed_at: Some(laravel::now().timestamp()),
        confirm_token_hash: None::<String>,
        confirm_expires_at: None::<Timestamp>,
    })
    .await?;
    payload.outcome = Some(UNSUBSCRIBED.to_owned());
    Ok(())
}
