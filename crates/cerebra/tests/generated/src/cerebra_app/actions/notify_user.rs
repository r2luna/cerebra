//! The `notify_user` action.

use cerebra::prelude::*;
use serde::Serialize;

/// The data [`notify_user`](fn@notify_user) reads and writes.
///
/// When a procedure runs this action, take the procedure's payload type instead: every step of a
/// procedure shares one payload.
#[laravel::input]
#[derive(Debug, Default, Serialize, cerebra::Payload)]
pub struct NotifyUserPayload {}

/// One unit of work. Change the payload to pass data to the next steps, or return
/// `Ok(Flow::Cancel)` to stop the procedure.
///
/// # Errors
///
/// An error stops the procedure and rolls its transaction back.
#[cerebra::action]
pub async fn notify_user(payload: &mut NotifyUserPayload) -> laravel::Result<Flow> {
    let _ = payload;

    Ok(Flow::Continue)
}
