//! The `Unsubscribe` procedure.

use cerebra::SensitiveString;
use cerebra::prelude::*;
use serde::Serialize;

use crate::audience::actions::{mark_unsubscribed, verify_unsubscribe_token};

/// What an unsubscribe link carries: the email it was in, and that email's token. The link's
/// signature has been checked before this runs.
#[derive(Debug, Default, Clone, Serialize, serde::Deserialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct UnsubscribePayload {
    pub delivery_id: i64,
    #[sensitive]
    pub token: SensitiveString,
    /// Set by `verify_unsubscribe_token`.
    #[serde(default)]
    pub subscriber_id: Option<i64>,
    #[serde(default)]
    pub email: Option<String>,
    /// `unsubscribed`, or `already_unsubscribed` for a second click.
    #[serde(default)]
    pub outcome: Option<String>,
}

pub const UNSUBSCRIBED: &str = "unsubscribed";
pub const ALREADY_UNSUBSCRIBED: &str = "already_unsubscribed";

/// Unsubscribes the reader an email was sent to, in one click from any of the blog's emails:
/// no more announcements. Clicking again does nothing more.
#[cerebra::procedure]
pub struct Unsubscribe;

impl Procedure for Unsubscribe {
    type Payload = UnsubscribePayload;

    fn steps() -> Steps<UnsubscribePayload> {
        steps![
            verify_unsubscribe_token::verify_unsubscribe_token,
            mark_unsubscribed::mark_unsubscribed
        ]
    }
}
