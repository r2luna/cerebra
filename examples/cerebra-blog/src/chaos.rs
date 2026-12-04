//! The admin's "Simulate failure" switch: after the next `after` deliveries succeed, the
//! `remaining` ones after them fail.
//!
//! It is a file on the `local` disk, not a table, on purpose. A delivery that fails rolls back
//! the step it runs in (each action of a procedure has its own transaction), and a counter in
//! that transaction would roll back with it: the same delivery would fail on every try. A
//! failure the switch has injected stays used, like a real outage that passed.

use laravel::storage;
use serde::{Deserialize, Serialize};

const PATH: &str = "chaos.json";

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chaos {
    /// How many deliveries still succeed before the failures start.
    #[serde(default)]
    pub after: u32,
    /// How many deliveries fail.
    pub remaining: u32,
}

impl Chaos {
    /// The switch as it is now: none armed when the file doesn't exist.
    ///
    /// # Errors
    ///
    /// The disk's error, or a file that isn't the switch.
    pub async fn load() -> laravel::Result<Self> {
        if !storage::exists(PATH).await? {
            return Ok(Self::default());
        }
        storage::json(PATH).await
    }

    /// Arm `remaining` deliveries to fail once `after` more have succeeded; `remaining: 0`
    /// disarms.
    ///
    /// # Errors
    ///
    /// The disk's error.
    pub async fn arm(self) -> laravel::Result<()> {
        storage::put(PATH, serde_json::to_vec(&self)?).await?;
        Ok(())
    }

    /// Whether the delivery about to happen must fail, using up one armed failure if so.
    ///
    /// # Errors
    ///
    /// The disk's error.
    pub async fn take() -> laravel::Result<bool> {
        let chaos = Self::load().await?;
        if chaos.remaining == 0 {
            return Ok(false);
        }
        if chaos.after > 0 {
            Self {
                after: chaos.after - 1,
                ..chaos
            }
            .arm()
            .await?;
            return Ok(false);
        }
        Self {
            remaining: chaos.remaining - 1,
            ..chaos
        }
        .arm()
        .await?;
        Ok(true)
    }
}
