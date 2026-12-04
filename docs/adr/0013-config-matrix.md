# ADR 0013: Every configuration, domain and name, tested

- **Status:** Accepted (decisions made while the maintainer was away; for review)
- **Date:** 2026-12-03
- **Laravel Rust version:** `=0.1.4`
- **Question:** "Are domains and every possible configuration tested?" Only partly, before this.

## Context

The generators and `cerebra:show` depend on four settings (`CEREBRA_ROOT`,
`CEREBRA_USE_DOMAINS`, `CEREBRA_USE_SUFFIX`, the three suffixes) and on what the user types as
names and domains. The golden test (`tests/generated.rs`) covered a handful of layouts; no test
covered their combinations, the names a user can type, or introspection under each layout.

## Decisions

### D1. The generator matrix

`tests/matrix.rs` builds the matrix from 14 rows: `CEREBRA_ROOT` ∈ {unset, `logic`, `cerebra`}
× `CEREBRA_USE_DOMAINS` × `CEREBRA_USE_SUFFIX` (12 rows), plus custom suffixes
(`Flow`/`Task`/`Finder`) and a nested root (`app/logic`). Each row generates two procedures, two
actions and two queries, one of each with `--test` and one query with `--model`, into the
domains `billing` and `shipping` when domains are on: 132 generations. The names are typed in
every style: PascalCase, spaced, `snake_case`, kebab-case and camelCase. In a suffixed row, one
name of each kind already ends with its suffix.

- **`the_matrix_writes_every_layout`** (fast, always run) generates all 132 into one crate.
  It asserts the exact set of files, every module file's `pub mod` declarations, and the names:
  the struct, payload and function; the suffix applied once; the test's `use` path. The
  expectations are computed independently of the generators' code.
- **`the_matrix_compiles`** (`#[ignore]`d, CI job `matrix`) generates the same crate under
  `target/cerebra-matrix/`. It runs `cargo check --all-targets` and `cargo test --no-run`,
  offline, with the workspace's lock file and a target directory kept between runs. Then, in
  each row's configuration, it runs the crate's binary: `cerebra:show --json` must report every
  item's domain, group and module path, and `cerebra:show --domain billing` must list the
  billing items only. All generated tests are folded into one test binary (`autotests = false`),
  so they link once. The first build takes minutes; later ones about 20 seconds. It is ignored
  by default to keep `cargo test` and the flake loop fast; the generator code it exercises is
  covered by the fast half.
- Structural assertions replace golden files: 132 generated files would be a golden tree that
  hides intent, and the golden test still pins the stubs' exact text.

**Result:** every combination writes the expected files and compiles. No layout bug was found
in the generators' paths or module declarations.

| Row | `CEREBRA_ROOT` | Domains | Suffix | Generated, for example | Compiles |
| --- | --- | --- | --- | --- | --- |
| r0 | unset | off | off | `src/procedures/place_order_r0.rs`, `src/actions/charge_card_r0.rs`, `src/queries/find_users_r0.rs` | ✓ |
| r1 | unset | off | on | `src/procedures/place_order_r1_procedure.rs`, `src/actions/charge_card_r1_action.rs`, `src/queries/find_users_r1_query.rs` | ✓ |
| r2 | unset | on | off | `src/billing/procedures/place_order_r2b.rs`, `src/shipping/actions/charge_card_r2s.rs` | ✓ |
| r3 | unset | on | on | `src/billing/procedures/place_order_r3b_procedure.rs`, `src/shipping/queries/find_users_r3s_query.rs` | ✓ |
| r4 | `logic` | off | off | `src/logic/procedures/place_order_r4.rs`, `src/logic/actions/charge_card_r4.rs` | ✓ |
| r5 | `logic` | off | on | `src/logic/actions/charge_card_r5_action.rs` | ✓ |
| r6 | `logic` | on | off | `src/logic/billing/procedures/place_order_r6b.rs`, `src/logic/shipping/queries/find_users_r6s.rs` | ✓ |
| r7 | `logic` | on | on | `src/logic/billing/actions/charge_card_r7b_action.rs` | ✓ |
| r8 | `cerebra` | off | off | `src/cerebra_app/procedures/place_order_r8.rs` | ✓ |
| r9 | `cerebra` | off | on | `src/cerebra_app/queries/find_users_r9_query.rs` | ✓ |
| r10 | `cerebra` | on | off | `src/cerebra_app/billing/actions/charge_card_r10b.rs` | ✓ |
| r11 | `cerebra` | on | on | `src/cerebra_app/shipping/procedures/place_order_r11s_procedure.rs` | ✓ |
| rc | unset, suffixes `Flow`/`Task`/`Finder` | on | on | `src/billing/procedures/place_order_rcb_flow.rs`, `src/billing/actions/charge_card_rcb_task.rs`, `src/shipping/queries/find_users_rcs_finder.rs` | ✓ |
| rn | `app/logic` | on | on | `src/app/logic/billing/procedures/place_order_rnb_procedure.rs` | ✓ |

Each row also declares every module on the way: `src/lib.rs`, then `mod.rs` per directory. Its
`--test` files are `tests/<file>.rs`, importing `matrix_app::<module path>`.

### D2. Names and domains

The generators write `snake_case` files and modules, PascalCase procedures. Input in any style
is normalized: `BillingOps`, `billingOps`, `billing-ops`, `"billing ops"` and `BILLING_OPS` are
`billing_ops`, declared once. What can't be a Rust module or function is refused, and every
message says why and what to write instead (`MakeError` in `console/make.rs`):

- **Keywords**: every strict and reserved keyword of the editions in use (the list grew from 39
  to 51: `abstract`, `become`, `box`, `do`, `final`, `macro`, `override`, `priv`, `typeof`,
  `unsized`, `virtual`, `yield` were missing). They are refused, not written as raw
  identifiers. `crate`, `self` and `super` can't be raw identifiers at all, and `r#type` modules
  would put `r#` into every `use` and test the stubs write. The message suggests `my_<name>`.
- **A leading digit**: refused, suggesting `v<name>`.
- **Non-ASCII letters**: refused. Rust accepts non-ASCII identifiers, but generated file names
  stay ASCII, which every file system and tool handles the same way.
- **Empty**: a blank domain is a missing one (the prompt, or "a domain is required"). One typed
  but empty in `snake_case`, such as `__`, is an invalid name; it used to be reported as missing.
- **Nested domains** (`billing/invoices`, `billing::invoices`, `billing.invoices`): refused.
  `cerebra:show` finds a domain as the one module before the kind directory, so a nested domain
  would show as `invoices` alone. The message offers `billing_invoices`, or `CEREBRA_ROOT=billing`
  with the domain `invoices`; a nested *root* (`app/logic`) is supported. A domain is nested
  when it joins two or more names; a path that climbs or starts at the root (`../x`, `/tmp`,
  `.`) is an invalid name instead (`tests/generator_paths.rs`).
- **Procedure names that shadow the prelude** (`Procedure`, `Steps`, `Step`, `Flow`, `Payload`,
  `Sensitive`, `SensitiveString`, `Serialize`): refused. The procedure stub imports them, so
  `impl Procedure for Procedure` didn't compile. With suffixes on, `make:procedure Procedure`
  is the suffix itself, kept once, and is refused too. Actions and queries are functions and
  shadow nothing.
- **A suffix setting that can't end a name** (`CEREBRA_ACTION_SUFFIX=Do-It!`): reported as the
  setting's error, naming the variable, instead of blaming the item's name.

The domain prompt offers the existing domains, Brain's `possibleDomains`: the directories under
the root that hold a kind directory, sorted. It is tested with no root, a root, the renamed
root, a nested root and `./logic`, with and without suffixes; the prompted generation is tested
in each of those layouts (`tests/domains.rs`).

### D3. Introspection in every layout

- **`cerebra:show --json`** now reports each item's `domain` and `group`, and the `module` of
  actions and queries, computed as the printer computes them under the running application's
  `CEREBRA_ROOT`. These fields are added within schema `cerebra.registry/1`, as its rule allows
  (ADR 0012 D10).
- **Bug fixed:** `domain_of` took any module named `<root>_app` for the root, so under
  `CEREBRA_ROOT=billing` a domain `billing_app` lost its domain. Only a root renamed by the
  generators (`cerebra`, `laravel` and `serde`, as the first segment) is written `<root>_app`, and
  only that form now counts as the root.
- Unit tests walk every layout: no root, `logic`, `cerebra`, `app/logic`, `serde/logic` and
  `actions` (a root named like a kind directory). Each kind is tested with no domain and with
  the domains `billing`, `billing_app` and `logic_ops`, plus a subdirectory group in each. A root
  that is itself the module before the kind directory means its items have no domain.
  Command-level tests check grouping and `--domain` filtering (case-insensitive, as Brain's
  `PrinterTest`) under each root and suffix setting, and with a kind-named root.
- **`cerebra:run`** reads the same registry entries. A target's name is its kind and module
  path, independent of the layout settings, which only change where generators write. A target
  in a domain's subdirectory group runs with domains on, under a root, and with suffixes. The
  matrix's `--json` check proves the paths in every generated layout.

### D4. Configuration parsing

- The three switches read every spelling Laravel's `Env` does, in any case: `true`, `1`,
  `on`, `yes`, `(true)` and `false`, `0`, `off`, `no`, `(false)`. A blank value (empty, `null`,
  `empty`, `(empty)`) is unset, so the default. Anything else (`maybe`, `2`, `y`, `enabled`)
  stops the application at startup with "the environment is invalid", naming the variable and
  the value.
- `section_mut` beats the environment for every field, and the generators use the overridden
  settings.
- `CEREBRA_ROOT`: unset, empty, a blank word, `.`, `/`, `./` and `/./` are the flat layout. A
  leading `./` and a trailing `/.` mean nothing: `./logic` and `logic/.` are `logic`.
  **Fixed:** `./logic` used to be refused as a `.` module. Other text is a root (`app/logic`
  nested); `..` stays refused (ADR 0012 D3).

### D5. Differences from Brain

Ported from `BaseCommandTest.php`, the `Make*CommandTest.php` files, `BrainMapTest.php` and
`PrinterTest.php`:

| Brain | Cerebra | Why |
| --- | --- | --- |
| With domains on and no domain given, files go to `TempDomain` | The generator asks, offering existing domains; without an answer it refuses ("a domain is required") | A placeholder domain is a module someone must rename later |
| `possibleDomains` lists every directory under the root, and creates the root | Lists only directories holding `procedures`/`actions`/`queries`, and creates nothing | With the flat layout the root is `src/`, where the app's other modules live |
| Domains keep the typed case (`App\Brain\Domain\Actions`) | `snake_case` directories | Rust modules |
| Refuses PHP's reserved words | Refuses Rust's keywords, and procedure names that shadow the prelude | The language's own rules |
| Default root `Brain` | Default flat layout (ADR 0006 D1) | Laravel Rust's own layout |
| The suffix isn't added twice (`CreateTenantAction`) | Same, in `snake_case` (`create_tenant_action`) | |

## Consequences

- A name that used to produce code that didn't compile (`make:procedure Procedure`) is
  refused, as are a few keywords that were let through.
- The `cerebra:show --json` output gains fields, within its schema version.
- CI gains the job `matrix`, which builds the generated crate with Cargo.
- The fuzz target `generator_names` keeps its invariant: what is accepted is a plain identifier.
