use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("subscribers", |table| {
            table.id();
            table.string("email").unique();
            // `pending`, `confirmed` or `unsubscribed`.
            table.string("status").index();
            // The SHA-256 of the confirmation token: the token itself is only in the email.
            table.string("confirm_token_hash").nullable();
            table.timestamp("confirm_expires_at").nullable();
            table.timestamp("confirmed_at").nullable();
            table.timestamp("unsubscribed_at").nullable();
            table.timestamps();
        })
        .await
}
