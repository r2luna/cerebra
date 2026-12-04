//! The `record_login` action.

use laravel::model::update;

use crate::identity::procedures::authenticate::AuthenticatePayload;
use crate::models::User;

/// Records when the admin last logged in.
///
/// # Errors
///
/// The database's error.
#[cerebra::action]
pub async fn record_login(payload: &mut AuthenticatePayload) -> laravel::Result<()> {
    let mut admin = User::find_or_fail(payload.user_id.unwrap_or_default()).await?;
    update!(admin {
        last_login_at: Some(laravel::now().timestamp())
    })
    .await?;
    Ok(())
}
