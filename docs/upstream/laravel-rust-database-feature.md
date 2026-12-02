# Draft: `laravel-rust` 0.1.4 doesn't compile with the `database` feature and no driver

> **Status: draft, not filed.** For the maintainer to review and file with Laravel Rust, if
> they choose to. Found while building Cerebra (ADR 0003, "Findings for later phases"). Its
> workaround is in Cerebra's `Cargo.toml` (see "Workaround" below).

---

**Title:** `laravel-rust` with `default-features = false, features = ["database"]` fails to
compile in `laravel-rust-database`

**Version:** `laravel-rust = "=0.1.4"`

### What happens

The package guide (`docs/packages.md`) recommends that a package depend on `laravel-rust`
with `default-features = false` and enable only the features it needs. A package that needs
the database enables `database`. But `database` without a driver feature
(`database-sqlite`, `database-postgres` or `database-mysql`) doesn't compile:

```toml
[package]
name = "repro"
version = "0.0.0"
edition = "2024"

[dependencies]
laravel-rust = { version = "=0.1.4", default-features = false, features = ["database"] }
```

```shell
$ cargo check
error[E0004]: non-exhaustive patterns: type `&mut AnyTransaction<'_>` is non-empty
  --> laravel-rust-database-0.1.4/src/db/neutral/transaction.rs:91:19
   |
91 |         dispatch!(self, AnyTransaction, tx => tx.begin().await.map(Into::into))
   |                   ^^^^
...
error: could not compile `laravel-rust-database` (lib) due to 58 previous errors
```

The 58 errors break down as:

- 49 × `E0004`: `AnyConnection`, `AnyRow`, `AnyTransaction`, `AnyQueryResult` and
  `refresh::Database` have no variants, so every `dispatch!` match over them is empty;
- 7 × `E0599` / `E0277`: values of type `!`;
- 2 × `E0392`: unused lifetimes on the variant-less enums.

### Why it matters

An application always enables a driver, and Cargo unifies features, so applications are
fine. But every build of the package **on its own** fails:

- `cargo publish` verification;
- docs.rs;
- `cargo check -p <package>` in the package's own workspace.

So a package has to enable a specific driver it doesn't need, or add driver features of its
own.

### Suggestion

One of these:

- make `database` compile without a driver (for example, give the `Any*` enums an
  uninhabited placeholder variant when no driver is enabled, so matches stay exhaustive);
- have `database` imply a default driver;
- document in `docs/packages.md` that a package must enable a driver for its own builds, and
  how to set `[package.metadata.docs.rs]`.

### Workaround (what Cerebra does)

Cerebra declares optional driver features that forward to Laravel's, enables one for docs.rs,
and builds and verifies itself with it:

```toml
[features]
sqlite = ["laravel-rust/database-sqlite"]
postgres = ["laravel-rust/database-postgres"]
mysql = ["laravel-rust/database-mysql"]

[package.metadata.docs.rs]
features = ["sqlite"]
```

```shell
cargo publish --dry-run -p cerebra --features sqlite
```
