# ADR 0002: Sensitive data (Phase 2)

> **Renamed since:** Cerebra's *workflows* are now *procedures* ([ADR 0011](0011-rename-procedure.md)).
> This ADR keeps the old names as history: read `Workflow` as `Procedure`, `#[cerebra::workflow]`
> as `#[cerebra::procedure]`, and a durable workflow's `<Name>Durable` adapter as `<Name>Workflow`.

- **Status:** Proposed (Phase 2 output, revised after the independent review, waiting for
  maintainer review)
- **Date:** 2026-12-01
- **Laravel Rust version:** `=0.1.4`
- **Builds on:** [ADR 0001](0001-design.md) (Q3: `Newtype` rejects generics) and
  [ADR 0003](0003-core-runtime.md) (events, runner). The number was reserved for this record
  before 0003 was written.
- **Revised:** after `.reference/codex/review-phase2.md` (verdict "fix-first"). D2–D7 changed.
  See "Review resolutions" for each finding.

## Context

PHP Brain marks payload keys sensitive with `#[Sensitive('password', 'credit_card')]` on a
workflow or action class. It wraps those values in `SensitiveValue`, which:

- redacts its string cast, JSON, `var_dump` and `print_r`;
- encrypts itself when serialized for the queue;
- feeds `SensitiveValue::redact($message, $payload)`, which scrubs error messages in events.

Keys declared on a workflow are inherited by its actions and nested workflows.

The maintainer decided on **option A** from ADR 0001 Q3: concrete, validatable types,
`SensitiveString` plus other `Newtype`-derived concrete types as needed, and a generic
`Sensitive<T>` only for values that aren't validated.

## Decisions

### D1. Two types, redacting by construction

| Type | For | Validation |
|---|---|---|
| `cerebra::SensitiveString` | Strings: passwords, tokens, card numbers | Derives `laravel::Newtype`, so `#[validate(required, min_length(8))]` runs against the real value |
| `cerebra::Sensitive<T>` | Anything else (structs, lists, numbers) | None. `Newtype` can't be generic, and `Validate` rejects non-form field types, so a payload holding one opts out with `#[payload(no_validate)]` (D3) |

Both types behave the same way:

- `Debug`, `{:#?}` and `Display` print `[redacted]` (`cerebra::REDACTED`), so `{:?}`,
  `tracing` fields and `panic!` messages can't leak them.
- `Serialize` always writes `"[redacted]"` for every serializer except Cerebra's own (D4).
- `expose()` is the only read, which makes secret reads easy to audit.

Assigning a new value keeps it sensitive, because the field's type is what's sensitive.
Only `SensitiveString` ships as a validatable type; more concrete `Newtype` types can be
added when a real need appears.

### D2. `#[sensitive]`, inherited keys, and enums

A workflow and its actions share **one payload type**, so keys declared on the payload are
inherited by every workflow, action and nested workflow that uses it. Brain's F1 holds by
construction. `Payload::sensitive_keys()` and the registry (`ActionInfo::sensitive`,
`WorkflowInfo::sensitive`) list them, which covers Brain's F6 "brain map".

A field is a key when its type is `SensitiveString` or `Sensitive<..>` (also inside
`Option`, `Vec` or `Box`; detected syntactically), or when it is marked `#[sensitive]`.
These rules apply to **struct fields and to the fields of every enum variant**. Enum keys
are written `Variant.field`, or `Variant.0` for tuple variants. Unions are rejected.

A marked field's type must implement `cerebra::Redacted`, which is **sealed**. It is
implemented only for `SensitiveString`, `Sensitive<T>`, and `Option`, `Vec` or `Box` of
them, so a custom type can't claim to be redacted without supporting collection and
storage (D4, D5); wrap it in `Sensitive<T>` instead. A plain `String` marked
`#[sensitive]`, in a struct or in an enum variant, is a compile error that says "a
`#[sensitive]` field of type `String` would show its value"
(`tests/ui/payload_sensitive_plain_type.rs`, `tests/ui/payload_enum_sensitive_plain_type.rs`).

### D3. What `#[derive(cerebra::Payload)]` generates

- **`validate()`**, via `laravel::validation::Validate`. `#[payload(no_validate)]` drops this,
  which is needed for payloads holding a `Sensitive<T>`.
- **`snapshot()`**: the payload as JSON with every sensitive value `[redacted]`, for lifecycle
  diagnostics only. A snapshot can't be restored; replayable or queued data uses `Stored<P>`
  (D5).
- **`sensitive_keys()`** (D2).
- **A hidden `__secrets()`.** It walks the whole payload (D4), and then visits **every
  sensitive field explicitly**, so `#[serde(skip_serializing)]` on a sensitive field can't hide
  its value from message redaction.
- **It requires `serde::Serialize`.** A payload without serialization can still write
  `impl cerebra::Payload for X {}`; its snapshot is `null` and it has no secrets.

### D4. One serializer, an explicit handshake, a frame per walk

The first version switched serialization behaviour with a thread-wide mode. Any `serde_json`
call made while that mode was "expose" or "collect", such as one inside a user's serde hook,
saw plaintext (review blocker 2). It is replaced by:

- **An explicit handshake.** A sensitive wrapper serializes as the newtype struct
  `"$cerebra::Sensitive"` around a `Hidden` value. `Hidden` writes its real value **only if it
  receives a one-shot token**. Cerebra's own serializer, the `Walker`, sets that token
  immediately before calling the wrapper, and the wrapper takes it on entry. A fresh
  `serde_json` call from inside a hook, even in the middle of a walk, finds no token and gets
  `"[redacted]"`. `Stored` uses a second token, so the walker treats a `Stored<P>` field as
  the payload it holds.
- **One walker, three policies:**

  | Policy | A sensitive value becomes |
  |---|---|
  | redact (snapshots) | `"[redacted]"` |
  | collect (`redact`, `__secrets`) | `"[redacted]"`; every string and number inside is recorded (floats also in their `Display` form, bytes as text) |
  | store (`Stored<P>`) | a versioned envelope (D5) |

- **A frame per walk.** Each walk owns its secret frame. A `cerebra::redact` started inside
  a hook during another walk can't erase the outer one's secrets.
- **Errors don't stop collection.** A sibling whose serializer fails becomes `null`, and the
  other fields are still visited. A failure **inside** a sensitive value, or in the payload's
  own `Serialize`, makes the collection incomplete. Messages are then **withheld**
  (`cerebra::WITHHELD`) instead of redacted with a partial list.
- **Redaction is one pass.** At each position the longest matching secret is replaced, and
  a replacement is never scanned again: with the secrets `very-private` and `redacted`, the
  output is `[redacted]`, not `[[redacted]]`. This ports Brain's longest-first redaction.

### D5. Encrypted at rest: `cerebra::Stored<T>`, versioned envelopes

Laravel's queue and workflow store serialize with plain `serde_json` and don't encrypt
(ADR 0001, Codex §4). `Stored<T>` walks `T` with the store policy. **Each** sensitive value
becomes its own envelope:

```json
{ "$cerebra_sensitive": 1, "ciphertext": "<laravel::crypt::encrypt of its plain JSON>" }
```

That's `APP_KEY` and the configured cipher; decryption also tries `APP_PREVIOUS_KEYS`.
Wrappers nested inside a secret get envelopes of their own, and an envelope's decrypted
contents are used **verbatim**. So a nested `SensitiveString` whose value is literally
`"[redacted]"`, or a `Sensitive<Value>` holding an envelope-shaped object, round-trips
exactly. Public fields stay readable.

Deserializing a sensitive value accepts three shapes:

- **An envelope:** it must be exactly version 1 with a string ciphertext, or it fails.
- **A plain value:** accepted. That covers HTTP input and Brain's `314e947` (values queued
  before encryption).
- **The literal `"[redacted]"`:** refused, so a payload that went through plain JSON can't
  silently restore `[redacted]` as a password.

Failures are explicit and never fall back to plaintext:

- outside the application ("needs the application (its APP_KEY)");
- with an unusable key;
- with a tampered or malformed envelope;
- with a value JSON can't hold.

No error message quotes the input.

`Stored<P>` is for queued jobs and durable inputs **and step outputs** (Phases 3 and 4).
`snapshot()` is for diagnostics only (PLAN.md, Phase 4).

### D6. Events and Cerebra's own errors: redacted with every value seen

- **Action events** carry `payload`, the redacted snapshot at that moment.
- **`ActionError.message`** is redacted with the payload's secrets **before and after** the
  step, plus every secret the run has seen. An action that swaps in a new token and then
  reports the old one is still redacted.
- **`WorkflowError.message`** is redacted with every value the payload held during the run.
  Steps record their before and after secrets in a run-wide set, shared with nested runs.
  That includes an `after_commit` callback that captured a token replaced by an earlier
  step.
- **`InvalidPayload`** is rebuilt with every validation message redacted, keeping field
  names and the form. A custom rule may quote the value it rejects. Laravel passes the
  projected field to custom rules
  (`laravel-rust-http-0.1.4/src/validation/mod.rs`).

The caller of `run` still gets an action's original error (ADR 0003 D8). Redaction is by
value, the same contract as Brain: a credential that isn't modelled as
`SensitiveString`/`Sensitive<T>` can appear in a message.

### D7. Secondary diagnostics, and the raw-error boundary

- **Listener failures.** When a lifecycle listener fails after the run already has an error
  to return (an `ActionError`/`WorkflowError` listener, or a `WorkflowProcessed` listener
  next to an after-commit failure), Cerebra reports it with `laravel::report`. The report is
  a fresh error holding only the **redacted** message and the original status; the original
  error and its causes are dropped, because causes can hold more
  (`a_failing_error_listener_is_reported_redacted`).
- **The raw-error boundary.** The original, unredacted error is returned to the synchronous
  caller of `run` or `action::run`. Logging it is the caller's decision. **Phases 3 and 4
  adapters must not hand that original error to Laravel's queue worker or workflow engine.**
  Laravel persists it in `failed_jobs.exception` and in the workflow run's error
  (`laravel-rust-queue-0.1.4/src/queue/worker.rs`,
  `laravel-rust-workflow-0.1.4/src/workflow/advance.rs`). The generated wrappers will return a
  redacted error with the original status. Until then, anyone writing a manual `#[job]` or
  `#[workflow]` around Cerebra must do the same.
- **`ValidationError::Failed`** (a rule that couldn't run) is returned unchanged, like an
  action's error. Cerebra emits no event for it.

## Known limitations

These are documented rather than fixed in v1. Each one says why.

1. **`SensitiveString` as a route parameter or query binding uses the real value.**
   `#[derive(laravel::Newtype)]` is the only public way to make a field validatable
   (`Project` is `__private`), and it also generates `RouteParam` and SQL binding impls that
   use the inner value (`laravel-rust-database-macros-0.1.4/src/binding.rs`). Passing the
   wrapper to `route!` puts the token into the URL; binding it in `db::query!` writes it as
   text. They are explicit uses, documented on the type, and pinned by
   `route_parameters_use_the_real_value_as_documented`, so a change is noticed. The
   alternative would be a non-validatable type, which reverses decision D1. Re-examined in
   [ADR 0009](0009-v2-console-sensitive.md) D4: still not possible without Laravel's
   private API.
2. **Map keys inside a secret are secrets too**, and keys that aren't strings, numbers or
   booleans are refused by storage, as `serde_json` refuses them.
3. **Short sensitive values redact every occurrence.** A `Sensitive<u8>` of `1` replaces
   every `1` in a message, as Brain does. Prefer modelling such values so they aren't secret,
   or accept it.
4. **A public input object containing the key `$cerebra_sensitive` is read as an envelope**
   (and fails to decrypt). The key is reserved. Inside `Stored`, nested values always have
   their own envelopes, so stored data never collides.
5. ~~**`#[serde(skip_serializing)]` on a sensitive field of a nested struct isn't seen.**~~
   Fixed by [ADR 0009](0009-v2-console-sensitive.md) D5 for a nested struct that derives
   `cerebra::Payload` (directly, or in an `Option`, `Vec` or `Box`): the outer payload
   collects it through its `__secrets`. A nested struct without the derive is still only
   reached through serialization.
6. **`u128`/`i128` beyond 64 bits** rely on `serde_json`'s `arbitrary_precision`, which
   Laravel enables. A secret is stored exactly as `serde_json` would store it.

## Port coverage of Brain's fix commits

`.reference/brain-commits/` holds the two commits:

| Commit | Change | Cerebra |
|---|---|---|
| `314e947` | Read `SensitiveValue` jobs queued before encryption (legacy plain property) | Plain values deserialize (D5). `plain_values_deserialize`, and `a_job_queued_before_encryption_still_runs` (a real `jobs` row with plaintext, run by `queue:work`) |
| `f2871b4` | Merge parent keys into nested flows; wrap upfront with every action's keys, so earlier, skipped and cancelled events and validation errors are redacted (F1, F2, F3) | Keys on the payload type (D2): `a_nested_workflow_redacts_with_the_same_keys`, `cancelled_and_earlier_events_are_redacted`, `a_validation_failure_never_shows_the_value` |
| | Validate against the unwrapped copy | `rules_validate_the_real_value` (`Newtype` projection) |
| | Encrypt on serialization; queued jobs never store plaintext (F4) | D5: `stored_payloads_encrypt_each_sensitive_value`, the real `jobs` / `workflow_runs` / `workflow_steps` rows, tamper, `APP_PREVIOUS_KEYS` |
| | Hide the value from `VarDumper` / `print_r` (F5) | `sensitive_values_never_show_themselves` (`{:?}`, `{:#?}`) |
| | Inherit `#[Sensitive]` from parent classes; dot-notation keys (F6, F11) | Types and nested structs (D2): `nested_sensitive_fields_are_redacted_in_snapshots`, `nested_input_reaches_the_action_and_stays_redacted` |
| | Redact exception messages in event meta and the finalize middleware (F10) | D6: `error_messages_in_events_are_redacted`, `a_standalone_action_error_is_redacted` |
| | `brain:run`: hidden prompts, F7 result tables, F8 workflow-level flags, F9 rerun preview, F10 run error message | **Phase 6** (`cerebra:run`): the registry exposes the keys and `redact` is ready. Tracked in PLAN.md Phase 6 |

**F2 is an intentional behaviour difference.** In PHP, validation runs inside the flow and
fires an `Error` event whose payload must be redacted. In Cerebra, validation runs **before**
the first step (ADR 0003 D2), so no event fires at all, and the 422 itself must not show the
value. `a_validation_failure_never_shows_the_value` checks the status, the field and the
absence of the value, for both entry points.

## Review resolutions

| Finding | Resolution |
|---|---|
| Blocker: `#[sensitive]` on enum variants bypassed the type check | **Fixed** (D2): every variant is checked, keyed and collected; UI test for a plain marked field; positive test `enum_payloads_redact_every_variant` |
| Blocker: re-entrant serialization during collection or encryption emitted plaintext | **Fixed** (D4): explicit one-shot handshake, no thread-wide mode; `a_serde_hook_never_sees_plaintext` |
| Major: replaced values leaked in error events | **Fixed** (D6): before, after and run-wide union; `both_error_events_hide_a_replaced_token`, `a_committed_follow_up_hides_an_earlier_token` |
| Major: serde could omit secrets (`skip_serializing`, failing siblings, custom `Redacted`) | **Fixed** (D3, D4): explicit field collection, error-tolerant walking with a withheld fallback, sealed `Redacted`; `skipped_fields_and_failing_siblings_are_still_collected`, `an_incomplete_collection_withholds_the_message`, `a_failing_payload_serializer_withholds_messages` |
| Major: nested collector calls erased the outer collection; nested `Stored` | **Fixed** (D4): a frame per walk; `Stored` transparent inside diagnostics; `a_nested_redaction_keeps_the_outer_secrets`, `a_stored_field_is_redacted_not_encrypted_in_diagnostics`, `a_stored_field_is_stored_once` |
| Major: custom validation messages exposed the value | **Fixed** (D6): scrubbed `InvalidPayload`; `custom_rule_messages_are_scrubbed` |
| Major: raw secondary listener errors; storage covers payloads only | **Fixed** for listener errors (D7, `a_failing_error_listener_is_reported_redacted`). **Documented** raw-error boundary for Phase 3/4 adapters (D7, PLAN.md) |
| Major: nested ciphertext didn't round-trip; unversioned envelope | **Fixed** (D5): per-wrapper versioned envelopes, verbatim contents; `nested_wrappers_round_trip_verbatim`, `a_tampered_or_malformed_envelope_fails` |
| Minor: float `Display` form | **Fixed** (D4): `a_float_is_redacted_in_its_display_form` |
| Minor: markers re-scanned | **Fixed** (D4): `a_replacement_is_never_rescanned` |
| Minor: `Newtype` `RouteParam` and DB bindings | **Documented** (Known limitation 1, rustdoc on `SensitiveString`), pinned by a test |
| Minor: PLAN wording | **Fixed**: `Stored<P>` for durable inputs and step outputs; `snapshot()` for diagnostics only |
| Test gap: F4 real rows | **Fixed**: exact envelopes at each sensitive field, public fields, independent decryption, restore from the row, tampered real ciphertext, `APP_PREVIOUS_KEYS`, legacy row through `queue:work`, encrypted step output in `workflow_steps` and its replay |
| Test gap: F2, F11 | **Fixed**: F2 recorded as intentional (above) with a stricter test; F11 with nested plain input run through an action |
| Test gap: pooled events, partial tracing | **Fixed**: per-run outcomes and event counts; tracing asserts the public field, the card, the structured payload and the password |

Against the fixed code, the review's probe crate passes 10 of 11. The enum probe now fails
to compile, as intended. The remaining failure is the route-parameter probe: Known
limitation 1.

## Consequences

- Payloads that derive `cerebra::Payload` must also derive `Serialize`.
- A payload with a generic `Sensitive<T>` can't have `#[validate]` rules (the cost of
  option A).
- Every queued or durable payload, input or step output, must be `Stored<P>`. Generated
  wrappers in Phases 3 and 4 must also redact the errors they hand to Laravel.
- Each step collects the payload's secrets before and after it runs (two walks); a snapshot
  costs one walk per event.
