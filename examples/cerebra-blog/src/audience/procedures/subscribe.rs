//! The `Subscribe` procedure.

use cerebra::SensitiveString;
use cerebra::prelude::*;
use serde::Serialize;

use crate::audience::actions::{
    check_subscription, normalize_subscriber_email, send_confirmation, upsert_pending_subscriber,
};

/// The public subscribe form.
#[laravel::input]
#[derive(Debug, Default, Clone, Serialize, cerebra::Payload)]
pub struct SubscribePayload {
    #[transform(lowercase)]
    #[validate(required, email, max_length(255))]
    pub email: String,
    /// Set by `check_subscription`: the address is confirmed already, so nothing is sent.
    #[serde(default)]
    pub already_confirmed: bool,
    /// Set by `upsert_pending_subscriber`.
    #[serde(default)]
    pub subscriber_id: Option<i64>,
    /// Set by `upsert_pending_subscriber`: the confirmation token, for the email only. The
    /// database keeps its hash; the queued job keeps it encrypted.
    #[serde(default)]
    #[sensitive]
    pub token: Option<SensitiveString>,
}

/// Subscribes an email address: a pending subscriber, and a confirmation email with a signed
/// link. An address that is confirmed already is left alone, and gets no email. The form says
/// the same either way, so it doesn't tell who subscribed.
#[cerebra::procedure]
pub struct Subscribe;

impl Procedure for Subscribe {
    type Payload = SubscribePayload;

    fn steps() -> Steps<SubscribePayload> {
        steps![
            normalize_subscriber_email::normalize_subscriber_email,
            check_subscription::check_subscription,
            upsert_pending_subscriber::upsert_pending_subscriber.run_if(needs_confirmation),
            send_confirmation::send_confirmation.run_if(needs_confirmation)
        ]
    }
}

fn needs_confirmation(payload: &SubscribePayload) -> bool {
    !payload.already_confirmed
}
