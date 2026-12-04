//! Tests of the `ConfirmSubscription` procedure, through the emailed link: subscribe, then open
//! the signed link the confirmation email holds.

mod support;

use laravel::mail::{self, MailFake};
use laravel::testing::prelude::*;

use app::mail::ConfirmSubscriptionMail;
use app::models::Subscriber;

/// Subscribe through the public form; the confirmation email's link, as the reader gets it.
async fn subscribe(app: &Application, mail: &MailFake, email: &str) -> String {
    app.post("/subscriptions")
        .form([("email", email)])
        .from("/")
        .await
        .assert_redirect_to("/");
    let sent = mail.queued::<ConfirmSubscriptionMail>();
    let last = sent.last().expect("a confirmation email");
    support::local(&last.mailable().confirm_url)
}

async fn status(email: &str) -> laravel::Result<String> {
    Ok(Subscriber::query()
        .filter(Subscriber::email.eq(email))
        .first()
        .await?
        .expect("subscribed")
        .status)
}

/// The signed link confirms, and says so.
#[laravel::test(app = ::app::testing::create)]
async fn confirm_subscription_runs(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let link = subscribe(&app, &mail, "reader@example.com").await;
    assert_eq!(status("reader@example.com").await?, "pending");

    app.get(&link)
        .await
        .assert_ok()
        .assert_inertia()
        .component("subscriptions/Result")
        .equals("outcome", "confirmed")
        .equals("email", "reader@example.com");
    assert_eq!(status("reader@example.com").await?, "confirmed");
    Ok(())
}

/// A second click cancels the procedure, with a friendly page.
#[laravel::test(app = ::app::testing::create)]
async fn a_second_click_cancels_gracefully(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let link = subscribe(&app, &mail, "twice@example.com").await;
    app.get(&link).await.assert_ok();

    app.get(&link)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("outcome", "already_confirmed");
    assert_eq!(status("twice@example.com").await?, "confirmed");
    Ok(())
}

/// A changed link (another subscriber, another token, no signature) is refused before any
/// procedure runs: a `403`, with a page that says the link is broken.
#[laravel::test(app = ::app::testing::create)]
async fn a_tampered_link_is_rejected(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let link = subscribe(&app, &mail, "victim@example.com").await;
    let (path, query) = link.split_once('?').unwrap();
    let id = path.split('/').nth(2).unwrap().parse::<i64>().unwrap();
    for tampered in [
        link.replace(&format!("/subscriptions/{id}/"), &format!("/subscriptions/{}/", id + 1)),
        link.replace("token=", "token=x"),
        path.to_owned(),
        format!(
            "{path}?{}",
            query
                .split('&')
                .filter(|part| !part.starts_with("signature="))
                .collect::<Vec<_>>()
                .join("&")
        ),
    ] {
        app.get(&tampered)
            .await
            .assert_forbidden()
            .assert_inertia()
            .component("subscriptions/Result")
            .equals("outcome", "link_invalid");
    }
    assert_eq!(status("victim@example.com").await?, "pending");
    Ok(())
}

/// A link past its time is refused by its signature's expiry, with its own page.
#[laravel::test(app = ::app::testing::create)]
async fn an_expired_link_is_rejected(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    app.freeze_time();
    let link = subscribe(&app, &mail, "late@example.com").await;

    app.travel(25.hours());

    app.get(&link)
        .await
        .assert_forbidden()
        .assert_inertia()
        .equals("outcome", "link_expired");
    assert_eq!(status("late@example.com").await?, "pending");
    Ok(())
}

/// Subscribing again sends a new link: the older one, still signed and on time, no longer
/// matches the stored hash, and the procedure cancels.
#[laravel::test(app = ::app::testing::create)]
async fn an_older_link_cancels_as_expired(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let older = subscribe(&app, &mail, "again@example.com").await;
    let newer = subscribe(&app, &mail, "again@example.com").await;

    app.get(&older)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("outcome", "expired");
    assert_eq!(status("again@example.com").await?, "pending");
    app.get(&newer).await.assert_inertia().equals("outcome", "confirmed");
    Ok(())
}
