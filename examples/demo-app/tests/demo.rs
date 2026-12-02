//! The demo application, end to end: Cerebra as an application uses it.

use app::actions::{record_onboarding, send_welcome_email};
use app::procedures::onboard_user::{OnboardUser, OnboardUserPayload, OnboardUserWorkflow};
use app::procedures::register_user::{RegisterUser, RegisterUserPayload};
use app::queries::find_user::find_user;
use cerebra::Stored;
use laravel::testing::prelude::*;

const PASSWORD: &str = "correct horse battery";

fn sign_up(email: &str) -> RegisterUserPayload {
    RegisterUserPayload {
        email: email.into(),
        password: PASSWORD.into(),
        user_id: None,
        progress: None,
    }
}

async fn welcome_emails() -> laravel::Result<Vec<String>> {
    let rows = laravel::db::query!("SELECT email FROM welcome_emails").select().await?;
    rows.iter().map(|row| row.try_get::<String>("email")).collect()
}

/// The procedure creates the user with a hashed password, and the queued action sends the
/// welcome email once the user is committed (on the `sync` queue, right after).
#[laravel::test]
async fn registering_creates_the_user_and_welcomes_them(_app: Application) -> laravel::Result<()> {
    let payload = RegisterUser::run(sign_up("taylor@laravel.com")).await?;
    let user = find_user("taylor@laravel.com").await?.expect("created");
    assert_eq!(payload.user_id, Some(user.id));
    assert_eq!(payload.progress.as_deref(), Some("tracked"), "the shared action");
    assert!(laravel::hash::check(PASSWORD, &user.password).await, "hashed");
    assert_eq!(welcome_emails().await?, ["taylor@laravel.com"]);
    Ok(())
}

/// The welcome email is a job on the `emails` queue.
#[laravel::test]
async fn the_welcome_email_is_queued(_app: Application) -> laravel::Result<()> {
    let queue = laravel::queue::fake();
    RegisterUser::run(sign_up("abigail@laravel.com")).await?;
    queue.assert_pushed_where::<send_welcome_email::send_welcome_email::Job>(|job| job.queue() == "emails");
    assert_eq!(welcome_emails().await?, [] as [&str; 0], "not run: faked");
    Ok(())
}

/// An invalid payload is rejected before any step, with a `422`, and the password never
/// appears in the error.
#[laravel::test]
async fn an_invalid_sign_up_is_rejected(_app: Application) -> laravel::Result<()> {
    let error = RegisterUser::run(sign_up("not an email")).await.unwrap_err();
    assert_eq!(error.status().as_u16(), 422);
    assert!(!format!("{error:?}").contains(PASSWORD));
    assert!(find_user("not an email").await?.is_none());
    Ok(())
}

/// The durable procedure runs its step once, recorded, and keeps its change.
#[laravel::test]
async fn onboarding_is_a_durable_procedure(app: Application) -> laravel::Result<()> {
    let run = app
        .workflow(OnboardUserWorkflow {
            payload: Stored(OnboardUserPayload {
                user_id: 7,
                onboarded: false,
                progress: None,
            }),
        })
        .await;
    run.assert_completed();
    let output = run.info().expect("the run").output::<Stored<OnboardUserPayload>>()?;
    let output = output.expect("an output").0;
    assert!(output.onboarded);
    assert_eq!(
        output.progress.as_deref(),
        Some("tracked"),
        "the shared action, as a step"
    );
    let rows = laravel::db::query!("SELECT step_key FROM onboardings").select().await?;
    assert_eq!(rows.len(), 1);
    let key = rows[0].try_get::<String>("step_key")?;
    assert_eq!(
        key,
        format!("{}:{}", run.id(), record_onboarding::record_onboarding::NAME),
        "Laravel's step key"
    );
    assert_eq!(OnboardUser::NAME, "demo.onboard_user");

    // A try that runs again after a crash, with the same key, inserts nothing.
    record_onboarding::record(7, Some(&key)).await?;
    let rows = laravel::db::query!("SELECT user_id FROM onboardings").select().await?;
    assert_eq!(rows.len(), 1, "idempotent");
    Ok(())
}

/// `cerebra:show` maps the application.
#[laravel::test]
async fn cerebra_show_maps_the_application(app: Application) {
    let result = app.command("cerebra:show -v").await;
    result.assert_successful();
    let output = result.output();
    for expected in [
        "PROC  RegisterUser",
        "1. A create_user",
        "2. A track_progress",
        "3. A send_welcome_email",
        "PROC  OnboardUser",
        "ACTN  track_progress<RegisterUserPayload>",
        "ACTN  track_progress<OnboardUserPayload>",
        "QERY  find_user",
    ] {
        assert!(output.contains(expected), "{expected}: {output}");
    }
}
