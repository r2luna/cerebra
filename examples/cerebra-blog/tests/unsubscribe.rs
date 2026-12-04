//! Tests of the `Unsubscribe` procedure, through the one-click link at the bottom of every email.

mod support;

use laravel::mail::{self, MailFake};
use laravel::testing::prelude::*;

use app::mail::NewPostMail;
use app::models::{Delivery, Subscriber};
use app::publishing::procedures::publish_post::{PublishPost, PublishPostPayload};

async fn publish(title: &str, slug: &str) -> laravel::Result<()> {
    let post = support::draft(title, slug).await?;
    PublishPost::run(PublishPostPayload {
        post_id: Some(post.id),
        ..PublishPostPayload::default()
    })
    .await?;
    Ok(())
}

/// The unsubscribe link of the last announcement `email` got.
fn link(mail: &MailFake, email: &str) -> String {
    let sent = mail.queued::<NewPostMail>();
    let last = sent
        .iter()
        .rev()
        .find(|queued| queued.has_to(email))
        .expect("an announcement");
    support::local(&last.mailable().unsubscribe_url)
}

async fn status(email: &str) -> laravel::Result<String> {
    Ok(Subscriber::query()
        .filter(Subscriber::email.eq(email))
        .first()
        .await?
        .expect("subscribed")
        .status)
}

/// One click unsubscribes, a second does nothing more, and the next post isn't sent to them.
#[laravel::test(app = ::app::testing::create)]
async fn unsubscribe_runs(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    support::subscriber("leaving@example.com", "confirmed").await?;
    support::subscriber("staying@example.com", "confirmed").await?;
    publish("First", "first").await?;
    let link = link(&mail, "leaving@example.com");

    app.get(&link)
        .await
        .assert_ok()
        .assert_inertia()
        .component("subscriptions/Result")
        .equals("outcome", "unsubscribed")
        .equals("email", "leaving@example.com");
    assert_eq!(status("leaving@example.com").await?, "unsubscribed");
    app.get(&link)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("outcome", "already_unsubscribed");

    publish("Second", "second").await?;
    let second: Vec<String> = Delivery::query()
        .filter(Delivery::post_id.eq(2_i64))
        .get()
        .await?
        .into_iter()
        .map(|delivery| delivery.recipient)
        .collect();
    assert_eq!(second, ["staying@example.com"]);
    Ok(())
}

/// A changed link is refused before the procedure runs; a signed link whose token doesn't match
/// the email's hash (as if the hash was changed) is a `404`.
#[laravel::test(app = ::app::testing::create)]
async fn a_tampered_link_is_rejected(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    support::subscriber("victim@example.com", "confirmed").await?;
    support::subscriber("other@example.com", "confirmed").await?;
    publish("First", "first").await?;
    let link = link(&mail, "victim@example.com");
    let (path, _) = link.split_once('?').unwrap();

    for tampered in [
        link.replace("token=", "token=x"),
        link.replace("/unsubscribe/1?", "/unsubscribe/2?"),
        path.to_owned(),
    ] {
        app.get(&tampered)
            .await
            .assert_forbidden()
            .assert_inertia()
            .equals("outcome", "link_invalid");
    }
    let signed = laravel::url::signed_route(
        app::http::handlers::unsubscriptions::show,
        [("delivery", "1"), ("token", "not-the-token")],
    )?;
    app.get(support::local(&signed)).await.assert_not_found();
    assert_eq!(status("victim@example.com").await?, "confirmed");
    assert_eq!(status("other@example.com").await?, "confirmed");
    Ok(())
}
