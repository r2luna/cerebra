//! Tests of the `DeletePost` procedure.

use laravel::testing::prelude::*;

use app::models::Post;
use app::publishing::procedures::create_post::{CreatePost, CreatePostPayload};
use app::publishing::procedures::delete_post;

#[laravel::test(app = ::app::testing::create)]
async fn delete_post_runs(_app: Application) -> laravel::Result<()> {
    let created = CreatePost::run(CreatePostPayload {
        title: "To delete".to_owned(),
        body: "Body".to_owned(),
        ..CreatePostPayload::default()
    })
    .await?;
    let id = created.post_id.expect("inserted");

    delete_post::DeletePost::run(delete_post::DeletePostPayload {
        post_id: Some(id),
        ..delete_post::DeletePostPayload::default()
    })
    .await?;

    assert!(Post::find(id).await?.is_none());
    Ok(())
}
