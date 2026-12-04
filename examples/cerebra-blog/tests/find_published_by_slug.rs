//! Tests of the `find_published_by_slug` query.

use laravel::model::create;
use laravel::testing::prelude::*;

use app::blog::queries::find_published_by_slug;
use app::models::Post;

#[laravel::test(app = ::app::testing::create)]
async fn find_published_by_slug_reads(_app: Application) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    for (slug, published_at) in [
        ("live", Some(now - 1.hours())),
        ("draft", None),
        ("soon", Some(now + 1.hours())),
    ] {
        create!(Post {
            title: slug,
            slug: slug,
            body: "Body",
            published_at: published_at,
        })
        .await?;
    }

    let result = find_published_by_slug::find_published_by_slug("live").await?;
    assert_eq!(result.map(|post| post.slug).as_deref(), Some("live"));
    for hidden in ["draft", "soon", "missing"] {
        assert!(
            find_published_by_slug::find_published_by_slug(hidden).await?.is_none(),
            "{hidden}"
        );
    }

    Ok(())
}
