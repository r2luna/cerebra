use laravel::db::AnyTransaction;

/// What the actions record, so the tests can see them run: the welcome emails sent and the
/// onboardings done.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("welcome_emails", |table| {
            table.id();
            table.string("email");
        })
        .await?;
    tx.schema()
        .create("onboardings", |table| {
            table.id();
            table.big_integer("user_id");
            // The durable step's idempotency key: a step that runs again inserts nothing.
            table.string("step_key").nullable().unique();
        })
        .await
}
