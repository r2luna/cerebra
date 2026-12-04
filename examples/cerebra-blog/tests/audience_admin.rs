//! The `audience` domain through HTTP: the public subscribe form, and the admin's Subscribers,
//! Outbox and Announcements pages, the "Simulate failure" switch and Retry.

mod support;

use laravel::storage;
use laravel::testing::prelude::*;

use app::chaos::Chaos;
use app::http::handlers::subscriptions::CHECK_YOUR_INBOX;
use app::models::{Announcement, Delivery};
use app::publishing::procedures::publish_post::{PublishPost, PublishPostPayload};

/// The form answers the same for a new address and a confirmed one.
#[laravel::test]
async fn the_subscribe_form_answers_the_same_either_way(app: Application) -> laravel::Result<()> {
    support::subscriber("fan@example.com", "confirmed").await?;
    for email in ["new@example.com", "fan@example.com"] {
        let answered = app.post("/subscriptions").form([("email", email)]).from("/").await;
        // Inertia keeps the next page's flash in the session.
        answered
            .assert_redirect_to("/")
            .assert_session_has("inertia.flash_data.status", CHECK_YOUR_INBOX);
    }
    Ok(())
}

/// An invalid email is the form's error, from Cerebra's payload validation.
#[laravel::test]
async fn the_subscribe_form_refuses_an_invalid_email(app: Application) -> laravel::Result<()> {
    app.post("/subscriptions")
        .form([("email", "nope")])
        .from("/")
        .header("X-Inertia", "true")
        .await
        .assert_redirect_back_with_errors(&["email"]);
    Ok(())
}

#[laravel::test]
async fn the_audience_pages_are_for_admins_only(app: Application) -> laravel::Result<()> {
    for path in ["/admin/subscribers", "/admin/outbox", "/admin/announcements"] {
        app.get(path).await.assert_redirect_to("/admin/login");
    }
    app.put("/admin/chaos")
        .json(serde_json::json!({ "remaining": 3 }))
        .await
        .assert_status(401);
    app.post("/admin/announcements/1/retry")
        .await
        .assert_redirect_to("/admin/login");
    Ok(())
}

#[laravel::test]
async fn the_subscribers_page_lists_and_counts(app: Application) -> laravel::Result<()> {
    let admin = support::admin().await?;
    support::subscriber("a@example.com", "confirmed").await?;
    support::subscriber("b@example.com", "pending").await?;
    support::subscriber("c@example.com", "unsubscribed").await?;
    app.get("/admin/subscribers")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .component("admin/Subscribers")
        .has_count("subscribers", 3)
        .equals("subscribers.0.email", "c@example.com")
        .equals("stats.confirmed", 1)
        .equals("stats.pending", 1)
        .equals("stats.unsubscribed", 1);
    Ok(())
}

/// The Outbox shows each email with its tokens redacted, opens the reader's copy from the
/// mailbox, and arms the switch.
#[laravel::test]
async fn the_outbox_shows_the_emails_and_arms_the_switch(app: Application) -> laravel::Result<()> {
    let disk = storage::fake("local")?;
    let admin = support::admin().await?;
    support::subscriber("reader@example.com", "confirmed").await?;
    let post = support::draft("Outbox", "outbox").await?;
    PublishPost::run(PublishPostPayload {
        post_id: Some(post.id),
        ..PublishPostPayload::default()
    })
    .await?;
    let delivery = Delivery::find_or_fail(1).await?;
    assert!(delivery.html.contains("/unsubscribe/1?[redacted]"), "{}", delivery.html);
    assert!(!delivery.html.contains("token="));

    let page = app
        .get("/admin/outbox")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    page.component("admin/Outbox")
        .has_count("emails", 1)
        .equals("emails.0.kind", "announcement")
        .equals("emails.0.status", "sent")
        .equals("emails.0.subject", "New post: Outbox")
        .equals("emails.0.post", "Outbox")
        .equals("chaos.remaining", 0);

    // The test application's mailer is `log`, so nothing is in the mailbox yet.
    app.get("/admin/outbox/1/delivered")
        .acting_as(&admin)
        .await
        .assert_not_found();
    disk.put("mailbox/1.html", "<p>token=abc</p>").await?;
    let delivered = app.get("/admin/outbox/1/delivered").acting_as(&admin).await;
    delivered.assert_ok();
    assert!(delivered.text().contains("token=abc"));

    app.put("/admin/chaos")
        .acting_as(&admin)
        .from("/admin/outbox")
        .form([("remaining", "2"), ("after", "1")])
        .await
        .assert_redirect_to("/admin/outbox");
    assert_eq!(Chaos::load().await?, Chaos { after: 1, remaining: 2 });
    assert!(!Chaos::take().await?, "one more succeeds first");
    assert!(Chaos::take().await? && Chaos::take().await?);
    assert!(!Chaos::take().await?, "then they succeed again");
    Ok(())
}

/// The Announcements page shows each run from the workflow store; Retry refuses a run that
/// hasn't failed.
#[laravel::test]
async fn the_announcements_page_shows_each_run(app: Application) -> laravel::Result<()> {
    let admin = support::admin().await?;
    support::subscriber("a@example.com", "confirmed").await?;
    support::subscriber("b@example.com", "confirmed").await?;
    support::subscriber("c@example.com", "confirmed").await?;
    let post = support::draft("Shown", "shown").await?;
    PublishPost::run(PublishPostPayload {
        post_id: Some(post.id),
        ..PublishPostPayload::default()
    })
    .await?;

    app.get("/admin/announcements")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .component("admin/Announcements")
        .has_count("runs", 1)
        .equals("runs.0.post", "Shown")
        .equals("runs.0.status", "completed")
        .equals("runs.0.outcome", "announced")
        .equals("runs.0.subscribers", 3)
        .equals("runs.0.notified", 3)
        .equals("runs.0.batches_done", 2)
        .has_count("runs.0.steps", 10);

    let announcement = Announcement::find_or_fail(1).await?;
    let refused = app
        .post(format!("/admin/announcements/{}/retry", announcement.id))
        .acting_as(&admin)
        .from("/admin/announcements")
        .await;
    refused.assert_redirect_to("/admin/announcements").assert_session_has(
        "inertia.flash_data.status",
        "Only a failed announcement can be retried.",
    );
    app.post("/admin/announcements/99/retry")
        .acting_as(&admin)
        .await
        .assert_not_found();
    Ok(())
}
