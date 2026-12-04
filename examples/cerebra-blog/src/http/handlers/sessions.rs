//! The admin's login and logout: the `identity` domain's `Authenticate` checks the credentials,
//! then Laravel's session guard logs the admin in.

use laravel::auth::Auth;
use laravel::inertia::{self, Inertia, Page};
use laravel::prelude::*;

use crate::http::handlers::admin_posts;
use crate::identity::procedures::authenticate::{Authenticate, AuthenticatePayload};
use crate::models::User;

#[laravel::auth::page(login)]
pub async fn create() -> Page {
    inertia::render("admin/Login", ())
}

/// Logs the admin in. A wrong email or password is a validation error on `email`, shown on the
/// form; the password is never flashed back as old input.
pub async fn store(auth: Auth<User>, request: Request) -> laravel::Result<Redirect> {
    let payload = request.parse::<AuthenticatePayload>()?;
    let authenticated = Authenticate::run(payload).await?;
    let admin = User::find_or_fail(authenticated.user_id.unwrap_or_default()).await?;
    auth.login(&admin).remember(authenticated.remember).await?;
    Ok(Redirect::intended(admin_posts::index, ()))
}

pub async fn destroy(auth: Auth<User>, inertia: Inertia) -> laravel::Result<Redirect> {
    auth.logout().await?;
    inertia.clear_history();
    Ok(Redirect::to("/"))
}
