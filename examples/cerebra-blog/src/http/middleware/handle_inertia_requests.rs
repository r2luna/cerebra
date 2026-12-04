use laravel::inertia::{self, Props, props};
use laravel::prelude::*;
use serde_json::json;

use crate::models::User;

pub struct HandleInertiaRequests;

impl inertia::Middleware for HandleInertiaRequests {
    async fn share(&self, request: &Request) -> laravel::Result<Props> {
        let user: Option<User> = request.user().await?;
        Ok(props! {
            name => laravel::config().app.name.clone(),
            auth => json!({ "user": user.map(|user| json!({ "name": user.name, "email": user.email })) }),
        })
    }

    fn error_page(&self) -> Option<&str> {
        Some("Error")
    }

    // Browsers only offer the Web Crypto API Inertia encrypts with on secure origins: over plain
    // HTTP on anything but localhost (e.g. a LAN or Tailscale address) every page would fail with
    // "Unable to encrypt history". Encrypt when the app is served over HTTPS.
    fn configure(&self, config: inertia::Config) -> inertia::Config {
        config.encrypt_history(laravel::config().app.url.starts_with("https://"))
    }
}
