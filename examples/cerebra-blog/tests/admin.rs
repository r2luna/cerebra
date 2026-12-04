//! The admin: login through the `identity` domain, then post CRUD through the `publishing`
//! domain's procedures.

mod support;

use laravel::testing::prelude::*;
use laravel::workflow;

use app::audience::procedures::announce_new_post::AnnounceNewPostWorkflow;
use app::identity::FAILED;
use app::models::{Post, User};

// ------------------------------------------------------------------ access

#[laravel::test]
async fn admin_routes_redirect_guests_to_login(app: Application) -> laravel::Result<()> {
    let post = support::draft("Draft", "draft").await?;
    for path in [
        "/admin".to_owned(),
        "/admin/posts".to_owned(),
        "/admin/posts/create".to_owned(),
        format!("/admin/posts/{}/edit", post.id),
        "/admin/architecture".to_owned(),
    ] {
        app.get(&path).await.assert_redirect_to("/admin/login");
    }
    app.post("/admin/posts")
        .form([("title", "Sneaky"), ("body", "Body")])
        .await
        .assert_redirect_to("/admin/login");
    app.delete(format!("/admin/posts/{}", post.id))
        .await
        .assert_redirect_to("/admin/login");
    assert_eq!(Post::all().await?.len(), 1, "nothing changed");
    Ok(())
}

/// A logged-in user who isn't an admin is refused.
#[laravel::test]
async fn non_admins_are_forbidden(app: Application) -> laravel::Result<()> {
    let writer = User::factory().create().await?;
    app.get("/admin/posts").acting_as(&writer).await.assert_forbidden();
    Ok(())
}

// ------------------------------------------------------------------ login

#[laravel::test]
async fn a_wrong_password_is_rejected(app: Application) -> laravel::Result<()> {
    support::admin().await?;
    app.post("/admin/login")
        .from("/admin/login")
        .form([("email", support::EMAIL), ("password", "not the password")])
        .await
        .assert_redirect_back_with_errors(&["email"])
        .assert_invalid_messages(&[("email", FAILED)])
        .assert_guest();
    Ok(())
}

#[laravel::test]
async fn the_right_password_logs_in_and_logout_logs_out(app: Application) -> laravel::Result<()> {
    let admin = support::admin().await?;
    let login = app
        .post("/admin/login")
        .form([("email", "ADMIN@example.com"), ("password", support::PASSWORD)])
        .await;
    login.assert_redirect_to("/admin/posts").assert_authenticated_as(&admin);
    app.get("/admin/posts").with_cookies_from(&login).await.assert_ok();
    assert!(User::find_or_fail(admin.id).await?.last_login_at.is_some(), "recorded");

    let logout = app.post("/admin/logout").with_cookies_from(&login).await;
    logout.assert_redirect_to("/").assert_guest();
    app.get("/admin/posts")
        .with_cookies_from(&logout)
        .await
        .assert_redirect_to("/admin/login");
    Ok(())
}

// ------------------------------------------------------------------ CRUD

#[laravel::test]
async fn posts_go_through_their_whole_life(app: Application) -> laravel::Result<()> {
    let admin = support::admin().await?;

    // Create: a draft, invisible to the public.
    app.post("/admin/posts")
        .acting_as(&admin)
        .form([("title", "My first post"), ("body", "Hello **readers**.")])
        .await
        .assert_redirect_to("/admin/posts");
    let post = Post::query().first().await?.expect("created");
    assert_eq!((post.slug.as_str(), post.published_at), ("my-first-post", None));
    app.get("/posts/my-first-post").await.assert_not_found();

    // Read: the admin's table and edit form.
    let table = app
        .get("/admin/posts")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    table
        .component("admin/posts/Index")
        .has_count("posts", 1)
        .equals("posts.0.status", "draft");
    app.get(format!("/admin/posts/{}/edit", post.id))
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .component("admin/posts/Form")
        .equals("post.title", "My first post");

    // Update.
    app.put(format!("/admin/posts/{}", post.id))
        .acting_as(&admin)
        .form([("title", "My first post, edited"), ("body", "Edited.")])
        .await
        .assert_redirect_to("/admin/posts");
    let post = Post::find_or_fail(post.id).await?;
    assert_eq!(
        (post.title.as_str(), post.body.as_str()),
        ("My first post, edited", "Edited.")
    );
    assert_eq!(post.slug, "my-first-post-edited");

    // Publish: public now, and the announcement to the subscribers is started.
    let workflows = workflow::fake();
    app.post(format!("/admin/posts/{}/publication", post.id))
        .acting_as(&admin)
        .await
        .assert_redirect_to("/admin/posts");
    workflows.assert_started_times::<AnnounceNewPostWorkflow>(1);
    app.get("/posts/my-first-post-edited").await.assert_ok();

    // Unpublish: a draft again.
    app.delete(format!("/admin/posts/{}/publication", post.id))
        .acting_as(&admin)
        .await
        .assert_redirect_to("/admin/posts");
    app.get("/posts/my-first-post-edited").await.assert_not_found();
    workflows.assert_started_times::<AnnounceNewPostWorkflow>(1);

    // Delete.
    app.delete(format!("/admin/posts/{}", post.id))
        .acting_as(&admin)
        .await
        .assert_redirect_to("/admin/posts");
    assert!(Post::all().await?.is_empty());
    Ok(())
}

/// A future `publish_at` schedules the post: not public yet, and marked scheduled.
#[laravel::test]
async fn a_post_can_be_scheduled(app: Application) -> laravel::Result<()> {
    let admin = support::admin().await?;
    let post = support::draft("Later", "later").await?;
    let at = (laravel::now().timestamp() + 3.hours()).to_string();
    app.post(format!("/admin/posts/{}/publication", post.id))
        .acting_as(&admin)
        .json(serde_json::json!({ "publish_at": at }))
        .await;
    app.get("/posts/later").await.assert_not_found();
    app.get("/admin/posts")
        .acting_as(&admin)
        .await
        .assert_inertia()
        .equals("posts.0.status", "scheduled");
    Ok(())
}

/// Cerebra's `InvalidPayload` is the form's errors: back to the form, nothing written.
#[laravel::test]
async fn invalid_posts_show_their_errors(app: Application) -> laravel::Result<()> {
    let admin = support::admin().await?;
    app.post("/admin/posts")
        .acting_as(&admin)
        .from("/admin/posts/create")
        .form([("title", ""), ("body", "")])
        .await
        .assert_redirect_back_with_errors(&["title", "body"]);
    let too_long = "x".repeat(201);
    app.post("/admin/posts")
        .acting_as(&admin)
        .from("/admin/posts/create")
        .form([("title", too_long.as_str()), ("body", "Body")])
        .await
        .assert_redirect_back_with_errors(&["title"])
        .assert_session_has_input("title", too_long.as_str());
    assert!(Post::all().await?.is_empty());

    let post = support::draft("Kept", "kept").await?;
    app.put(format!("/admin/posts/{}", post.id))
        .acting_as(&admin)
        .from(&format!("/admin/posts/{}/edit", post.id))
        .form([("title", "Changed"), ("body", "")])
        .await
        .assert_redirect_back_with_errors(&["body"]);
    assert_eq!(Post::find_or_fail(post.id).await?.title, "Kept");

    // An Inertia visit is sent back to the form with the errors, which Laravel hands the page as
    // its `errors` prop. (Following the redirect would need the built assets' version.)
    app.post("/admin/posts")
        .acting_as(&admin)
        .from("/admin/posts/create")
        .header("X-Inertia", "true")
        .form([("title", ""), ("body", "Body")])
        .await
        .assert_redirect_back_with_errors(&["title"])
        .assert_invalid_messages(&[("title", "The title field is required.")]);
    Ok(())
}

/// Slugs stay unique through the admin: the same title three times, and an edit onto a taken
/// title.
#[laravel::test]
async fn slugs_are_unique(app: Application) -> laravel::Result<()> {
    let admin = support::admin().await?;
    for _ in 0..3 {
        app.post("/admin/posts")
            .acting_as(&admin)
            .form([("title", "Same title"), ("body", "Body")])
            .await
            .assert_redirect_to("/admin/posts");
    }
    let mut slugs: Vec<String> = Post::all().await?.into_iter().map(|post| post.slug).collect();
    slugs.sort();
    assert_eq!(slugs, ["same-title", "same-title-2", "same-title-3"]);

    let other = support::draft("Other", "other").await?;
    app.put(format!("/admin/posts/{}", other.id))
        .acting_as(&admin)
        .form([("title", "Same title"), ("body", "Body")])
        .await
        .assert_redirect_to("/admin/posts");
    assert_eq!(Post::find_or_fail(other.id).await?.slug, "same-title-4");
    Ok(())
}

#[laravel::test]
async fn a_missing_post_is_a_404(app: Application) -> laravel::Result<()> {
    let admin = support::admin().await?;
    app.get("/admin/posts/999/edit")
        .acting_as(&admin)
        .await
        .assert_not_found();
    app.delete("/admin/posts/999")
        .acting_as(&admin)
        .await
        .assert_not_found();
    app.post("/admin/posts/999/publication")
        .acting_as(&admin)
        .await
        .assert_not_found();
    Ok(())
}
