//! Tests of the `published_posts` query.

use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

use app::blog::queries::published_posts;
use app::models::Post;

/// A post published at `published` (in the past or the future), or a draft.
pub async fn post(title: &str, slug: &str, published: Option<Timestamp>) -> laravel::Result<Post> {
    create!(Post {
        title: title,
        slug: slug,
        body: "Body",
        published_at: published,
    })
    .await
}

#[laravel::test(app = ::app::testing::create)]
async fn published_posts_reads(_app: Application) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    post("Older", "older", Some(now - 48.hours())).await?;
    post("Newer", "newer", Some(now - 1.hours())).await?;
    post("Draft", "draft", None).await?;
    post("Scheduled", "scheduled", Some(now + 24.hours())).await?;

    let result = published_posts::published_posts().await?;

    let titles: Vec<&str> = result.iter().map(|post| post.title.as_str()).collect();
    assert_eq!(titles, ["Newer", "Older"], "published only, newest first");

    Ok(())
}
