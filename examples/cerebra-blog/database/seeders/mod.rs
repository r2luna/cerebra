use laravel::db::seeder;

use crate::config::admin::Admin;
use crate::models::User;
use crate::publishing::procedures::create_post::{CreatePost, CreatePostPayload};
use crate::publishing::procedures::publish_post::{PublishPost, PublishPostPayload};

/// The admin from `ADMIN_EMAIL` and `ADMIN_PASSWORD`, if they are set, and three sample posts,
/// written through the `publishing` procedures: two published, one draft.
#[seeder(default)]
pub async fn database() -> laravel::Result<()> {
    let admin = laravel::config().section::<Admin>().clone();
    if let (Some(email), Some(password)) = (&admin.email, &admin.password) {
        User::ensure_admin(email, password).await?;
    }
    for (title, body, publish) in SAMPLES {
        let created = CreatePost::run(CreatePostPayload {
            title: (*title).to_owned(),
            body: (*body).to_owned(),
            ..CreatePostPayload::default()
        })
        .await?;
        if *publish {
            PublishPost::run(PublishPostPayload {
                post_id: created.post_id,
                ..PublishPostPayload::default()
            })
            .await?;
        }
    }
    Ok(())
}

const SAMPLES: &[(&str, &str, bool)] = &[
    (
        "Hello, Cerebra",
        "This blog is a **Cerebra** demo. Its code is split into three *domains*:\n\n\
         - `blog`: the queries behind these pages\n\
         - `publishing`: the procedures behind the admin's buttons\n\
         - `identity`: the admin's login\n\n\
         Log in at [/admin](/admin) and open **Architecture** to see them.",
        true,
    ),
    (
        "Writing posts in Markdown",
        "Posts are written in Markdown.\n\n## What works\n\n\
         1. Headings, paragraphs and lists\n2. **Bold**, *italic* and `code`\n3. Links and quotes\n\n\
         > Raw HTML is shown as text, never run.\n\n```\nfn main() {}\n```",
        true,
    ),
    (
        "A draft nobody sees",
        "Drafts stay in the admin until they are published.",
        false,
    ),
];
