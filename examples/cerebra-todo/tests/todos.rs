use app::chaos::Chaos;
use app::models::todo;
use app::procedures::complete::{CompletePayload, CompleteTodo, mark_complete, prepare_completion};
use app::procedures::create::{CreatePayload, CreateTodo, check_duplicate, notify};
use app::procedures::delete::{DeletePayload, DeleteTodo, remove_todo};
use app::procedures::protection::{ProtectTodo, ProtectionPayload};
use app::runs;
use laravel::db;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use laravel::workflow::{self, Status};

const SECRET: &str = "demo secret that should stay out of storage";

fn new_todo(allow_duplicate: bool) -> CreatePayload {
    CreatePayload {
        title: "Pick   up milk".into(),
        secret_note: Some(SECRET.into()),
        allow_duplicate,
        todo_id: None,
    }
}

#[laravel::test]
async fn the_dashboard_supports_partial_reloads(app: Application) {
    // An Inertia visit without an asset version gets `409` once the frontend is built (the
    // version is a hash of Vite's manifest): then it's a full page load, as in a browser.
    let visit = app.get("/").header("X-Inertia", "true").await;
    let response = if visit.status().as_u16() == 409 {
        app.get("/").await
    } else {
        visit
    };
    let page = response.assert_ok().assert_inertia();
    page.component("Todos").has_count("todos", 0).has_count("events", 0);
    page.reload_only(&["events", "workers"])
        .await
        .has_count("events", 0)
        .has_count("workers.pending", 0)
        .missing("plans");
}

#[laravel::test(app = database_queue)]
async fn creation_normalizes_checks_duplicates_and_records_a_redacted_nested_run(
    app: Application,
) -> laravel::Result<()> {
    migrate(&app).await;
    let queue = laravel::queue::fake();
    let created = CreateTodo::run(new_todo(false)).await?;
    assert_eq!(created.title, "Pick up milk");
    assert!(created.todo_id.is_some());

    let error = CreateTodo::run(new_todo(false)).await.unwrap_err();
    assert_eq!(error.status().as_u16(), 409);
    CreateTodo::run(new_todo(true)).await?;
    assert_eq!(todo::list().await?.len(), 2);
    queue.assert_pushed_times::<notify::Job>(2);

    let events = runs::recent().await?;
    let skipped = events.iter().find(|event| event.state == "skipped").unwrap();
    assert_eq!(skipped.action.as_deref(), Some(check_duplicate::NAME));
    assert_eq!(skipped.procedure, "todos.prepare");
    assert!(skipped.parent_run_id.is_some());
    assert_eq!(skipped.payload.as_ref().unwrap()["secret_note"], "[redacted]");
    assert!(events.iter().any(|event| event.state == "queued"));
    assert!(events.iter().any(|event| event.state == "failed"));
    assert!(!serde_json::to_string(&events)?.contains(SECRET));
    Ok(())
}

#[laravel::test(app = database_queue)]
async fn protecting_a_todo_cancels_delete_and_unprotecting_allows_it(app: Application) -> laravel::Result<()> {
    migrate(&app).await;
    let _queue = laravel::queue::fake();
    let id = CreateTodo::run(new_todo(false)).await?.todo_id.unwrap();
    let delete = DeletePayload {
        todo_id: id,
        protected: None,
    };
    ProtectTodo::run(ProtectionPayload {
        todo_id: id,
        protected: true,
    })
    .await?;
    let cancelled = DeleteTodo::run(delete.clone()).await?;
    assert_eq!(cancelled.protected, Some(true));
    assert_eq!(todo::list().await?.len(), 1);
    assert!(
        runs::recent()
            .await?
            .iter()
            .any(|event| { event.action.as_deref() == Some(remove_todo::NAME) && event.state == "cancelled" })
    );

    ProtectTodo::run(ProtectionPayload {
        todo_id: id,
        protected: false,
    })
    .await?;
    DeleteTodo::run(delete).await?;
    assert!(todo::list().await?.is_empty());
    Ok(())
}

fn database_queue() -> Application {
    let dir = tempfile::tempdir().expect("test database directory");
    let url = |name| format!("sqlite://{}?mode=rwc", dir.path().join(name).display());
    app::testing::configure()
        .with_envs([
            ("QUEUE_CONNECTION", "database".to_owned()),
            ("DATABASE_URL", url("main.sqlite")),
            ("EVENTS_DATABASE_URL", url("events.sqlite")),
        ])
        .with_services(move |services| {
            services.instance(dir);
        })
        .create()
}

async fn migrate(app: &Application) {
    app.command("migrate").await.assert_successful();
}

#[laravel::test(app = database_queue)]
async fn the_worker_retries_notifications_and_records_redacted_terminal_failures(
    app: Application,
) -> laravel::Result<()> {
    migrate(&app).await;
    let mut chaos = Chaos::load().await?;
    chaos.notify_failures = 3;
    chaos.save().await?;
    CreateTodo::run(new_todo(false)).await?;

    for attempt in 1..=3 {
        work_next(&app).await?;
        let errors = runs::recent()
            .await?
            .into_iter()
            .filter(|event| event.action.as_deref() == Some(notify::NAME) && event.state == "failed")
            .collect::<Vec<_>>();
        assert_eq!(errors.len(), attempt);
        assert_eq!(
            errors.last().unwrap().message,
            Some(format!("Notification attempt {attempt} failed. Demo note: [redacted]"))
        );
    }

    let workers = serde_json::to_value(runs::workers().await?)?;
    assert_eq!(workers["pending"], json!([]));
    assert_eq!(workers["failed"].as_array().unwrap().len(), 1);
    let (stored_payload, stored_error) = db::query!("SELECT payload, error FROM failed_jobs")
        .select_one_as::<(String, String)>()
        .await?
        .unwrap();
    assert!(!stored_payload.contains(SECRET));
    assert!(!stored_error.contains(SECRET));
    assert!(stored_error.contains("[redacted]"));
    assert!(!todo::list().await?[0].notified);
    Ok(())
}

#[laravel::test(app = database_queue)]
async fn durable_completion_sleeps_then_retry_acknowledges_committed_work(app: Application) -> laravel::Result<()> {
    migrate(&app).await;
    app.freeze_time();
    let todo_id = CreateTodo::run(new_todo(false)).await?.todo_id.unwrap();
    work_next(&app).await?;
    let mut chaos = Chaos::load().await?;
    chaos.fail_after_commit = true;
    chaos.save().await?;

    let id = CompleteTodo::start(CompletePayload { todo_id, title: None }).await?;
    work_next(&app).await?;
    let sleeping = workflow::find(id).await?.unwrap();
    assert_eq!(sleeping.status(), Status::Waiting);
    assert!(sleeping.wake_at().is_some());
    assert!(!todo::list().await?[0].completed);

    app.travel(7.seconds());
    work_next(&app).await?;
    assert_eq!(workflow::find(id).await?.unwrap().status(), Status::Failed);
    assert!(todo::list().await?[0].completed);
    let events = runs::recent().await?;
    assert!(events.iter().any(|event| event.committed == Some(true)));

    app.command_args(["workflow:retry", &id.to_string()])
        .await
        .assert_successful();
    work_next(&app).await?;
    assert_eq!(workflow::find(id).await?.unwrap().status(), Status::Completed);
    let events = runs::recent().await?;
    for name in [prepare_completion::NAME, mark_complete::NAME] {
        assert_eq!(
            events
                .iter()
                .filter(|event| event.action.as_deref() == Some(name) && event.state == "running")
                .count(),
            1
        );
    }
    Ok(())
}

async fn work_next(app: &Application) -> laravel::Result<()> {
    let available = Timestamp::UNIX_EPOCH;
    db::query!("UPDATE jobs SET available_at = {available}")
        .update()
        .await?;
    app.command("queue:work --max-jobs=1 --stop-when-empty")
        .await
        .assert_successful();
    Ok(())
}
