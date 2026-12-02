use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("todos", |table| {
            table.id();
            table.string("title");
            table.boolean("completed").default(false);
            table.boolean("protected").default(false);
            table.boolean("notified").default(false);
        })
        .await?;

    tx.schema()
        .create("chaos", |table| {
            table.id();
            table.string("fail_action").nullable();
            table.string("slow_action").nullable();
            table.integer("slow_seconds");
            table.integer("notify_failures");
            table.boolean("fail_after_commit");
        })
        .await?;

    tx.query("INSERT INTO chaos VALUES (1, NULL, NULL, 5, 0, FALSE)")
        .statement()
        .await?;

    // Events must stay visible even while the application transaction is open or rolls back.
    let events = db::connection("events")?;
    events
        .query(
            "CREATE TABLE IF NOT EXISTS procedure_events (
                id INTEGER PRIMARY KEY,
                run_id TEXT,
                parent_run_id TEXT,
                procedure TEXT,
                action TEXT,
                state TEXT NOT NULL,
                occurred_ms INTEGER NOT NULL,
                payload TEXT,
                message TEXT,
                committed BOOLEAN
            )",
        )
        .statement()
        .await?;
    events
        .query(
            "CREATE INDEX IF NOT EXISTS procedure_events_run ON procedure_events (run_id, action, id)",
        )
        .statement()
        .await?;
    events
        .query(
            "CREATE INDEX IF NOT EXISTS procedure_events_parent ON procedure_events (parent_run_id, id)",
        )
        .statement()
        .await?;
    Ok(())
}
