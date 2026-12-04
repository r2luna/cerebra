//! The `ConfirmSubscription` procedure.

use cerebra::SensitiveString;
use cerebra::prelude::*;
use serde::Serialize;

use crate::audience::actions::{check_confirmable, find_subscriber, mark_confirmed};

/// What a confirmation link carries: the subscriber and the token. The link's signature has
/// been checked before this runs (Laravel's `ValidateSignature`).
#[derive(Debug, Default, Clone, Serialize, serde::Deserialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct ConfirmSubscriptionPayload {
    pub subscriber_id: i64,
    #[sensitive]
    pub token: SensitiveString,
    /// Set by `find_subscriber`.
    #[serde(default)]
    pub email: Option<String>,
    /// What happened: `confirmed`, `already_confirmed` or `expired`, for the page.
    #[serde(default)]
    pub outcome: Option<String>,
}

pub const CONFIRMED: &str = "confirmed";
pub const ALREADY_CONFIRMED: &str = "already_confirmed";
pub const EXPIRED: &str = "expired";

/// Confirms a subscription from its emailed link. A second click, or a link that is too old or
/// was replaced by a newer one, cancels the procedure: the page says so, kindly.
#[cerebra::procedure]
pub struct ConfirmSubscription;

impl Procedure for ConfirmSubscription {
    type Payload = ConfirmSubscriptionPayload;

    fn steps() -> Steps<ConfirmSubscriptionPayload> {
        steps![
            find_subscriber::find_subscriber,
            check_confirmable::check_confirmable,
            mark_confirmed::mark_confirmed
        ]
    }
}
