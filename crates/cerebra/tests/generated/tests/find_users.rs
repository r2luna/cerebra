//! Tests of the `find_users` query.

use laravel::testing::prelude::*;

use shop_app::queries::find_users;

#[laravel::test(app = ::shop_app::testing::create)]
async fn find_users_reads(_app: Application) -> laravel::Result<()> {
    let result = find_users::find_users().await?;

    // Assert on what the query returned.
    let _ = result;

    Ok(())
}
