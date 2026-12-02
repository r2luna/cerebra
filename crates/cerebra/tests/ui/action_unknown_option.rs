pub struct Order;
impl cerebra::Payload for Order {}

#[cerebra::action(queued = true)]
pub async fn charge(_payload: &mut Order) {}

fn main() {}
