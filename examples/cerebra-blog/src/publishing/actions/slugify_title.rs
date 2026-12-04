//! The `slugify_title` action.

use crate::models::Post;
use crate::publishing::Sluggable;
use crate::publishing::procedures::create_post::CreatePostPayload;
use crate::publishing::procedures::update_post::UpdatePostPayload;

/// Gives the post a slug from its title, unique among all posts: `hello-world`, then
/// `hello-world-2`, `hello-world-3`. A post whose slug already comes from this title keeps it,
/// so editing only the body never changes a published URL.
///
/// # Errors
///
/// The database's error.
#[cerebra::action(payloads = [CreatePostPayload, UpdatePostPayload])]
pub async fn slugify_title(payload: &mut impl Sluggable) -> laravel::Result<()> {
    let base = slugify(payload.title());
    let own = *payload.post_id();
    if payload
        .slug_mut()
        .as_deref()
        .is_some_and(|slug| derives_from(slug, &base))
    {
        return Ok(());
    }
    let mut candidate = base.clone();
    let mut number = 2;
    while taken(&candidate, own).await? {
        candidate = format!("{base}-{number}");
        number += 1;
    }
    *payload.slug_mut() = Some(candidate);
    Ok(())
}

/// Whether `slug` is `base` or `base-<number>`.
fn derives_from(slug: &str, base: &str) -> bool {
    slug == base
        || slug
            .strip_prefix(base)
            .and_then(|rest| rest.strip_prefix('-'))
            .is_some_and(|number| !number.is_empty() && number.chars().all(|character| character.is_ascii_digit()))
}

/// Whether another post than `own` has `slug`.
async fn taken(slug: &str, own: Option<i64>) -> laravel::Result<bool> {
    let query = Post::query().filter(Post::slug.eq(slug));
    let query = match own {
        Some(id) => query.filter(Post::id.ne(id)),
        None => query,
    };
    Ok(query.first().await?.is_some())
}

/// `Hello, World!` as `hello-world`: ASCII letters and digits, words joined by `-`. A title with
/// none of them is `post`.
#[must_use]
pub fn slugify(title: &str) -> String {
    let words: Vec<String> = title
        .split(|character: char| !character.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    if words.is_empty() {
        "post".to_owned()
    } else {
        words.join("-")
    }
}

#[cfg(test)]
mod tests {
    use super::{derives_from, slugify};

    #[test]
    fn titles_become_slugs() {
        assert_eq!(slugify("Hello, World!"), "hello-world");
        assert_eq!(slugify("  Rust & Laravel: 2026  "), "rust-laravel-2026");
        assert_eq!(slugify("Ça va ?"), "a-va");
        assert_eq!(slugify("!!!"), "post");
        assert!(derives_from("hello-world", "hello-world"));
        assert!(derives_from("hello-world-12", "hello-world"));
        assert!(!derives_from("hello-world-x", "hello-world"));
        assert!(!derives_from("hello-world-", "hello-world"));
        assert!(!derives_from("other", "hello-world"));
    }
}
