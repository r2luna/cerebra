# ADR 0012: Security, data quality and AI-friendliness

- **Status:** Accepted (decisions made while the maintainer was away; for review)
- **Date:** 2026-12-02
- **Laravel Rust version:** `=0.1.4`
- **Inputs:** the independent security audit at `33a043b` (`.reference/security-audit/report.md`,
  verdict "fix first"), and the maintainer's requests for security tests, data-quality tests,
  AI tooling and a CRAP gate.

## Context

Cerebra's guarantees about secrets (ADR 0002) and data (ADR 0003–0005, 0010) were tested by
example. This batch makes them permanent, automated properties; fixes what the audit found;
and gives coding agents what they need to use Cerebra well.

## Decisions

### D1. Security properties are tested as properties

`tests/properties.rs` (proptest) runs on generated payloads with secrets in every shape (plain,
optional, in lists, numeric, in a nested payload) and hostile strings (any Unicode, empty, one
character, marker-like, JSON-escaped, thousands of characters, `common::arbitrary`).

- **"Nothing shows a secret" is tested as independence**: `Debug`, `Display`, the plain
  serialization, the snapshot and a `tracing` field (`tests/tracing.rs`) render the same for any
  two sets of secrets of the same shape. A contains-check fails on short secrets, which occur in
  field names; independence can't be satisfied by any leak.
- Redaction: nothing between the markers holds a secret; a message without one comes back
  unchanged; redacting twice changes nothing; every rendering is gone; and over an alphabet
  without case, escapes or other Unicode forms the result equals a slow reference.
- `Stored<T>` round-trips exactly; its JSON holds no plaintext (outside the envelopes it is the
  same for any secrets, and no distinctive secret is in a ciphertext); damaged, truncated and
  malformed stored payloads fail cleanly.
- Debounce digests (unit test): deterministic, 64 hex digits, distinct for distinct values and
  keys. Keys are 32 bytes, as `APP_KEY` holds them: HMAC zero-pads short keys, so `[]` and
  `[0]` are the same key (the audit's note).
- Async properties (`tests/data_quality.rs`) draw cases from proptest strategies with a
  deterministic RNG: no shrinking, but the same cases every run.
- Each property was checked by sabotage: one-character secrets let through, a per-try step
  key, panics not caught. Each one failed.

### D2. Fuzzing

`fuzz/` holds four cargo-fuzz targets: stored envelopes, `cerebra:run` input, the module scanner
and generator names (fuzz/README.md). They need crate-private parsers, which
`cerebra::__fuzz` exposes only under `cfg(fuzzing)`, the flag `cargo fuzz` sets. It is never in
a normal build, the API or coverage, and `unexpected_cfgs` knows the flag. The crate is a
workspace of its own, excluded from the root one. CI builds the targets and runs each for 20
seconds on nightly with `continue-on-error`.

The `modules` target found a real bug in its first minute. The scanner read a file's leading
shebang line (`#!`, not followed by `[`) as code, so a `/*` or a `"` in it opened a comment or a
string that never ended, and every module after it was lost: a second `make:*` run would have
declared the same module again. A shebang line is now blanked before scanning, at the same
offsets (`modules::without_shebang`), with a regression test. Its "an inserted module is found
again" invariant applies to files that parse (`syn`), since an unclosed brace has no top level
to keep. LeakSanitizer is off for the targets (`ASAN_OPTIONS=detect_leaks=0`): `envelope` keeps
its application in a static.

### D3. Generators never write outside the crate

`tests/generator_paths.rs` tries traversal names, domains, roots and models, absolute paths, a
NUL, non-ASCII names, keywords, `#[path]` leaving the crate (also inside an inline module), and
symbolic links: a kind directory, `tests/`, `src/`, the crate root file, a module file, and a
dangling link planted at the destination. Each is refused, and nothing in the crate or outside
it changes. A unit property (`make.rs`) shows that any accepted name or path segment is a plain
identifier. The generators held already; these are regression tests. The audit's residual local
TOCTOU between the preflight and the write (I4) is accepted: the generators run as the
developer, on their own checkout.

### D4. Data quality

`tests/data_quality.rs`:

- **Validation**: an order with any subset of broken fields is rejected with exactly those
  fields by every entry point (`run`, a standalone action, a queued dispatch, a queued
  procedure, a durable start, `cerebra:run`). Nothing runs or is sent. As in Laravel, a rule
  other than `required` skips an empty value: a field that must be filled needs `required`.
- **Boundaries**: `cerebra:run` input and a stored job decode strictly. There is no coercion
  between types (`"5"` and `5.0` aren't an `i64`); a missing field is named; a wrong value is
  never quoted. An unknown field is ignored, as serde does by default, so a job queued by a
  newer deploy still restores. `cerebra:run`'s typed answers: a bool is
  `true/yes/y/1/on` or `false/no/n/0/off` in any case, and anything else is asked again. Before
  this, `Yes` on a sensitive bool field was silently read as `false`.
- **Atomicity**: for random skips and failure points (in a nested procedure, and after the
  commit), a sync procedure keeps all its writes or none, and pushes its queued job only when
  it committed. When the application's own after-commit work fails first, Laravel stops the
  remaining callbacks, so the job may not be pushed; the run reports it
  (`ProcedureError { committed: true }`).
- **Exactly once**: for random failure schedules, and an outage fixed by `workflow:retry`, each
  external effect of a durable run, keyed by its step key at an idempotent "gateway", happens
  once. Its final payload equals a sync run's. A first version counted rows in the step's own
  transaction and so tested rollback, not the key; the sabotage check caught it.
- **Round trips**: generated payloads restore unchanged from the real `jobs`, `workflow_runs`
  and `workflow_steps` rows.

### D5. Supply chain

`cargo deny check` (`deny.toml`) gates advisories (RustSec, yanked crates), licenses (permissive
only), bans (wildcards; duplicates only warn, as Laravel Rust's tree has many) and sources
(crates.io only). It runs in CI. cargo-deny was chosen over cargo-audit because it checks the
same advisory database and also licenses, bans and sources, in one tool. The first run found
a yanked `pin-project-lite`, now updated. Both crates `#![forbid(unsafe_code)]`, besides the
workspace lint, so they forbid it when built alone.

### D6. Envelopes open only when Cerebra restores what it stored (audit H1, L3)

**H1 (high).** Any deserialization of a sensitive wrapper opened an envelope, an HTTP body
included. Anyone holding a ciphertext from a jobs or workflow row could make the server use the
plaintext, and read it back through a validation rule (the audit recovered a PIN in 10,000
guesses).

- `Stored::deserialize` now marks a thread-local trusted scope (deserializing is synchronous,
  so the scope can't leak across tasks). Envelopes are opened only inside it.
- Anywhere else, an envelope is refused as a reserved key, never decrypted; plain values are
  accepted as before. Regression tests go through a JSON route, a form route and
  `cerebra:run` (`tests/audit.rs`).
- **Strict restore (L3).** Inside the scope, a plain value where an envelope belongs is
  refused, so a stored secret can't be replaced without the key. Cerebra has always stored
  envelopes, so only a row changed outside Cerebra is affected. Brain's legacy case of plain
  values in old jobs doesn't exist here (`a_plain_secret_in_a_job_row_is_refused`).
- **The job row's `step_key`** is `skip_deserializing`: a forged key could make a gateway take
  a new call for a repeat.
- **Not done: binding an envelope to its field or payload type.** serde gives a value no path,
  so binding needs a path-tracking deserializer, and type names change when a module moves,
  which would strand every queued job and durable run. The residual risk needs write access to
  the jobs or workflow tables, which already allows replacing the job, and is pinned by
  `an_envelope_moved_between_payloads_still_opens`. An optional secret whose key is damaged is
  absent, so restores as `None`: a secret can be dropped that way, never replaced.

### D7. Panics are errors (audit M1)

A panic in a queued action, a dispatched procedure or a `failed` hook reached Laravel's
worker, which stored its message, unredacted, in `failed_jobs`, and no `ActionError` was
announced. The durable driver's `Caught` now lives in `caught.rs` and wraps every step call
(`runner::attempt`), a queued action's work, and a `failed` hook. A panic becomes the error "the
step panicked: …" and follows the error path: rollback, `ActionError`, `ProcedureError`,
redaction. A sync `run` returns that error instead of unwinding into the caller.

- **Residual:** Rust's default panic hook still prints the raw message to stderr before
  `catch_unwind` sees it. Hooks are process-global, so this is the application's choice:
  install one with `std::panic::set_hook`, or keep stderr out of shared logs.

### D8. One matcher for redaction (audit M2, M3, L1, L4)

`Secrets::redact` is rewritten (`sensitive/secrets.rs`):

- **One Aho-Corasick matcher** per set of secrets, built on first use. It's a contiguous NFA:
  the DFA the crate picks for a few patterns grew with their length times the alphabet, and
  one long secret took tens of seconds to build. That was a denial of service in its own
  right, found by the property tests.
- **Renderings (M2).** Each secret is matched as `{:?}`, JSON and `escape_default` quote it; in
  NFC, NFD and NFKC; upper and lower case; and in any ASCII case. The walker also records an
  `f32` widened to `f64`, exponent forms, and hex (`0x…` always, bare hex when as long as the
  decimal form, so `10` doesn't redact every `a`).
- **Overlaps (L1).** Every byte any match covers is hidden, and each run of hidden bytes
  becomes one marker; adjacent secrets now give one marker rather than two.
- **Idempotent (L4).** Markers already in a message are copied through and never scanned
  (`[redacted]` can't form across a boundary: it has no self-overlap), so redacting twice
  changes nothing.
- **Cost (M3).** `merge` deduplicates, so a run's set stays the size of its distinct secrets.
  Past 10,000 secrets, 4 MiB of secrets, or 8 matches per byte of message, the message is
  withheld: fail closed. The audit's 150,000-secret case now costs nothing; 2,000 secrets
  over 1,000 messages fit the budget (`redacting_a_422_stays_within_budget`).
- The property tests build thousands of matchers, so `aho-corasick`, `unicode-normalization` and
  `proptest` are optimized in debug builds (`.cargo/config.toml`). They're not in
  `Cargo.toml`, whose profiles trybuild copies and can't parse.
- **Field names (L2).** The field names of a 422 are redacted like its messages: a map keyed by a
  secret names its entries after the key.

### D9. The audit's reproductions are regression tests

Every scratch reproduction is inverted: `tests/audit.rs` (H1, L2, L3, M2, L1, L4, M3),
`tests/panics.rs` (M1) and `tests/generator_paths.rs` (I4). `tests/leak_sweep.rs` is the
cross-sink sweep. It sends one payload, with secrets in every shape, through a sync run, a
panicking queued action on a real worker, a failing dispatched procedure, a failing durable
run, a JSON and a browser 422, and `cerebra:run`. Then it searches every sink for every
secret's raw, `{:?}`, JSON and upper-case forms: the database file's bytes (journal included),
the log with `CEREBRA_LOG_ENABLED`, every event, the responses, the session and the run
history. Removing the panic catch makes it fail.

The informational items: I1, a debounce digest is now keyed by an HKDF-SHA256 subkey of
`APP_KEY` (`cerebra:debounce:v1`, checked against RFC 5869), not by the key itself; I3,
`SensitiveString::ct_eq` compares in constant time for a given length, and the docs say
`PartialEq` isn't constant-time; I5, `history.json` is written 0600 through a temporary file
and a rename. I2, I6, I8 and I9 needed nothing. I7's raw-error boundary of a sync `run` is by
design (ADR 0002 D7).

### D10. AI-friendliness

- **A skill** (`crates/cerebra/skills/cerebra/SKILL.md`, `references/macros.md`), in the format of
  Laravel Rust's own `.agents/skills/*`: choosing a procedure, an action or a query; every
  macro option; sensitive data; queued against durable; testing; a table of compile errors
  and their fixes; do and don't.
- **`cerebra:install`** copies the skill into `.agents/skills/cerebra/` and keeps a Cerebra
  section in the application's `AGENTS.md` between markers, replacing it on the next run;
  unchanged files are left alone. Tested, and dogfooded on `examples/cerebra-todo`.
- **`cerebra:show --json`** prints the whole registry: procedures with their ordered steps
  (kind, `run_if`), payload fields, sensitive keys, queue and durable options, and module
  paths; actions; queries. It carries a versioned schema, `"schema": "cerebra.registry/1"`,
  documented in `docs/ai/reference.md`: fields may be added within a version, anything else takes
  a new one. It's golden-tested (`tests/golden/show.json`).
- **`llms.txt`** at the root and **`docs/ai/reference.md`**, an API cheat sheet an agent reads in one
  go.
- **Error messages** say what to write: an action that isn't `async` gets the signature to use,
  an option-less macro shows its bare form, and an unknown option points at the reference.
  `steps!` with the wrong payload is rustc's own type error, which a macro can't reword; the
  skill's table explains it.
- `AGENTS.md` lists the exact gates and where everything lives.

### D11. The CRAP gate

crap4j's score per function, `complexity² × (1 − coverage)³ + complexity`, gated at 30 for
`crates/cerebra/src/**` and `crates/cerebra-macros/src/**` (docs/crap.md). `tools/crap` (a
workspace member, unpublished, excluded from the coverage figure like `examples/`) counts
McCabe complexity with `syn`, and reads line coverage from the `lcov.info` the coverage step
writes, so the suite runs once. Each counting rule has a fixture test. A file the lcov doesn't
have (not compiled into the tests) is reported, not gated. Clippy's `cognitive_complexity` is
on at 20 and `too_many_lines` at 100 (`clippy.toml`). 80 lines flagged `quote!` templates,
whose length is text, not logic. The derive's field walk was split
(`payload::struct_fields`, `payload::enum_fields`); five tests made of one assertion per case
allow `cognitive_complexity`, with that reason. The gate's results and any further splits are
listed below.

**The gate at this batch.** 601 functions, 465 gated, none over 30, so no split was needed for
the gate itself. The riskiest gated functions are fully covered, so each scores its
complexity:

| CRAP | Function |
| --- | --- |
| 29 | `console/modules.rs` `scan`: the generators' hand-written Rust scanner |
| 17 | `cerebra-macros/src/schema.rs` `fields` |
| 15 | `cerebra-macros/src/action.rs` `Queuing::new`, `console/make.rs` `generate`, `console/run.rs` `ask` |

`scan` is one decision away from the threshold: the next change to it splits it (by token
kind: comments and literals, attributes, `mod` items) before adding a branch. Above 30, only
report-only code: `tools/crap` (its argument parser), and `examples/cerebra-todo`, whose
functions have no coverage data in the workspace's lcov.

## Consequences

- Restoring stored data is stricter, and input can never carry an envelope. Nothing is
  deployed, so no data is affected (ADR 0011's rule).
- Redaction hides more: other cases and renderings, overlapping secrets as one run, and
  withheld messages past the caps.
- A panic in a step is an error everywhere, including a sync `run`.
- CI gains cargo-deny, the CRAP gate and a non-blocking fuzz job.
