//! The `send_batch` action.

use laravel::model::update;

use crate::audience::outbox::{self, Envelope};
use crate::audience::procedures::announce_new_post::AnnounceNewPostPayload;
use crate::mail::NewPostMail;
use crate::models::delivery::ANNOUNCEMENT;
use crate::models::{Announcement, Delivery, Subscriber};

/// Emails the next batch of subscribers: one durable step per batch.
///
/// Exactly once, three ways: the step's transaction holds the batch's Outbox rows and its queued
/// emails, which Laravel pushes only when it commits, so a batch that fails sends nothing and a
/// retry starts it over; a step that committed is recorded and never runs again; and each email
/// has a unique key per post and subscriber, so a step that runs twice (a worker that crashed
/// between the commit and the record, ADR 0005 D7: same `step_key`), or a second run for the
/// post, skips whoever has it already. A subscriber who unsubscribed since the snapshot is
/// skipped too.
///
/// One try: a failed batch fails the run at once, and the admin's Retry (`workflow:retry`)
/// resumes it from this step.
///
/// # Errors
///
/// A simulated failure (the admin's switch); the database's, the signer's or the mailer's error.
#[cerebra::action(tries = 1)]
pub async fn send_batch(payload: &mut AnnounceNewPostPayload) -> laravel::Result<()> {
    let end = (payload.cursor + payload.batch_size).min(payload.subscriber_ids.len());
    let step_key = cerebra::current_run().and_then(|run| run.step_key);
    for &id in &payload.subscriber_ids[payload.cursor..end] {
        let key = format!("announcement:{}:{id}", payload.post_id);
        let sent = Delivery::query()
            .filter(Delivery::idempotency_key.eq(&key))
            .first()
            .await?;
        let subscriber = Subscriber::find(id).await?;
        let (None, Some(subscriber)) = (sent, subscriber.filter(Subscriber::is_confirmed)) else {
            continue;
        };
        outbox::simulated_failure(&subscriber).await?;
        let envelope = Envelope {
            subscriber: &subscriber,
            post_id: Some(payload.post_id),
            kind: ANNOUNCEMENT,
            idempotency_key: Some(key),
            secret_urls: Vec::new(),
        };
        outbox::deliver(envelope, |delivery_id, unsubscribe_url| NewPostMail {
            delivery_id,
            title: payload.title.clone(),
            excerpt: payload.excerpt.clone(),
            url: payload.url.clone(),
            unsubscribe_url,
        })
        .await?;
    }
    tracing::debug!(step_key = step_key.as_deref(), sent_through = end, "announcement batch");
    payload.cursor = end;
    payload.batches_done += 1;
    // In the batch's transaction: it counts only if the batch committed.
    let mut announcement = Announcement::find_or_fail(payload.announcement_id).await?;
    update!(announcement {
        batches_done: i64::try_from(payload.batches_done).unwrap_or(i64::MAX),
    })
    .await?;
    Ok(())
}
