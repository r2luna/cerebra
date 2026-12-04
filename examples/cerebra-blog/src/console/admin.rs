use laravel::config::Section;
use laravel::console::{Console, command};

use crate::config::admin::Admin;
use crate::models::User;

/// Create or update the blog's admin from `ADMIN_EMAIL` and `ADMIN_PASSWORD`. Run it again to
/// change the password. The password is hashed and never printed.
#[command("blog:admin")]
pub async fn admin(settings: Section<Admin>, console: &mut Console) -> laravel::Result<u8> {
    let (Some(email), Some(password)) = (&settings.email, &settings.password) else {
        console.error("Set ADMIN_EMAIL and ADMIN_PASSWORD in .env first.");
        return Ok(1);
    };
    if password.chars().count() < 12 {
        console.error("ADMIN_PASSWORD must be at least 12 characters long.");
        return Ok(1);
    }
    let admin = User::ensure_admin(email, password).await?;
    console.success(format!("The admin {} can log in at /admin.", admin.email));
    Ok(0)
}
