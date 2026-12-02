#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Order;
impl cerebra::Payload for Order {}

pub async fn on_failed(_order: &Order, _failure: &cerebra::JobFailure) {}

#[cerebra::action(failed = on_failed)]
pub async fn notify(_order: &Order) {}

#[cerebra::action(queued, payloads = Order)]
pub async fn listed_badly(_order: &Order) {}

fn main() {}
