//! A fresh SQLite database file per test application, which the application owns: the file is
//! deleted when the application is dropped, so test runs leave nothing in the temp directory.
//!
//! Kept out of `common/mod.rs`, whose `migrations!` may only be expanded once per test crate:
//! test files with migrations of their own include this module by path.

#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use laravel::foundation::ApplicationBuilder;

/// A SQLite file named after the test process and a counter, never the clock: tests run on
/// parallel threads and could read the same timestamp. Dropping it deletes the file and any
/// journal SQLite left next to it.
#[derive(Debug)]
pub struct TempDatabase {
    path: PathBuf,
}

impl TempDatabase {
    pub fn new(prefix: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "cerebra-{prefix}-{}-{}.sqlite",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        // A leftover file from an earlier process with the same pid wouldn't start empty.
        remove(&path);
        Self { path }
    }

    pub fn url(&self) -> String {
        format!("sqlite://{}?mode=rwc", self.path.display())
    }

    pub fn path(&self) -> &std::path::Path {
        &self.path
    }
}

impl Drop for TempDatabase {
    fn drop(&mut self) {
        remove(&self.path);
    }
}

fn remove(path: &std::path::Path) {
    let _ = std::fs::remove_file(path);
    for suffix in ["-journal", "-wal", "-shm"] {
        let mut sibling = path.as_os_str().to_owned();
        sibling.push(suffix);
        let _ = std::fs::remove_file(sibling);
    }
}

/// `builder` on a fresh SQLite file that the application owns, as a service instance: the file
/// is deleted when the application is dropped, at the end of the test.
pub fn on_a_file(builder: ApplicationBuilder, prefix: &str) -> ApplicationBuilder {
    owning(builder, TempDatabase::new(prefix))
}

/// `builder` on `database`, which the application then owns.
pub fn owning(builder: ApplicationBuilder, database: TempDatabase) -> ApplicationBuilder {
    builder
        .with_envs([("DB_CONNECTION", "sqlite".to_owned()), ("DATABASE_URL", database.url())])
        .with_services(move |app| {
            app.instance(database);
        })
}
