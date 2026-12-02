#[derive(serde::Serialize, cerebra::Payload)]
#[payload(no_validate)]
pub enum Login {
    Token {
        #[sensitive]
        token: String,
    },
}

fn main() {}
