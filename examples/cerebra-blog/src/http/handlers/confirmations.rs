//! The confirmation link of a subscription: signed, and checked by `ValidateSignature` before
//! this runs. Runs `audience`'s `ConfirmSubscription`.

use cerebra::SensitiveString;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::audience::procedures::confirm_subscription::{ConfirmSubscription, ConfirmSubscriptionPayload};

/// The link's query: the token. Signed with the rest of the URL.
#[laravel::query]
pub struct Link {
    pub token: String,
}

pub async fn show(Params(subscriber): Params<i64>, Query(link): Query<Link>) -> laravel::Result<Page> {
    let done = ConfirmSubscription::run(ConfirmSubscriptionPayload {
        subscriber_id: subscriber,
        token: SensitiveString::new(link.token),
        ..ConfirmSubscriptionPayload::default()
    })
    .await?;
    Ok(inertia::render(
        "subscriptions/Result",
        props! { outcome => done.outcome, email => done.email },
    ))
}
