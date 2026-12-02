use cerebra::SensitiveString;

#[laravel::model::model]
pub struct Credential {
    pub id: String,
    pub label: String,
}

#[derive(serde::Serialize, serde::Deserialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct Rotate {
    #[sensitive]
    #[payload(model = Credential)]
    pub token: SensitiveString,
}

fn main() {}
