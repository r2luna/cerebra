# ADR 0007: Console (Phase 6)

> **Renamed since:** Cerebra's *workflows* are now *procedures* ([ADR 0011](0011-rename-procedure.md)).
> This ADR keeps the old names as history: read `Workflow` as `Procedure`, `#[cerebra::workflow]`
> as `#[cerebra::procedure]`, and a durable workflow's `<Name>Durable` adapter as `<Name>Workflow`.

- **Status:** Proposed (Phase 6 output, revised after the independent review and a
  maintainer design change, waiting for maintainer review)
- **Date:** 2026-12-02
- **Laravel Rust version:** `=0.1.4`
- **Builds on:** [ADR 0002](0002-sensitive.md) (redaction), [ADR 0004](0004-queues.md) and
  [ADR 0005](0005-durable.md) (dispatch and start), [ADR 0006](0006-config-provider.md)
  (`CerebraConfig`).

## Context

PHP Brain's console has four parts:

- **Generators:** `make:workflow`, `make:action` and `make:query`, on top of Laravel's
  `GeneratorCommand`. `BaseCommand` asks for missing arguments and suggests existing domains
  (`possibleDomains`), and `--test` delegates to `brain:make:test`.
- **`brain:show`:** a `Printer` over a `BrainMap` that Brain builds by scanning class files.
- **`brain:run`:** an interactive runner. It picks a target, prompts for each docblock property
  (`PropertyInput`), shows a preview, runs the target and records a history (`RunHistory`).
  Brain's `f2871b4` (F7–F10) keeps sensitive values masked in the preview, the history and
  error messages.

Laravel Rust commands are `#[command]` async functions. Their parameters become clap
arguments, and `&mut Console` gives output and prompts (`docs/console.md`). Tests drive them
with `app.command(..)` and scripted answers. A prompt without a default fails with
`PromptError::NonInteractive` when there is no terminal.

## Decisions

### D1. Commands are discovered `#[command]` functions

`console/mod.rs` defines `make:workflow`, `make:action`, `make:query`, `cerebra:show` and
`cerebra:run`. The provider's `app.discover` registers them (ADR 0006 D2).

- The Rust functions behind `cerebra:show` and `cerebra:run` are named `cerebra_show` and
  `cerebra_run`. `#[command]` generates an item named after the function, which would clash
  with the `show` and `run` modules.
- The names follow PLAN.md. None of them clashes with Laravel Rust 0.1.4's own commands, whose
  only `make:` commands are `make:migration` and `make:user`.
- Each command returns its exit status. Expected refusals print an error and exit `1`:
  - a file that already exists;
  - an invalid name;
  - nothing registered;
  - a run that failed.

### D2. Generators: Rust names, a flat layout, declared modules

`make:<kind> [name] [domain] [--test]`, and `make:query` also takes `--model <Model>`:

- **Layout:** by default, `src/[<domain>/]<kind>/<file>.rs`, where `<kind>` is `workflows`,
  `actions` or `queries`.
  - This is Laravel Rust's own flat layout ("reusable action functions under `src/actions/`").
  - **The default was changed by the maintainer** from Brain's `root = "cerebra"`. That
    default created `src/cerebra/`, whose `pub mod cerebra;` shadows the `cerebra` crate in the
    application's `src/lib.rs`, a footgun on first use.
  - A root is opt-in, `CEREBRA_ROOT=logic`, giving `src/logic/[<domain>/]<kind>/`. A root may
    have several levels, such as `app/logic` (ADR 0006 D1).
  - The domain is converted to `snake_case`, as Brain's `Workflows` directory becomes
    `workflows`.
- **A first module named like a crate is renamed.** That is the root, or the domain when there
  is no root, and the names are those the generated code imports: `cerebra`, `laravel` and
  `serde`. A module with such a name at the crate root would shadow that crate in
  `src/lib.rs`.
  - So `CEREBRA_ROOT=cerebra` writes `src/cerebra_app/`, and the command warns, naming the
    directory it used and how to choose another (`a_root_named_like_the_crate_is_renamed`).
  - `cerebra:show` reads `<name>_app` as the root, not as a domain (D3).
- **Names:**
  - Files and functions are `snake_case`, structs `PascalCase`. `RegisterUser`,
    `register-user` and `register user` all give `register_user.rs`.
  - With `CEREBRA_USE_SUFFIX`, the kind's suffix is added once (Brain's `getNameInput`): a
    `CheckoutWorkflow` struct, a `charge_action` function, a `totals_query` function.
  - A name that isn't a Rust identifier once converted, or is a keyword, is refused.
- **Modules are declared**, because Rust skips an undeclared file silently.
  - For each module from the crate root down to the new file, its parent gets a `pub mod
    <name>;` unless it declares it already.
  - The parent of `src/` is `src/lib.rs`, or `src/main.rs` for a binary crate. Without either,
    the command refuses.
  - The parent of a directory is its `mod.rs`, else an existing `<dir>.rs` next to it, else a
    new `mod.rs`.
  - A declaration goes in alphabetical order within the file's last run of `mod` lines, as
    rustfmt's `reorder_modules` keeps them, else at the end.
  - **A module declared inline (`mod x { .. }`) or at another path (`#[path = ..] mod x;`) is
    refused** (review major; *superseded by [ADR 0009](0009-v2-console-sensitive.md) D2,
    which follows both*). A file written under it wouldn't be part of the crate. The
    error names the file and how to fix it, and nothing is written
    (`inline_and_relocated_modules_are_refused`). Resolving custom `#[path]` layouts was
    rejected: a path may point anywhere, and refusing is honest.
- **All or nothing** (review major). A generation is planned, then checked, then written:
  - **Plan:** the new files, the new `mod.rs` files, and the edited module files with their
    old and new contents.
  - **Check, before writing:** no new file may exist; no existing part of a new file's path
    may be a file; every edited module file must be writable; and with `--test`,
    `Cargo.toml` must parse.
  - **Write:** new files are created with `OpenOptions::create_new`, as Laravel's own
    generator does, so a file created since the check isn't overwritten. If any write fails,
    the others are undone: created files and directories are removed, and edited files get
    their old contents back.
  - So a failure leaves the crate as it was, and a retry works once the cause is fixed
    (`a_blocked_destination_changes_nothing`, `a_failed_write_undoes_the_others`).
- **Prompts** (Brain's `afterPromptingForMissingArguments`):
  - a missing name is asked for;
  - with domains on, a missing domain is asked for, autocompleting the existing domains;
  - when the name was asked for, "Create a test too?" is asked too (default no).
  - The existing domains are the directories under the root that hold a `workflows`,
    `actions` or `queries` directory. With the flat layout, the root is `src/`, where the
    application's other modules live too.
  - Without a terminal the prompts fail with `PromptError::NonInteractive`
    (`a_prompt_without_an_answer_fails`).
- **`--test`** writes `tests/<file>.rs`, an integration test that imports the library by its
  name.
  - The name comes from parsing `Cargo.toml` with the `toml` crate (review minor): `[lib] name`,
    else the package name with `-` replaced by `_`. Laravel Rust already depends on `toml`, so
    the dependency adds nothing to the build.
  - A manifest that can't be read, isn't TOML, or names no library is an error before
    anything is written (`an_invalid_manifest_is_reported_first`).
  - The test names its application factory, `#[laravel::test(app = ::<library>::testing::create)]`
    (review major). Laravel's default, `::app::testing::create`, only works for a library
    named `app`.
- **Stubs** are embedded with `include_str!` from `crates/cerebra/stubs/`:
  - A workflow has a payload struct, `#[laravel::input]` plus `serde::Serialize`, `Default`
    and `cerebra::Payload`, and an empty `steps![]`. Laravel applications already depend on
    `serde`; Laravel's docs derive `serde::Serialize` directly.
  - An action has its own payload struct, a doc comment saying to switch to the workflow's
    payload, and returns `Ok(Flow::Continue)`.
  - A query returns `laravel::Result<()>`. With `--model User`, it imports `crate::models::User`
    and returns `User::query().get()`: Brain's positional `model` argument, as an option.
  - Every stub has a `# Errors` section, so a crate with clippy's pedantic lints accepts it.
- **The generated code compiles through its crate root**, which `tests/generated.rs` proves
  (review major):
  - It runs the generators under three configurations in a temporary crate whose library is
    named `shop_app`: the defaults, domains with suffixes, and `CEREBRA_ROOT=cerebra`, renamed.
  - It requires the output to equal `tests/generated/` byte for byte.
  - It compiles the generated tree from the generated `src/lib.rs`:
    `#[path = "generated/src"] pub mod app_root { include!("generated/src/lib.rs"); }` loads
    exactly the modules the generator declared, so an undeclared file isn't compiled.
  - `extern crate self as shop_app` makes the generated tests'
    `use shop_app::…` and `app = ::shop_app::testing::create` resolve, as in an application
    with a renamed library.
  - The four generated tests run with the suite.

  `CEREBRA_BLESS=1` rewrites the golden files after a stub changes. This was chosen over
  `cargo check` on a scratch crate: it compiles in seconds with the test suite instead of
  building Laravel Rust again, and clippy covers the generated code.
- **No separate `make:test`** (rejected). Brain's `brain:make:test` is the internal helper
  behind `--test`, and Cerebra's `--test` writes the test itself.

### D3. `cerebra:show` prints the registry the way Brain's `Printer` does

The map comes from the registry, not from scanning files.

- **Domains:**
  - An item's domain is the module just before its `workflows`, `actions` or `queries`
    module, unless that module is the crate or the configured root (or the root renamed
    `<name>_app`, D2).
  - An item outside that layout has no domain, and prints under `(NO DOMAIN)` when domains
    are on.
  - `WorkflowInfo` gained `module`, because a durable workflow's `path` is its explicit
    `name`, not its module (ADR 0005 D1).
- **Lines:**
  - Each item prints as `FLOW`, `ACTN` or `QERY`, then its struct or function name and dot
    leaders to the width.
  - Markers follow: `durable` (Brain's `chained`), and `queued`. Actions also get `run_if`.
  - With domains on, each domain gets an uppercase header and items are drawn as a tree, as
    Brain does.
  - The width comes from `COLUMNS` (at least 40), default 80. Laravel's console exposes no
    terminal width.
  - The markup tags are left out of captured or redirected output (`Console::markup`), so
    tests read plain text.
- **`-v`** lists each workflow's steps, with the same rule as Brain:
  - a step prints as `1. A name` or `2. W name`, with `queued` and `run_if` markers;
  - nested workflows are expanded, and a workflow that contains itself isn't expanded again;
  - steps also print when a kind filter and a name filter are both given.
- **`-vv`** adds the payload's fields, `→ name: type`, with `[sensitive]` (Brain's
  properties). A workflow's fields print once, under it, not under every step as Brain prints
  per-task properties: every step of a Cerebra workflow shares the same payload.
- **Filters** (Brain's `PrinterTest` "filtering"):
  - `--workflows` / `-w`, `--actions` / `-a`, `--queries` / `-Q`;
  - `--filter`, a case-insensitive substring; a workflow whose name doesn't match stays when
    some of its steps match, with only those steps;
  - `--domain`, a case-insensitive substring.
- **An empty registry** is an error, exit `1` (Brain throws "The brain map is empty").
- **Not ported:** Brain's grouping by subdirectory inside a kind's directory, which its
  `BrainMap` reads from file paths. The deprecated `--processes` and `--tasks` options are
  dropped too.

### D4. `cerebra:run`

1. **Target:** a searchable choice of every workflow and action whose payload deserializes
   (D5). Each is labelled `FLOW  Name` or `ACTN  name`, with its path as a hint.
   - **Each choice's value is its kind and path**, such as `workflow:app::Register` (review
     major). A sync workflow may be named like an action's path, and the two must stay apart.
   - **Two targets with the same kind and path can't be told apart.** They are left out, with
     a warning, so they don't disable the picker: Laravel refuses a menu with duplicate
     values.
2. **Mode:** asked only when the target can be sent elsewhere. A queued workflow or action can
   be dispatched, and a durable workflow can be started. Otherwise it runs now.
3. **Payload** (Brain's `PropertyInput`), from the field schema:
   - the required fields first; then, if there are optional fields (`Option<..>` or
     `#[serde(default)]`), "Fill optional fields?" (default no). An optional field left empty
     is left out, so it keeps its `None` or serde default;
   - a required `bool` → a yes/no question;
   - **an optional `bool` → a choice of "Leave it out", "Yes" or "No"**, defaulting to "Leave
     it out" (review minor). A yes/no question couldn't leave it out;
   - a sensitive field → hidden input (`password`), Brain's sensitive prompt. Brain's F8
     (workflow-level sensitive flags reach the workflow's actions) holds by construction:
     sensitive keys belong to the payload type, which a workflow and its actions share
     (ADR 0002 D2);
   - integers and floats → validated text;
   - string types → text;
   - anything else → `name (JSON or text)`, **without echo**: JSON when it parses, otherwise
     a string. A field of another type, such as a struct or an enum, can hold a
     `SensitiveString` of its own that its name doesn't mark sensitive (Phase 7 review
     major);
   - **a payload without a schema** (an enum, a tuple struct, a unit struct, a `flatten`ed
     field, `()`) → the whole payload as JSON, **without echo**, with a default of `null`
     (review blocker). Its secrets can't be told apart from the rest of it, so the whole input
     is treated as secret.
4. **Decode before showing anything** (review blocker):
   - The input is decoded into the payload first (`Runner::inspect`). An input that doesn't
     decode is refused before the preview, with a redacted error.
   - The preview is the decoded payload's redacted snapshot. A secret nested in an enum
     variant, a tuple or a `flatten`ed struct is `[redacted]` because its type is sensitive,
     whatever its key.
5. **What stays private** (`Private`), in the preview, the result and every error:
   - the decoded payload's secrets (`Secrets`, every sensitive value at any depth);
   - every value typed into a sensitive field's prompt;
   - every field that is sensitive now, or was marked sensitive when the run was recorded
     (review major: a field that stopped being sensitive stays so for its recorded runs).

   Those fields show as `********`, and the values are replaced in any other text (F7, F9,
   F10).
6. **Preview and confirmation:** the call (`Name::run(..)`, `::dispatch(..)` or
   `::start(..)`), then "Execute?" (default yes). Declining prints "Cancelled." and saves
   nothing.
7. **Run:**
   - Running now uses redacting runners (`run_redacted`, `run_action_redacted`): every error
     is redacted with the secrets the run saw, as for a worker (ADR 0002 D7).
   - **Sending is redacted the same way** (review major). The sender decodes the payload,
     takes its secrets, a serde default's included, then sends it, and redacts the error
     (such as a validation that couldn't run) with them.
   - A failure prints the redacted message, exits `1`, and isn't saved.
   - Success shows the final payload's snapshot, scrubbed the same way. A dispatch or start
     shows the job's or run's ID.
8. **History:** `storage/cerebra/history.json` (Brain's `RunHistory`):
   - newest first, the 50 newest kept, with a `.gitignore` next to it;
   - each entry records the target's path, kind and mode as typed values;
   - **sensitive values are never written.** Sensitive fields are removed from the stored
     payload, and their names are kept;
   - if what is left still contains a private value, for example a secret with no schema or
     one copied into another field, the payload isn't stored at all (`withheld`). The check
     runs on the decoded JSON, key by key and scalar by scalar, not on its text, where JSON
     escapes a secret holding a `"` or a `\` (Phase 7 review blocker). Secrets that couldn't
     be collected withhold the payload too;
   - `--rerun` asks again for the sensitive fields (hidden), or for the whole payload when it
     was withheld. It then previews, confirms, runs and records like a new run.
   - **A rerun finds its target by kind and path** (review major). A recorded action never
     runs a workflow of the same name. A target that is gone, or now registered twice, is
     an error.
   - **A rerun needs its recorded mode** (review major). A run recorded as `dispatch` or
     `start` is refused, before anything is asked, if the target can't do that any more.
   - A history that can't be written is a warning, since the run already happened.
9. **Without a terminal**, the first prompt (the target choice, which has no default) fails
   with `PromptError::NonInteractive`. The command exits non-zero and writes nothing
   (`without_a_terminal_it_fails_cleanly`).

Not ported: Brain's model search (`PropertyInput::promptModel`). A Cerebra payload holds the
data, and a model ID field is asked for as a number.

### D5. The field schema and the runner

- **`Payload::__fields()`** (hidden) comes from `#[derive(cerebra::Payload)]`
  (`cerebra-macros/src/schema.rs`). It returns `Some(&[FieldInfo])` for a struct with named
  fields, and `None` otherwise. Each `FieldInfo` has:
  - `name`: serde's name, with `rename`, the `deserialize` name of `rename(..)`, and the
    container's `rename_all`, every rule;
  - `ty`, as written;
  - `sensitive`;
  - `optional`.

  Fields with `skip` or `skip_deserializing` are left out. A `flatten`ed field makes the
  schema `None`, since its fields can't be listed. So does a unit struct (review minor): it
  decodes from `null`, not from `{}`.
- **The runner** (`registry::Runner`, `runnable.rs`) is the target with its payload type
  erased:
  - `inspect` decodes the payload and returns its snapshot and its secrets;
  - `run` decodes the payload and runs it now;
  - `send` decodes the payload and sends it: `dispatch` for queued targets, `start` for
    durable workflows. Its error is redacted with the payload's secrets (D4).
  - Decoding errors never quote a value: serde's "missing field" and "unknown field" messages
    name only fields; any other error reads "a value has the wrong type".
- **Only for payloads that deserialize.** `#[derive(Payload)]` doesn't require `Deserialize`,
  so the macros decide by autoref specialization: `(&Probe::<P>::new()).decoder()` resolves
  to the `Decodable` impl when `P: DeserializeOwned`, and to `NotDecodable` otherwise. This is
  decided where they expand, with the payload type known. A payload that doesn't deserialize
  has no runner, and `cerebra:run` doesn't offer it.
- **The registry gained fields:**
  - `ActionInfo`: `fields` and `runner`;
  - `WorkflowInfo`: `module`, `fields` and `runner`.

  The registry's structs are built only by the macros; reading code is unaffected.

## Tests

- `tests/console.rs`:
  - the generators: the flat default and an opt-in root, a root renamed from `cerebra`, the
    declarations, an existing `<dir>.rs` module, inline and `#[path]` modules refused, never
    overwriting, a blocked destination changing nothing, `--test` with the library's name
    and factory, an invalid manifest, prompts for a missing name and domain, a prompt
    without an answer, the suffix, invalid names, no crate root;
  - `cerebra:show`: markers, `-v`, `-vv`, every filter, domains and `(NO DOMAIN)`.
- `tests/run.rs`:
  - running now;
  - dispatching a queued action, starting a durable workflow;
  - optional fields of every input kind, an optional `bool` left out or set;
  - a redacted failure that isn't saved, an invalid payload, an input that doesn't decode;
  - cancelling;
  - reruns: with sensitive fields, without them, without history, of a removed target, of
    a field that is no longer sensitive, in a mode the target lost;
  - a payload without a schema (an enum holding a secret, entered hidden, previewed
    redacted, withheld from the history, rerun), a unit struct, and a payload that doesn't
    deserialize;
  - a failed send redacted with a serde default's secret;
  - an unwritable history;
  - running without a terminal.
- `tests/run_collision.rs`: a workflow named like an action's path, and two workflows with
  one name.
- `tests/empty.rs`: `cerebra:show` and `cerebra:run` with nothing registered.
- `tests/generated.rs`: the golden files, compiled through the generated crate root, for a
  library named `shop_app`, with their tests run (D2).
- Unit tests:
  - names, segments, the crate-name rename, domains, manifests, declarations, preflight and
    rollback (`make.rs`);
  - the printer's exact lines with and without domains, and domain detection (`show.rs`);
  - inputs, parsing, masking, redaction, what the history may store, modes, target identity
    and the history (`run.rs`);
  - decoding and the runner (`runnable.rs`);
  - the schema and every `rename_all` rule (`schema.rs`).

## Known limitations

- **The domain comes from module paths.** A module layout that doesn't use `workflows` /
  `actions` / `queries` modules shows no domains.
- **`cerebra:run` can't build every field.** It needs JSON for anything that isn't a scalar
  or a string.
- **A payload that doesn't implement `Deserialize` can't be run** from the console.
- **A payload without a schema is entered hidden**, even when it holds no secret, since that
  can't be known before it is decoded.
- **Custom `#[path]` module layouts are refused**, not followed (D2).

## Review resolutions

The review was Codex's review of the staged Phase 6 (`.reference/codex/review-phase6.md`,
verdict fix-first). Its repros (`.reference/codex/phase6-repro/`) are ported to
`tests/run.rs`, `tests/run_collision.rs`, `tests/console.rs` and `tests/generated.rs`.

| Finding | Resolution |
| --- | --- |
| **Blocker** A payload without a schema leaks its secret in the prompt, the preview and the history | **Fixed** (D4): it is entered without echo, and decoded before the preview, which shows its redacted snapshot. The history withholds any payload that would still hold a private value; its rerun asks for it again. Test: `a_secret_without_a_schema_stays_private`. |
| **Major** A rerun forgets which fields the history marked sensitive | **Fixed** (D4): the recorded sensitive fields join the current ones in the preview, the result, errors and the new history entry. Test: `a_rerun_keeps_the_recorded_sensitive_fields`. |
| **Major** Sending bypasses typed redaction | **Fixed** (D4, D5): the sender redacts its error with the decoded payload's secrets. Test: `a_failed_send_is_redacted_with_the_typed_payload`. |
| **Major** Colliding target paths break the picker or rerun the wrong code | **Fixed** (D4): choices and history entries are identified by kind and path. A twice-registered identity is left out with a warning, and its history entries are refused. Tests: `tests/run_collision.rs`. |
| **Major** Generated files outside the module tree | **Fixed** (D2): inline and `#[path]` declarations are refused before anything is written. The golden test now compiles through the generated `lib.rs`. Test: `inline_and_relocated_modules_are_refused`. Resolving custom paths was rejected (D2). |
| **Major** A failed generation leaves a broken crate | **Fixed** (D2): plan, preflight, `create_new`, and rollback. Tests: `a_blocked_destination_changes_nothing`, `a_failed_write_undoes_the_others`, `generation_checks_everything_before_writing`. |
| **Major** Generated tests require a library named `app` | **Fixed** (D2): the stubs name `::<library>::testing::create`. The golden crate's library is `shop_app`. |
| **Major** A rerun can send in a different mode than its preview | **Fixed** (D4): the mode is typed, and a rerun is refused when the target can't run in it any more. Test: `a_rerun_in_a_mode_the_target_lost_is_refused`. |
| **Minor** Unit struct payloads can't run | **Fixed** (D5): a unit struct has no schema, so it is asked for as JSON (`null`). Test: `a_unit_struct_payload_runs`. |
| **Minor** Manifest names read by line | **Fixed** (D2): `Cargo.toml` is parsed with the `toml` crate, and errors are reported before writing. Tests: `the_library_name_comes_from_the_manifest`, `an_invalid_manifest_is_reported_first`. |
| **Minor** An optional `bool` can't be left out | **Fixed** (D4): it is a three-way choice. Test: `an_action_runs_with_optional_fields`. |
| **Maintainer** The default root shadows the `cerebra` crate | **Changed** (D2, ADR 0006 D1): the flat layout is the default, a root is opt-in, and a root named like an imported crate is renamed `<name>_app`, with a warning. |

### Phase 7 review

Codex's review of the staged Phase 7 (`.reference/codex/review-phase7.md`) found two gaps
in `cerebra:run`. Its repro is ported to `tests/run.rs`.

| Finding | Resolution |
| --- | --- |
| **Blocker** A secret that JSON escapes is written to the history | **Fixed** (D4): the history check walks the decoded JSON instead of matching its escaped text. Tests: `history_keeps_no_secret_that_json_escapes`, `run::tests` (keys, arrays, numbers, incomplete secrets). |
| **Major** A `SensitiveString` nested in a named field of another type is echoed | **Fixed** (D4): every `JSON or text` field is entered without echo. Test: `an_action_runs_with_optional_fields`. |
