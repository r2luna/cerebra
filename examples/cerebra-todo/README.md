# Cerebra To-do

A local Laravel Rust demo with a to-do list and a live view of the Cerebra procedures that change it. The
app has its own Cargo workspace and uses React, Inertia, and two SQLite files.

## How to run

From the repository root, with Rust 1.99.1 and a Node version supported by `package.json`:

```sh
cd examples/cerebra-todo
npm ci
if [ ! -f .env ]; then
    cp .env.example .env
    ~/.laravel/bin/laravel key:generate
fi
~/.laravel/bin/laravel migrate
~/.laravel/bin/laravel dev
```

Run `key:generate` only when setting up a new `.env`. Keep that key so existing queued and durable payloads
can still be decrypted. Open [http://localhost:8000](http://localhost:8000). The dev command starts the
web server, queue worker, and Vite.

## Things to try

- Add a title with extra spaces and a demo secret note. Expand **PrepareTodo**'s action history to see the
  normalized title and `[redacted]`. The app doesn't save the note on the to-do.
- Add the same title again to see the duplicate check fail. Enable **Skip duplicate check** and repeat to
  see that action marked skipped.
- Slow **insert_todo** by 5 seconds and add a to-do. The action stays running while the list waits for
  the transaction to finish.
- Set **Fail notification attempts** to 2, add a to-do with a note, and watch the job retry after 3 and
  6 seconds, then succeed. The note is also redacted in the failure message. Set it to 3 to see
  the terminal job in **Failed jobs**.
- Select **Complete**. The durable run records its first step, sleeps for 6 seconds, then marks the
  to-do complete. Set **Fail an action** to **mark_complete** to interrupt it. Turn the failure off,
  select the failed run, and click **Retry**. The prepare step stays recorded.
- Enable **Fail completion follow-up** and complete a different to-do. The to-do stays complete even
  though the workflow fails. **Retry** acknowledges the failed follow-up and leaves the completed steps
  intact.
- Select **Protect** on a to-do, then **Delete**. The timeline shows cancellation and the to-do stays.
  Unprotect it to delete it normally.

## How it works

Cerebra listeners record lifecycle events to `database/events.sqlite` on a separate connection so the
dashboard can see them during a to-do transaction and after a rollback. The events carry Cerebra's
redacted snapshots and messages. Inertia polls for the latest runs, to-dos, and worker state once a
second. The Retry button invokes Laravel's `workflow:retry` through the app binary, including
Cerebra's handling of a failed after-commit follow-up.

Laravel Rust 0.1.4 references: [database connections](https://laravel.com/rust/docs/database#defining-more-connections),
[Inertia polling](https://laravel.com/rust/docs/inertia#polling), and
[workflow commands](https://laravel.com/rust/docs/workflows#commands).

## Checks

```sh
npm run check
npm run build
cargo test
```
