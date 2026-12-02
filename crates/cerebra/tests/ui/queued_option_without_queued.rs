pub struct Order;
impl cerebra::Payload for Order {}

#[cerebra::action(delay = 10.minutes())]
pub async fn notify(_order: &Order) {}

fn main() {}
