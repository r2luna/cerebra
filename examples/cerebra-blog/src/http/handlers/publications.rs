//! A post's publication, a sub-resource of the post: `POST` publishes (now, or at `publish_at`),
//! `DELETE` takes it back to draft.

use laravel::inertia;
use laravel::prelude::*;

use crate::http::handlers::admin_posts;
use crate::publishing::procedures::publish_post::{PublishPost, PublishPostPayload};
use crate::publishing::procedures::unpublish_post::{UnpublishPost, UnpublishPostPayload};

pub async fn store(Params(id): Params<i64>, request: Request) -> laravel::Result<Redirect> {
    let mut payload = request.parse::<PublishPostPayload>()?;
    payload.post_id = Some(id);
    let published = PublishPost::run(payload).await?;
    let scheduled = published.published_at.is_some_and(|at| at > laravel::now().timestamp());
    inertia::flash(
        "status",
        if scheduled {
            "Post scheduled."
        } else {
            "Post published. Subscribers will be notified."
        },
    )?;
    Ok(redirect!(admin_posts::index))
}

pub async fn destroy(Params(id): Params<i64>) -> laravel::Result<Redirect> {
    UnpublishPost::run(UnpublishPostPayload {
        post_id: Some(id),
        ..UnpublishPostPayload::default()
    })
    .await?;
    inertia::flash("status", "Post taken back to draft.")?;
    Ok(redirect!(admin_posts::index))
}
