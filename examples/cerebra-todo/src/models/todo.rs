use laravel::db;
use serde::Serialize;

#[derive(Debug, db::FromRow, Serialize)]
pub struct Todo {
    pub id: i64,
    pub title: String,
    pub completed: bool,
    pub protected: bool,
    pub notified: bool,
}

#[cerebra::query]
pub async fn list() -> laravel::Result<Vec<Todo>> {
    db::query!("SELECT id, title, completed, protected, notified FROM todos ORDER BY id DESC")
        .select_as()
        .await
}
