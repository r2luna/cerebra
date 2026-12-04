use laravel::config::Section;

/// The admin `blog:admin` creates or updates, from `ADMIN_EMAIL` and `ADMIN_PASSWORD`. The
/// password is hashed by `User::ensure_admin`, and never printed: this type has no `Debug`.
#[derive(Clone, Section)]
pub struct Admin {
    /// The admin's email address, the login.
    #[env("ADMIN_EMAIL")]
    pub email: Option<String>,

    /// The admin's password, in plain text, only to hash it.
    #[env("ADMIN_PASSWORD")]
    pub password: Option<String>,
}
