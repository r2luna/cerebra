# Cerebra Blog

A small blog built with Laravel Rust and [Cerebra](../../README.md) to show Cerebra's **domains**
and its kinds of procedures. The public reads published posts and can subscribe by email. An
admin logs in with an email and password to write, publish and delete them. Publishing a post
starts a **durable procedure** that emails it to the confirmed subscribers, in batches that
survive failures and retries. Every query, procedure and action lives in one of four domains,
and the admin's **Architecture** page shows them.

The app has its own Cargo workspace and lock file, uses React, Inertia and Tailwind, and stores
everything in SQLite.

## How to run

From the repository root, with Rust 1.99.1 and a Node version `package.json` supports:

```sh
cd examples/cerebra-blog
npm ci
if [ ! -f .env ]; then
    cp .env.example .env
    ~/.laravel/bin/laravel key:generate
fi
~/.laravel/bin/laravel migrate
~/.laravel/bin/laravel blog:admin     # creates the admin from ADMIN_EMAIL / ADMIN_PASSWORD
~/.laravel/bin/laravel db:seed        # optional: three sample posts, five confirmed subscribers
~/.laravel/bin/laravel dev
```

Open [http://localhost:8000](http://localhost:8000) for the blog and
[http://localhost:8000/admin](http://localhost:8000/admin) for the admin. `laravel dev` starts
the web server, a queue worker and Vite. The worker sends the emails and runs the durable
announcements, so keep it running. Without the Laravel CLI, run each command as
`cargo run -- <command>`, such as `cargo run -- migrate`. `laravel schedule:work` is optional: it
runs `workflow:recover` (a run whose wake-up job was lost) and `workflow:prune`.

Email links are signed for `APP_URL`. Open the blog at that address, or set `APP_URL` to the
address you use (another machine on your network, say), or the links are refused as changed.

**No email is really sent.** `MAIL_MAILER=mailbox` is a development mailer of this app
(`src/mail/mailbox.rs`): it writes each email to `storage/app/private/mailbox/<id>.html`,
which stands for the readers' inboxes. The admin's **Outbox** lists every email and opens the
reader's copy, whose links work. Empty the mailbox by deleting that directory.

### The admin

`blog:admin` creates the admin from `ADMIN_EMAIL` and `ADMIN_PASSWORD` in `.env`, or updates the
user who has that email: run it again to change the password. The password must be at least
12 characters long. It is hashed with Laravel's hasher (bcrypt) and never printed or logged.
`.env.example` holds demo values only (`admin@example.com` / `change-me-please`): set your own
before running the app anywhere but your machine. Only users with `is_admin` can log in; the
command is the only thing that sets it.

## The domains

`CEREBRA_USE_DOMAINS=true` (in `.env`) makes Cerebra's generators write one directory per domain
under `src/`, with the default flat root. Every file below was created by a generator
(`cargo run -- make:procedure AnnounceNewPost audience --test`,
`cargo run -- make:query confirmed_subscribers audience --model Subscriber --test`, and so on) and
then filled in. The tests in `tests/` named after a procedure or a query were generated with them.

```
src/
├── blog/                         public reading: queries only, published posts only
│   └── queries/
│       ├── published_posts.rs        every published post, newest first
│       ├── find_published_by_slug.rs a post's page; a draft's slug finds nothing (404)
│       └── recent_posts.rs           the sidebar's recent posts
├── publishing/                   the admin's post CRUD
│   ├── mod.rs                        the traits the shared actions are written against
│   ├── procedures/
│   │   ├── create_post.rs            CreatePost:    slugify_title → insert_post
│   │   ├── update_post.rs            UpdatePost:    find_post → slugify_title → save_post
│   │   ├── publish_post.rs           PublishPost:   find_post → set_published_at → start_announcement
│   │   ├── unpublish_post.rs         UnpublishPost: find_post → clear_published_at
│   │   └── delete_post.rs            DeletePost:    find_post → delete_post_row
│   └── actions/
│       ├── slugify_title.rs          unique slugs (hello-world, hello-world-2, …), shared by Create and Update
│       ├── find_post.rs              404 for a missing post, shared by four procedures
│       ├── insert_post.rs, save_post.rs, set_published_at.rs,
│       ├── clear_published_at.rs, delete_post_row.rs
│       └── start_announcement.rs     starts audience's AnnounceNewPost: now, or when a scheduled post goes live
├── identity/                     the admin's login
│   ├── procedures/
│   │   └── authenticate.rs           Authenticate: normalize_email → find_admin → verify_password → record_login
│   └── actions/
│       ├── normalize_email.rs, find_admin.rs, verify_password.rs, record_login.rs
└── audience/                     the email subscribers, and each new post's announcement
    ├── mod.rs                        tokens: random, stored as SHA-256 only
    ├── outbox.rs                     every email: an Outbox row, a signed unsubscribe link, then the mailer
    ├── procedures/
    │   ├── subscribe.rs              Subscribe:           normalize_subscriber_email → check_subscription
    │   │                                                  → upsert_pending_subscriber (if not confirmed)
    │   │                                                  → send_confirmation (queued, if not confirmed)
    │   ├── confirm_subscription.rs   ConfirmSubscription: find_subscriber → check_confirmable → mark_confirmed
    │   ├── unsubscribe.rs            Unsubscribe:         verify_unsubscribe_token → mark_unsubscribed
    │   └── announce_new_post.rs      AnnounceNewPost (durable): claim_post → snapshot_subscribers
    │                                                  → send_batch ×5 (each if a batch is left) → record_stats
    ├── actions/                      one file per action above
    └── queries/
        ├── confirmed_subscribers.rs  who gets announcements
        └── subscriber_stats.rs       the Subscribers page's counts
```

`cargo run -- cerebra:show -v` prints the same map, and `cargo run -- cerebra:show --json` prints
it as JSON: each item carries its `domain`, and `AnnounceNewPost` is `"durable": true`.

How a request goes through them:

- **Public pages** (`/`, `/posts/{slug}`) call the `blog` queries. They only ever return a post
  whose `published_at` has passed, so a draft or a scheduled post is never visible.
- **Subscribing** (the form at the bottom of every public page) runs `audience`'s `Subscribe`.
  The form says "check your inbox" whatever the address's state, so it doesn't tell who
  subscribed. A **queued** action emails the confirmation link once the subscription commits.
- **The emailed links** (`/subscriptions/{id}/confirm`, `/unsubscribe/{email}`) are Laravel
  signed URLs, checked by `ValidateSignature` before `ConfirmSubscription` or `Unsubscribe`
  runs. A changed or expired link gets a page that says so, with a `403`.
- **Login** (`/admin/login`) runs `identity`'s `Authenticate`, whose payload holds the password as
  a `cerebra::SensitiveString`. Cerebra shows it as `[redacted]` in its events, log lines and
  errors, and never flashes it back to the form. A wrong email, a user who isn't an admin and a
  wrong password get the same message, in the same time: without an admin, the password is
  checked against a decoy hash. The handler then logs the admin into Laravel's session guard.
- **The admin** (`/admin/*`, behind Laravel's `Authenticate` middleware and `require_admin`) runs
  a `publishing` procedure for each button. An invalid form is Cerebra's `InvalidPayload`, a
  `422`, which Laravel turns into the Inertia form's errors. **Subscribers**, **Outbox** and
  **Announcements** read the `audience` domain and Laravel's workflow store.

### The announcement, step by step

`PublishPost`'s last action, `start_announcement`, starts `AnnounceNewPost`, a
`#[cerebra::procedure(durable)]`: a Laravel durable workflow whose every action is a recorded
step. The run starts at once, or, for a scheduled post, with a delay until the post goes live.

1. **`claim_post`**: loads the post and claims it for this run. A run whose post isn't live
   (unpublished meanwhile, or rescheduled later) or was claimed by another run cancels
   (`Flow::Cancel`), with the reason as its outcome.
2. **`snapshot_subscribers`**: records the confirmed subscribers' IDs in the payload. The step
   records the payload, so a retry emails the same people, and someone who subscribes halfway
   isn't added.
3. **`send_batch` ×5**: each step emails the next batch (`ANNOUNCE_BATCH_SIZE`, 2 by default),
   or is skipped by `run_if` when none is left. A durable procedure's steps must be the same on
   every replay, so the number of steps is fixed; the batches grow when there are more than
   5 × 2 subscribers. A subscriber who unsubscribed since the snapshot is skipped.
4. **`record_stats`**: counts the emails in the Outbox and records the outcome.

The Announcements page shows each run: its status, steps, tries and error from the workflow
store, and the batches done and subscribers notified.

## Decisions## Decisions

- **Domains are directories, not crates:** `src/blog`, `src/publishing`, `src/identity` and
  `src/audience`, as Cerebra's generators lay them out with `CEREBRA_USE_DOMAINS=true` and no
  `CEREBRA_ROOT`.
- **Shared actions use `payloads = [..]`.** `slugify_title` and `find_post` are each written once,
  against a trait in `publishing/mod.rs`. Each procedure's payload implements the trait from its
  own fields with `#[payload(get = ..)]` and `#[payload(get_mut = ..)]`.
- **Scheduling is a timestamp.** `PublishPost` with a future `publish_at` sets `published_at` to
  that time, and the public queries show posts whose `published_at` has passed: the post
  appears on time on its own. Its announcement is a **delayed durable start**, due when the post
  goes live, so no scheduler is needed (`tests/announcements_worker.rs`). A run that comes due
  for a post that was unpublished or rescheduled later cancels; rescheduling starts a new run
  for the new time.
- **A post is announced at most once, ever.** The run that announces it sets the
  announcement's `claimed_post_id`, a unique column, in its first step. Publishing a post that
  was announced already (publish → unpublish → publish) starts no run, and any other run for the
  post (two publishes racing, a schedule that was moved earlier) finds the claim and cancels.
  Editing a post never announces it again.
- **Exactly one email per subscriber, whatever fails.** Each action of a durable procedure runs
  in its own transaction. A batch writes its Outbox rows and *queues* its emails, which Laravel
  pushes only when the transaction commits: a batch that fails rolls back whole and has sent
  nothing, and a retry starts it over. A batch that committed is recorded and never runs
  again. If a worker crashes between the commit and the record, the step runs again with the
  same step key; each email's unique key (post and subscriber) makes it skip whoever has it.
- **Retry is `workflow:retry`.** A batch has one try: a failure fails the run at once, so the
  Announcements page shows it. **Retry** runs Laravel's `workflow:retry`, which resumes the run
  from its failed step and keeps the steps before it. Laravel Rust 0.1.4 offers retrying only as
  that command, so the handler runs the app's own binary, as `cerebra-todo` does.
- **Tokens are never stored in plain text.** A confirmation link carries a random token; the
  subscriber's row keeps its SHA-256, and a new subscription replaces it, so only the latest link
  works. Each email has its own unsubscribe token, whose hash is kept with the email's Outbox row.
  Both links are also signed with `APP_KEY` and the confirmation link expires
  (`SUBSCRIBE_CONFIRM_HOURS`, 24). In payloads a token is a `SensitiveString`: `[redacted]` in
  events, logs and errors, and encrypted in queued jobs and durable rows. The Outbox's copy of
  each email shows `[redacted]` in place of each link's token and signature. The signed links run
  without a session, which would otherwise keep each GET's full URL, token included, as the
  "previous URL" (`tests/tokens.rs` found that).
- **"Simulate failure" lives on the disk** (`storage/app/private/chaos.json`), not in a table. A
  delivery that fails rolls back its step's transaction, and a counter in that transaction would
  roll back with it: the same delivery would fail on every try. It fails the next N deliveries,
  optionally after M more succeed, to fail a batch halfway. An announcement's batch fails its run;
  a confirmation email's queued job is retried three times, then its `failed` hook records it in
  the Outbox as failed.
- **Validation lives on the payloads** (`#[validate(..)]`), which Cerebra checks before a
  procedure's first step. That's why the handlers parse the request straight into the payload
  and run the procedure.
- **Slugs survive edits.** Editing only the body keeps a post's slug. A new title gives a new one,
  so published URLs change only when the title does.
- **Markdown is rendered in the browser** by `resources/js/lib/markdown.tsx`, as React elements.
  It never uses `dangerouslySetInnerHTML`, so HTML in a post is shown as text. Links work for
  `http(s)`, `mailto` and paths on this site; anything else, such as `javascript:`, is plain text.
- **The Laravel Rust version:** the CLI's starter targets `laravel-rust` 0.2, but Cerebra is pinned
  to `=0.1.4`, so the app is too. The starter's `AGENTS.md` and `.agents/skills` may describe 0.2
  APIs: check them against the 0.1.4 docs (`$(ls -d ~/.cargo/registry/src/*/laravel-rust-0.1.4)/docs/`).
  `cerebra:install` added the `cerebra` skill.

## Things to try

The email flow, from subscribing to a failed run and its retry. Run `laravel dev`, and log in
at `/admin`.

1. **Subscribe.** On the home page, subscribe as `you@example.com`. The admin's **Subscribers**
   page shows it *pending*.
2. **Check the Outbox.** **Outbox** lists the confirmation email, its link shown as
   `…/confirm?[redacted]`. **Open as delivered** shows the reader's copy: click *Confirm my
   subscription*. You're *confirmed*. Click it again: "Already confirmed" (the procedure
   cancelled). Change a character of the link: "This link is not valid".
3. **Publish.** Write a post in **Posts** and publish it. With `db:seed`, five more subscribers
   are confirmed already.
4. **Watch Announcements.** The run is *completed*: its steps (`claim_post`,
   `snapshot_subscribers`, `send_batch` to `send_batch#5`, `record_stats`), the batches done and the
   subscribers notified. The Outbox holds one email per subscriber. Publish the same post again,
   after taking it back to draft: no new run, no new email.
5. **Simulate failures, then retry.** In the Outbox, arm "Fail 1 deliveries, after 3 more
   succeed", then publish another post. Its run *fails* at `send_batch#2`, with the error
   "Simulated failure delivering to subscriber #…". The Outbox has the first batch only: the
   second rolled back, so its first reader got nothing yet. Click **Retry**: the run resumes from
   `send_batch#2` and completes, and every subscriber has exactly one email for the post.
6. **Unsubscribe.** Open an announcement as delivered and click *Unsubscribe*. The next post
   isn't sent to that address.
7. **Schedule.** Schedule a post a few minutes ahead from its edit page. Announcements shows a
   *pending* run that starts then; the emails go out when the post appears, not before.

The rest of the blog:

- Open **Admin → Architecture**: the four domains, with each procedure's steps.
  `AnnounceNewPost` is marked *durable*, and its batch steps *if needed*; `send_confirmation` is
  queued.
- Create a post titled "Hello, Cerebra" twice: the second gets `/posts/hello-cerebra-2`.
- Leave the title empty and save: the error comes from Cerebra's payload validation.
- Visit a draft's URL (`/posts/a-draft-nobody-sees` after `db:seed`): it is a 404 until you publish.
- Log in with a wrong password, then run with `CEREBRA_LOG_ENABLED=true` in `.env`: the
  `ActionError` of `verify_password` is logged, and the password shows as `[redacted]`.
- Add a post body with `<script>alert(1)</script>` or `[a link](javascript:alert(1))`: both
  render as plain text.

## Tests

```sh
cargo test                                 # 65 tests
cargo clippy --all-targets -- -D warnings
cargo fmt --check
npm run check && npm run build
```

- `tests/public.rs`: the public pages show only published posts; a draft's or a scheduled post's
  slug is a 404.
- `tests/admin.rs`: guests are redirected to the login page, non-admins are refused, a wrong
  password is rejected and the right one logs in, logout, the whole CRUD through HTTP, validation
  errors, slug uniqueness, scheduling, and the announcement started on publish
  (`workflow::fake`).
- `tests/subscribe.rs`, `tests/confirm_subscription.rs`, `tests/unsubscribe.rs`: subscribing
  queues the confirmation (`queue::fake`) and stores a hash, a confirmed address is skipped
  (`run_if`), the signed link confirms, a changed, expired or replaced link is refused, a second
  click cancels kindly, and unsubscribing stops the next announcement.
- `tests/announce_new_post.rs`: publishing announces once to each confirmed subscriber, in
  batches, never to a pending or unsubscribed one; re-publishing starts nothing; a second run for
  the post, or one before it is live, cancels.
- `tests/announcements_worker.rs`: on a real worker (`queue:work`, the queue and the workflow
  store in a SQLite file), a batch that fails halfway, then `workflow:retry`, emails everyone
  exactly once; a scheduled post is announced when it goes live, not before; a confirmation that
  fails three times is recorded as failed.
- `tests/tokens.rs`: confirmation and unsubscribe tokens never appear in a recorded event, a log
  line or any stored row, the jobs and the workflow store included.
- `tests/audience_admin.rs`: the subscribe form, the Subscribers, Outbox and Announcements
  pages, the failure switch, Retry's refusal of a run that hasn't failed.
- `tests/sensitive.rs`: the password never appears in log lines, recorded Cerebra events,
  responses, the session or any stored row.
- `tests/architecture.rs`: `cerebra:show --json` and the Architecture page list the four domains,
  and mark `AnnounceNewPost` durable.
- `tests/admin_command.rs`: `blog:admin` creates and updates the admin, and refuses missing or
  short values.
- One generated test per procedure and query (`tests/create_post.rs`, `tests/announce_new_post.rs`,
  `tests/confirmed_subscribers.rs`, and so on).

Retry through the admin's button runs the app's binary, which a test binary isn't, so the tests
run `workflow:retry` as a command; `tests/audience_admin.rs` covers the button's refusal.
