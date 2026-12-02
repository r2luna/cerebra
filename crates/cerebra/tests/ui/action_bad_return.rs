pub struct Order;
impl cerebra::Payload for Order {}

#[cerebra::action]
pub async fn charge(_payload: &mut Order) -> i64 {
    42
}

fn main() {}
