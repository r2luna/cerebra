//! The public subscribe form, in the blog's sidebar: runs `audience`'s `Subscribe`.

use laravel::inertia;
use laravel::prelude::*;

use crate::audience::procedures::subscribe::{Subscribe, SubscribePayload};

/// The same answer whatever the address's state, so the form doesn't tell who subscribed.
pub const CHECK_YOUR_INBOX: &str = "Check your inbox: we sent you a link to confirm.";

pub async fn store(request: Request) -> laravel::Result<Redirect> {
    Subscribe::run(request.parse::<SubscribePayload>()?).await?;
    inertia::flash("status", CHECK_YOUR_INBOX)?;
    Ok(Redirect::back())
}
