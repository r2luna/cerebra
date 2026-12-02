//! Finds a user by email.

use crate::models::User;

/// The user with `email`, if there is one.
///
/// # Errors
///
/// The database's error.
#[cerebra::query]
pub async fn find_user(email: &str) -> laravel::Result<Option<User>> {
    User::query().filter(User::email.eq(email)).first().await
}
