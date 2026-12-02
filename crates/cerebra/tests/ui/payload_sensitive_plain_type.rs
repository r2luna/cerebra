#[derive(serde::Serialize, laravel::validation::Validate, cerebra::Payload)]
pub struct Login {
    pub email: String,
    #[sensitive]
    pub password: String,
}

fn main() {}
