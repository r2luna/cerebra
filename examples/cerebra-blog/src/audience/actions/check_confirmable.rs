//! The `check_confirmable` action.

use cerebra::prelude::*;

use crate::audience::procedures::confirm_subscription::{ALREADY_CONFIRMED, ConfirmSubscriptionPayload, EXPIRED};
use crate::audience::token_matches;
use crate::models::Subscriber;

/// Cancels the procedure when there is nothing to confirm: the subscriber is confirmed already,
/// or the link's token is too old or isn't the latest one sent.
///
/// # Errors
///
/// The database's error.
#[cerebra::action]
pub async fn check_confirmable(payload: &mut ConfirmSubscriptionPayload) -> laravel::Result<Flow> {
    let subscriber = Subscriber::find_or_fail(payload.subscriber_id).await?;
    if subscriber.is_confirmed() {
        payload.outcome = Some(ALREADY_CONFIRMED.to_owned());
        return Ok(Flow::Cancel);
    }
    let current = token_matches(payload.token.expose(), subscriber.confirm_token_hash.as_deref());
    let live = subscriber
        .confirm_expires_at
        .is_some_and(|at| at > laravel::now().timestamp());
    if !(current && live) {
        payload.outcome = Some(EXPIRED.to_owned());
        return Ok(Flow::Cancel);
    }
    Ok(Flow::Continue)
}
