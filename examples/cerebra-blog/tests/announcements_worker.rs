//! `AnnounceNewPost` on a real worker: the queue and the workflow store in a SQLite file, and
//! `queue:work` running the runs' advances and the emails, as `laravel dev` does.

mod support;

use std::collections::BTreeSet;

use laravel::storage;
use laravel::stream::TryStreamExt;
use laravel::testing::prelude::*;
use laravel::workflow::{self, Status};

use app::chaos::Chaos;
use app::models::{Announcement, Delivery, Post};
use app::publishing::procedures::publish_post::{PublishPost, PublishPostPayload};

fn on_a_worker() -> Application {
    let dir = tempfile::tempdir().expect("a directory for the database");
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("blog.sqlite").display());
    app::testing::configure()
        .with_envs([
            ("DATABASE_URL", url),
            ("QUEUE_CONNECTION", "database".to_owned()),
            ("WORKFLOW_STORE", "database".to_owned()),
            ("MAIL_MAILER", "mailbox".to_owned()),
            ("ANNOUNCE_BATCH_SIZE", "2".to_owned()),
        ])
        .with_services(move |services| {
            services.instance(dir);
        })
        .create()
}

const READERS: [&str; 5] = [
    "ada@example.com",
    "brian@example.com",
    "carol@example.com",
    "dennis@example.com",
    "edsger@example.com",
];

async fn work(app: &Application) {
    app.command("queue:work --stop-when-empty").await.assert_successful();
}

async fn publish(post: &Post, at: Option<laravel::time::Timestamp>) -> laravel::Result<Announcement> {
    let published = PublishPost::run(PublishPostPayload {
        post_id: Some(post.id),
        publish_at: at,
        ..PublishPostPayload::default()
    })
    .await?;
    Announcement::find_or_fail(published.announcement_id.expect("an announcement")).await
}

/// Who got the post, once each: the Outbox rows and the mailbox's files, one per email the
/// worker sent.
async fn announced(disk: &storage::FakeDisk) -> laravel::Result<Vec<String>> {
    let deliveries = Delivery::query()
        .filter(Delivery::kind.eq("announcement"))
        .order_by(Delivery::recipient.asc())
        .get()
        .await?;
    let mut recipients = Vec::new();
    for delivery in deliveries {
        disk.assert_exists(&app::mail::mailbox::path(delivery.id)).await;
        recipients.push(delivery.recipient);
    }
    let unique: BTreeSet<&String> = recipients.iter().collect();
    assert_eq!(unique.len(), recipients.len(), "someone got the post twice");
    let files: Vec<String> = storage::files("mailbox")?.try_collect().await?;
    assert_eq!(files.len(), recipients.len(), "one email per Outbox row: {files:?}");
    Ok(recipients)
}

/// A batch fails halfway (the switch lets three deliveries through, then fails one): the run
/// fails at its second batch, which rolled back whole, so carol, who was in it, got nothing yet.
/// `workflow:retry` resumes from that batch: everyone gets the post exactly once.
#[laravel::test(app = on_a_worker)]
async fn a_failed_batch_retries_without_emailing_anyone_twice(app: Application) -> laravel::Result<()> {
    app.command("migrate").await.assert_successful();
    let disk = storage::fake("local")?;
    for email in READERS {
        support::subscriber(email, "confirmed").await?;
    }
    support::subscriber("pending@example.com", "pending").await?;
    Chaos { after: 3, remaining: 1 }.arm().await?;
    let post = support::draft("Durable", "durable").await?;

    let announcement = publish(&post, None).await?;
    work(&app).await;

    let run_id = announcement.run_id.expect("started");
    let run = workflow::find(run_id).await?.unwrap();
    assert_eq!(run.status(), Status::Failed);
    assert!(
        run.error()
            .unwrap()
            .contains("Simulated failure delivering to subscriber #4"),
        "{:?}",
        run.error()
    );
    let failed: Vec<&str> = run
        .steps()
        .iter()
        .filter(|step| step.error().is_some())
        .map(|step| step.name())
        .filter(|name| name.contains("::actions::"))
        .collect();
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert!(failed[0].ends_with("send_batch#2"), "{failed:?}");
    assert_eq!(announced(&disk).await?, ["ada@example.com", "brian@example.com"]);
    assert_eq!(Announcement::find_or_fail(announcement.id).await?.batches_done, 1);

    app.command_args(["workflow:retry", &run_id.to_string()])
        .await
        .assert_successful();
    work(&app).await;

    assert_eq!(workflow::find(run_id).await?.unwrap().status(), Status::Completed);
    assert_eq!(announced(&disk).await?, READERS.map(str::to_owned).to_vec());
    let announcement = Announcement::find_or_fail(announcement.id).await?;
    assert_eq!(
        (
            announcement.batches_done,
            announcement.notified,
            announcement.outcome.as_deref()
        ),
        (3, 5, Some("announced"))
    );
    assert_eq!(Chaos::load().await?.remaining, 0);
    Ok(())
}

/// A scheduled post is announced when it goes live, by a delayed start, and not before.
#[laravel::test(app = on_a_worker)]
async fn a_scheduled_post_announces_when_it_goes_live(app: Application) -> laravel::Result<()> {
    app.command("migrate").await.assert_successful();
    let disk = storage::fake("local")?;
    app.freeze_time();
    support::subscriber("ada@example.com", "confirmed").await?;
    let post = support::draft("Later", "later").await?;
    let at = laravel::now().timestamp() + 2.hours();

    let announcement = publish(&post, Some(at)).await?;
    work(&app).await;

    let run_id = announcement.run_id.expect("started");
    assert_eq!(Announcement::find_or_fail(announcement.id).await?.outcome, None);
    assert_ne!(workflow::find(run_id).await?.unwrap().status(), Status::Completed);
    assert!(announced(&disk).await?.is_empty());

    app.travel(121.minutes());
    work(&app).await;

    assert_eq!(workflow::find(run_id).await?.unwrap().status(), Status::Completed);
    assert_eq!(announced(&disk).await?, ["ada@example.com"]);
    Ok(())
}

/// A confirmation email that fails on every try (three, from `send_confirmation`'s `tries`) is
/// in the Outbox as failed, with its error, written by the action's `failed` hook.
#[laravel::test(app = on_a_worker)]
async fn a_confirmation_that_fails_for_good_is_recorded(app: Application) -> laravel::Result<()> {
    app.command("migrate").await.assert_successful();
    let _disk = storage::fake("local")?;
    Chaos { after: 0, remaining: 3 }.arm().await?;

    app.post("/subscriptions")
        .form([("email", "unlucky@example.com")])
        .from("/")
        .await
        .assert_redirect_to("/");
    for _ in 0..3 {
        // Each retry waits for its backoff: make it due now.
        let due = laravel::time::Timestamp::UNIX_EPOCH;
        laravel::db::query!("UPDATE jobs SET available_at = {due}")
            .update()
            .await?;
        work(&app).await;
    }

    let deliveries = Delivery::all().await?;
    assert_eq!(deliveries.len(), 1, "three tries, one failed row");
    assert_eq!(deliveries[0].status, "failed");
    assert_eq!(deliveries[0].kind, "confirmation");
    assert!(
        deliveries[0].error.as_deref().unwrap().contains("Simulated failure"),
        "{:?}",
        deliveries[0].error
    );
    assert_eq!(Chaos::load().await?.remaining, 0);
    Ok(())
}
