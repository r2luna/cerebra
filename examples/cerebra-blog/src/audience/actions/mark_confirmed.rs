//! The `mark_confirmed` action.

use laravel::model::update;
use laravel::time::Timestamp;

use crate::audience::procedures::confirm_subscription::{CONFIRMED, ConfirmSubscriptionPayload};
use crate::models::Subscriber;
use crate::models::subscriber;

/// Confirms the subscriber, and forgets the token's hash: the link has done its job.
///
/// # Errors
///
/// The database's error.
#[cerebra::action]
pub async fn mark_confirmed(payload: &mut ConfirmSubscriptionPayload) -> laravel::Result<()> {
    let mut subscriber = Subscriber::find_or_fail(payload.subscriber_id).await?;
    update!(subscriber {
        status: subscriber::CONFIRMED,
        confirmed_at: Some(laravel::now().timestamp()),
        confirm_token_hash: None::<String>,
        confirm_expires_at: None::<Timestamp>,
    })
    .await?;
    payload.outcome = Some(CONFIRMED.to_owned());
    Ok(())
}
