//! Tests of the `subscriber_stats` query.

mod support;

use laravel::testing::prelude::*;

use app::audience::queries::subscriber_stats::{self, SubscriberStats};

/// One count per state.
#[laravel::test(app = ::app::testing::create)]
async fn subscriber_stats_reads(_app: Application) -> laravel::Result<()> {
    assert_eq!(subscriber_stats::subscriber_stats().await?, SubscriberStats::default());
    for (email, status) in [
        ("a@example.com", "confirmed"),
        ("b@example.com", "confirmed"),
        ("c@example.com", "pending"),
        ("d@example.com", "unsubscribed"),
    ] {
        support::subscriber(email, status).await?;
    }

    let result = subscriber_stats::subscriber_stats().await?;

    assert_eq!(
        result,
        SubscriberStats {
            pending: 1,
            confirmed: 2,
            unsubscribed: 1,
        }
    );
    Ok(())
}
