use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("announcements", |table| {
            table.id();
            table.foreign_id("post_id").index();
            // The durable run (`AnnounceNewPost`), once started.
            table.uuid("run_id").nullable().unique();
            // When the run starts: now, or when a scheduled post goes live.
            table.timestamp("starts_at");
            // Set by the run that announces the post: unique, so a post is announced once.
            table.big_integer("claimed_post_id").nullable().unique();
            // `announced`, or why the run announced nothing.
            table.string("outcome").nullable();
            table.big_integer("subscribers").default(0);
            table.big_integer("batch_size").default(0);
            table.big_integer("batches_done").default(0);
            table.big_integer("notified").default(0);
            table.timestamp("finished_at").nullable();
            table.timestamps();
        })
        .await
}
