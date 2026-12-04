//! `blog:admin` creates or updates the admin from `ADMIN_EMAIL` and `ADMIN_PASSWORD`, hashing
//! the password and never printing it.

use laravel::testing::prelude::*;

use app::models::User;

const PASSWORD: &str = "synthetic-command-password";

fn with_admin_env() -> Application {
    app::testing::configure()
        .with_envs([("ADMIN_EMAIL", "Boss@Example.com"), ("ADMIN_PASSWORD", PASSWORD)])
        .create()
}

#[laravel::test(app = with_admin_env)]
async fn the_command_creates_then_updates_the_admin(app: Application) -> laravel::Result<()> {
    let first = app.command("blog:admin").await;
    first.assert_successful();
    let said = format!("{}{}", first.output(), first.error_output());
    assert!(said.contains("boss@example.com can log in at /admin"), "{said}");
    assert!(!said.contains(PASSWORD), "{said}");
    let admin = User::query()
        .filter(User::email.eq("boss@example.com"))
        .first()
        .await?
        .expect("created");
    assert!(admin.is_admin);
    assert!(laravel::hash::check(PASSWORD, &admin.password).await, "hashed");

    app.command("blog:admin").await.assert_successful();
    assert_eq!(User::all().await?.len(), 1, "updated, not duplicated");
    Ok(())
}

fn without_admin_env() -> Application {
    app::testing::configure()
        .with_envs([("ADMIN_EMAIL", ""), ("ADMIN_PASSWORD", "")])
        .create()
}

#[laravel::test(app = without_admin_env)]
async fn the_command_needs_both_variables(app: Application) -> laravel::Result<()> {
    let result = app.command("blog:admin").await;
    result.assert_exit_code(1);
    assert!(result.error_output().contains("Set ADMIN_EMAIL and ADMIN_PASSWORD"));
    assert!(User::all().await?.is_empty());
    Ok(())
}

fn with_a_short_password() -> Application {
    app::testing::configure()
        .with_envs([("ADMIN_EMAIL", "boss@example.com"), ("ADMIN_PASSWORD", "short")])
        .create()
}

#[laravel::test(app = with_a_short_password)]
async fn the_command_refuses_a_short_password(app: Application) {
    app.command("blog:admin")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("at least 12 characters");
}
