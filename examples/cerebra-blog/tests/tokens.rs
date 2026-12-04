//! Confirmation and unsubscribe tokens never appear where they could leak: not in a recorded
//! Cerebra event, not in a log line, not anywhere in the database (each table, the queued jobs
//! and the workflow store included). Only the emails hold them, in the development mailbox,
//! which stands for the readers' inboxes. In a binary of its own: it installs a `tracing`
//! subscriber.

mod support;

use std::sync::{Arc, Mutex};

use cerebra::events::{
    ActionCancelled, ActionError, ActionProcessed, ActionProcessing, ActionSkipped, ProcedureError, ProcedureProcessed,
    ProcedureProcessing,
};
use laravel::event::Event;
use laravel::storage;
use laravel::testing::prelude::*;
use tracing_subscriber::layer::SubscriberExt as _;

use app::models::Subscriber;
use app::publishing::procedures::publish_post::{PublishPost, PublishPostPayload};

static EVENTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn recorded(event: impl std::fmt::Debug) {
    EVENTS.lock().unwrap().push(format!("{event:?}"));
}

/// A real worker on a SQLite file, Cerebra's event logging on, and every Cerebra event recorded.
fn app() -> Application {
    let dir = tempfile::tempdir().expect("a directory for the database");
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("blog.sqlite").display());
    app::testing::configure()
        .with_envs([
            ("DATABASE_URL", url),
            ("QUEUE_CONNECTION", "database".to_owned()),
            ("WORKFLOW_STORE", "database".to_owned()),
            ("SESSION_DRIVER", "database".to_owned()),
            ("MAIL_MAILER", "mailbox".to_owned()),
            ("CEREBRA_LOG_ENABLED", "true".to_owned()),
            ("LOG_LEVEL", "trace".to_owned()),
        ])
        .with_events(|events, _| {
            events.listen(async |event: Event<ProcedureProcessing>| recorded(&*event));
            events.listen(async |event: Event<ProcedureProcessed>| recorded(&*event));
            events.listen(async |event: Event<ProcedureError>| recorded(&*event));
            events.listen(async |event: Event<ActionProcessing>| recorded(&*event));
            events.listen(async |event: Event<ActionProcessed>| recorded(&*event));
            events.listen(async |event: Event<ActionSkipped>| recorded(&*event));
            events.listen(async |event: Event<ActionCancelled>| recorded(&*event));
            events.listen(async |event: Event<ActionError>| recorded(&*event));
        })
        .with_services(move |services| {
            services.instance(dir);
        })
        .create()
}

/// Every log line: target, message and fields.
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

async fn work(app: &Application) {
    app.command("queue:work --stop-when-empty").await.assert_successful();
}

/// The email `delivery` as its reader got it.
async fn inbox(delivery: i64) -> laravel::Result<String> {
    let bytes = storage::get(&app::mail::mailbox::path(delivery)).await?;
    Ok(String::from_utf8(bytes.to_vec()).expect("HTML"))
}

/// The link in `html` whose path holds `marker`, as the test client takes it.
fn link(html: &str, marker: &str) -> String {
    let href = html
        .split("href=\"")
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap())
        .find(|href| href.contains(marker))
        .unwrap_or_else(|| panic!("no `{marker}` link in {html}"));
    support::local(&href.replace("&amp;", "&"))
}

fn token(link: &str) -> String {
    let start = link.find("token=").expect("a token") + "token=".len();
    link[start..].split('&').next().unwrap().to_owned()
}

/// Every text column of every table a subscription, an email or an announcement writes to:
/// the app's own, the queue's and the workflow store's.
async fn stored_rows() -> laravel::Result<String> {
    use laravel::db::query;
    let mut rows = Vec::new();
    rows.extend(
        query!(
            "SELECT email || status || coalesce(confirm_token_hash, '') || coalesce(confirm_expires_at, '') FROM subscribers"
        )
        .select_as::<String>()
        .await?,
    );
    rows.extend(
        query!(
            "SELECT kind || status || recipient || subject || html || text || coalesce(idempotency_key, '') \
             || coalesce(unsubscribe_token_hash, '') || coalesce(error, '') FROM deliveries"
        )
        .select_as::<String>()
        .await?,
    );
    rows.extend(
        query!("SELECT coalesce(run_id, '') || coalesce(outcome, '') FROM announcements")
            .select_as::<String>()
            .await?,
    );
    rows.extend(
        query!("SELECT queue || payload FROM jobs")
            .select_as::<String>()
            .await?,
    );
    rows.extend(
        query!("SELECT payload || error FROM failed_jobs")
            .select_as::<String>()
            .await?,
    );
    rows.extend(
        query!(
            "SELECT workflow || input || context || coalesce(output, '') || coalesce(error, '') \
             || coalesce(unique_key, '') FROM workflow_runs"
        )
        .select_as::<String>()
        .await?,
    );
    rows.extend(
        query!("SELECT name || coalesce(output, '') || coalesce(error, '') FROM workflow_steps")
            .select_as::<String>()
            .await?,
    );
    rows.extend(
        query!("SELECT name || value FROM workflow_attributes")
            .select_as::<String>()
            .await?,
    );
    rows.extend(
        query!("SELECT id || payload FROM sessions")
            .select_as::<String>()
            .await?,
    );
    rows.extend(query!("SELECT key || value FROM cache").select_as::<String>().await?);
    Ok(rows.join("\n"))
}

fn assert_clean(sink: &str, haystack: &[u8], tokens: &[String]) {
    for token in tokens {
        assert!(
            !haystack.windows(token.len()).any(|window| window == token.as_bytes()),
            "{sink} holds the token {token}: {}",
            String::from_utf8_lossy(haystack)
                .lines()
                .filter(|line| line.contains(token.as_str()))
                .map(|line| line.chars().take(400).collect::<String>())
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
}

#[laravel::test(app = app)]
async fn tokens_never_leak(app: Application) -> laravel::Result<()> {
    app.command("migrate").await.assert_successful();
    let _disk = storage::fake("local")?;
    let logs = Logs::default();
    let _subscriber = tracing::subscriber::set_default(tracing_subscriber::registry().with(logs.clone()));
    tracing::callsite::rebuild_interest_cache();

    // Subscribe: the confirmation email is queued, and a worker sends it.
    app.post("/subscriptions")
        .form([("email", "reader@example.com")])
        .from("/")
        .await
        .assert_redirect_to("/");
    work(&app).await;
    let confirmation = inbox(1).await?;
    let confirm = link(&confirmation, "/confirm");
    app.get(&confirm)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("outcome", "confirmed");

    // Publish: the durable announcement emails the reader, who unsubscribes from it.
    let post = support::draft("News", "news").await?;
    PublishPost::run(PublishPostPayload {
        post_id: Some(post.id),
        ..PublishPostPayload::default()
    })
    .await?;
    work(&app).await;
    let announcement = inbox(2).await?;
    let unsubscribe = link(&announcement, "/unsubscribe/");
    app.get(&unsubscribe)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("outcome", "unsubscribed");
    let reader = Subscriber::find_or_fail(1).await?;
    assert_eq!(reader.status, "unsubscribed");

    let tokens = vec![
        token(&confirm),
        token(&link(&confirmation, "/unsubscribe/")),
        token(&unsubscribe),
    ];
    assert!(tokens.iter().all(|token| token.len() == 40), "{tokens:?}");

    let events = EVENTS.lock().unwrap().join("\n");
    assert!(events.contains("ConfirmSubscription") || events.contains("confirm_subscription"));
    assert!(events.contains("[redacted]"), "the tokens show redacted: {events}");
    assert_clean("the recorded events", events.as_bytes(), &tokens);

    let lines = logs.0.lock().unwrap().join("\n");
    assert!(lines.contains("cerebra::events::ActionProcessing"), "logging is on");
    assert_clean("the log", lines.as_bytes(), &tokens);

    let rows = stored_rows().await?;
    assert!(
        rows.contains("reader@example.com") && rows.contains("[redacted]"),
        "{rows}"
    );
    assert!(rows.contains("send_batch"), "the workflow store is read: {rows}");
    assert_clean("the stored rows", rows.as_bytes(), &tokens);
    Ok(())
}
