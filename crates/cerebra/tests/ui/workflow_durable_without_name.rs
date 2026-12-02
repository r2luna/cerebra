use cerebra::prelude::*;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Order;
impl cerebra::Payload for Order {}

#[cerebra::workflow(durable)]
pub struct PlaceOrder;

impl Workflow for PlaceOrder {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![]
    }
}

fn main() {}
