//! The admin's password never appears where it could leak (Cerebra's `SensitiveString`): not in
//! a log line, not in a recorded event, not in a response or the session, not in a stored row.
//! In a binary of its own, since it installs a `tracing` subscriber.

mod support;

use std::sync::{Arc, Mutex};

use cerebra::events::{ActionError, ActionProcessed, ActionProcessing, ProcedureError, ProcedureProcessing};
use laravel::event::Event;
use laravel::testing::prelude::*;
use tracing_subscriber::layer::SubscriberExt as _;

const WRONG: &str = "synthetic-wrong-password-9Z1";

static EVENTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn recorded(event: impl std::fmt::Debug) {
    EVENTS.lock().unwrap().push(format!("{event:?}"));
}

/// The test application, with sessions and the queue in the database, Cerebra's event logging on,
/// and every Cerebra event recorded.
fn app() -> Application {
    app::testing::configure()
        .with_envs([
            ("SESSION_DRIVER", "database"),
            ("QUEUE_CONNECTION", "database"),
            ("CEREBRA_LOG_ENABLED", "true"),
            ("LOG_LEVEL", "trace"),
        ])
        .with_events(|events, _| {
            events.listen(async |event: Event<ProcedureProcessing>| recorded(&*event));
            events.listen(async |event: Event<ProcedureError>| recorded(&*event));
            events.listen(async |event: Event<ActionProcessing>| recorded(&*event));
            events.listen(async |event: Event<ActionProcessed>| recorded(&*event));
            events.listen(async |event: Event<ActionError>| recorded(&*event));
        })
        .create()
}

/// Every log line, as `tracing` hands it over: target, message and fields.
#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<String>>>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Logs {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        struct Fields(String);
        impl tracing::field::Visit for Fields {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                use std::fmt::Write as _;
                write!(self.0, "{}={value:?} ", field.name()).unwrap();
            }
        }
        let mut fields = Fields(String::new());
        event.record(&mut fields);
        self.0
            .lock()
            .unwrap()
            .push(format!("{} {}", event.metadata().target(), fields.0));
    }
}

/// Every form a leak could take: as typed, `{:?}`-quoted and JSON-quoted.
fn assert_clean(sink: &str, text: &str) {
    for password in [support::PASSWORD, WRONG] {
        for form in [
            password.to_owned(),
            format!("{password:?}"),
            serde_json::to_string(password).unwrap(),
        ] {
            assert!(!text.contains(&form), "{sink} holds a password: {text}");
        }
    }
}

/// The rows of every table a login or a job could write to.
async fn stored_rows() -> laravel::Result<String> {
    let mut rows = Vec::new();
    rows.extend(
        laravel::db::query!(
            "SELECT name || email || password || coalesce(remember_token, '') || coalesce(last_login_at, '') FROM users"
        )
        .select_as::<String>()
        .await?,
    );
    rows.extend(
        laravel::db::query!("SELECT id || payload FROM sessions")
            .select_as::<String>()
            .await?,
    );
    rows.extend(
        laravel::db::query!("SELECT queue || payload FROM jobs")
            .select_as::<String>()
            .await?,
    );
    rows.extend(
        laravel::db::query!("SELECT payload || error FROM failed_jobs")
            .select_as::<String>()
            .await?,
    );
    Ok(rows.join("\n"))
}

#[laravel::test(app = app)]
async fn the_password_never_leaks(app: Application) -> laravel::Result<()> {
    let logs = Logs::default();
    let _subscriber = tracing::subscriber::set_default(tracing_subscriber::registry().with(logs.clone()));
    tracing::callsite::rebuild_interest_cache();
    let admin = support::admin().await?;

    // A wrong password: refused, and the form gets its old input back, without the password.
    let refused = app
        .post("/admin/login")
        .from("/admin/login")
        .form([("email", support::EMAIL), ("password", WRONG)])
        .await;
    refused.assert_redirect_back_with_errors(&["email"]).assert_guest();
    assert_clean("the refused response", &refused.text());
    for key in ["_old_input", "errors", "_flash"] {
        assert_clean(&format!("the session's {key}"), &format!("{:?}", refused.session(key)));
    }

    // The right one, then a publish, whose queued job is stored in the jobs table.
    let login = app
        .post("/admin/login")
        .form([("email", support::EMAIL), ("password", support::PASSWORD)])
        .await;
    login.assert_redirect_to("/admin/posts").assert_authenticated_as(&admin);
    assert_clean("the login response", &login.text());
    let post = support::draft("Draft", "draft").await?;
    app.post(format!("/admin/posts/{}/publication", post.id))
        .with_cookies_from(&login)
        .await
        .assert_redirect_to("/admin/posts");

    let events = EVENTS.lock().unwrap().join("\n");
    assert_clean("the recorded events", &events);
    assert!(
        events.contains("ActionError") && events.contains("verify_password"),
        "{events}"
    );
    assert!(
        events.contains("[redacted]"),
        "the password field is shown redacted: {events}"
    );

    let lines = logs.0.lock().unwrap().join("\n");
    assert!(
        lines.contains("Event: cerebra::events::ActionProcessing"),
        "logging is on: {lines}"
    );
    assert_clean("the log", &lines);

    let rows = stored_rows().await?;
    assert!(rows.contains("$2"), "the users table holds a bcrypt hash");
    assert_clean("the stored rows", &rows);
    Ok(())
}
