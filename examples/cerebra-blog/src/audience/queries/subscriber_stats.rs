//! The `subscriber_stats` query.

use serde::Serialize;

use crate::models::Subscriber;
use crate::models::subscriber::{CONFIRMED, PENDING, UNSUBSCRIBED};

/// How many subscribers are in each state.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SubscriberStats {
    pub pending: u64,
    pub confirmed: u64,
    pub unsubscribed: u64,
}

/// Counts the subscribers by state, for the admin's Subscribers page.
///
/// # Errors
///
/// The database's error.
#[cerebra::query]
pub async fn subscriber_stats() -> laravel::Result<SubscriberStats> {
    let count = async |status: &str| Subscriber::query().filter(Subscriber::status.eq(status)).count().await;
    Ok(SubscriberStats {
        pending: count(PENDING).await?,
        confirmed: count(CONFIRMED).await?,
        unsubscribed: count(UNSUBSCRIBED).await?,
    })
}
