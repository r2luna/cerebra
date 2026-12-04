//! The `identity` domain: the admin's login. `Authenticate` checks the credentials; the HTTP
//! handler then logs the admin into Laravel's session guard.

pub mod actions;
pub mod procedures;

/// What a failed login says, whatever failed: an unknown email, a user who isn't an admin, or a
/// wrong password, so the form can't be used to find out which emails exist.
pub const FAILED: &str = "These credentials do not match our records.";
