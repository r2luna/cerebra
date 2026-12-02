//! Tests of the `archive_order` action.

use laravel::testing::prelude::*;

use shop_app::logic::actions::archive_order;

#[laravel::test(app = ::shop_app::testing::create)]
async fn archive_order_runs(_app: Application) -> laravel::Result<()> {
    let mut payload = archive_order::ArchiveOrderPayload::default();
    archive_order::archive_order::run(&mut payload).await?;

    // Assert on what the action left in the payload.

    Ok(())
}
