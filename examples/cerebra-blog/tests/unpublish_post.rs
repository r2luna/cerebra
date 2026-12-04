//! Tests of the `UnpublishPost` procedure.

use laravel::testing::prelude::*;

use app::models::Post;
use app::publishing::procedures::create_post::{CreatePost, CreatePostPayload};
use app::publishing::procedures::publish_post::{PublishPost, PublishPostPayload};
use app::publishing::procedures::unpublish_post;

#[laravel::test(app = ::app::testing::create)]
async fn unpublish_post_runs(_app: Application) -> laravel::Result<()> {
    let created = CreatePost::run(CreatePostPayload {
        title: "Back to draft".to_owned(),
        body: "Body".to_owned(),
        ..CreatePostPayload::default()
    })
    .await?;
    let id = created.post_id.expect("inserted");
    PublishPost::run(PublishPostPayload {
        post_id: Some(id),
        ..PublishPostPayload::default()
    })
    .await?;

    unpublish_post::UnpublishPost::run(unpublish_post::UnpublishPostPayload {
        post_id: Some(id),
        ..unpublish_post::UnpublishPostPayload::default()
    })
    .await?;

    assert_eq!(Post::find_or_fail(id).await?.published_at, None);
    Ok(())
}
