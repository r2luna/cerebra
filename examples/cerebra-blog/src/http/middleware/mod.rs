mod handle_inertia_requests;

use laravel::auth::Auth;
use laravel::http::{Next, middleware};
use laravel::prelude::*;

pub use handle_inertia_requests::HandleInertiaRequests;

use crate::models::User;

/// Lets only admins through, after Laravel's `Authenticate` has sent guests to the login page.
/// Only an admin can log in (`identity::actions::find_admin`), so this is a second line, for a
/// user whose admin flag was removed while logged in.
#[middleware]
pub async fn require_admin(auth: Auth<User>, request: Request, next: Next) -> laravel::Result<Response> {
    match auth.user().await? {
        Some(user) if user.is_admin => Ok(next.run(request).await),
        _ => laravel::abort!(403),
    }
}
