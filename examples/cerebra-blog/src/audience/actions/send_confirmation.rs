//! The `send_confirmation` action.

use cerebra::JobFailure;
use laravel::model::create;
use laravel::url;

use crate::audience::outbox::{self, Envelope};
use crate::audience::procedures::subscribe::SubscribePayload;
use crate::config::audience::Audience;
use crate::http::handlers::confirmations;
use crate::mail::{ConfirmSubscriptionMail, REDACTED};
use crate::models::Subscriber;
use crate::models::delivery::{CONFIRMATION, FAILED};

/// Emails the confirmation link: signed with `APP_KEY`, expiring with the token. Queued: a
/// worker sends it after the subscription commits, and tries three times.
///
/// # Errors
///
/// A simulated failure (the admin's switch); the database's, the signer's or the mailer's error.
#[cerebra::action(queued, tries = 3, failed = record_failure)]
pub async fn send_confirmation(payload: &SubscribePayload) -> laravel::Result<()> {
    let (Some(id), Some(token)) = (payload.subscriber_id, &payload.token) else {
        return Ok(());
    };
    let subscriber = Subscriber::find_or_fail(id).await?;
    outbox::simulated_failure(&subscriber).await?;
    let hours = laravel::config().section::<Audience>().confirm_hours;
    let expires = subscriber
        .confirm_expires_at
        .unwrap_or_else(|| laravel::now().timestamp());
    let confirm_url = url::temporary_signed_route(
        confirmations::show,
        expires,
        [("subscriber", id.to_string()), ("token", token.expose().to_owned())],
    )?;
    let envelope = Envelope {
        subscriber: &subscriber,
        post_id: None,
        kind: CONFIRMATION,
        idempotency_key: None,
        secret_urls: vec![confirm_url.clone()],
    };
    outbox::deliver(envelope, |delivery_id, unsubscribe_url| ConfirmSubscriptionMail {
        delivery_id,
        confirm_url: confirm_url.clone(),
        unsubscribe_url,
        hours,
    })
    .await?;
    Ok(())
}

/// Once the job has failed for good: an Outbox row for the email that was never sent, with
/// the (redacted) error.
///
/// # Errors
///
/// The database's error.
pub async fn record_failure(payload: &SubscribePayload, failure: &JobFailure) -> laravel::Result<()> {
    let Some(id) = payload.subscriber_id else {
        return Ok(());
    };
    let Some(subscriber) = Subscriber::find(id).await? else {
        return Ok(());
    };
    create!(crate::models::Delivery {
        subscriber_id: subscriber.id,
        post_id: None::<i64>,
        kind: CONFIRMATION,
        status: FAILED,
        recipient: &subscriber.email,
        subject: "Confirm your subscription",
        html: format!("<p>Not sent. The confirmation link was {REDACTED}.</p>"),
        text: format!("Not sent. The confirmation link was {REDACTED}."),
        idempotency_key: None::<String>,
        unsubscribe_token_hash: None::<String>,
        error: Some(failure.message.clone()),
        sent_at: None::<laravel::time::Timestamp>,
    })
    .await?;
    Ok(())
}
