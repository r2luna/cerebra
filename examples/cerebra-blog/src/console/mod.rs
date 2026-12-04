mod admin;
mod inspire;

use laravel::schedule::{self, Schedule};

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.command("inspire").hourly();
    // Requeue an `AnnounceNewPost` run whose wake-up job was lost (a worker crash, a cleared
    // queue), and keep the workflow tables small (`laravel schedule:work` in development).
    schedule.command("workflow:recover").every_five_minutes();
    schedule.command("workflow:prune").daily();
}
