//! The development mailer, `MAIL_MAILER=mailbox`: sends nothing, and writes each email to
//! `storage/app/private/mailbox/<outbox id>.html` instead, as the reader would get it, links
//! and tokens included. It stands for the readers' inboxes: the admin's Outbox opens an email
//! from there to click its links. It never logs a body, so tokens stay out of the log.

use laravel::mail::{Email, SentMessage, Transport};
use laravel::storage;

use crate::mail::DELIVERY_HEADER;

pub struct Mailbox;

/// The mailbox file of the Outbox row `delivery`.
#[must_use]
pub fn path(delivery: i64) -> String {
    format!("mailbox/{delivery}.html")
}

impl Transport for Mailbox {
    async fn send(&self, email: &Email) -> laravel::Result<SentMessage> {
        let delivery = email
            .headers()
            .iter()
            .find(|(name, _)| name == DELIVERY_HEADER)
            .and_then(|(_, value)| value.parse::<i64>().ok())
            .ok_or_else(|| laravel::Error::msg("the mailbox takes the blog's emails only"))?;
        let body = email.html().map_or_else(
            || format!("<pre>{}</pre>", email.text().unwrap_or_default()),
            str::to_owned,
        );
        storage::put(&path(delivery), body).await?;
        Ok(SentMessage::new(format!("mailbox-{delivery}")))
    }
}
