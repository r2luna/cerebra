//! Tests of the `confirmed_subscribers` query.

mod support;

use laravel::testing::prelude::*;

use app::audience::queries::confirmed_subscribers;

/// Only confirmed subscribers, oldest first: never a pending or an unsubscribed one.
#[laravel::test(app = ::app::testing::create)]
async fn confirmed_subscribers_reads(_app: Application) -> laravel::Result<()> {
    support::subscriber("first@example.com", "confirmed").await?;
    support::subscriber("pending@example.com", "pending").await?;
    support::subscriber("gone@example.com", "unsubscribed").await?;
    support::subscriber("second@example.com", "confirmed").await?;

    let result = confirmed_subscribers::confirmed_subscribers().await?;

    let emails: Vec<&str> = result.iter().map(|subscriber| subscriber.email.as_str()).collect();
    assert_eq!(emails, ["first@example.com", "second@example.com"]);
    Ok(())
}
