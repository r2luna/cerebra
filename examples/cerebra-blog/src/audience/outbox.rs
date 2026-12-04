//! Every email the `audience` domain sends goes through [`deliver`]: it is recorded in the
//! Outbox (`deliveries`), with its own unsubscribe link, then queued. Laravel pushes a queued
//! email when the transaction commits, so a step that fails sends nothing and keeps no row.

use laravel::mail::{self, Mailable};
use laravel::model::{create, update};
use laravel::url;

use crate::audience::{hash_token, new_token};
use crate::chaos::Chaos;
use crate::http::handlers::unsubscriptions;
use crate::mail::REDACTED;
use crate::models::delivery::SENT;
use crate::models::{Delivery, Subscriber};

/// One email to send.
pub struct Envelope<'a> {
    pub subscriber: &'a Subscriber,
    pub post_id: Option<i64>,
    pub kind: &'static str,
    /// Unique: a second delivery with the same key is never made.
    pub idempotency_key: Option<String>,
    /// URLs in the email that carry a token, besides the unsubscribe link, to redact.
    pub secret_urls: Vec<String>,
}

/// Fails when the admin's "Simulate failure" switch is armed.
///
/// # Errors
///
/// A `503` that names the subscriber, when a failure is armed; the disk's error.
pub async fn simulated_failure(subscriber: &Subscriber) -> laravel::Result<()> {
    if Chaos::take().await? {
        return Err(laravel::abort_with(
            503,
            format!("Simulated failure delivering to subscriber #{}.", subscriber.id),
        ));
    }
    Ok(())
}

/// Records the email in the Outbox and queues it. `build` makes the email from its unsubscribe
/// Outbox row and its unsubscribe link, signed and carrying a token of its own, of which only
/// the hash is stored.
///
/// # Errors
///
/// The database's, the signer's, the renderer's or the queue's error.
pub async fn deliver<M>(envelope: Envelope<'_>, build: impl Fn(i64, String) -> M) -> laravel::Result<Delivery>
where
    M: Mailable + Clone + Send + 'static,
{
    let token = new_token();
    let mut delivery = create!(Delivery {
        subscriber_id: envelope.subscriber.id,
        post_id: envelope.post_id,
        kind: envelope.kind,
        status: SENT,
        recipient: &envelope.subscriber.email,
        subject: "",
        html: "",
        text: "",
        idempotency_key: envelope.idempotency_key.clone(),
        unsubscribe_token_hash: Some(hash_token(&token)),
        error: None::<String>,
        sent_at: Some(laravel::now().timestamp()),
    })
    .await?;
    let unsubscribe_url = url::signed_route(
        unsubscriptions::show,
        [("delivery", delivery.id.to_string()), ("token", token)],
    )?;
    let email = build(delivery.id, unsubscribe_url.clone());
    let rendered = mail::render(email.clone())?;
    let mut secrets = envelope.secret_urls;
    secrets.push(unsubscribe_url);
    update!(delivery {
        subject: rendered.subject(),
        html: redact(rendered.html().unwrap_or_default(), &secrets),
        text: redact(rendered.text().unwrap_or_default(), &secrets),
    })
    .await?;
    mail::to(envelope.subscriber.email.as_str()).queue(email).await?;
    Ok(delivery)
}

/// `body` with each of `urls` replaced by its path and `[redacted]` for its query, which holds
/// the token and the signature. HTML writes `&` as `&amp;`: both forms are replaced.
#[must_use]
pub fn redact(body: &str, urls: &[String]) -> String {
    let mut redacted = body.to_owned();
    for url in urls {
        let shown = url
            .split_once('?')
            .map_or_else(|| url.clone(), |(path, _)| format!("{path}?{REDACTED}"));
        redacted = redacted
            .replace(&url.replace('&', "&amp;"), &shown)
            .replace(url, &shown);
    }
    redacted
}

#[cfg(test)]
mod tests {
    use super::redact;

    #[test]
    fn urls_lose_their_query_in_both_forms() {
        let url = "http://blog.test/unsubscribe/1?token=abc&signature=def".to_owned();
        let body = format!("<a href=\"{}\">x</a> {url}", url.replace('&', "&amp;"));
        let redacted = redact(&body, &[url]);
        assert_eq!(
            redacted,
            "<a href=\"http://blog.test/unsubscribe/1?[redacted]\">x</a> http://blog.test/unsubscribe/1?[redacted]"
        );
    }
}
