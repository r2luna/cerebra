//! Tests of the `PublishPost` procedure.

use laravel::queue;
use laravel::testing::prelude::*;

use app::models::Post;
use app::publishing::actions::notify_subscribers::notify_subscribers;
use app::publishing::procedures::create_post::{CreatePost, CreatePostPayload};
use app::publishing::procedures::publish_post;

async fn draft() -> laravel::Result<i64> {
    let created = CreatePost::run(CreatePostPayload {
        title: "To publish".to_owned(),
        body: "Body".to_owned(),
        ..CreatePostPayload::default()
    })
    .await?;
    Ok(created.post_id.expect("inserted"))
}

/// Publishing sets `published_at` and queues the subscribers' notification.
#[laravel::test(app = ::app::testing::create)]
async fn publish_post_runs(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let id = draft().await?;
    let payload = publish_post::PublishPost::run(publish_post::PublishPostPayload {
        post_id: Some(id),
        ..publish_post::PublishPostPayload::default()
    })
    .await?;

    assert!(Post::find_or_fail(id).await?.is_published());
    assert_eq!(payload.slug.as_deref(), Some("to-publish"));
    queue.assert_pushed_times::<notify_subscribers::Job>(1);
    Ok(())
}

/// A time in the future schedules the post: it isn't published yet.
#[laravel::test(app = ::app::testing::create)]
async fn a_future_time_schedules_the_post(_app: Application) -> laravel::Result<()> {
    let id = draft().await?;
    let at = laravel::now().timestamp() + 2.hours();
    publish_post::PublishPost::run(publish_post::PublishPostPayload {
        post_id: Some(id),
        publish_at: Some(at),
        ..publish_post::PublishPostPayload::default()
    })
    .await?;
    let post = Post::find_or_fail(id).await?;
    // Stored to the microsecond: compare whole seconds.
    assert_eq!(post.published_at.map(|at| at.as_second()), Some(at.as_second()));
    assert!(!post.is_published());
    Ok(())
}
