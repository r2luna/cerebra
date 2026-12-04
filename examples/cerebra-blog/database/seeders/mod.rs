use laravel::db::seeder;
use laravel::model::create;
use laravel::time::Timestamp;

use crate::config::admin::Admin;
use crate::models::{Subscriber, User, subscriber};
use crate::publishing::procedures::create_post::{CreatePost, CreatePostPayload};
use crate::publishing::procedures::publish_post::{PublishPost, PublishPostPayload};

/// The admin from `ADMIN_EMAIL` and `ADMIN_PASSWORD`, if they are set, five confirmed sample
/// subscribers and a pending one, and three sample posts, written through the `publishing`
/// procedures: two published, one draft. Publishing starts their announcements, which a worker
/// (`laravel dev`) sends to the five.
#[seeder(default)]
pub async fn database() -> laravel::Result<()> {
    let admin = laravel::config().section::<Admin>().clone();
    if let (Some(email), Some(password)) = (&admin.email, &admin.password) {
        User::ensure_admin(email, password).await?;
    }
    for (email, status) in SUBSCRIBERS {
        let exists = Subscriber::query()
            .filter(Subscriber::email.eq(*email))
            .first()
            .await?
            .is_some();
        if !exists {
            let now = laravel::now().timestamp();
            create!(Subscriber {
                email: *email,
                status: *status,
                confirm_token_hash: None::<String>,
                confirm_expires_at: None::<Timestamp>,
                confirmed_at: (*status == subscriber::CONFIRMED).then_some(now),
                unsubscribed_at: None::<Timestamp>,
            })
            .await?;
        }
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

const SUBSCRIBERS: &[(&str, &str)] = &[
    ("ada@example.com", subscriber::CONFIRMED),
    ("brian@example.com", subscriber::CONFIRMED),
    ("carol@example.com", subscriber::CONFIRMED),
    ("dennis@example.com", subscriber::CONFIRMED),
    ("edsger@example.com", subscriber::CONFIRMED),
    ("pending@example.com", subscriber::PENDING),
];

const SAMPLES: &[(&str, &str, bool)] = &[
    (
        "Hello, Cerebra",
        "This blog is a **Cerebra** demo. Its code is split into four *domains*:\n\n\
         - `blog`: the queries behind these pages\n\
         - `publishing`: the procedures behind the admin's buttons\n\
         - `identity`: the admin's login\n\
         - `audience`: the subscribers, and this email announcement\n\n\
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
