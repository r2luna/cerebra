#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Order;
impl cerebra::Payload for Order {}

#[cerebra::action(queued, max_exceptions = 3)]
pub async fn notify(_order: &Order) {}

fn main() {}
