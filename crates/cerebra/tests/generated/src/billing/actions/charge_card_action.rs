//! The `charge_card_action` action.

use cerebra::prelude::*;
use serde::Serialize;

/// The data [`charge_card_action`](fn@charge_card_action) reads and writes.
///
/// When a workflow runs this action, take the workflow's payload type instead: every step of a
/// workflow shares one payload.
#[laravel::input]
#[derive(Debug, Default, Serialize, cerebra::Payload)]
pub struct ChargeCardActionPayload {}

/// One unit of work. Change the payload to pass data to the next steps, or return
/// `Ok(Flow::Cancel)` to stop the workflow.
///
/// # Errors
///
/// An error stops the workflow and rolls its transaction back.
#[cerebra::action]
pub async fn charge_card_action(payload: &mut ChargeCardActionPayload) -> laravel::Result<Flow> {
    let _ = payload;

    Ok(Flow::Continue)
}
