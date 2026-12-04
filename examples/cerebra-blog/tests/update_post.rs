//! Tests of the `UpdatePost` procedure.

use laravel::testing::prelude::*;

use app::models::Post;
use app::publishing::procedures::create_post::{CreatePost, CreatePostPayload};
use app::publishing::procedures::update_post;

async fn post(title: &str) -> laravel::Result<i64> {
    let created = CreatePost::run(CreatePostPayload {
        title: title.to_owned(),
        body: "Body".to_owned(),
        ..CreatePostPayload::default()
    })
    .await?;
    Ok(created.post_id.expect("inserted"))
}

fn edit(id: i64, title: &str, body: &str) -> update_post::UpdatePostPayload {
    update_post::UpdatePostPayload {
        post_id: Some(id),
        title: title.to_owned(),
        body: body.to_owned(),
        ..update_post::UpdatePostPayload::default()
    }
}

#[laravel::test(app = ::app::testing::create)]
async fn update_post_runs(_app: Application) -> laravel::Result<()> {
    let id = post("First title").await?;
    update_post::UpdatePost::run(edit(id, "First title", "New body")).await?;
    let saved = Post::find_or_fail(id).await?;
    assert_eq!(
        (saved.body.as_str(), saved.slug.as_str()),
        ("New body", "first-title"),
        "same title, same slug"
    );

    update_post::UpdatePost::run(edit(id, "A new title", "New body")).await?;
    assert_eq!(
        Post::find_or_fail(id).await?.slug,
        "a-new-title",
        "a new title, a new slug"
    );
    Ok(())
}

/// A new title that another post's slug already has gets a number; the post's own slug never
/// counts as taken.
#[laravel::test(app = ::app::testing::create)]
async fn an_update_keeps_slugs_unique(_app: Application) -> laravel::Result<()> {
    post("Taken").await?;
    let id = post("Other").await?;
    update_post::UpdatePost::run(edit(id, "Taken", "Body")).await?;
    assert_eq!(Post::find_or_fail(id).await?.slug, "taken-2");
    update_post::UpdatePost::run(edit(id, "Taken", "Changed body")).await?;
    assert_eq!(Post::find_or_fail(id).await?.slug, "taken-2", "kept");
    Ok(())
}

#[laravel::test(app = ::app::testing::create)]
async fn a_missing_post_is_a_404(_app: Application) {
    let error = update_post::UpdatePost::run(edit(999, "Title", "Body"))
        .await
        .expect_err("no such post");
    assert_eq!(error.status().as_u16(), 404);
}
