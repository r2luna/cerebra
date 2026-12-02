//! The `RegisterUser` procedure.

use cerebra::prelude::*;
use serde::Serialize;

/// The data the steps of [`RegisterUser`] read and write.
///
/// Add its fields with their `#[validate(..)]` rules. Type a secret `SensitiveString` and mark
/// it `#[sensitive]`: it is then redacted everywhere and encrypted when stored.
#[laravel::input]
#[derive(Debug, Default, Serialize, cerebra::Payload)]
pub struct RegisterUserPayload {}

/// Runs its steps in order, in one database transaction.
#[cerebra::procedure]
pub struct RegisterUser;

impl Procedure for RegisterUser {
    type Payload = RegisterUserPayload;

    fn steps() -> Steps<RegisterUserPayload> {
        steps![
            // Add actions and nested procedures, in the order they run.
        ]
    }
}
