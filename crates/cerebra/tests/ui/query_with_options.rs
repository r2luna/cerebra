#[cerebra::query(cached = true)]
pub fn find_user(id: i64) -> i64 {
    id
}

fn main() {}
