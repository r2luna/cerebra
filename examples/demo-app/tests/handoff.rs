//! The queued welcome email is handed to the queue only once the procedure's transaction has
//! really committed: a SQLite file, a root transaction, the `database` queue and a real worker.
//! The other demo tests run inside `refresh_database`'s transaction, which never commits.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use app::actions::{create_user, send_welcome_email};
use app::procedures::register_user::RegisterUserPayload;
use app::queries::find_user::find_user;
use cerebra::prelude::*;
use laravel::testing::prelude::*;

/// A SQLite file the application owns: deleted, with its journals, when it is dropped.
struct TempDatabase(PathBuf);

impl TempDatabase {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "cerebra-demo-{}-{}.sqlite",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let database = Self(path);
        database.remove();
        database
    }

    fn remove(&self) {
        let _ = std::fs::remove_file(&self.0);
        for suffix in ["-journal", "-wal", "-shm"] {
            let mut sibling = self.0.as_os_str().to_owned();
            sibling.push(suffix);
            let _ = std::fs::remove_file(sibling);
        }
    }
}

impl Drop for TempDatabase {
    fn drop(&mut self) {
        self.remove();
    }
}

fn on_a_file() -> Application {
    let database = TempDatabase::new();
    let url = format!("sqlite://{}?mode=rwc", database.0.display());
    app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("DB_CONNECTION", "sqlite".to_owned()),
            ("DATABASE_URL", url),
            ("QUEUE_CONNECTION", "database".to_owned()),
            ("WORKFLOW_STORE", "memory".to_owned()),
        ])
        .with_services(move |app| {
            app.instance(database);
        })
        .create()
}

async fn jobs() -> laravel::Result<i64> {
    let rows = laravel::db::query!("SELECT COUNT(*) AS count FROM jobs")
        .select()
        .await?;
    rows[0].try_get::<i64>("count")
}

/// A step after the queued one: it fails if the welcome email's job is already in the
/// `jobs` table, inside the transaction, and fails on purpose for a `fail@` address.
///
/// # Errors
///
/// Those two failures, or the database's error.
#[cerebra::action]
pub async fn probe(payload: &RegisterUserPayload) -> laravel::Result<()> {
    let pushed = jobs().await?;
    if pushed != 0 {
        return Err(laravel::abort_with(
            500,
            format!("{pushed} job(s) pushed before the commit"),
        ));
    }
    if payload.email.starts_with("fail@") {
        return Err(laravel::abort_with(500, "the step after the queued one failed"));
    }
    Ok(())
}

#[cerebra::procedure(name = "demo.probed_register_user")]
pub struct ProbedRegisterUser;

impl Procedure for ProbedRegisterUser {
    type Payload = RegisterUserPayload;

    fn steps() -> Steps<RegisterUserPayload> {
        steps![create_user::create_user, send_welcome_email::send_welcome_email, probe]
    }
}

fn sign_up(email: &str) -> RegisterUserPayload {
    RegisterUserPayload {
        email: email.into(),
        password: "correct horse battery".into(),
        user_id: None,
        progress: None,
    }
}

/// The job is pushed after the commit, not during the later steps, and a worker on the
/// `emails` queue then sends the email.
#[laravel::test(app = on_a_file)]
async fn the_welcome_email_is_handed_off_after_the_commit(app: Application) -> laravel::Result<()> {
    app.command("migrate").await.assert_successful();
    ProbedRegisterUser::run(sign_up("taylor@laravel.com")).await?;
    assert_eq!(jobs().await?, 1, "pushed once committed");
    assert!(find_user("taylor@laravel.com").await?.is_some());

    app.command("queue:work --queue=emails --stop-when-empty")
        .await
        .assert_successful();
    let rows = laravel::db::query!("SELECT email FROM welcome_emails").select().await?;
    let emails = rows
        .iter()
        .map(|row| row.try_get::<String>("email"))
        .collect::<laravel::Result<Vec<_>>>()?;
    assert_eq!(emails, ["taylor@laravel.com"]);
    assert_eq!(jobs().await?, 0, "done");
    Ok(())
}

/// A step that fails after the queued one rolls the user back and drops the job.
#[laravel::test(app = on_a_file)]
async fn a_rolled_back_registration_hands_off_nothing(app: Application) -> laravel::Result<()> {
    app.command("migrate").await.assert_successful();
    let error = ProbedRegisterUser::run(sign_up("fail@laravel.com")).await.unwrap_err();
    assert!(error.to_string().contains("the step after"), "{error}");
    assert_eq!(jobs().await?, 0, "dropped");
    assert!(find_user("fail@laravel.com").await?.is_none(), "rolled back");
    Ok(())
}
