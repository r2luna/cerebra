//! Onboarding a user: a durable workflow, which resumes from its last recorded step after a
//! restart.

use cerebra::prelude::*;
use serde::{Deserialize, Serialize};

use crate::actions::record_onboarding;

#[derive(Debug, Clone, Serialize, Deserialize, laravel::validation::Validate, cerebra::Payload)]
pub struct OnboardUserPayload {
    pub user_id: i64,
    #[serde(default)]
    pub onboarded: bool,
}

/// Records the onboarding as a step of a Laravel durable workflow.
#[cerebra::workflow(durable, name = "demo.onboard_user")]
pub struct OnboardUser;

impl Workflow for OnboardUser {
    type Payload = OnboardUserPayload;

    fn steps() -> Steps<OnboardUserPayload> {
        steps![record_onboarding::record_onboarding]
    }
}
