use laravel::inertia::Inertia;
use laravel::prelude::*;

use crate::procedures::protection::{ProtectTodo, ProtectionPayload};

#[laravel::input]
#[validate(anyone)]
pub struct UpdateProtection {
    pub protected: bool,
}

pub async fn update(
    Params(todo_id): Params<i64>,
    inertia: Inertia,
    Valid(input): Valid<UpdateProtection>,
) -> impl IntoResponse {
    let result = ProtectTodo::run(ProtectionPayload {
        todo_id,
        protected: input.protected,
    })
    .await;
    if result.is_err() {
        inertia.flash("notice", "Protection could not be changed. See the run for details.");
    }
    inertia.back()
}
