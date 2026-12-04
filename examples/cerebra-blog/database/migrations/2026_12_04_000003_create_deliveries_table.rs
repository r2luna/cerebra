use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("deliveries", |table| {
            table.id();
            table.foreign_id("subscriber_id").index();
            // Null for a confirmation email.
            table.foreign_id("post_id").nullable().index();
            // `confirmation` or `announcement`.
            table.string("kind");
            // `sent` or `failed`.
            table.string("status");
            table.string("recipient");
            table.string("subject");
            // The rendered email, with its links' tokens replaced by `[redacted]`.
            table.long_text("html");
            table.long_text("text");
            // One announcement per post and subscriber, whatever retries or replays happen.
            table.string("idempotency_key").nullable().unique();
            // The SHA-256 of this email's unsubscribe token.
            table.string("unsubscribe_token_hash").nullable();
            table.text("error").nullable();
            table.timestamp("sent_at").nullable();
            table.timestamps();
        })
        .await
}
