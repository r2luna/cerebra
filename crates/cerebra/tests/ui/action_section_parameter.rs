use laravel::config::Section;

pub struct Order;
impl cerebra::Payload for Order {}

pub struct Billing;

#[cerebra::action]
pub async fn charge(_payload: &mut Order, _billing: Section<Billing>) {}

fn main() {}
