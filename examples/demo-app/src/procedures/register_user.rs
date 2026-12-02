//! Registering a user: create the account, then send a welcome email from the queue.

use cerebra::SensitiveString;
use cerebra::prelude::*;
use serde::Serialize;

use crate::actions::track_progress::{self, Tracked};
use crate::actions::{create_user, send_welcome_email};

/// What the sign-up form sends, and what the steps add to it.
#[laravel::input]
#[derive(Debug, Clone, Serialize, cerebra::Payload)]
pub struct RegisterUserPayload {
    #[validate(required, email)]
    pub email: String,
    /// Redacted in logs, events and errors, and encrypted in the queued job.
    #[sensitive]
    #[validate(required, min_length(8))]
    pub password: SensitiveString,
    /// Set by `create_user`.
    #[serde(default)]
    pub user_id: Option<i64>,
    /// Written by the shared `track_progress` action.
    #[serde(default)]
    #[payload(get_mut = Tracked)]
    pub progress: Option<String>,
}

/// Creates the user, then queues the welcome email, which is sent once the user is committed.
#[cerebra::procedure(name = "demo.register_user")]
pub struct RegisterUser;

impl Procedure for RegisterUser {
    type Payload = RegisterUserPayload;

    fn steps() -> Steps<RegisterUserPayload> {
        steps![
            create_user::create_user,
            track_progress::track_progress,
            send_welcome_email::send_welcome_email
        ]
    }
}
