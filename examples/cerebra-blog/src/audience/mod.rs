//! The `audience` domain: the blog's email subscribers. A reader subscribes, confirms through
//! a signed link, and can unsubscribe from any email through another one. `AnnounceNewPost`,
//! a durable procedure, emails the confirmed subscribers when a post goes live.
//!
//! Tokens: each link carries a random token, and only its SHA-256 is stored. The links are also
//! signed with `APP_KEY` (Laravel's signed URLs), so a changed link fails before any procedure
//! runs. In payloads a token is a `SensitiveString`: redacted in events, logs and errors, and
//! encrypted in queued jobs and durable rows.

use sha2::{Digest, Sha256};

pub mod actions;
pub mod outbox;
pub mod procedures;
pub mod queries;

/// A new random token for a link.
#[must_use]
pub fn new_token() -> String {
    laravel::str::random(40)
}

/// What is stored of a token: its SHA-256, in hex.
#[must_use]
pub fn hash_token(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Whether `token` is the one whose hash is `hash`, comparing every byte.
#[must_use]
pub fn token_matches(token: &str, hash: Option<&str>) -> bool {
    let Some(hash) = hash else {
        return false;
    };
    let given = hash_token(token);
    given.len() == hash.len()
        && given
            .bytes()
            .zip(hash.bytes())
            .fold(0u8, |difference, (a, b)| difference | (a ^ b))
            == 0
}

/// The email as the subscriber typed it, trimmed and lowercased.
#[must_use]
pub fn normalize_email(email: &str) -> String {
    email.trim().to_lowercase()
}
