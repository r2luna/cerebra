//! Tests of the durable `AnnounceNewPost` procedure, as publishing starts it. The test
//! application runs workflows on the `sync` queue and the `memory` store, so a run goes to its
//! end inside the publish. `tests/announcements_worker.rs` runs it on a real worker.

mod support;

use std::collections::BTreeSet;

use laravel::mail;
use laravel::testing::prelude::*;
use laravel::workflow::{self, Status};

use app::audience::actions::claim_post::ALREADY_ANNOUNCED;
use app::audience::procedures::announce_new_post::{AnnounceNewPost, AnnounceNewPostPayload};
use app::mail::NewPostMail;
use app::models::{Announcement, Delivery, Post};
use app::publishing::procedures::publish_post::{PublishPost, PublishPostPayload};
use app::publishing::procedures::unpublish_post::{UnpublishPost, UnpublishPostPayload};

const CONFIRMED: [&str; 5] = [
    "ada@example.com",
    "brian@example.com",
    "carol@example.com",
    "dennis@example.com",
    "edsger@example.com",
];

/// Five confirmed subscribers, one pending and one unsubscribed.
async fn audience() -> laravel::Result<()> {
    for email in CONFIRMED {
        support::subscriber(email, "confirmed").await?;
    }
    support::subscriber("pending@example.com", "pending").await?;
    support::subscriber("gone@example.com", "unsubscribed").await?;
    Ok(())
}

async fn publish(post: &Post) -> laravel::Result<PublishPostPayload> {
    PublishPost::run(PublishPostPayload {
        post_id: Some(post.id),
        ..PublishPostPayload::default()
    })
    .await
}

/// Who got an announcement, once each.
async fn announced_to() -> laravel::Result<Vec<String>> {
    let deliveries = Delivery::query()
        .filter(Delivery::kind.eq("announcement"))
        .get()
        .await?;
    let recipients: Vec<String> = deliveries.into_iter().map(|delivery| delivery.recipient).collect();
    let unique: BTreeSet<&String> = recipients.iter().collect();
    assert_eq!(
        unique.len(),
        recipients.len(),
        "someone got the post twice: {recipients:?}"
    );
    let mut recipients = recipients;
    recipients.sort();
    Ok(recipients)
}

/// Publishing announces the post to each confirmed subscriber once, in batches of two (three
/// batches for five), and records the stats. The pending and the unsubscribed get nothing.
#[laravel::test(app = ::app::testing::create)]
async fn announce_new_post_runs(_app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    audience().await?;
    let post = support::draft("Hello, subscribers", "hello-subscribers").await?;

    let published = publish(&post).await?;

    assert_eq!(announced_to().await?, CONFIRMED.map(str::to_owned).to_vec());
    mail.assert_queued_times::<NewPostMail>(5);
    mail.assert_queued_where::<NewPostMail>(|queued| {
        queued.mailable().title == "Hello, subscribers"
            && queued.mailable().url.ends_with("/posts/hello-subscribers")
            && queued.mailable().unsubscribe_url.contains("signature=")
            && queued.has_to("ada@example.com")
    });
    let announcement = Announcement::find_or_fail(published.announcement_id.unwrap()).await?;
    assert_eq!(announcement.outcome.as_deref(), Some("announced"));
    assert_eq!(announcement.claimed_post_id, Some(post.id));
    assert_eq!(
        (
            announcement.subscribers,
            announcement.batch_size,
            announcement.batches_done,
            announcement.notified
        ),
        (5, 2, 3, 5)
    );
    let run = workflow::find(announcement.run_id.unwrap()).await?.unwrap();
    assert_eq!(run.status(), Status::Completed);
    // Cerebra's own bookkeeping steps (`cerebra:processing`, …) aside, one step per action.
    let steps: Vec<&str> = run
        .steps()
        .iter()
        .map(|step| step.name())
        .filter(|name| name.contains("::actions::"))
        .collect();
    assert_eq!(steps.len(), 8, "claim, snapshot, five batch slots, stats: {steps:?}");
    assert!(steps[6].ends_with("send_batch#5"), "{steps:?}");
    Ok(())
}

/// No confirmed subscriber: the run announces to no one, and still claims the post.
#[laravel::test(app = ::app::testing::create)]
async fn no_subscribers_announce_to_no_one(_app: Application) -> laravel::Result<()> {
    support::subscriber("pending@example.com", "pending").await?;
    let post = support::draft("Quiet", "quiet").await?;

    let published = publish(&post).await?;

    assert!(announced_to().await?.is_empty());
    let announcement = Announcement::find_or_fail(published.announcement_id.unwrap()).await?;
    assert_eq!((announcement.notified, announcement.batches_done), (0, 0));
    assert_eq!(announcement.outcome.as_deref(), Some("announced"));
    Ok(())
}

/// Publish → unpublish → publish: the post was announced once, and is not again. The second
/// publish starts no run.
#[laravel::test(app = ::app::testing::create)]
async fn republishing_does_not_announce_again(_app: Application) -> laravel::Result<()> {
    audience().await?;
    let post = support::draft("Once", "once").await?;
    publish(&post).await?;
    UnpublishPost::run(UnpublishPostPayload {
        post_id: Some(post.id),
        ..UnpublishPostPayload::default()
    })
    .await?;

    let again = publish(&post).await?;

    assert_eq!(again.announcement_id, None);
    assert_eq!(Announcement::all().await?.len(), 1);
    assert_eq!(announced_to().await?.len(), 5);
    Ok(())
}

/// Two runs for one post (two publishes racing past `start_announcement`'s check): the second
/// finds the post claimed and cancels, sending nothing.
#[laravel::test(app = ::app::testing::create)]
async fn a_second_run_for_a_post_cancels(_app: Application) -> laravel::Result<()> {
    audience().await?;
    let post = support::draft("Raced", "raced").await?;
    publish(&post).await?;
    let second = laravel::model::create!(Announcement {
        post_id: post.id,
        run_id: None::<laravel::workflow::RunId>,
        starts_at: laravel::now().timestamp(),
        claimed_post_id: None::<i64>,
        outcome: None::<String>,
        subscribers: 0,
        batch_size: 0,
        batches_done: 0,
        notified: 0,
        finished_at: None::<laravel::time::Timestamp>,
    })
    .await?;

    let run_id = AnnounceNewPost::start(AnnounceNewPostPayload {
        announcement_id: second.id,
        post_id: post.id,
        ..AnnounceNewPostPayload::default()
    })
    .await?;

    let second = Announcement::find_or_fail(second.id).await?;
    assert_eq!(second.outcome.as_deref(), Some(ALREADY_ANNOUNCED));
    assert_eq!(second.claimed_post_id, None);
    assert_eq!(announced_to().await?.len(), 5);
    let run = workflow::find(run_id).await?.unwrap();
    assert_eq!(run.status(), Status::Completed, "a cancelled procedure ends its run");
    Ok(())
}

/// A post scheduled for later is not announced by a run that starts before it goes live.
#[laravel::test(app = ::app::testing::create)]
async fn a_run_before_the_post_is_live_cancels(_app: Application) -> laravel::Result<()> {
    audience().await?;
    let post = support::scheduled("Tomorrow", "tomorrow").await?;
    let announcement = laravel::model::create!(Announcement {
        post_id: post.id,
        run_id: None::<laravel::workflow::RunId>,
        starts_at: laravel::now().timestamp(),
        claimed_post_id: None::<i64>,
        outcome: None::<String>,
        subscribers: 0,
        batch_size: 0,
        batches_done: 0,
        notified: 0,
        finished_at: None::<laravel::time::Timestamp>,
    })
    .await?;

    AnnounceNewPost::start(AnnounceNewPostPayload {
        announcement_id: announcement.id,
        post_id: post.id,
        ..AnnounceNewPostPayload::default()
    })
    .await?;

    let announcement = Announcement::find_or_fail(announcement.id).await?;
    assert!(announcement.outcome.unwrap().starts_with("skipped"));
    assert_eq!(announcement.claimed_post_id, None, "a later run can still announce it");
    assert!(announced_to().await?.is_empty());
    Ok(())
}
