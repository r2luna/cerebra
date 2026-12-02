# ADR 0009: v2 console and sensitive-data follow-ups (batch 2)

> **Renamed since:** Cerebra's *workflows* are now *procedures* ([ADR 0011](0011-rename-procedure.md)).
> This ADR keeps the old names as history: read `Workflow` as `Procedure`, `#[cerebra::workflow]`
> as `#[cerebra::procedure]`, and a durable workflow's `<Name>Durable` adapter as `<Name>Workflow`.

- **Status:** Proposed (v2 batch 2 output, revised after the independent review, waiting for
  maintainer review)
- **Date:** 2026-12-02
- **Laravel Rust version:** `=0.1.4`
- **Builds on:** [ADR 0007](0007-console.md) (generators, `cerebra:show`, `cerebra:run`),
  [ADR 0002](0002-sensitive.md) (D1 `SensitiveString`, D3 explicit collection, known
  limitations 1 and 5).

## Context

PLAN.md "Next steps / v2" listed five console and sensitive-data items:

1. `cerebra:show` doesn't port Brain's grouping by subdirectory.
2. The generators refuse custom `#[path]` and inline module layouts.
3. `cerebra:run` doesn't port Brain's model search (`PropertyInput::promptModel`).
4. A `SensitiveString` route parameter or query binding uses the real value (ADR 0002
   limitation 1).
5. `#[serde(skip_serializing)]` on a sensitive field of a nested struct isn't collected (ADR
   0002 limitation 5).

The maintainer was away; every decision below was taken without them and is open to review.

## Decisions

### D1. `cerebra:show` groups by subdirectory

Brain's `BrainMap` gives each item a `group`, the directory between its kind directory and its
file (`getRelativePath()`), and `Printer::renderGroupedItems` prints a domain's ungrouped items
first, then each group under its label, as a tree.

- **A group comes from the module path** (`show::group_of`), as domains do (ADR 0007 D3): the
  modules between the item's own kind directory and the item. The kind directory is the last
  module named after the item's kind (`queries` for a query), so a root or a domain named like
  another kind, such as `CEREBRA_ROOT=actions` above `queries`, isn't taken for it (review
  minor; domains use the same boundary). Rust has modules, not
  files, so "its file" is decided by name: **the last module is the item's file when it is
  named after the item** (`snake_case` of a workflow's name), as the generators write it.
  So `actions/refunds/partial_refund.rs` is in `refunds`, `actions/charge.rs` holding
  `charge` is in no group, and an action of `actions/refunds.rs` that isn't named `refunds`
  is in `refunds`. The last case differs from Brain, which has one class per file: a Rust
  file that holds several items is a group of them. Nested directories join with `/`
  (`ADMIN/USERS`).
- **Rendering is Brain's**, ported line for line and checked against `PrinterTest`'s three
  grouping cases (`brain_s_groups_*`): ungrouped items first, closing the tree only when there
  is no group; a blank line before the groups and between them; each group's label (indented
  with domains on) and its items as a closed tree. Labels are upper case with `_` as spaces.
- **Groups are sorted by name.** Brain keeps their first-seen order, which in Cerebra would be
  the `inventory` registration order, which depends on linking.
- **The filters are unchanged.** `--domain` still selects domains; `--filter` and the kind
  options filter items before grouping, as Brain does.

### D2. The generators follow `#[path]` and inline modules

ADR 0007 D2 refused a parent module declared inline or with `#[path]`, because a file written
under it might not be part of the crate. The generators now resolve the module tree as rustc
does, and write where rustc will look.

**Rules, verified on a scratch crate with rustc 1.99** before writing any code:

- `mod x;` is `x.rs` or `x/mod.rs` in the parent's module directory (as before).
- `#[path = "p"] mod x;` outside an inline module is `p` relative to **the directory of the
  file that declares it**, for a `mod.rs`-style file and for a `foo.rs` file alike. The
  children of a module loaded with `#[path]` sit **next to that file**: rustc treats it as a
  `mod.rs`-style file.
- `mod x { .. }` keeps its children inline: their files are under the module directory
  joined with `x`; for a `foo.rs` file, that directory is `foo/`.
- `#[path = "p"]` inside an inline module is relative to that module directory.

**The walk** (`make::declarations` and `descend`) keeps a cursor: the file being read, the
inline modules within it, and the module directory. For each segment of the destination it
finds the declaration in the current scope, inserts `pub mod <segment>;` if it is missing,
and moves on: into the declared file, into the inline block, or to the `#[path]` target.
Several declarations in one file are planned as one edit, so the all-or-nothing plan of ADR
0007 D2 still holds.

**The scanner** (`console/modules.rs`) isn't a Rust parser. It skips comments (nested),
strings, raw strings, byte strings and character literals, matches braces, reads attributes
and records each `mod name;` / `mod name { .. }` whose enclosing braces are all inline modules,
with the `#[path]` before it (a plain string without escapes, or a raw string `r".."` /
`r#".."#`; anything else is "unknown" and refused), and the item's span: from its first outer
attribute or doc comment (`///`, `/** */`), else its first word, to its `;` or closing `}`. A `mod` inside a function, an `impl` or a macro body isn't
a module of the file's tree and isn't recorded. Using `syn` was considered: it would add a
runtime dependency to `cerebra` for one command, and `syn` doesn't keep the byte positions an
edit needs without `proc-macro2`'s `span-locations`.

**Inserting** keeps ADR 0007's rules (alphabetical within the last run of `mod name;` items,
else at the end of the scope), per scope, using the items' spans: the new line goes **before a
whole item, attributes and doc comments included, or after one**, so it can never take over an
attribute, whether multi-line, separated by a blank line, or a doc comment (review major; the
first version looked only at the previous line). Runs are items whose spans follow each other
line by line. An inline module's declaration is indented like its block; a one-line block
(`mod x {}`) is opened onto its own lines.

**`#[path]` on an inline module** (`#[path = "relocated"] mod logic { .. }`) sets the module's
directory, resolved like a file module's `#[path]`: relative to the declaring file's directory
at the top level, to the module directory inside another inline module (review major;
verified with rustc for `lib.rs`, a `foo.rs` file and a nested inline module).

**Symbolic links.** Paths are first normalized lexically (`..` may not leave the crate). Then,
before anything is written, every planned creation and edit is resolved through its deepest
existing ancestor with `canonicalize` and must stay under the crate's canonical directory
(`make::resolves_inside`). A `#[path = "shared/logic.rs"]` where `src/shared` links to a sibling
checkout is refused with `MakeError::Outside`, and nothing is written there or in the crate
(review major).

**Still refused**, each with the reason in the error and nothing written:

- a module declared more than once in one scope, as `#[cfg]` variants are: which file holds it
  depends on the build;
- a `#[cfg_attr(.., path = ..)]` module, or a `#[path]` that isn't a plain or raw string
  literal, which the scanner doesn't read, on a file module or an inline one;
- a `#[path]` that leaves the crate's directory, or is absolute, and a destination that
  resolves outside it through a symbolic link;
- a new module whose name is already declared inline, or at a `#[path]` (the file exists).

**Proof that the result compiles:** the golden crate of `tests/generated.rs` now starts with
`#[path = "custom/logic_root.rs"] pub mod logic;` and an inline `pub mod inline_app { }`, and
generates into both (`CEREBRA_ROOT=logic make:action archive_order --test`,
`CEREBRA_ROOT=inline_app make:query open_orders`), and into an inline module with `#[path]`
(`#[path = "elsewhere"] pub mod moved {}`, `CEREBRA_ROOT=moved make:action ship_order`, whose
files land in `src/elsewhere/`). The test crate compiles the generated tree
through its `lib.rs`, so a file the generator put where rustc doesn't look fails the build, and
the generated test for `archive_order` runs with the others.

`domains()` (the prompt's suggestions) still lists directories under the root, so a domain
under a `#[path]` module elsewhere isn't suggested; typing it works.

### D3. `cerebra:run` picks a model's key by searching

Brain's `promptModel` runs Laravel Prompts' `search()` over the model's display column
(`name`, `title` or `email`, else the key), `like %term%`, ten rows, and stores the chosen id.

**Feasible in Laravel Rust 0.1.4**, with public APIs only:

- `#[laravel::model::model]` structs implement `laravel::model::Model`, whose `META` gives
  the column names (`Meta::columns`, `Field::name`), the key column (`Meta::key`,
  `Column::name`, `Column::get`) and each column's value (`Field::value`, a `db::Value`)
  (`laravel-rust-database-0.1.4/src/model/mod.rs`). `ModelKey` is `Display + Serialize`.
- The model's `query()` is an inherent function the model macro generates, returning a
  `db::Builder<M>` with `filter`, `limit` and `get` (`model-macros/src/model.rs`;
  `database/src/db/builder.rs`); `db::col(..).like(..)` builds the condition. The generic
  `__query::<M>()` behind it is `#[doc(hidden)]`, so the derive calls `<User>::query()` at the
  concrete type and hands the builder to Cerebra's generic `search_model`.

**Design:**

- The field holds the key, as Brain's property holds the id:
  `#[payload(model = User)] pub user_id: i64`. A field-level `#[payload(..)]` reuses the derive's
  existing helper, so no new attribute name can clash with Laravel's `#[model]`. An unknown
  field option is a compile error naming `model = Model`.
- The derive generates a search function per marked field, and `FieldInfo::model` carries
  `registry::ModelInfo { name, search }`. The schema is a `const`, since it now holds function
  pointers.
- `cerebra:run` asks for a term, then offers the rows found (`Taylor (#1)`), or "Search
  again"; nothing found warns and asks again. Laravel Rust's console has `ask`, `choice` and
  static `autocomplete`, but **no live search prompt** (`laravel-rust-console-0.1.4/src/console/prompt.rs`),
  so the term and the choice are two steps. An optional field left empty isn't sent.
- The display column is guessed from the model's declared columns, not by asking the database
  schema as Brain does: the model's columns are the ones its rows have.
- The term is a `like` pattern, so `%` and `_` in it are wildcards, as in Brain.
- **Matching ignores case on every driver.** Laravel Rust's `like` is case-insensitive by
  design: `ILIKE` on PostgreSQL, `LIKE` with the default collations on MySQL and for ASCII on
  SQLite (`database/src/db/builder/expr.rs`, `like`). Brain's raw `LIKE` is case-sensitive on
  PostgreSQL only. Cerebra keeps Laravel's behaviour, the same on every driver, rather than
  emulate one driver's quirk; on PostgreSQL a search for `taylor` also finds `Taylor`, which
  counts toward the ten rows (review minor; `the_search_shows_ten_labelled_rows` searches in
  upper case).
- **A sensitive field can't use the picker** (review blocker). The term is echoed and the
  rows' keys are shown in the menu, so a key that is a secret would be printed. The derive
  refuses `#[payload(model = ..)]` on a sensitive field at compile time
  (`tests/ui/payload_sensitive_model.rs`), and `cerebra:run` sends any sensitive field, even
  with a hand-written schema, to the hidden prompt (`a_sensitive_model_field_is_entered_without_echo`).

### D4. `SensitiveString` keeps its route-parameter and query-binding impls

Re-examined, with the source:

- `#[derive(Validate)]` (and `#[laravel::input]`) project **every** non-skipped field through
  `laravel::validation::__private::Project`, and transform through `__private::TransformText`
  (`laravel-rust-validation-macros-0.1.4/src/validation/mod.rs`). There is no public field
  opt-out: `#[serde(skip)]` skips the field for deserialization too.
- Public derives implement `Project` four ways (`laravel-rust-database-macros-0.1.4/src/binding.rs`
  and the validation macros): `Newtype`, `Json`, `Enum` and `Validate` itself. Only `Newtype`
  projects **the original string**, with its text transforms; `Enum` is for fieldless enums and
  `Validate` projects a nested object. `#[derive(laravel::Newtype)]` also emits `Nullable`,
  `From<T> for db::Value`, `From<&T>`, `From<&&T>` and `Decode` **unconditionally**, and
  `RouteParam` when the inner type has it.
- **`db::Json` was checked** (review minor): its `Project` validates the value's serialization
  (`project_json`), and its bindings bind that serialization. For a redacting wrapper both are
  the redaction marker. Probed with a `Json` wrapper around a `SensitiveString` under
  `#[validate(min_length(20))]`: a 31-character token **fails** validation (the rule sees
  `"[redacted]"`), and the binding is `Json("[redacted]")`. It removes the plaintext binding
  but breaks validation of the real value, which is ADR 0002 D1's point.
- Wrapping a private newtype doesn't help: the inner type must itself be bindable for the
  unconditional impls to compile, and its own `RouteParam` makes the outer one hold.

So keeping validation of the real string while removing the impls means implementing
`__private::Project` and `TransformText` by hand.
Cerebra never calls or implements `__`-prefixed APIs (PLAN §8, ADR 0001): they can change in
any 0.x release, and the pin to `=0.1.4` protects the build, not the upgrade. Making binding a
compile error would require exactly that, or making `SensitiveString` non-validatable, which
reverses ADR 0002 D1. **Not done.** The behaviour stays documented on the type and in the
README, and two tests pin it (`route_parameters_use_the_real_value_as_documented`,
`query_bindings_use_the_real_value_as_documented`), so a Laravel release that changes it is
noticed. The fix belongs upstream: a public `Project`, or a `Newtype` option without bindings.

### D5. Nested payloads' secrets are collected

ADR 0002 D3 collects each sensitive field of a payload explicitly, so `#[serde(skip_serializing)]`
on it can't hide its value; a nested struct's skipped field was only reachable through
serialization, which skips it.

**The explicit collection contract is the nested type's own `#[derive(cerebra::Payload)]`**,
which now also implements `__private::Collect` for it (`collect_secrets` merges its
`__secrets()`, which visits its own sensitive fields explicitly). `Collect` is implemented for
the standard containers of a collecting type: `Box`, `Option`, slices and arrays, `Vec`,
`VecDeque`, `HashSet`, `BTreeSet`, and the values of `HashMap` and `BTreeMap`, to any depth.
The outer derive probes every non-sensitive field with autoref specialization
(`__private::Nested`, `NestedPayload`, `NotNested`): a field whose type implements `Collect`
collects; any other field collects nothing more, since the outer walk already saw what it
serializes. Enum variants' fields are probed the same way.

**Dispatch is by type, never by name** (review major). The first version unwrapped `Option`,
`Vec` and `Box` by the last segment of the field's type path, so a user's own `domain::Vec<T>`
without `iter()` stopped deriving `Payload` (E0599). Now such a type simply doesn't implement
`Collect` and takes the existing serialization path (`Wallet::custom` in the test).

- Resolution happens where the payload is derived, at the field's concrete type. In a generic
  payload (`struct P<T> { inner: T }`) the field is never seen as a payload and only the walk
  applies.
- Tuples, user containers and other generics don't forward `Collect`; their nested payloads are
  reached through serialization only. Recorded as a known limitation.
- A nested struct that doesn't derive `Payload` isn't covered: there is no contract to call.

## Consequences

- `registry::FieldInfo` has a new public field, `model`.
- A payload's `__secrets()` calls nested payloads' `__secrets()`, which walk their own value
  again. The cost is a second walk of nested payloads when an error is redacted.
- The generators now edit `#[path]` files and inline blocks of the user's code.

## Known limitations

- Groups and domains come from module paths; an item whose file isn't named after it is
  grouped under its file (D1).
- The generators refuse `#[cfg]` duplicates and `cfg_attr` paths, and the domain prompt
  doesn't suggest domains under a `#[path]` module elsewhere (D2).
- The model search is a term then a choice (D3).
- `SensitiveString` route parameters and query bindings use the real value (D4).
- Nested payloads inside tuples, user containers or generic fields, and nested structs without
  the derive, are collected through serialization only (D5).
- Matching in the model search ignores case on every driver, unlike Brain on PostgreSQL (D3).

## Tests

- **D1:** `show::tests` `the_group_is_the_subdirectory_below_the_kind`, and Brain's
  `PrinterTest` cases with exact markup and dot counts (`brain_s_groups_without_domains`,
  `brain_s_groups_are_separated`, `brain_s_groups_with_domains`); `tests/console.rs` has a
  `billing::actions::refunds::partial_refund` fixture, asserted grouped in `cerebra:show` and
  under `--domain=bill`.
- **D2:** `modules::tests` (comments, strings, raw and byte strings, character literals and
  lifetimes, nested brackets, `cfg` duplicates, `cfg_attr`, scopes, insertion order, one-line
  blocks, never under an attribute); `make::tests` `custom_layouts_are_followed` (`#[path]` in
  a `mod.rs`-style file, an inline module, `#[path]` inside an inline module, an inline module
  in a `foo.rs` file), `layouts_that_can_t_be_followed_safely_are_refused`,
  `paths_are_normalized_inside_the_crate`, `the_plan_is_read_and_updated_where_it_already_is`;
  `tests/console.rs` `inline_and_relocated_modules_are_followed` and
  `layouts_that_depend_on_the_build_are_refused` through the real command; the golden crate
  (above), compiled.
- **D3:** `search::tests` (display column, labels); `tests/run.rs`
  `a_model_field_is_picked_by_searching` (a search with no match, a search with two rows,
  "search again", the row, and an optional model field left empty, on the fixture `users`
  table) and `the_schema_names_the_model`; macro tests for the expansion and the unknown option.
- **D4:** `query_bindings_use_the_real_value_as_documented`, next to the existing route test.
- **D5:** `tests/sensitive_review.rs` `nested_skipped_fields_are_collected` (direct, `Option`,
  `Vec`, `Box`, an enum variant; the snapshot still omits the skipped field); macro test
  `every_other_field_is_probed_for_a_nested_payload`.

**Review regressions:** `items_keep_their_attributes` (multi-line attribute, blank line, doc
comments, inline `#[path]`, raw strings), `a_relocated_inline_module_is_followed`,
`a_symbolic_link_out_of_the_crate_is_refused` (Unix), the golden crate's `moved` module,
`a_sensitive_model_field_is_entered_without_echo`, `tests/ui/payload_sensitive_model.rs`,
`nested_skipped_fields_are_collected` (now with `Vec<Option<Box<Card>>>`, a `BTreeMap`, an
array and a user's `domain::Vec`), `nested::tests::standard_containers_forward_to_their_items`,
`the_group_is_the_subdirectory_below_the_kind` (`CEREBRA_ROOT=actions`),
`the_search_shows_ten_labelled_rows` (12 matching rows: exactly 10, real labels and keys, an
upper-case term).

**Sabotage checks** (each applied, the tests run, then reverted):

| Mutation | Fails |
| --- | --- |
| `group_of` always `None` | `show_lists_every_item`, `show_filters` |
| a `#[path]` module's children under the module's name, not next to its file | `custom_layouts_are_followed`, `inline_and_relocated_modules_are_followed`, `the_generators_write_the_golden_files` |
| an inline module treated as a file module | `inline_and_relocated_modules_are_followed`, `the_generators_write_the_golden_files` |
| the search without its `like` condition | `a_model_field_is_picked_by_searching` |
| `Nested` collects nothing | `nested_skipped_fields_are_collected` |
| the picker used for a sensitive field | `a_sensitive_model_field_is_entered_without_echo` |
| outer attributes not part of an item's span | `items_keep_their_attributes`, `declarations_go_in_order_in_their_scope` |
| an inline module's `#[path]` ignored | `a_relocated_inline_module_is_followed`, `the_generators_write_the_golden_files` |
| `resolves_inside` always true | `a_symbolic_link_out_of_the_crate_is_refused` |
| `Vec` doesn't forward `Collect` | `nested_skipped_fields_are_collected` |
| the first kind directory of any kind as the boundary | `the_group_is_the_subdirectory_below_the_kind` |
| the search without `limit` | `the_search_shows_ten_labelled_rows` |

## Review resolutions

The independent Codex review (`.reference/codex/review-phasev2b2.md`, verdict fix-first) raised
one blocker, four majors and four minors, with repros in `.reference/codex/phasev2b2-repro/`.
Each reproduced. None is rejected.

| Finding | Resolution |
| --- | --- |
| Blocker: the model picker echoes and shows a sensitive key | **Fixed** (D3): refused at compile time on a sensitive field; `cerebra:run` sends sensitive fields to the hidden prompt regardless |
| Major: an insertion can take over an attribute (multi-line, blank line) | **Fixed** (D2): insertion between whole item spans, attributes and doc comments included |
| Major: `#[path]` on an inline module dropped; raw-string paths unread | **Fixed** (D2): the inline module's directory follows its `#[path]`; raw strings read; other forms refused |
| Major: writes outside the crate through a symbolic link | **Fixed** (D2): every destination resolved with `canonicalize` before writing; `MakeError::Outside` |
| Major: custom container types break the derive | **Fixed** (D5): `Collect` trait dispatch for standard containers; other types untouched |
| Minor: group boundary when `CEREBRA_ROOT` is a kind name | **Fixed** (D1): the item's own kind directory, last occurrence; domains too |
| Minor: `ILIKE` on PostgreSQL | **Documented** (D3): case-insensitive on every driver, as Laravel's `like`; tested with an upper-case term |
| Minor: the picker test misses the limit and labels | **Fixed**: 12 rows, exactly 10, real labels and keys |
| Minor: D4 overstated | **Fixed** (D4): narrowed to projection of the original string; `db::Json` probed and rejected, with evidence; item 4 stays not possible |

D4 changes no code; its tests pin Laravel's behaviour.
