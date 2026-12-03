use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("effects", |table| {
            table.id();
            table.big_integer("case_id");
            table.string("step");
            table.string("step_key").nullable().unique();
        })
        .await?;
    tx.schema()
        .create("outages", |table| {
            table.big_integer("case_id");
            table.string("step");
        })
        .await
}
