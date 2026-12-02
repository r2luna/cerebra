//! Tests of the `RegisterUser` procedure.

use laravel::testing::prelude::*;

use shop_app::procedures::register_user;

#[laravel::test(app = ::shop_app::testing::create)]
async fn register_user_runs(_app: Application) -> laravel::Result<()> {
    let payload = register_user::RegisterUser::run(register_user::RegisterUserPayload::default()).await?;

    // Assert on what the steps left in the payload.
    let _ = payload;

    Ok(())
}
