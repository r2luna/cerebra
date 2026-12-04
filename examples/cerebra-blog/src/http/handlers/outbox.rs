//! The admin's Outbox: every email the blog handed to the mailer, as rendered, with its links'
//! tokens redacted, and the "Simulate failure" switch.

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::storage;
use laravel::time::Timestamp;
use laravel::view::Html;
use serde::Serialize;

use crate::chaos::Chaos;
use crate::mail::mailbox;
use crate::models::{Delivery, Post};

#[derive(Serialize)]
pub struct Email {
    pub id: i64,
    pub kind: String,
    pub status: String,
    pub recipient: String,
    pub subject: String,
    pub post: Option<String>,
    pub html: String,
    pub text: String,
    pub error: Option<String>,
    pub sent_at: Option<Timestamp>,
    pub created_at: Timestamp,
}

/// The newest emails first, the last 200.
pub async fn index() -> laravel::Result<Page> {
    let deliveries = Delivery::query().order_by(Delivery::id.desc()).limit(200).get().await?;
    let mut emails = Vec::with_capacity(deliveries.len());
    for delivery in deliveries {
        let post = match delivery.post_id {
            Some(id) => Post::find(id).await?.map(|post| post.title),
            None => None,
        };
        emails.push(Email {
            id: delivery.id,
            kind: delivery.kind,
            status: delivery.status,
            recipient: delivery.recipient,
            subject: delivery.subject,
            post,
            html: delivery.html,
            text: delivery.text,
            error: delivery.error,
            sent_at: delivery.sent_at,
            created_at: delivery.created_at,
        });
    }
    let chaos = Chaos::load().await?;
    Ok(inertia::render("admin/Outbox", props! { emails, chaos }))
}

/// The switch's form: how many deliveries fail, after how many more succeed.
#[laravel::input]
#[validate(authenticated)]
pub struct ChaosForm {
    #[serde(default)]
    #[validate(max_value(100))]
    pub after: u32,
    #[validate(max_value(100))]
    pub remaining: u32,
}

pub async fn update_chaos(Valid(form): Valid<ChaosForm>) -> laravel::Result<Redirect> {
    Chaos {
        after: form.after,
        remaining: form.remaining,
    }
    .arm()
    .await?;
    let failing = match form.remaining {
        1 => "1 delivery".to_owned(),
        n => format!("{n} deliveries"),
    };
    let status = match (form.remaining, form.after) {
        (0, _) => "Simulated failures are off.".to_owned(),
        (_, 0) => format!("The next {failing} will fail."),
        (_, after) => format!("After {after} more succeed, {failing} will fail."),
    };
    inertia::flash("status", status)?;
    Ok(Redirect::back())
}

/// An email as the reader got it, from the development mailbox (`MAIL_MAILER=mailbox`), links
/// and tokens included: the place to click a confirmation or an unsubscribe link while trying
/// the blog. A `404` with another mailer, or before a worker has sent it.
pub async fn delivered(Params(id): Params<i64>) -> laravel::Result<impl IntoResponse> {
    let path = mailbox::path(id);
    if !storage::exists(&path).await? {
        return Err(laravel::abort(404));
    }
    let html = String::from_utf8_lossy(&storage::get(&path).await?).into_owned();
    Ok(Html::raw(html))
}
