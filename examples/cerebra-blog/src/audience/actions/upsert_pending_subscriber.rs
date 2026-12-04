//! The `upsert_pending_subscriber` action.

use cerebra::SensitiveString;
use laravel::model::{create, update};
use laravel::time::{Timestamp, ToSpan};

use crate::audience::procedures::subscribe::SubscribePayload;
use crate::audience::{hash_token, new_token};
use crate::config::audience::Audience;
use crate::models::Subscriber;
use crate::models::subscriber::PENDING;

/// Creates a pending subscriber, or refreshes one: pending again (after unsubscribing too), with
/// a new confirmation token, which makes the older links stop working. Stores the token's hash.
///
/// # Errors
///
/// The database's error.
#[cerebra::action]
pub async fn upsert_pending_subscriber(payload: &mut SubscribePayload) -> laravel::Result<()> {
    let token = new_token();
    let hours = laravel::config().section::<Audience>().confirm_hours;
    let expires = laravel::now().timestamp() + hours.hours();
    let hash = Some(hash_token(&token));
    let subscriber = match payload.subscriber_id {
        Some(id) => {
            let mut subscriber = Subscriber::find_or_fail(id).await?;
            update!(subscriber {
                status: PENDING,
                confirm_token_hash: hash,
                confirm_expires_at: Some(expires),
                unsubscribed_at: None::<Timestamp>,
            })
            .await?;
            subscriber
        }
        None => {
            create!(Subscriber {
                email: &payload.email,
                status: PENDING,
                confirm_token_hash: hash,
                confirm_expires_at: Some(expires),
                confirmed_at: None::<Timestamp>,
                unsubscribed_at: None::<Timestamp>,
            })
            .await?
        }
    };
    payload.subscriber_id = Some(subscriber.id);
    payload.token = Some(SensitiveString::from(token));
    Ok(())
}
