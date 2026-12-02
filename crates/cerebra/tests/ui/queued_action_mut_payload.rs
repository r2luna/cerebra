#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Order;
impl cerebra::Payload for Order {}

#[cerebra::action(queued)]
pub async fn notify(_order: &mut Order) {}

fn main() {}
