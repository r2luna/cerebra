//! Tests of the `CreatePost` procedure.

use laravel::testing::prelude::*;

use app::models::Post;
use app::publishing::procedures::create_post;

fn draft(title: &str) -> create_post::CreatePostPayload {
    create_post::CreatePostPayload {
        title: title.to_owned(),
        body: "Some **text**.".to_owned(),
        ..create_post::CreatePostPayload::default()
    }
}

#[laravel::test(app = ::app::testing::create)]
async fn create_post_runs(_app: Application) -> laravel::Result<()> {
    let payload = create_post::CreatePost::run(draft("Hello, World!")).await?;

    let post = Post::find_or_fail(payload.post_id.expect("inserted")).await?;
    assert_eq!(post.slug, "hello-world");
    assert_eq!(post.published_at, None, "a draft");

    Ok(())
}

/// The same title twice: the second post gets `-2`, then `-3`.
#[laravel::test(app = ::app::testing::create)]
async fn slugs_are_unique(_app: Application) -> laravel::Result<()> {
    let slugs: Vec<Option<String>> = [
        create_post::CreatePost::run(draft("Same title")).await?.slug,
        create_post::CreatePost::run(draft("Same title")).await?.slug,
        create_post::CreatePost::run(draft("Same  title!")).await?.slug,
    ]
    .into();
    assert_eq!(
        slugs,
        [
            Some("same-title".into()),
            Some("same-title-2".into()),
            Some("same-title-3".into())
        ]
    );
    Ok(())
}

/// The payload's rules run before the first step: nothing is written.
#[laravel::test(app = ::app::testing::create)]
async fn an_invalid_post_is_refused(_app: Application) -> laravel::Result<()> {
    let error = create_post::CreatePost::run(create_post::CreatePostPayload::default())
        .await
        .expect_err("title and body are required");
    assert_eq!(error.status().as_u16(), 422);
    assert!(Post::all().await?.is_empty());
    Ok(())
}
