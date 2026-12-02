//! The `CheckoutWorkflow` workflow.

use cerebra::prelude::*;
use serde::Serialize;

/// The data the steps of [`CheckoutWorkflow`] read and write.
///
/// Add its fields with their `#[validate(..)]` rules. Type a secret `SensitiveString` and mark
/// it `#[sensitive]`: it is then redacted everywhere and encrypted when stored.
#[laravel::input]
#[derive(Debug, Default, Serialize, cerebra::Payload)]
pub struct CheckoutWorkflowPayload {}

/// Runs its steps in order, in one database transaction.
#[cerebra::workflow]
pub struct CheckoutWorkflow;

impl Workflow for CheckoutWorkflow {
    type Payload = CheckoutWorkflowPayload;

    fn steps() -> Steps<CheckoutWorkflowPayload> {
        steps![
            // Add actions and nested workflows, in the order they run.
        ]
    }
}
