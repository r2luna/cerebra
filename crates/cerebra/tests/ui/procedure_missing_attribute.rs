use cerebra::prelude::*;

pub struct Order;
impl cerebra::Payload for Order {}

pub struct Checkout;

impl Procedure for Checkout {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![]
    }
}

fn main() {}
