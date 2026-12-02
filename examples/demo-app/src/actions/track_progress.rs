//! Tracks progress, for any payload that implements [`Tracked`].

/// What `track_progress` needs of a payload: a progress note it can write. Each payload gets
/// it from its own field with `#[payload(get_mut = Tracked)]`.
pub trait Tracked {
    /// The payload's progress note.
    fn progress_mut(&mut self) -> &mut Option<String>;
}

/// One action for two procedures with different payloads (ADR 0010 D4): it is written against
/// the trait, and `payloads = [..]` lists the payload types it is expanded for.
#[cerebra::action(payloads = [
    crate::procedures::register_user::RegisterUserPayload,
    crate::procedures::onboard_user::OnboardUserPayload,
])]
#[allow(
    clippy::unused_async,
    reason = "an action is an `async fn`, whether it awaits or not"
)]
pub async fn track_progress(payload: &mut impl Tracked) {
    *payload.progress_mut() = Some("tracked".to_owned());
}
