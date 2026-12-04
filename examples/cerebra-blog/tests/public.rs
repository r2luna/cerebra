//! The public pages: the `blog` domain's queries, which never show a draft.

mod support;

use laravel::testing::prelude::*;

#[laravel::test]
async fn the_home_page_lists_only_published_posts(app: Application) -> laravel::Result<()> {
    support::published("Live post", "live-post").await?;
    support::draft("Secret draft", "secret-draft").await?;
    support::scheduled("Future post", "future-post").await?;

    let page = app.get("/").await.assert_ok().assert_inertia();
    page.component("blog/Index")
        .has_count("posts", 1)
        .equals("posts.0.title", "Live post")
        .equals("posts.0.excerpt", "A Markdown body.");
    Ok(())
}

#[laravel::test]
async fn a_post_page_shows_its_body(app: Application) -> laravel::Result<()> {
    support::published("Live post", "live-post").await?;
    support::published("Another", "another").await?;

    let page = app.get("/posts/live-post").await.assert_ok().assert_inertia();
    page.component("blog/Show")
        .equals("post.title", "Live post")
        .equals("post.body", "A **Markdown** body.")
        .has_count("recent", 1);
    Ok(())
}

/// A draft's and a scheduled post's slugs are `404`s, like a slug that doesn't exist.
#[laravel::test]
async fn unpublished_slugs_are_not_found(app: Application) -> laravel::Result<()> {
    support::draft("Secret draft", "secret-draft").await?;
    support::scheduled("Future post", "future-post").await?;
    for slug in ["secret-draft", "future-post", "missing"] {
        app.get(format!("/posts/{slug}")).await.assert_not_found();
    }
    Ok(())
}
