//! Tests of the `recent_posts` query.

use laravel::model::create;
use laravel::testing::prelude::*;

use app::blog::queries::recent_posts;
use app::models::Post;

#[laravel::test(app = ::app::testing::create)]
async fn recent_posts_reads(_app: Application) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    for hours in 1..=4 {
        let slug = format!("post-{hours}");
        create!(Post {
            title: &slug,
            slug: &slug,
            body: "Body",
            published_at: Some(now - hours.hours()),
        })
        .await?;
    }

    let result = recent_posts::recent_posts(2).await?;

    let slugs: Vec<&str> = result.iter().map(|post| post.slug.as_str()).collect();
    assert_eq!(slugs, ["post-1", "post-2"]);

    Ok(())
}
