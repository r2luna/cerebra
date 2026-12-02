use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("deliveries", |table| {
            table.id();
            table.string("action");
            table.string("email");
        })
        .await?;
    tx.schema()
        .create("attempts", |table| {
            table.id();
            table.string("action");
        })
        .await
}
