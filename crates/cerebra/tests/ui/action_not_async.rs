#[derive(Debug)]
pub struct Order;
impl cerebra::Payload for Order {}

#[cerebra::action]
pub fn charge(_payload: &mut Order) {}

fn main() {}
