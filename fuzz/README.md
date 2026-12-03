# Fuzz targets

[cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz) targets for the parsers that read
untrusted input (ADR 0012 D2). They are outside the workspace, since they need nightly Rust
and libFuzzer, and reach crate-private code through `cerebra::__fuzz`, which only exists when
`cargo fuzz` builds with `--cfg fuzzing`.

| Target | What it reads | What it checks |
| --- | --- | --- |
| `envelope` | A real stored payload with bytes changed or cut, and arbitrary bytes | Restoring a `Stored<T>`, a `SensitiveString` or a `Sensitive<Value>` never panics, and its error never quotes a secret |
| `run_input` | A typed `cerebra:run` answer, and the JSON payload built from it | Never panics; a decoding error only names fields or says a value has the wrong type |
| `modules` | Any Rust file, a scope and a module name | The generators' module scanner never panics, and a module it inserts is found again |
| `generator_names` | Any name, domain and root | What the generators accept is a plain identifier, so no path leaves the crate |

```shell
cargo install cargo-fuzz
rustup toolchain install nightly

cargo +nightly fuzz build                                  # every target
ASAN_OPTIONS=detect_leaks=0 cargo +nightly fuzz run envelope -- -max_total_time=60   # one minute
cargo +nightly fuzz run modules -- -max_total_time=3600 -jobs=8 -workers=8   # longer, in parallel
```

The `envelope` target keeps its application in a static on purpose: set
`ASAN_OPTIONS=detect_leaks=0` (CI does). LeakSanitizer can't run under `ptrace` restrictions
anyway, where it fails at exit with an empty input as the "crash".

CI builds every target and runs each for a few seconds, without blocking a merge. Run them
longer before a release, or after changing the code they reach. A crash leaves its input in
`fuzz/artifacts/<target>/`: rerun it with `cargo +nightly fuzz run <target> <file>`, then turn
it into a regression test in `crates/cerebra/tests/` before fixing it. The corpus
(`fuzz/corpus/`) and artifacts are git-ignored.
