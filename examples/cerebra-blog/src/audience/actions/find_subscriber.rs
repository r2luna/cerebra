//! The `find_subscriber` action.

use crate::audience::procedures::confirm_subscription::ConfirmSubscriptionPayload;
use crate::models::Subscriber;

/// Checks that the subscriber exists, a `404` otherwise.
///
/// # Errors
///
/// A `404` when there's no such subscriber; the database's error.
#[cerebra::action]
pub async fn find_subscriber(payload: &mut ConfirmSubscriptionPayload) -> laravel::Result<()> {
    let subscriber = Subscriber::find_or_fail(payload.subscriber_id).await?;
    payload.email = Some(subscriber.email);
    Ok(())
}
