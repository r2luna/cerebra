use cerebra::prelude::*;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Order;
impl cerebra::Payload for Order {}

#[cerebra::procedure(durable)]
pub struct PlaceOrder;

impl Procedure for PlaceOrder {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![]
    }
}

fn main() {}
