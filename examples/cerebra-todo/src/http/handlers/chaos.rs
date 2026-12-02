use laravel::inertia::Inertia;
use laravel::prelude::*;

use crate::chaos::Chaos;

pub async fn update(inertia: Inertia, Valid(settings): Valid<Chaos>) -> laravel::Result<impl IntoResponse> {
    settings.save().await?;
    Ok(inertia.flash("notice", "Chaos settings saved.").back())
}
