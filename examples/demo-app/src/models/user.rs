//! A user, with a hashed password.

use laravel::hash::PasswordHash;
use laravel::model::model;

#[model]
pub struct User {
    pub id: i64,
    pub email: String,
    #[serde(skip)]
    pub password: PasswordHash,
}
