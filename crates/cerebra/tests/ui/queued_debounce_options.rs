#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Order {
    pub id: i64,
}
impl cerebra::Payload for Order {}

#[cerebra::action(queued, max_wait = 1.minutes())]
pub async fn without_debounce(_order: &Order) {}

#[cerebra::action(queued, debounce_id = |order: &Order| order.id)]
pub async fn id_without_debounce(_order: &Order) {}

#[cerebra::action(queued, max_errors = 0)]
pub async fn no_errors_allowed(_order: &Order) {}

#[cerebra::action(queued, connection = redis)]
pub async fn unquoted_connection(_order: &Order) {}

fn main() {}
