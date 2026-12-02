//! Tests of the `create_user` action.

use laravel::testing::prelude::*;

use shop_app::actions::create_user;

#[laravel::test(app = ::shop_app::testing::create)]
async fn create_user_runs(_app: Application) -> laravel::Result<()> {
    let mut payload = create_user::CreateUserPayload::default();
    create_user::create_user::run(&mut payload).await?;

    // Assert on what the action left in the payload.

    Ok(())
}
