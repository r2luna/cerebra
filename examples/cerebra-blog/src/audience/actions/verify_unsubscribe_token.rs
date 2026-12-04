//! The `verify_unsubscribe_token` action.

use crate::audience::procedures::unsubscribe::UnsubscribePayload;
use crate::audience::token_matches;
use crate::models::{Delivery, Subscriber};

/// Finds the email the link was in and checks the link's token against the hash stored with
/// it: a `404` for a link that isn't one of ours.
///
/// # Errors
///
/// A `404` when the email or its subscriber is gone or the token doesn't match; the database's
/// error.
#[cerebra::action]
pub async fn verify_unsubscribe_token(payload: &mut UnsubscribePayload) -> laravel::Result<()> {
    let delivery = Delivery::find_or_fail(payload.delivery_id).await?;
    if !token_matches(payload.token.expose(), delivery.unsubscribe_token_hash.as_deref()) {
        return Err(laravel::abort(404));
    }
    let subscriber = Subscriber::find_or_fail(delivery.subscriber_id).await?;
    payload.subscriber_id = Some(subscriber.id);
    payload.email = Some(subscriber.email);
    Ok(())
}
