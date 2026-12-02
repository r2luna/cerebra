use laravel::{abort_with, db};
use serde::Serialize;

#[derive(Clone, Copy)]
pub enum Action {
    NormalizeTitle,
    CheckDuplicate,
    InsertTodo,
    Notify,
    PrepareCompletion,
    MarkComplete,
    CheckProtection,
    RemoveTodo,
    SetProtection,
}

impl Action {
    pub const ALL: [Self; 9] = [
        Self::NormalizeTitle,
        Self::CheckDuplicate,
        Self::InsertTodo,
        Self::Notify,
        Self::PrepareCompletion,
        Self::MarkComplete,
        Self::CheckProtection,
        Self::RemoveTodo,
        Self::SetProtection,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            Self::NormalizeTitle => "normalize_title",
            Self::CheckDuplicate => "check_duplicate",
            Self::InsertTodo => "insert_todo",
            Self::Notify => "notify",
            Self::PrepareCompletion => "prepare_completion",
            Self::MarkComplete => "mark_complete",
            Self::CheckProtection => "check_protection",
            Self::RemoveTodo => "remove_todo",
            Self::SetProtection => "set_protection",
        }
    }
}

#[laravel::input]
#[validate(anyone)]
#[derive(Debug, db::FromRow, Serialize)]
pub struct Chaos {
    pub fail_action: Option<String>,
    pub slow_action: Option<String>,
    #[validate(min_value(1), max_value(15))]
    pub slow_seconds: u32,
    #[validate(max_value(3))]
    pub notify_failures: u32,
    pub fail_after_commit: bool,
}

impl Chaos {
    pub async fn load() -> laravel::Result<Self> {
        let outside = db::default_connection()?.outside_transaction();
        db::query!(
            outside,
            "SELECT fail_action, slow_action, slow_seconds, notify_failures, fail_after_commit
             FROM chaos WHERE id = 1"
        )
        .select_one_as()
        .await?
        .ok_or_else(|| abort_with(500, "Chaos settings are missing."))
    }

    pub async fn save(self) -> laravel::Result<()> {
        let Self {
            fail_action,
            slow_action,
            slow_seconds,
            notify_failures,
            fail_after_commit,
        } = self;
        for action in [&fail_action, &slow_action].into_iter().flatten() {
            if !Action::ALL.iter().any(|candidate| candidate.key() == action) {
                return Err(abort_with(422, "Unknown action."));
            }
        }

        db::query!(
            "UPDATE chaos SET fail_action = {fail_action}, slow_action = {slow_action},
             slow_seconds = {slow_seconds}, notify_failures = {notify_failures},
             fail_after_commit = {fail_after_commit} WHERE id = 1"
        )
        .update()
        .await?;
        Ok(())
    }

    pub async fn before(action: Action) -> laravel::Result<Self> {
        let settings = Self::load().await?;
        if settings.slow_action.as_deref() == Some(action.key()) {
            tokio::time::sleep(std::time::Duration::from_secs(u64::from(settings.slow_seconds))).await;
        }
        if settings.fail_action.as_deref() == Some(action.key()) {
            return Err(abort_with(503, format!("Chaos forced {} to fail.", action.key())));
        }
        Ok(settings)
    }
}
