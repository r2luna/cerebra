//! The `claim_post` action.

use cerebra::prelude::*;
use laravel::model::update;
use laravel::url;

use crate::audience::procedures::announce_new_post::AnnounceNewPostPayload;
use crate::http::handlers::blog;
use crate::models::{Announcement, Post};

pub const NOT_LIVE: &str = "skipped: the post isn't published (unpublished, or scheduled later)";
pub const ALREADY_ANNOUNCED: &str = "skipped: the post was announced already";

/// Claims the post for this run, which makes it the one announcement the post gets, and loads
/// what the email shows. Cancels the run when the post isn't live (it was unpublished, or
/// rescheduled later, after this run was started), or another run claimed it first.
///
/// # Errors
///
/// The database's error, or the unique `claimed_post_id` refusing a claim made at the same time.
#[cerebra::action]
pub async fn claim_post(payload: &mut AnnounceNewPostPayload) -> laravel::Result<Flow> {
    let mut announcement = Announcement::find_or_fail(payload.announcement_id).await?;
    let post = Post::find(payload.post_id).await?.filter(Post::is_published);
    let Some(post) = post else {
        return skip(&mut announcement, NOT_LIVE).await;
    };
    let claimed = Announcement::query()
        .filter(Announcement::claimed_post_id.eq(post.id))
        .first()
        .await?;
    if claimed.is_some() {
        return skip(&mut announcement, ALREADY_ANNOUNCED).await;
    }
    update!(announcement {
        claimed_post_id: Some(post.id)
    })
    .await?;
    payload.url = url::route(blog::show, post.slug.as_str())?;
    payload.excerpt = blog::excerpt(&post.body);
    payload.title = post.title;
    Ok(Flow::Continue)
}

async fn skip(announcement: &mut Announcement, outcome: &str) -> laravel::Result<Flow> {
    update!(announcement {
        outcome: Some(outcome),
        finished_at: Some(laravel::now().timestamp()),
    })
    .await?;
    Ok(Flow::Cancel)
}
