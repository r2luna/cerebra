//! The `ship_order` action.

use cerebra::prelude::*;
use serde::Serialize;

/// The data [`ship_order`](fn@ship_order) reads and writes.
///
/// When a workflow runs this action, take the workflow's payload type instead: every step of a
/// workflow shares one payload.
#[laravel::input]
#[derive(Debug, Default, Serialize, cerebra::Payload)]
pub struct ShipOrderPayload {}

/// One unit of work. Change the payload to pass data to the next steps, or return
/// `Ok(Flow::Cancel)` to stop the workflow.
///
/// # Errors
///
/// An error stops the workflow and rolls its transaction back.
#[cerebra::action]
pub async fn ship_order(payload: &mut ShipOrderPayload) -> laravel::Result<Flow> {
    let _ = payload;

    Ok(Flow::Continue)
}
