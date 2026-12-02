#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Order;
impl cerebra::Payload for Order {}

#[cerebra::action(queued, connection = "redis")]
pub async fn notify(_order: &Order) {}

fn main() {}
