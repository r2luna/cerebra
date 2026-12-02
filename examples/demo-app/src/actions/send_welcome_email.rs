//! Sends the welcome email, from a queue worker.

use crate::procedures::register_user::RegisterUserPayload;

/// Queued: runs in a worker, after the procedure's transaction commits. Here it records the
/// email it would send.
///
/// # Errors
///
/// The database's error.
#[cerebra::action(queued, queue = "emails")]
pub async fn send_welcome_email(payload: &RegisterUserPayload) -> laravel::Result<()> {
    let email = &payload.email;
    laravel::db::query!("INSERT INTO welcome_emails (email) VALUES ({email})")
        .insert()
        .await?;
    Ok(())
}
