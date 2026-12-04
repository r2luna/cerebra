//! The admin's posts: every change runs a `publishing` procedure. An invalid form is Cerebra's
//! `InvalidPayload`, a `422` that Laravel turns into the form's errors.

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::models::Post;
use crate::publishing::procedures::create_post::{CreatePost, CreatePostPayload};
use crate::publishing::procedures::delete_post::{DeletePost, DeletePostPayload};
use crate::publishing::procedures::update_post::{UpdatePost, UpdatePostPayload};

/// A post in the admin's table.
#[derive(Serialize)]
pub struct Row {
    pub id: i64,
    pub title: String,
    pub slug: String,
    /// `draft`, `scheduled` or `published`.
    pub status: &'static str,
    pub published_at: Option<Timestamp>,
    pub updated_at: Timestamp,
}

impl From<Post> for Row {
    fn from(post: Post) -> Self {
        let status = match post.published_at {
            None => "draft",
            Some(_) if post.is_published() => "published",
            Some(_) => "scheduled",
        };
        Self {
            id: post.id,
            title: post.title,
            slug: post.slug,
            status,
            published_at: post.published_at,
            updated_at: post.updated_at,
        }
    }
}

/// A post in the edit form.
#[derive(Serialize)]
pub struct Editable {
    pub id: i64,
    pub title: String,
    pub body: String,
    pub slug: String,
}

#[laravel::auth::page(home)]
pub async fn index() -> laravel::Result<Page> {
    let posts: Vec<Row> = Post::query()
        .order_by(Post::updated_at.desc())
        .get()
        .await?
        .into_iter()
        .map(Row::from)
        .collect();
    Ok(inertia::render("admin/posts/Index", props! { posts }))
}

pub async fn create() -> Page {
    inertia::render("admin/posts/Form", props! { post => None::<Editable> })
}

pub async fn store(request: Request) -> laravel::Result<Redirect> {
    let created = CreatePost::run(request.parse::<CreatePostPayload>()?).await?;
    inertia::flash(
        "status",
        format!("Draft saved at /posts/{}.", created.slug.unwrap_or_default()),
    )?;
    Ok(redirect!(index))
}

pub async fn edit(Params(id): Params<i64>) -> laravel::Result<Page> {
    let post = Post::find_or_fail(id).await?;
    let post = Editable {
        id: post.id,
        title: post.title,
        body: post.body,
        slug: post.slug,
    };
    Ok(inertia::render("admin/posts/Form", props! { post => Some(post) }))
}

pub async fn update(Params(id): Params<i64>, request: Request) -> laravel::Result<Redirect> {
    let mut payload = request.parse::<UpdatePostPayload>()?;
    payload.post_id = Some(id);
    UpdatePost::run(payload).await?;
    inertia::flash("status", "Post saved.")?;
    Ok(redirect!(index))
}

pub async fn destroy(Params(id): Params<i64>) -> laravel::Result<Redirect> {
    DeletePost::run(DeletePostPayload {
        post_id: Some(id),
        ..DeletePostPayload::default()
    })
    .await?;
    inertia::flash("status", "Post deleted.")?;
    Ok(redirect!(index))
}
