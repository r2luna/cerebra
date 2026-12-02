use cerebra::prelude::*;

pub struct Order;
impl cerebra::Payload for Order {}

pub struct Invoice;
impl cerebra::Payload for Invoice {}

#[cerebra::action]
pub async fn send_invoice(_payload: &mut Invoice) {}

#[cerebra::procedure]
pub struct Checkout;

impl Procedure for Checkout {
    type Payload = Order;

    fn steps() -> Steps<Order> {
        steps![send_invoice]
    }
}

fn main() {}
