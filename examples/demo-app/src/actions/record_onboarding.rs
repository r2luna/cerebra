//! Records an onboarding.

use crate::procedures::onboard_user::OnboardUserPayload;

/// A step of the durable `OnboardUser` procedure: recorded once, never repeated on replay.
///
/// A worker that crashes between the step's commit and its record runs it again, so the
/// insert is keyed by the step's idempotency key, `"<run id>:<step name>"`: a second try
/// changes nothing.
///
/// # Errors
///
/// The database's error.
#[cerebra::action(tries = 3)]
pub async fn record_onboarding(payload: &mut OnboardUserPayload) -> laravel::Result<()> {
    let key = cerebra::current_run().and_then(|run| run.step_key);
    record(payload.user_id, key.as_deref()).await?;
    payload.onboarded = true;
    Ok(())
}

/// Records `user_id`'s onboarding once per `step_key`. Without a key (outside a durable run),
/// every call inserts a row.
///
/// # Errors
///
/// The database's error.
pub async fn record(user_id: i64, step_key: Option<&str>) -> laravel::Result<()> {
    laravel::db::query!(
        "INSERT INTO onboardings (user_id, step_key) VALUES ({user_id}, {step_key})
         ON CONFLICT (step_key) DO NOTHING"
    )
    .insert()
    .await?;
    Ok(())
}
