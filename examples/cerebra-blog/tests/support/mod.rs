//! What the HTTP tests share: an admin, and posts in each state.

#![allow(dead_code)]

use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

use app::models::{Post, User};

pub const EMAIL: &str = "admin@example.com";
pub const PASSWORD: &str = "synthetic-admin-password-7Q2";

pub async fn admin() -> laravel::Result<User> {
    User::ensure_admin(EMAIL, PASSWORD).await
}

pub async fn post(title: &str, slug: &str, published_at: Option<Timestamp>) -> laravel::Result<Post> {
    create!(Post {
        title: title,
        slug: slug,
        body: "A **Markdown** body.",
        published_at: published_at,
    })
    .await
}

pub async fn published(title: &str, slug: &str) -> laravel::Result<Post> {
    post(title, slug, Some(laravel::now().timestamp() - 1.hours())).await
}

pub async fn draft(title: &str, slug: &str) -> laravel::Result<Post> {
    post(title, slug, None).await
}

pub async fn scheduled(title: &str, slug: &str) -> laravel::Result<Post> {
    post(title, slug, Some(laravel::now().timestamp() + 24.hours())).await
}
