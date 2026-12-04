use laravel::auth::{Authenticatable, RememberToken};
use laravel::hash::PasswordHash;
use laravel::model::{Faker, IntoCreate, create, factory, model, update};
use laravel::time::Timestamp;

#[model]
#[derive(Authenticatable)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub email: String,
    pub email_verified_at: Option<Timestamp>,
    #[serde(skip)]
    pub password: PasswordHash,
    /// Only admins can log in (`identity::actions::find_admin`).
    pub is_admin: bool,
    pub last_login_at: Option<Timestamp>,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl User {
    /// Creates the admin with `email`, or updates the user who has it: an admin, with `password`
    /// hashed by `create!` or `update!` (the plain text never reaches the database).
    ///
    /// # Errors
    ///
    /// The database's or the hasher's error.
    pub async fn ensure_admin(email: &str, password: &str) -> laravel::Result<Self> {
        let email = email.trim().to_lowercase();
        let existing = Self::query().filter(Self::email.eq(&email)).first().await?;
        if let Some(mut admin) = existing {
            update!(admin {
                password: password,
                is_admin: true,
            })
            .await?;
            return Ok(admin);
        }
        create!(Self {
            name: "Admin",
            email: &email,
            email_verified_at: laravel::now(),
            password: password,
            is_admin: true,
            last_login_at: None::<Timestamp>,
        })
        .await
    }
}

#[factory(User)]
pub struct UserFactory;

impl UserFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<User> {
        create!(User {
            name: fake.name(),
            email: fake.unique().email(),
            email_verified_at: laravel::now(),
            password: "password",
            is_admin: false,
            last_login_at: None::<Timestamp>,
        })
    }

    /// An admin, who can log in to `/admin`.
    pub fn admin(self) -> Self {
        self.state(|user, _| user.is_admin(true))
    }

    pub fn unverified(self) -> Self {
        self.state(|user, _| user.email_verified_at(None::<Timestamp>))
    }
}
