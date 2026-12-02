#[cerebra::action]
pub async fn charge<P: cerebra::Payload>(_payload: &mut P) {}

fn main() {}
