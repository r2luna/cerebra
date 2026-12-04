//! The `confirmed_subscribers` query.

use crate::models::Subscriber;
use crate::models::subscriber::CONFIRMED;

/// The subscribers who get announcements: confirmed, and not unsubscribed since, oldest first.
///
/// # Errors
///
/// The database's error.
#[cerebra::query]
pub async fn confirmed_subscribers() -> laravel::Result<Vec<Subscriber>> {
    Subscriber::query()
        .filter(Subscriber::status.eq(CONFIRMED))
        .order_by(Subscriber::id.asc())
        .get()
        .await
}
