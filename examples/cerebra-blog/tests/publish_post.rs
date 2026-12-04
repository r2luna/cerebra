//! Tests of the `PublishPost` procedure.

use laravel::testing::prelude::*;
use laravel::workflow;

use app::audience::procedures::announce_new_post::AnnounceNewPostWorkflow;
use app::models::Post;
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

/// Publishing sets `published_at` and starts the announcement to the subscribers.
#[laravel::test(app = ::app::testing::create)]
async fn publish_post_runs(_app: Application) -> laravel::Result<()> {
    let workflows = workflow::fake();
    let id = draft().await?;
    let payload = publish_post::PublishPost::run(publish_post::PublishPostPayload {
        post_id: Some(id),
        ..publish_post::PublishPostPayload::default()
    })
    .await?;

    assert!(Post::find_or_fail(id).await?.is_published());
    assert_eq!(payload.slug.as_deref(), Some("to-publish"));
    workflows.assert_started_times::<AnnounceNewPostWorkflow>(1);
    assert!(payload.announcement_id.is_some());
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
