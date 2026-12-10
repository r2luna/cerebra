# cerebra-macros

The procedural macros of [Cerebra](https://crates.io/crates/cerebra): `#[cerebra::action]`,
`#[cerebra::procedure]`, `#[cerebra::query]` and `#[derive(cerebra::Payload)]`.

Don't depend on this crate directly. Depend on `cerebra`, which re-exports these macros and
holds the runtime they expand to.

Licensed under the [MIT license](https://github.com/r2luna/cerebra/blob/master/LICENSE.md).
