//! The `find_admin` action.

use crate::identity::procedures::authenticate::AuthenticatePayload;
use crate::models::User;

/// Finds the admin with the email. Not finding one isn't an error yet: `verify_password` fails
/// it, after taking as long as a wrong password does.
///
/// # Errors
///
/// The database's error.
#[cerebra::action]
pub async fn find_admin(payload: &mut AuthenticatePayload) -> laravel::Result<()> {
    let admin = User::query()
        .filter(User::email.eq(&payload.email) & User::is_admin.eq(true))
        .first()
        .await?;
    payload.user_id = admin.map(|admin| admin.id);
    Ok(())
}
