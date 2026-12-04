//! The admin's Subscribers page: every subscriber, its state, and the counts.

use laravel::inertia::{self, Page, props};
use laravel::time::Timestamp;
use serde::Serialize;

use crate::audience::queries::subscriber_stats::subscriber_stats;
use crate::models::Subscriber;

#[derive(Serialize)]
pub struct Row {
    pub id: i64,
    pub email: String,
    pub status: String,
    pub confirmed_at: Option<Timestamp>,
    pub unsubscribed_at: Option<Timestamp>,
    pub created_at: Timestamp,
}

pub async fn index() -> laravel::Result<Page> {
    let subscribers: Vec<Row> = Subscriber::query()
        .order_by(Subscriber::id.desc())
        .get()
        .await?
        .into_iter()
        .map(|subscriber| Row {
            id: subscriber.id,
            email: subscriber.email,
            status: subscriber.status,
            confirmed_at: subscriber.confirmed_at,
            unsubscribed_at: subscriber.unsubscribed_at,
            created_at: subscriber.created_at,
        })
        .collect();
    let stats = subscriber_stats().await?;
    Ok(inertia::render("admin/Subscribers", props! { subscribers, stats }))
}
