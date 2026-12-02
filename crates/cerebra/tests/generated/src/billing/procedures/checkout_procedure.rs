//! The `CheckoutProcedure` procedure.

use cerebra::prelude::*;
use serde::Serialize;

/// The data the steps of [`CheckoutProcedure`] read and write.
///
/// Add its fields with their `#[validate(..)]` rules. Type a secret `SensitiveString` and mark
/// it `#[sensitive]`: it is then redacted everywhere and encrypted when stored.
#[laravel::input]
#[derive(Debug, Default, Serialize, cerebra::Payload)]
pub struct CheckoutProcedurePayload {}

/// Runs its steps in order, in one database transaction.
#[cerebra::procedure]
pub struct CheckoutProcedure;

impl Procedure for CheckoutProcedure {
    type Payload = CheckoutProcedurePayload;

    fn steps() -> Steps<CheckoutProcedurePayload> {
        steps![
            // Add actions and nested procedures, in the order they run.
        ]
    }
}
