//! The `verify_password` action.

use laravel::hash::PasswordHash;
use laravel::validation::invalid;
use tokio::sync::OnceCell;

use crate::identity::FAILED;
use crate::identity::procedures::authenticate::AuthenticatePayload;
use crate::models::User;

/// Checks the password against the admin's hash. Without an admin, it checks it against a hash
/// of nothing in particular instead, so a login takes as long whether the email exists or not.
///
/// # Errors
///
/// A validation error on `email` when the login fails; the database's error.
#[cerebra::action]
pub async fn verify_password(payload: &mut AuthenticatePayload) -> laravel::Result<()> {
    let admin = match payload.user_id {
        Some(id) => User::find(id).await?,
        None => None,
    };
    let password = payload.password.expose();
    let matches = match &admin {
        Some(admin) => laravel::hash::check(password, &admin.password).await,
        None => {
            let _ = laravel::hash::check(password, decoy().await?).await;
            false
        }
    };
    if !matches {
        payload.user_id = None;
        invalid!(email => FAILED);
    }
    Ok(())
}

/// A bcrypt hash made once per process, with the configured rounds, to check against when there
/// is no account.
async fn decoy() -> laravel::Result<&'static PasswordHash> {
    static DECOY: OnceCell<PasswordHash> = OnceCell::const_new();
    DECOY
        .get_or_try_init(async || laravel::hash::make("cerebra-blog: no such account").await)
        .await
}
