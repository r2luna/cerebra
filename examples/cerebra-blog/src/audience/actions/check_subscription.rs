//! The `check_subscription` action.

use crate::audience::procedures::subscribe::SubscribePayload;
use crate::models::Subscriber;

/// Looks the address up: a confirmed subscriber needs nothing more, and the next steps skip.
///
/// # Errors
///
/// The database's error.
#[cerebra::action]
pub async fn check_subscription(payload: &mut SubscribePayload) -> laravel::Result<()> {
    let existing = Subscriber::query()
        .filter(Subscriber::email.eq(&payload.email))
        .first()
        .await?;
    payload.subscriber_id = existing.as_ref().map(|subscriber| subscriber.id);
    payload.already_confirmed = existing.is_some_and(|subscriber| subscriber.is_confirmed());
    Ok(())
}
