//! Onboarding a user: a durable procedure, which resumes from its last recorded step after a
//! restart.

use cerebra::prelude::*;
use serde::{Deserialize, Serialize};

use crate::actions::record_onboarding;
use crate::actions::track_progress::{self, Tracked};

#[derive(Debug, Clone, Serialize, Deserialize, laravel::validation::Validate, cerebra::Payload)]
pub struct OnboardUserPayload {
    pub user_id: i64,
    #[serde(default)]
    pub onboarded: bool,
    /// Written by the shared `track_progress` action.
    #[serde(default)]
    #[payload(get_mut = Tracked)]
    pub progress: Option<String>,
}

/// Records the onboarding as a step of a Laravel durable workflow.
#[cerebra::procedure(durable, name = "demo.onboard_user")]
pub struct OnboardUser;

impl Procedure for OnboardUser {
    type Payload = OnboardUserPayload;

    fn steps() -> Steps<OnboardUserPayload> {
        steps![record_onboarding::record_onboarding, track_progress::track_progress]
    }
}
