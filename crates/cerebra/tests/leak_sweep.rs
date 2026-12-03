//! The cross-sink leak sweep (audit test 11, ADR 0012 D9): one payload with secrets in every
//! shape goes through every way Cerebra runs code (sync run, queued action, dispatched
//! procedure, durable run, HTTP, `cerebra:run`), with failures and panics quoting the secrets.
//! Then every sink is searched for each secret in every rendering a leak would take (as it is,
//! `{:?}`, JSON, upper case): the database file's bytes, the log, every Cerebra event, the
//! responses, the session and the run history.
//!
//! In a binary of its own: it installs a `tracing` subscriber (ADR 0003 D9).

#![allow(
    clippy::unused_async,
    clippy::missing_errors_doc,
    clippy::missing_panics_doc,
    reason = "fixtures stand in for user code"
)]

#[path = "common/database.rs"]
mod database;
#[path = "common/directory.rs"]
mod directory;

use std::sync::{Arc, Mutex};

use cerebra::events::{
    ActionCancelled, ActionError, ActionProcessed, ActionProcessing, ActionQueued, ActionSkipped, ProcedureError,
    ProcedureProcessed, ProcedureProcessing,
};
use cerebra::prelude::*;
use cerebra::{CerebraServiceProvider, Sensitive, SensitiveString, Stored};
use directory::TempDirectory;
use laravel::event::Event;
use laravel::http::Request;
use laravel::testing::prelude::*;
use laravel::validation::{Field, RuleError, ValidationRule};
use serde::{Deserialize, Serialize};
use tracing_subscriber::layer::SubscriberExt as _;

const PASSWORD: &str = "Sweep-Pass\"word\\7Q2";
const CODE: &str = "sweep-c\u{f6}de-\u{fc}nicode-4K";
const PIN: u64 = 918_273_645_511;
const CARD: &str = "4111-sweep-9999";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct Card {
    pub holder: String,
    pub number: SensitiveString,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct Vault {
    pub email: String,
    pub password: SensitiveString,
    pub pin: Sensitive<u64>,
    pub codes: Vec<SensitiveString>,
    pub card: Option<Card>,
}

fn vault() -> Vault {
    Vault {
        email: "john@example.com".into(),
        password: PASSWORD.into(),
        pin: Sensitive::new(PIN),
        codes: vec![CODE.into()],
        card: Some(Card {
            holder: "John".into(),
            number: CARD.into(),
        }),
    }
}

/// Every secret, in every rendering a leak takes.
fn leaks() -> Vec<String> {
    [PASSWORD.to_owned(), CODE.to_owned(), PIN.to_string(), CARD.to_owned()]
        .into_iter()
        .flat_map(|secret| {
            [
                format!("{secret:?}").trim_matches('"').to_owned(),
                serde_json::to_string(&secret).unwrap().trim_matches('"').to_owned(),
                secret.to_uppercase(),
                secret,
            ]
        })
        .collect()
}

fn assert_clean(sink: &str, text: &str) {
    for leak in leaks() {
        assert!(!text.contains(&leak), "{sink} leaked {leak:?}");
    }
}

/// The message of a careless error: every secret, in every rendering.
fn quoting(vault: &Vault) -> String {
    let card = vault
        .card
        .as_ref()
        .map(|card| card.number.expose().to_owned())
        .unwrap_or_default();
    format!(
        "rejected {} {:?} {} pin {} codes {:?} card {card} {}",
        vault.password.expose(),
        vault.password.expose(),
        serde_json::json!({ "password": vault.password.expose(), "codes": vault.codes.iter().map(SensitiveString::expose).collect::<Vec<_>>() }),
        vault.pin.expose(),
        vault.codes.iter().map(SensitiveString::expose).collect::<Vec<_>>(),
        vault.password.expose().to_uppercase(),
    )
}

#[cerebra::action]
pub async fn refuse(vault: &mut Vault) -> laravel::Result<()> {
    Err(laravel::Error::msg(quoting(vault)))
}

#[cerebra::action(queued, tries = 1)]
pub async fn explode(vault: &Vault) -> laravel::Result<()> {
    panic!("{}", quoting(vault));
}

#[cerebra::action(tries = 1)]
pub async fn refuse_durably(vault: &mut Vault) -> laravel::Result<()> {
    Err(laravel::Error::msg(quoting(vault)))
}

#[cerebra::procedure]
pub struct Sync;

impl Procedure for Sync {
    type Payload = Vault;
    fn steps() -> Steps<Vault> {
        steps![explode, refuse]
    }
}

#[cerebra::procedure]
pub struct Queues;

impl Procedure for Queues {
    type Payload = Vault;
    fn steps() -> Steps<Vault> {
        steps![explode]
    }
}

#[cerebra::procedure(queued)]
pub struct Later;

impl Procedure for Later {
    type Payload = Vault;
    fn steps() -> Steps<Vault> {
        steps![refuse]
    }
}

#[cerebra::procedure(durable, name = "sweep.durable")]
pub struct Durably;

impl Procedure for Durably {
    type Payload = Vault;
    fn steps() -> Steps<Vault> {
        steps![refuse_durably]
    }
}

// ------------------------------------------------------------------ HTTP

struct QuoteIt;

impl ValidationRule for QuoteIt {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        std::future::ready(()).await;
        let text = field.value.and_then(|value| value.as_str()).unwrap_or_default();
        Err(RuleError::invalid(format!("{text} / {text:?} is not accepted")))
    }
}

#[laravel::input]
#[derive(Debug, Clone, Serialize, cerebra::Payload)]
pub struct Login {
    #[validate(email)]
    pub email: String,
    #[validate(QuoteIt)]
    pub password: SensitiveString,
}

#[cerebra::action]
pub async fn log_in(_login: &mut Login) {}

async fn store(request: Request) -> laravel::Result<&'static str> {
    log_in::run(&mut request.parse::<Login>()?).await?;
    Ok("in")
}

// ------------------------------------------------------------------ events

static EVENTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn recorded(event: impl std::fmt::Debug) {
    EVENTS.lock().unwrap().push(format!("{event:?}"));
}

// ------------------------------------------------------------------ logs

/// Captures every log line: its target, message and fields.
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

    fn on_new_span(
        &self,
        attributes: &tracing::span::Attributes<'_>,
        _: &tracing::span::Id,
        _: tracing_subscriber::layer::Context<'_, S>,
    ) {
        struct Fields(String);
        impl tracing::field::Visit for Fields {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                use std::fmt::Write as _;
                write!(self.0, "{}={value:?} ", field.name()).unwrap();
            }
        }
        let mut fields = Fields(String::new());
        attributes.record(&mut fields);
        self.0.lock().unwrap().push(fields.0);
    }
}

// ------------------------------------------------------------------ the sweep

fn storage_migrations() -> laravel::db::Migrations {
    laravel::db::migrations!("tests/fixtures/storage")
}

struct Sandbox {
    _directory: TempDirectory,
    _database: database::TempDatabase,
}

fn app() -> Application {
    let directory = TempDirectory::new("leak-sweep");
    let database = database::TempDatabase::new("leak-sweep");
    let url = database.url();
    *DATABASE.lock().unwrap() = Some(database.path().to_path_buf());
    let base = directory.path().to_path_buf();
    Application::configure()
        .for_testing(base)
        .with_envs([
            ("DB_CONNECTION", "sqlite".to_owned()),
            ("DATABASE_URL", url),
            ("QUEUE_CONNECTION", "database".to_owned()),
            ("WORKFLOW_STORE", "database".to_owned()),
            ("CEREBRA_LOG_ENABLED", "true".to_owned()),
            ("LOG_LEVEL", "trace".to_owned()),
        ])
        .with_migrations(storage_migrations())
        .with_providers(|providers| {
            providers.add(CerebraServiceProvider);
        })
        .with_events(|events, _| {
            events.listen(async |event: Event<ProcedureProcessing>| recorded(&*event));
            events.listen(async |event: Event<ProcedureProcessed>| recorded(&*event));
            events.listen(async |event: Event<ProcedureError>| recorded(&*event));
            events.listen(async |event: Event<ActionProcessing>| recorded(&*event));
            events.listen(async |event: Event<ActionProcessed>| recorded(&*event));
            events.listen(async |event: Event<ActionSkipped>| recorded(&*event));
            events.listen(async |event: Event<ActionCancelled>| recorded(&*event));
            events.listen(async |event: Event<ActionQueued>| recorded(&*event));
            events.listen(async |event: Event<ActionError>| recorded(&*event));
        })
        .with_routing(|routing, _| {
            routing
                .web(|route| {
                    route.post("/login", store);
                })
                .api(|route| {
                    route.post("/login", store);
                });
        })
        .with_services(move |app| {
            app.instance(Sandbox {
                _directory: directory,
                _database: database,
            });
        })
        .create()
}

/// The database file of the test's application, set when it is built.
static DATABASE: Mutex<Option<std::path::PathBuf>> = Mutex::new(None);

/// The database file and its journal, as bytes, lossily as text.
fn database_bytes() -> String {
    let path = DATABASE.lock().unwrap().clone().expect("the database file");
    ["", "-journal", "-wal"]
        .iter()
        .filter_map(|suffix| {
            let mut file = path.clone().into_os_string();
            file.push(suffix);
            std::fs::read(file).ok()
        })
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

#[laravel::test(app = app)]
async fn no_secret_reaches_any_sink(app: Application) -> laravel::Result<()> {
    let logs = Logs::default();
    let _subscriber = tracing::subscriber::set_default(tracing_subscriber::registry().with(logs.clone()));
    tracing::callsite::rebuild_interest_cache();
    app.command("migrate").await.assert_successful();

    // A sync run (its own returned error is the caller's, unredacted by design), a queued
    // action that panics in a worker, a dispatched procedure that fails, a durable run that
    // fails.
    assert!(Sync::run(vault()).await.is_err());
    Queues::run(vault()).await?;
    Later::dispatch(vault()).await?;
    app.command("queue:work --stop-when-empty").await.assert_successful();
    let run = app
        .workflow(DurablyWorkflow {
            payload: Stored(vault()),
        })
        .await;
    run.assert_failed();

    // HTTP: a JSON 422, and a browser form redirected back with errors and old input.
    let json = app
        .post("/api/login")
        .json(serde_json::json!({ "email": "not an email", "password": PASSWORD }))
        .await;
    json.assert_unprocessable();
    assert_clean("the JSON 422", &json.text());
    let form = app
        .post("/login")
        .from("/login")
        .form([("email", "not an email"), ("password", PASSWORD)])
        .await;
    form.assert_redirect_back_with_errors(&["email", "password"]);
    for key in ["errors", "_old_input", "_flash"] {
        assert_clean(&format!("the session's {key}"), &format!("{:?}", form.session(key)));
    }

    // `cerebra:run`: a failing run, then a successful one, which the history keeps.
    let failing = app
        .command("cerebra:run")
        .expects_choice("What do you want to run?", "action:leak_sweep::log_in".to_owned())
        .expects_question("email", "nope")
        .expects_password("password", PASSWORD)
        .expects_confirmation("Execute?", true)
        .await;
    assert_clean(
        "cerebra:run",
        &format!("{}{}", failing.output(), failing.error_output()),
    );
    let history =
        std::fs::read_to_string(laravel::config().app.storage_path("cerebra/history.json")).unwrap_or_default();
    assert_clean("the run history", &history);

    // Every sink.
    let errors: Vec<String> = laravel::db::query!("SELECT error FROM failed_jobs")
        .select_as::<String>()
        .await?;
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert_clean("the database file", &database_bytes());
    let lines = logs.0.lock().unwrap().join("\n");
    assert!(lines.contains("Event: cerebra::events::ActionError"), "logging is on");
    assert_clean("the log", &lines);
    let events = EVENTS.lock().unwrap().join("\n");
    assert!(
        events.contains("ActionError") && events.contains("ProcedureError"),
        "{events}"
    );
    assert_clean("the events", &events);
    Ok(())
}
