//! Creates the user.

use laravel::model::create;

use crate::models::User;
use crate::procedures::register_user::RegisterUserPayload;

/// Creates the user, hashing the password, and keeps its ID for the next steps.
///
/// # Errors
///
/// The database's error, such as for an email that is taken.
#[cerebra::action]
pub async fn create_user(payload: &mut RegisterUserPayload) -> laravel::Result<()> {
    let user = create!(User {
        email: &payload.email,
        password: payload.password.expose(),
    })
    .await?;
    payload.user_id = Some(user.id);
    Ok(())
}
