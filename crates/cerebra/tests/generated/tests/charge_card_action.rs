//! Tests of the `charge_card_action` action.

use laravel::testing::prelude::*;

use shop_app::billing::actions::charge_card_action;

#[laravel::test(app = ::shop_app::testing::create)]
async fn charge_card_action_runs(_app: Application) -> laravel::Result<()> {
    let mut payload = charge_card_action::ChargeCardActionPayload::default();
    charge_card_action::charge_card_action::run(&mut payload).await?;

    // Assert on what the action left in the payload.

    Ok(())
}
