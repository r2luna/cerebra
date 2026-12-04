//! The `Authenticate` procedure.

use cerebra::SensitiveString;
use cerebra::prelude::*;
use serde::Serialize;

use crate::identity::actions::{find_admin, normalize_email, record_login, verify_password};

/// The login form. The password is a `SensitiveString`: Cerebra shows it as `[redacted]` in
/// every event, log line and error, and never stores it.
#[laravel::input]
#[derive(Debug, Default, Clone, Serialize, cerebra::Payload)]
pub struct AuthenticatePayload {
    #[transform(lowercase)]
    #[validate(required, email, max_length(255))]
    pub email: String,
    #[validate(required, max_length(255))]
    pub password: SensitiveString,
    #[serde(default)]
    pub remember: bool,
    /// Set by `find_admin`: the admin with this email, if there is one.
    #[serde(default)]
    pub user_id: Option<i64>,
}

/// Checks an admin's credentials and records the login. A failure is a validation error on
/// `email`, the same for every cause.
#[cerebra::procedure]
pub struct Authenticate;

impl Procedure for Authenticate {
    type Payload = AuthenticatePayload;

    fn steps() -> Steps<AuthenticatePayload> {
        steps![
            normalize_email::normalize_email,
            find_admin::find_admin,
            verify_password::verify_password,
            record_login::record_login
        ]
    }
}
