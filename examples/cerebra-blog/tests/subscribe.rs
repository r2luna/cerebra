//! Tests of the `Subscribe` procedure.

mod support;

use laravel::queue;
use laravel::testing::prelude::*;

use app::audience::actions::send_confirmation::send_confirmation;
use app::audience::hash_token;
use app::audience::procedures::subscribe::{Subscribe, SubscribePayload};
use app::models::Subscriber;

fn payload(email: &str) -> SubscribePayload {
    SubscribePayload {
        email: email.to_owned(),
        ..SubscribePayload::default()
    }
}

async fn find(email: &str) -> laravel::Result<Subscriber> {
    Ok(Subscriber::query()
        .filter(Subscriber::email.eq(email))
        .first()
        .await?
        .expect("subscribed"))
}

/// A new address: a pending subscriber with the hash of a token, never the token, and the
/// confirmation email queued for a worker.
#[laravel::test(app = ::app::testing::create)]
async fn subscribe_runs(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let done = Subscribe::run(payload("Reader@Example.com")).await?;

    let subscriber = find("reader@example.com").await?;
    assert_eq!(subscriber.status, "pending");
    let token = done.token.expect("a token for the email");
    assert_eq!(subscriber.confirm_token_hash, Some(hash_token(token.expose())));
    assert_ne!(subscriber.confirm_token_hash.as_deref(), Some(token.expose()));
    assert!(subscriber.confirm_expires_at.is_some());
    queue.assert_pushed_times::<send_confirmation::Job>(1);
    Ok(())
}

/// Subscribing again while pending, or after unsubscribing, makes a new token: the older link
/// stops working.
#[laravel::test(app = ::app::testing::create)]
async fn subscribing_again_replaces_the_token(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    Subscribe::run(payload("again@example.com")).await?;
    let first = find("again@example.com").await?.confirm_token_hash;
    support::subscriber("gone@example.com", "unsubscribed").await?;

    Subscribe::run(payload("again@example.com")).await?;
    Subscribe::run(payload("gone@example.com")).await?;

    assert_ne!(find("again@example.com").await?.confirm_token_hash, first);
    assert_eq!(find("gone@example.com").await?.status, "pending");
    assert_eq!(Subscriber::all().await?.len(), 2);
    queue.assert_pushed_times::<send_confirmation::Job>(3);
    Ok(())
}

/// A confirmed address is left alone: `run_if` skips the upsert and the email.
#[laravel::test(app = ::app::testing::create)]
async fn a_confirmed_address_is_skipped(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    support::subscriber("fan@example.com", "confirmed").await?;

    let done = Subscribe::run(payload("fan@example.com")).await?;

    assert!(done.already_confirmed);
    assert!(done.token.is_none());
    assert_eq!(find("fan@example.com").await?.status, "confirmed");
    queue.assert_nothing_pushed();
    Ok(())
}

/// Not an email: Cerebra's payload validation refuses it before any step.
#[laravel::test(app = ::app::testing::create)]
async fn an_invalid_email_is_refused(_app: Application) -> laravel::Result<()> {
    assert!(Subscribe::run(payload("not-an-email")).await.is_err());
    assert!(Subscriber::all().await?.is_empty());
    Ok(())
}
