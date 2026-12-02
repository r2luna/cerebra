//! The `find_users` query.

use crate::models::User;

/// Reads [`User`] rows, without changing anything.
///
/// # Errors
///
/// The database's error.
#[cerebra::query]
pub async fn find_users() -> laravel::Result<Vec<User>> {
    User::query()
        // Add your clauses here, and select only the columns you need.
        .get()
        .await
}
