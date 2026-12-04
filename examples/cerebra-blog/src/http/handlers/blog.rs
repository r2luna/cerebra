//! The public pages: they read only through the `blog` domain's queries, which never return a
//! draft or a scheduled post.

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::blog::queries::find_published_by_slug::find_published_by_slug;
use crate::blog::queries::published_posts::published_posts;
use crate::blog::queries::recent_posts::recent_posts;
use crate::models::Post;

/// A post in a list: its title, link and date, and the start of its text.
#[derive(Serialize)]
pub struct Summary {
    pub title: String,
    pub slug: String,
    pub excerpt: String,
    pub published_at: Option<Timestamp>,
}

impl From<Post> for Summary {
    fn from(post: Post) -> Self {
        Self {
            excerpt: excerpt(&post.body),
            title: post.title,
            slug: post.slug,
            published_at: post.published_at,
        }
    }
}

/// A post's page.
#[derive(Serialize)]
pub struct Article {
    pub title: String,
    pub body: String,
    pub published_at: Option<Timestamp>,
}

pub async fn index() -> laravel::Result<Page> {
    let posts: Vec<Summary> = published_posts().await?.into_iter().map(Summary::from).collect();
    Ok(inertia::render("blog/Index", props! { posts }))
}

pub async fn show(Params(slug): Params<String>) -> laravel::Result<Page> {
    let post = find_published_by_slug(&slug).await?.or_abort(404)?;
    let recent: Vec<Summary> = recent_posts(6)
        .await?
        .into_iter()
        .filter(|other| other.id != post.id)
        .take(5)
        .map(Summary::from)
        .collect();
    let post = Article {
        title: post.title,
        body: post.body,
        published_at: post.published_at,
    };
    Ok(inertia::render("blog/Show", props! { post, recent }))
}

/// The first paragraph of a Markdown body as plain text, at most 180 characters.
#[must_use]
pub fn excerpt(body: &str) -> String {
    let paragraph = body
        .split("\n\n")
        .map(str::trim)
        .find(|block| !block.is_empty() && !block.starts_with("```") && !block.starts_with('#'))
        .unwrap_or_default();
    let mut text = String::new();
    // After a `]`, a `(` opens a link's address, which is left out until its `)`.
    let (mut closed, mut in_address) = (false, false);
    for character in paragraph.chars() {
        match character {
            ')' if in_address => in_address = false,
            _ if in_address => {}
            '(' if closed => in_address = true,
            '*' | '_' | '`' | '#' | '>' | '[' | ']' => {}
            '\n' => text.push(' '),
            other => text.push(other),
        }
        closed = character == ']';
    }
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= 180 {
        return text;
    }
    let cut: String = text.chars().take(180).collect();
    let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head);
    format!("{cut}…")
}

#[cfg(test)]
mod tests {
    use super::excerpt;

    #[test]
    fn excerpts_are_plain_text() {
        assert_eq!(
            excerpt("# Title\n\nSome **bold** and a [link](https://x.y).\n\nMore."),
            "Some bold and a link."
        );
        assert_eq!(excerpt("```\ncode\n```\n\n> quoted `text`"), "quoted text");
        let long = "word ".repeat(100);
        let short = excerpt(&long);
        assert!(short.ends_with('…') && short.chars().count() <= 181, "{short}");
        assert_eq!(excerpt(""), "");
    }
}
