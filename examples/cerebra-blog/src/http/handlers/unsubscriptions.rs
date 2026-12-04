//! The one-click unsubscribe link at the bottom of every email: signed, and checked by
//! `ValidateSignature` before this runs. Runs `audience`'s `Unsubscribe`.

use cerebra::SensitiveString;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::audience::procedures::unsubscribe::{Unsubscribe, UnsubscribePayload};

/// The link's query: the email's token. Signed with the rest of the URL.
#[laravel::query]
pub struct Link {
    pub token: String,
}

pub async fn show(Params(delivery): Params<i64>, Query(link): Query<Link>) -> laravel::Result<Page> {
    let done = Unsubscribe::run(UnsubscribePayload {
        delivery_id: delivery,
        token: SensitiveString::new(link.token),
        ..UnsubscribePayload::default()
    })
    .await?;
    Ok(inertia::render(
        "subscriptions/Result",
        props! { outcome => done.outcome, email => done.email },
    ))
}
