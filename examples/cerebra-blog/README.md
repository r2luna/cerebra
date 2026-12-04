# Cerebra Blog

A small blog built with Laravel Rust and [Cerebra](../../README.md) to show Cerebra's **domains**.
The public reads published posts. An admin logs in with an email and password to write,
publish and delete them. Every query, procedure and action lives in one of three domains, and
the admin's **Architecture** page shows them.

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
~/.laravel/bin/laravel db:seed        # optional: three sample posts (two published, one draft)
~/.laravel/bin/laravel dev
```

Open [http://localhost:8000](http://localhost:8000) for the blog and
[http://localhost:8000/admin](http://localhost:8000/admin) for the admin. `laravel dev` starts
the web server, a queue worker and Vite. Without the Laravel CLI, run each command as
`cargo run -- <command>`, such as `cargo run -- migrate`.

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
(`cargo run -- make:query published_posts blog --model Post --test`, and so on) and then filled
in. The tests in `tests/` named after a procedure or a query were generated with them.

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
│   │   ├── publish_post.rs           PublishPost:   find_post → set_published_at → notify_subscribers (queued)
│   │   ├── unpublish_post.rs         UnpublishPost: find_post → clear_published_at
│   │   └── delete_post.rs            DeletePost:    find_post → delete_post_row
│   └── actions/
│       ├── slugify_title.rs          unique slugs (hello-world, hello-world-2, …), shared by Create and Update
│       ├── find_post.rs              404 for a missing post, shared by four procedures
│       ├── insert_post.rs, save_post.rs, set_published_at.rs,
│       ├── clear_published_at.rs, delete_post_row.rs
│       └── notify_subscribers.rs     queued: runs in the worker after the publish commits, and logs
└── identity/                     the admin's login
    ├── procedures/
    │   └── authenticate.rs           Authenticate: normalize_email → find_admin → verify_password → record_login
    └── actions/
        ├── normalize_email.rs, find_admin.rs, verify_password.rs, record_login.rs
```

`cargo run -- cerebra:show -v` prints the same map, and `cargo run -- cerebra:show --json` prints
it as JSON: each item carries its `domain`.

How a request goes through them:

- **Public pages** (`/`, `/posts/{slug}`) call the `blog` queries. They only ever return a post
  whose `published_at` has passed, so a draft or a scheduled post is never visible.
- **Login** (`/admin/login`) runs `identity`'s `Authenticate`, whose payload holds the password as
  a `cerebra::SensitiveString`. Cerebra shows it as `[redacted]` in its events, log lines and
  errors, and never flashes it back to the form. A wrong email, a user who isn't an admin and a
  wrong password get the same message, in the same time: without an admin, the password is
  checked against a decoy hash. The handler then logs the admin into Laravel's session guard.
- **The admin** (`/admin/*`, behind Laravel's `Authenticate` middleware and `require_admin`) runs
  a `publishing` procedure for each button. An invalid form is Cerebra's `InvalidPayload`, a
  `422`, which Laravel turns into the Inertia form's errors.

## Decisions

- **Domains are directories, not crates:** `src/blog`, `src/publishing` and `src/identity`, as
  Cerebra's generators lay them out with `CEREBRA_USE_DOMAINS=true` and no `CEREBRA_ROOT`.
- **Shared actions use `payloads = [..]`.** `slugify_title` and `find_post` are each written once,
  against a trait in `publishing/mod.rs`. Each procedure's payload implements the trait from its
  own fields with `#[payload(get = ..)]` and `#[payload(get_mut = ..)]`.
- **Scheduling is a timestamp.** `PublishPost` with a future `publish_at` sets `published_at` to
  that time, and the public queries show posts whose `published_at` has passed. No job or durable
  run waits; the post appears on time on its own. The notification is queued when it is
  scheduled, not when it appears.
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

- Open **Admin → Architecture**: the three domains, with each procedure's steps. `PublishPost`'s
  `notify_subscribers` is marked queued.
- Create a post titled "Hello, Cerebra" twice: the second gets `/posts/hello-cerebra-2`.
- Leave the title empty and save: the error comes from Cerebra's payload validation.
- Visit a draft's URL (`/posts/a-draft-nobody-sees` after `db:seed`): it is a 404 until you publish.
- Publish a post and watch the `laravel dev` output: the queue worker logs "notifying
  subscribers of a new post" once the publish has committed.
- Schedule a post a few minutes ahead from its edit page: it shows as *scheduled*, stays a 404,
  then appears on its own.
- Log in with a wrong password, then run with `CEREBRA_LOG_ENABLED=true` in `.env`: the
  `ActionError` of `verify_password` is logged, and the password shows as `[redacted]`.
- Add a post body with `<script>alert(1)</script>` or `[a link](javascript:alert(1))`: both
  render as plain text.

## Tests

```sh
cargo test                                 # 36 tests
cargo clippy --all-targets -- -D warnings
cargo fmt --check
npm run check && npm run build
```

- `tests/public.rs`: the public pages show only published posts; a draft's or a scheduled post's
  slug is a 404.
- `tests/admin.rs`: guests are redirected to the login page, non-admins are refused, a wrong
  password is rejected and the right one logs in, logout, the whole CRUD through HTTP, validation
  errors, slug uniqueness, scheduling, and the queued notification on publish
  (`queue::fake`).
- `tests/sensitive.rs`: the password never appears in log lines, recorded Cerebra events,
  responses, the session or any stored row.
- `tests/architecture.rs`: `cerebra:show --json` and the Architecture page list the three domains.
- `tests/admin_command.rs`: `blog:admin` creates and updates the admin, and refuses missing or
  short values.
- One generated test per procedure and query (`tests/create_post.rs`, `tests/published_posts.rs`,
  and so on).
