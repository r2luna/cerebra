//! `cerebra:run` (ADR 0007 D4), ported from PHP Brain's `RunBrainCommandTest`, its F7–F10
//! privacy cases (`f2871b4`) included.

#![allow(
    clippy::missing_errors_doc,
    clippy::unused_async,
    reason = "fixtures stand in for user code"
)]
#![allow(clippy::doc_markdown, reason = "doc comments quote PHP Brain's test names verbatim")]

mod common;

use cerebra::prelude::*;
use cerebra::{CerebraServiceProvider, SensitiveString};
use common::directory::TempDirectory;
use laravel::testing::prelude::*;
use serde::Serialize;

const SECRET: &str = "synthetic-run-password";
const ANOTHER: &str = "synthetic-rerun-password";

#[laravel::input]
#[derive(Debug, Clone, Serialize, cerebra::Payload)]
pub struct SignUp {
    #[validate(email)]
    pub email: String,
    #[sensitive]
    pub password: SensitiveString,
    pub age: u32,
    pub admin: bool,
    pub nickname: Option<String>,
    pub rating: Option<f64>,
    pub tags: Option<Vec<String>>,
    pub newsletter: Option<bool>,
}

#[cerebra::action]
pub async fn create_account(payload: &mut SignUp) -> laravel::Result<()> {
    if payload.nickname.as_deref() == Some("fail") {
        return Err(laravel::abort_with(
            500,
            format!("rejected {}", payload.password.expose()),
        ));
    }
    payload.nickname = Some("created".into());
    Ok(())
}

#[cerebra::action(queued)]
pub async fn send_welcome(_payload: &SignUp) {}

#[cerebra::procedure]
pub struct Register;

impl Procedure for Register {
    type Payload = SignUp;

    fn steps() -> Steps<SignUp> {
        steps![create_account]
    }
}

#[cerebra::procedure(durable, name = "run.onboard")]
pub struct Onboard;

impl Procedure for Onboard {
    type Payload = SignUp;

    fn steps() -> Steps<SignUp> {
        steps![create_account]
    }
}

/// No schema: the payload is `()`, asked for as JSON.
#[cerebra::procedure]
pub struct Ping;

impl Procedure for Ping {
    type Payload = ();

    fn steps() -> Steps<()> {
        steps![]
    }
}

/// A payload that doesn't deserialize: `cerebra:run` doesn't offer it.
pub struct Opaque;

impl cerebra::Payload for Opaque {}

#[cerebra::action]
pub async fn opaque(_payload: &mut Opaque) {}

/// A secret no schema describes: entered as JSON (Codex's Phase 6 blocker).
#[derive(Serialize, serde::Deserialize, cerebra::Payload)]
#[payload(no_validate)]
pub enum Credentials {
    Login { token: SensitiveString },
}

#[cerebra::action]
pub async fn login(_credentials: &mut Credentials) {}

fn default_token() -> SensitiveString {
    SECRET.into()
}

/// A payload whose serde default supplies a secret, and whose validation can't run, quoting it.
#[derive(Clone, Serialize, serde::Deserialize)]
pub struct DefaultCredential {
    #[serde(default = "default_token")]
    pub token: SensitiveString,
}

impl cerebra::Payload for DefaultCredential {
    async fn validate(&self) -> Result<(), laravel::validation::ValidationError> {
        std::future::ready(()).await;
        Err(laravel::validation::ValidationError::Failed(laravel::Error::msg(
            format!("credential backend failed for {}", self.token.expose()),
        )))
    }

    fn __secrets(&self) -> cerebra::__private::Secrets {
        cerebra::__private::Secrets::of(&self.token)
    }
}

#[cerebra::action(queued)]
pub async fn submit(_credential: &DefaultCredential) {}

/// A unit struct decodes from `null`.
#[derive(Serialize, serde::Deserialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct Tick;

#[cerebra::action]
pub async fn tick(_tick: &mut Tick) {}

/// A field that was sensitive when a run was recorded, and isn't any more.
#[derive(Serialize, serde::Deserialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct NowPublic {
    pub token: String,
}

#[cerebra::action]
pub async fn now_public(_payload: &mut NowPublic) {}

fn app() -> Application {
    let directory = TempDirectory::new("run");
    let base = directory.path().to_path_buf();
    Application::configure()
        .for_testing(base)
        .with_envs([("DB_CONNECTION", "sqlite"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(CerebraServiceProvider);
        })
        .with_services(move |app| {
            app.instance(directory);
        })
        .create()
}

/// A target's identity in the picker: its kind and its path.
fn target(path: &str) -> String {
    let kind = if [Register::NAME, Onboard::NAME, Ping::NAME].contains(&path) {
        "procedure"
    } else {
        "action"
    };
    format!("{kind}:{path}")
}

fn history() -> Option<String> {
    std::fs::read_to_string(laravel::config().app.storage_path("cerebra/history.json")).ok()
}

/// Answers the prompts of a `SignUp` payload, without its optional field.
fn sign_up(command: laravel::testing::TestCommand, password: &str) -> laravel::testing::TestCommand {
    command
        .expects_question("email", "john@example.com")
        .expects_password("password", password)
        .expects_question("age", "42")
        .expects_confirmation("admin", true)
        .expects_confirmation("Fill optional fields?", false)
}

/// "runs a process synchronously", F7 and "redacts sensitive values in history": the preview
/// masks the password, the result is the redacted payload, and the history keeps no secret.
#[laravel::test(app = app)]
async fn a_workflow_runs_now(app: Application) {
    let result = sign_up(
        app.command("cerebra:run")
            .expects_choice("What do you want to run?", target(Register::NAME)),
        SECRET,
    )
    .expects_confirmation("Execute?", true)
    .await;
    result
        .assert_successful()
        .assert_error_output_contains("Register::run(..)")
        .assert_error_output_contains("Done.");
    let output = result.output();
    assert!(output.contains("********"), "masked in the preview: {output}");
    assert!(output.contains("created"), "the result: {output}");
    assert!(!format!("{output}{}", result.error_output()).contains(SECRET));

    let history = history().expect("saved");
    assert!(!history.contains(SECRET), "{history}");
    let entries: serde_json::Value = serde_json::from_str(&history).unwrap();
    assert_eq!(entries[0]["target"], Register::NAME);
    assert_eq!(entries[0]["mode"], "now");
    assert_eq!(entries[0]["sensitive"], serde_json::json!(["password"]));
    assert_eq!(entries[0]["payload"]["email"], "john@example.com");
    assert_eq!(entries[0]["payload"]["age"], 42);
    assert!(
        entries[0]["payload"].get("password").is_none(),
        "never stored: {history}"
    );
    let ignore = std::fs::read_to_string(laravel::config().app.storage_path("cerebra/.gitignore")).unwrap();
    assert_eq!(ignore, "*\n!.gitignore\n");
}

/// "dispatches a task asynchronously": a queued action can be sent to the queue.
#[laravel::test(app = app)]
async fn a_queued_action_is_dispatched(app: Application) {
    let queue = laravel::queue::fake();
    sign_up(
        app.command("cerebra:run")
            .expects_choice("What do you want to run?", target(send_welcome::NAME))
            .expects_choice("How should it run?", "queued".to_owned()),
        SECRET,
    )
    .expects_confirmation("Execute?", true)
    .await
    .assert_successful()
    .assert_error_output_contains("send_welcome::dispatch(..)")
    .assert_error_output_contains("Sent: ");
    queue.assert_pushed_times::<send_welcome::Job>(1);
    let history = history().unwrap();
    assert!(history.contains("\"mode\": \"queued\""), "{history}");
}

/// A durable procedure can be started.
#[laravel::test(app = app)]
async fn a_durable_procedure_is_started(app: Application) {
    let workflows = laravel::workflow::fake();
    sign_up(
        app.command("cerebra:run")
            .expects_choice("What do you want to run?", target(Onboard::NAME))
            .expects_choice("How should it run?", "durable".to_owned()),
        SECRET,
    )
    .expects_confirmation("Execute?", true)
    .await
    .assert_successful()
    .assert_error_output_contains("Onboard::start(..)");
    workflows.assert_started_times::<OnboardWorkflow>(1);
}

/// "fills optional properties when accepted", "catches exceptions and displays error
/// gracefully", F10 and "does not save failed runs to history".
#[laravel::test(app = app)]
async fn a_failure_is_redacted_and_not_saved(app: Application) {
    let result = app
        .command("cerebra:run")
        .expects_choice("What do you want to run?", target(create_account::NAME))
        .expects_question("email", "john@example.com")
        .expects_password("password", SECRET)
        .expects_question("age", "42")
        .expects_confirmation("admin", false)
        .expects_confirmation("Fill optional fields?", true)
        .expects_question("nickname", "fail")
        .expects_question("rating", "")
        .expects_password("tags (JSON or text)", "")
        .expects_choice("newsletter", "omit".to_owned())
        .expects_confirmation("Execute?", true)
        .await;
    result
        .assert_exit_code(1)
        .assert_error_output_contains("rejected [redacted]");
    assert!(!format!("{}{}", result.output(), result.error_output()).contains(SECRET));
    assert_eq!(history(), None);
}

/// The same failure in a procedure: `cerebra:run` shows the run's error redacted with every
/// secret the run saw.
#[laravel::test(app = app)]
async fn a_failing_procedure_is_redacted(app: Application) {
    let result = app
        .command("cerebra:run")
        .expects_choice("What do you want to run?", target(Register::NAME))
        .expects_question("email", "john@example.com")
        .expects_password("password", SECRET)
        .expects_question("age", "42")
        .expects_confirmation("admin", false)
        .expects_confirmation("Fill optional fields?", true)
        .expects_question("nickname", "fail")
        .expects_question("rating", "")
        .expects_password("tags (JSON or text)", "")
        .expects_choice("newsletter", "omit".to_owned())
        .expects_confirmation("Execute?", true)
        .await;
    result
        .assert_exit_code(1)
        .assert_error_output_contains("rejected [redacted]");
    assert!(!format!("{}{}", result.output(), result.error_output()).contains(SECRET));
}

/// "fills optional properties when accepted" and "prompts bool with confirm": an empty optional
/// field is left out, a number is parsed, and other types take JSON.
#[laravel::test(app = app)]
async fn an_action_runs_with_optional_fields(app: Application) {
    let result = app
        .command("cerebra:run")
        .expects_choice("What do you want to run?", target(create_account::NAME))
        .expects_question("email", "john@example.com")
        .expects_password("password", SECRET)
        .expects_question("age", "42")
        .expects_confirmation("admin", false)
        .expects_confirmation("Fill optional fields?", true)
        .expects_question("nickname", "")
        .expects_question("rating", "4.5")
        .expects_password("tags (JSON or text)", r#"["vip", "beta"]"#)
        .expects_choice("newsletter", "true".to_owned())
        .expects_confirmation("Execute?", true)
        .await;
    result
        .assert_successful()
        .assert_error_output_contains("create_account::run(..)")
        .assert_error_output_contains("Done.");
    let output = result.output();
    assert!(output.contains("created"), "{output}");
    assert!(output.contains("4.5"), "{output}");
    assert!(output.contains(r#"["vip","beta"]"#), "{output}");
}

/// A run without sensitive fields reruns without asking anything but the run and the
/// confirmation.
#[laravel::test(app = app)]
async fn a_rerun_without_sensitive_fields(app: Application) {
    app.command("cerebra:run")
        .expects_choice("What do you want to run?", target(Ping::NAME))
        .expects_password("Payload (JSON)", "null")
        .expects_confirmation("Execute?", true)
        .await
        .assert_successful();
    app.command("cerebra:run --rerun")
        .expects_choice("Select a previous run:", "0".to_owned())
        .expects_confirmation("Execute?", true)
        .await
        .assert_successful()
        .assert_error_output_missing("Sensitive fields")
        .assert_error_output_contains("Ping::run(..)");
}

/// An invalid payload is rejected with its redacted validation message.
#[laravel::test(app = app)]
async fn an_invalid_payload_is_rejected(app: Application) {
    app.command("cerebra:run")
        .expects_choice("What do you want to run?", target(Register::NAME))
        .expects_question("email", "not an email")
        .expects_password("password", SECRET)
        .expects_question("age", "42")
        .expects_confirmation("admin", false)
        .expects_confirmation("Fill optional fields?", false)
        .expects_confirmation("Execute?", true)
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("valid email address");
}

/// "cancels when user declines confirmation" and "does not save cancelled runs to history".
#[laravel::test(app = app)]
async fn declining_cancels(app: Application) {
    sign_up(
        app.command("cerebra:run")
            .expects_choice("What do you want to run?", target(Register::NAME)),
        SECRET,
    )
    .expects_confirmation("Execute?", false)
    .await
    .assert_successful()
    .assert_error_output_contains("Cancelled.");
    assert_eq!(history(), None);
}

/// "reruns with sensitive data re-prompts for sensitive values" and F9: the rerun asks for the
/// password again and masks it.
#[laravel::test(app = app)]
async fn a_rerun_asks_for_sensitive_fields_again(app: Application) {
    sign_up(
        app.command("cerebra:run")
            .expects_choice("What do you want to run?", target(Register::NAME)),
        SECRET,
    )
    .expects_confirmation("Execute?", true)
    .await
    .assert_successful();
    let result = app
        .command("cerebra:run --rerun")
        .expects_choice("Select a previous run:", "0".to_owned())
        .expects_password("password", ANOTHER)
        .expects_confirmation("Execute?", true)
        .await;
    result
        .assert_successful()
        .assert_error_output_contains("Sensitive fields (enter them again):")
        .assert_error_output_contains("Done.");
    assert!(result.output().contains("********"), "{}", result.output());
    assert!(!result.output().contains(ANOTHER));
    let history = history().unwrap();
    assert!(!history.contains(SECRET) && !history.contains(ANOTHER), "{history}");
    let entries: Vec<serde_json::Value> = serde_json::from_str(&history).unwrap();
    assert_eq!(entries.len(), 2, "the rerun is recorded too");
}

/// A history that can't be written doesn't undo the run: it is a warning.
#[laravel::test(app = app)]
async fn an_unwritable_history_is_a_warning(app: Application) {
    let storage = laravel::config().app.storage_path("cerebra");
    std::fs::create_dir_all(storage.parent().unwrap()).unwrap();
    std::fs::write(&storage, "a file where the directory goes").unwrap();
    app.command("cerebra:run")
        .expects_choice("What do you want to run?", target(Ping::NAME))
        .expects_password("Payload (JSON)", "null")
        .expects_confirmation("Execute?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("The run history couldn't be saved")
        .assert_error_output_contains("Done.");
}

/// "shows warning when --rerun with no history".
#[laravel::test(app = app)]
async fn a_rerun_without_history(app: Application) {
    app.command("cerebra:run --rerun")
        .await
        .assert_successful()
        .assert_error_output_contains("No previous runs found.");
}

/// A recorded target that is gone fails cleanly.
#[laravel::test(app = app)]
async fn a_rerun_of_a_removed_target(app: Application) {
    let path = laravel::config().app.storage_path("cerebra/history.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        r#"[{"target":"gone::Thing","kind":"action","mode":"now","payload":null,"timestamp":"2026-01-01 00:00:00"}]"#,
    )
    .unwrap();
    app.command("cerebra:run --rerun")
        .expects_choice("Select a previous run:", "0".to_owned())
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("`gone::Thing` isn't a registered action any more");
}

/// A payload without a schema, such as `()`, is asked for as JSON; a payload that doesn't
/// deserialize isn't offered.
#[laravel::test(app = app)]
async fn a_payload_without_fields_is_json(app: Application) {
    app.command("cerebra:run")
        .expects_choice("What do you want to run?", target(Ping::NAME))
        .expects_password("Payload (JSON)", "null")
        .expects_confirmation("Execute?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("Done.");
    let actions = cerebra::registry::actions();
    let opaque = actions.iter().find(|action| action.path == opaque::NAME).unwrap();
    assert!((opaque.runner)().is_none(), "Opaque doesn't deserialize");
    assert!((opaque.fields)().is_none());
    let register = cerebra::registry::procedures()
        .into_iter()
        .find(|procedure| procedure.path == Register::NAME)
        .unwrap();
    assert!((register.runner)().is_some_and(|runner| runner.dispatch().is_none()));
}

/// Without a terminal, the first prompt fails with `PromptError::NonInteractive`.
#[laravel::test(app = app)]
async fn without_a_terminal_it_fails_cleanly(app: Application) {
    app.command("cerebra:run --no-interaction")
        .await
        .assert_failed()
        .assert_error_output_contains("interactive");
    assert_eq!(history(), None);
}

/// Writes `entries` as the history.
fn recorded(entries: &serde_json::Value) {
    let path = laravel::config().app.storage_path("cerebra/history.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, entries.to_string()).unwrap();
}

/// Codex's blocker: a payload without a schema is entered without echo, the preview shows its
/// typed, redacted form, and a payload that would hold a secret isn't stored. Its rerun asks
/// for the whole payload again.
#[laravel::test(app = app)]
async fn a_secret_without_a_schema_stays_private(app: Application) {
    let input = format!(r#"{{"Login": {{"token": "{SECRET}"}}}}"#);
    let result = app
        .command("cerebra:run")
        .expects_choice("What do you want to run?", target(login::NAME))
        .expects_password("Payload (JSON)", input.clone())
        .expects_confirmation("Execute?", true)
        .await;
    result.assert_successful();
    let output = format!("{}{}", result.output(), result.error_output());
    assert!(output.contains("[redacted]"), "the typed preview: {output}");
    assert!(!output.contains(SECRET), "{output}");
    let history = history().unwrap();
    assert!(!history.contains(SECRET), "{history}");
    assert!(history.contains("\"withheld\": true"), "{history}");

    let rerun = app
        .command("cerebra:run --rerun")
        .expects_choice("Select a previous run:", "0".to_owned())
        .expects_password("Payload (JSON)", input)
        .expects_confirmation("Execute?", true)
        .await;
    rerun
        .assert_successful()
        .assert_error_output_contains("This run's payload wasn't stored: enter it again.");
    assert!(!format!("{}{}", rerun.output(), rerun.error_output()).contains(SECRET));
}

/// Codex's major: an error from sending is redacted with the decoded payload's secrets, a
/// serde default's included.
#[laravel::test(app = app)]
async fn a_failed_send_is_redacted_with_the_typed_payload(app: Application) {
    let result = app
        .command("cerebra:run")
        .expects_choice("What do you want to run?", target(submit::NAME))
        .expects_choice("How should it run?", "queued".to_owned())
        .expects_password("Payload (JSON)", "{}")
        .expects_confirmation("Execute?", true)
        .await;
    result
        .assert_exit_code(1)
        .assert_error_output_contains("credential backend failed for [redacted]");
    assert!(!format!("{}{}", result.output(), result.error_output()).contains(SECRET));
}

/// Codex's minor: a unit struct payload decodes from `null`.
#[laravel::test(app = app)]
async fn a_unit_struct_payload_runs(app: Application) {
    app.command("cerebra:run")
        .expects_choice("What do you want to run?", target(tick::NAME))
        .expects_password("Payload (JSON)", "null")
        .expects_confirmation("Execute?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("Done.");
}

/// Codex's major: a field the history marked sensitive stays sensitive in the rerun, though
/// the payload's type no longer says so.
#[laravel::test(app = app)]
async fn a_rerun_keeps_the_recorded_sensitive_fields(app: Application) {
    recorded(&serde_json::json!([{
        "target": now_public::NAME,
        "kind": "action",
        "mode": "now",
        "payload": {},
        "sensitive": ["token"],
        "timestamp": "2026-01-01 00:00:00"
    }]));
    let result = app
        .command("cerebra:run --rerun")
        .expects_choice("Select a previous run:", "0".to_owned())
        .expects_password("token", SECRET)
        .expects_confirmation("Execute?", true)
        .await;
    result.assert_successful();
    assert!(result.output().contains("********"), "{}", result.output());
    assert!(!format!("{}{}", result.output(), result.error_output()).contains(SECRET));
    let history = history().unwrap();
    assert!(!history.contains(SECRET), "{history}");
    assert!(history.contains("\"token\""), "still marked sensitive: {history}");
}

/// Codex's major: a run recorded with a mode its target can't run in any more is refused before
/// anything is asked.
#[laravel::test(app = app)]
async fn a_rerun_in_a_mode_the_target_lost_is_refused(app: Application) {
    recorded(&serde_json::json!([{
        "target": Register::NAME,
        "kind": "procedure",
        "mode": "queued",
        "payload": {},
        "timestamp": "2026-01-01 00:00:00"
    }]));
    app.command("cerebra:run --rerun")
        .expects_choice("Select a previous run:", "0".to_owned())
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("was recorded with `dispatch`, which it can't do any more");
}

/// An input that doesn't decode is reported, redacted, before the preview.
#[laravel::test(app = app)]
async fn an_input_that_does_not_decode_is_refused_before_the_preview(app: Application) {
    let result = app
        .command("cerebra:run")
        .expects_choice("What do you want to run?", target(login::NAME))
        .expects_password("Payload (JSON)", format!(r#"{{"Logout": "{SECRET}"}}"#))
        .await;
    result
        .assert_exit_code(1)
        .assert_error_output_contains("the input isn't a");
    assert!(!result.error_output().contains(SECRET));
    assert_eq!(history(), None);
}

/// Codex's Phase 7 blocker: a secret that JSON escapes (a `"` in it) is still kept out of the
/// history, which is checked on the decoded value, not on its escaped text.
#[laravel::test(app = app)]
async fn history_keeps_no_secret_that_json_escapes(app: Application) {
    let token = r#"synthetic"secret"#;
    let payload = serde_json::json!({ "Login": { "token": token } }).to_string();
    let result = app
        .command("cerebra:run")
        .expects_choice("What do you want to run?", target(login::NAME))
        .expects_password("Payload (JSON)", payload)
        .expects_confirmation("Execute?", true)
        .await;
    result.assert_successful();
    assert!(!result.output().contains(token), "{}", result.output());
    let history = history().unwrap();
    assert!(!history.contains("synthetic"), "{history}");
}

// ------------------------------------------------------------------ model search (ADR 0009 D3)

/// The fixture migrations' `users` table.
#[laravel::model::model]
pub struct User {
    pub id: i64,
    pub email: String,
}

/// A payload holding models' keys, picked by searching their table: Brain's `promptModel`.
#[derive(Debug, Clone, Serialize, serde::Deserialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct Assign {
    #[payload(model = User)]
    pub user_id: i64,
    #[payload(model = User)]
    pub reviewer_id: Option<i64>,
}

/// Records the `user_id` it received in the test's own database, so parallel tests can't mix
/// them up.
///
/// # Panics
///
/// When the optional reviewer was sent.
#[cerebra::action]
pub async fn assign(payload: &mut Assign) -> laravel::Result<()> {
    assert_eq!(payload.reviewer_id, None);
    let email = format!("assigned:{}", payload.user_id);
    laravel::db::query!("INSERT INTO users (email) VALUES ({email})")
        .insert()
        .await?;
    Ok(())
}

/// The `user_id` `assign` received.
async fn assigned() -> laravel::Result<i64> {
    let rows = laravel::db::query!("SELECT email FROM users WHERE email LIKE 'assigned:%'")
        .select()
        .await?;
    let email = rows[0].try_get::<String>("email")?;
    Ok(email.trim_start_matches("assigned:").parse().expect("an id"))
}

/// The test application with the `users` table, its history in a temporary directory.
fn with_users() -> Application {
    let directory = TempDirectory::new("run-models");
    let base = directory.path().to_path_buf();
    common::configure()
        .for_testing(base)
        .with_services(move |app| {
            app.instance(directory);
        })
        .create()
}

/// Brain's model picker: a search that finds nothing, a search with two rows, "search again",
/// then the row; the payload gets its key. An optional model field left empty isn't sent.
#[laravel::test(app = with_users)]
async fn a_model_field_is_picked_by_searching(app: Application) -> laravel::Result<()> {
    for email in ["taylor@example.com", "jane@example.com"] {
        laravel::db::query!("INSERT INTO users (email) VALUES ({email})")
            .insert()
            .await?;
    }
    let jane = laravel::db::query!("SELECT id FROM users WHERE email = 'jane@example.com'")
        .select()
        .await?[0]
        .try_get::<i64>("id")?;
    app.command("cerebra:run")
        .expects_choice("What do you want to run?", target(assign::NAME))
        .expects_question("user_id (User): search", "nobody")
        .expects_question("user_id (User): search", "example")
        .expects_choice("user_id (User)", "again".to_owned())
        .expects_question("user_id (User): search", "jane")
        .expects_choice("user_id (User)", "0".to_owned())
        .expects_confirmation("Fill optional fields?", true)
        .expects_question("reviewer_id (User): search", "")
        .expects_confirmation("Execute?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("Nothing matches; search again.");
    assert_eq!(assigned().await?, jane);
    Ok(())
}

/// The registry describes the model a field holds.
#[laravel::test]
fn the_schema_names_the_model() {
    let fields = <Assign as cerebra::Payload>::__fields().expect("a schema");
    assert_eq!(fields[0].model.map(|model| model.name), Some("User"));
    assert_eq!(fields[0].model, fields[1].model, "the same model");
    assert!(format!("{:?}", fields[0].model).contains("User"));
}

/// A payload whose schema, written by hand, marks a sensitive field with a model: the review's
/// case that the derive now refuses (`tests/ui/payload_sensitive_model.rs`).
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct SignIn {
    pub credential: SensitiveString,
}

impl cerebra::Payload for SignIn {
    fn __fields() -> Option<&'static [cerebra::registry::FieldInfo]> {
        const FIELDS: &[cerebra::registry::FieldInfo] = &[cerebra::registry::FieldInfo {
            name: "credential",
            ty: "SensitiveString",
            sensitive: true,
            optional: false,
            model: Some(cerebra::registry::ModelInfo {
                name: "User",
                search: never_searched,
            }),
        }];
        Some(FIELDS)
    }
}

fn never_searched(_term: String) -> cerebra::BoxFuture<'static, laravel::Result<Vec<cerebra::registry::Found>>> {
    unreachable!("a sensitive field is never searched")
}

#[cerebra::action]
pub async fn sign_in(_payload: &mut SignIn) {}

/// Review blocker: a sensitive model field is entered without echo, never searched.
#[laravel::test(app = app)]
async fn a_sensitive_model_field_is_entered_without_echo(app: Application) {
    app.command("cerebra:run")
        .expects_choice("What do you want to run?", target(sign_in::NAME))
        .expects_password("credential", SECRET)
        .expects_confirmation("Execute?", false)
        .await
        .assert_successful()
        .assert_output_missing(SECRET);
}

/// Review minor: the search shows at most ten rows, labelled with the display column and the
/// key, and matches regardless of case on every driver, as Laravel Rust's `like` does (`ILIKE`
/// on PostgreSQL); the menu offers exactly those rows.
#[laravel::test(app = with_users)]
async fn the_search_shows_ten_labelled_rows(app: Application) -> laravel::Result<()> {
    for number in 1..=12 {
        let email = format!("user{number:02}@example.com");
        laravel::db::query!("INSERT INTO users (email) VALUES ({email})")
            .insert()
            .await?;
    }
    let model = <Assign as cerebra::Payload>::__fields().expect("a schema")[0]
        .model
        .expect("a model");
    let found = (model.search)("EXAMPLE".to_owned()).await?;
    assert_eq!(found.len(), 10, "Brain's limit");
    assert_eq!(found[0].label, "user01@example.com (#1)");
    assert_eq!(found[9].label, "user10@example.com (#10)");
    assert_eq!(found[9].key, serde_json::json!(10));
    assert_eq!((model.search)("nobody".to_owned()).await?, []);

    app.command("cerebra:run")
        .expects_choice("What do you want to run?", target(assign::NAME))
        .expects_question("user_id (User): search", "USER07")
        .expects_choice("user_id (User)", "0".to_owned())
        .expects_confirmation("Fill optional fields?", false)
        .expects_confirmation("Execute?", true)
        .await
        .assert_successful();
    assert_eq!(assigned().await?, 7);
    Ok(())
}
