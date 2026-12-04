//! The blog's emails. In development they go to the `mailbox` mailer ([`mailbox::Mailbox`]),
//! which writes each one to a file instead of sending it. The Outbox (`deliveries`) keeps a
//! copy of each, with its tokens redacted.

pub mod mailbox;

use laravel::mail::{Mailable, Message};
use laravel::view::{data, view};

/// What stands for a token in the Outbox's copy of an email.
pub const REDACTED: &str = "[redacted]";

/// The header that names an email's Outbox row, for the mailbox's file name.
pub const DELIVERY_HEADER: &str = "X-Outbox-Delivery";

/// Sent by `send_confirmation`: the signed link that confirms a subscription.
#[derive(Clone)]
pub struct ConfirmSubscriptionMail {
    pub delivery_id: i64,
    pub confirm_url: String,
    pub unsubscribe_url: String,
    pub hours: i64,
}

impl Mailable for ConfirmSubscriptionMail {
    fn build(&self) -> laravel::Result<Message> {
        let message = Message::new().subject("Confirm your subscription").view(view(
            "mail.confirm-subscription",
            data! {
                confirm_url => self.confirm_url,
                unsubscribe_url => self.unsubscribe_url,
                hours => self.hours,
            },
        ));
        Ok(headers(message, self.delivery_id, &self.unsubscribe_url))
    }
}

/// Sent by `AnnounceNewPost`'s batches: a new post, with a link to it.
#[derive(Clone)]
pub struct NewPostMail {
    pub delivery_id: i64,
    pub title: String,
    pub excerpt: String,
    pub url: String,
    pub unsubscribe_url: String,
}

impl Mailable for NewPostMail {
    fn build(&self) -> laravel::Result<Message> {
        let message = Message::new().subject(format!("New post: {}", self.title)).view(view(
            "mail.new-post",
            data! {
                title => self.title,
                excerpt => self.excerpt,
                url => self.url,
                unsubscribe_url => self.unsubscribe_url,
            },
        ));
        Ok(headers(message, self.delivery_id, &self.unsubscribe_url))
    }
}

/// The Outbox row, and the one-click unsubscribe header mail clients show as a button.
fn headers(message: Message, delivery_id: i64, unsubscribe_url: &str) -> Message {
    message
        .header(DELIVERY_HEADER, delivery_id.to_string())
        .header("List-Unsubscribe", format!("<{unsubscribe_url}>"))
}
