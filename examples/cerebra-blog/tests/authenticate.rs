//! Tests of the `Authenticate` procedure.

use laravel::testing::prelude::*;

use app::identity::FAILED;
use app::identity::procedures::authenticate;
use app::models::User;

const PASSWORD: &str = "correct horse battery staple";

fn login(email: &str, password: &str) -> authenticate::AuthenticatePayload {
    authenticate::AuthenticatePayload {
        email: email.to_owned(),
        password: password.into(),
        ..authenticate::AuthenticatePayload::default()
    }
}

#[laravel::test(app = ::app::testing::create)]
async fn authenticate_runs(_app: Application) -> laravel::Result<()> {
    let admin = User::ensure_admin("Admin@Example.com", PASSWORD).await?;
    let payload = authenticate::Authenticate::run(login("ADMIN@Example.com", PASSWORD)).await?;

    assert_eq!(payload.user_id, Some(admin.id), "the email is normalized");
    assert!(User::find_or_fail(admin.id).await?.last_login_at.is_some(), "recorded");
    Ok(())
}

/// A wrong password, an unknown email and a user who isn't an admin fail the same way, with no
/// login recorded.
#[laravel::test(app = ::app::testing::create)]
async fn every_failure_looks_the_same(_app: Application) -> laravel::Result<()> {
    let admin = User::ensure_admin("admin@example.com", PASSWORD).await?;
    let writer = User::factory().create().await?;
    for (email, password) in [
        ("admin@example.com", "wrong password"),
        ("nobody@example.com", PASSWORD),
        (writer.email.as_str(), "password"),
    ] {
        let error = authenticate::Authenticate::run(login(email, password))
            .await
            .expect_err("refused");
        assert_eq!(error.status().as_u16(), 422, "{email}");
        assert!(format!("{error:#}").contains(FAILED), "{error:#}");
    }
    assert!(User::find_or_fail(admin.id).await?.last_login_at.is_none());
    Ok(())
}
