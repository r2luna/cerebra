//! `crap`: the CRAP gate's command line (docs/crap.md).
//!
//! ```text
//! cargo run -p cerebra-crap -- [--lcov lcov.info] [--root .] [--threshold 30] [--top 20]
//!                              [--include GLOB].. [--gate GLOB].. [--fail | --report] [--json]
//! ```
//!
//! By default it prints the top functions and exits 0; `--report` prints every function and
//! exits 0; `--fail` exits 1 when a gated function is over the threshold.

#![allow(clippy::print_stdout, clippy::print_stderr, reason = "a command-line tool")]

use std::path::PathBuf;
use std::process::ExitCode;

use cerebra_crap::{Coverage, Options, THRESHOLD, failing, json, score, table};

/// What to include when no `--include` is given: every crate's and example's Rust code.
const INCLUDE: &[&str] = &["crates/*/src/**/*.rs", "examples/**/*.rs", "tools/**/*.rs"];
/// What the gate applies to when no `--gate` is given (ADR 0012 D11).
const GATE: &[&str] = &["crates/cerebra/src/**", "crates/cerebra-macros/src/**"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Top,
    Report,
    Fail,
}

struct Arguments {
    lcov: PathBuf,
    root: PathBuf,
    threshold: f64,
    top: usize,
    include: Vec<String>,
    gate: Vec<String>,
    mode: Mode,
    json: bool,
}

fn arguments(raw: impl IntoIterator<Item = String>) -> Result<Arguments, String> {
    let mut arguments = Arguments {
        lcov: PathBuf::from("lcov.info"),
        root: PathBuf::from("."),
        threshold: THRESHOLD,
        top: 20,
        include: Vec::new(),
        gate: Vec::new(),
        mode: Mode::Top,
        json: false,
    };
    let mut raw = raw.into_iter();
    while let Some(flag) = raw.next() {
        let mut value = || raw.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--lcov" => arguments.lcov = value()?.into(),
            "--root" => arguments.root = value()?.into(),
            "--threshold" => arguments.threshold = value()?.parse().map_err(|_| "--threshold needs a number")?,
            "--top" => arguments.top = value()?.parse().map_err(|_| "--top needs a whole number")?,
            "--include" => arguments.include.push(value()?),
            "--gate" => arguments.gate.push(value()?),
            "--fail" => arguments.mode = Mode::Fail,
            "--report" => arguments.mode = Mode::Report,
            "--json" => arguments.json = true,
            other => return Err(format!("unknown argument `{other}`")),
        }
    }
    if arguments.include.is_empty() {
        arguments.include = INCLUDE.iter().map(ToString::to_string).collect();
    }
    if arguments.gate.is_empty() {
        arguments.gate = GATE.iter().map(ToString::to_string).collect();
    }
    Ok(arguments)
}

fn main() -> ExitCode {
    match run(std::env::args().skip(1)) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("crap: {error}");
            ExitCode::from(2)
        }
    }
}

fn run(raw: impl IntoIterator<Item = String>) -> Result<ExitCode, String> {
    let arguments = arguments(raw)?;
    let lcov = std::fs::read_to_string(&arguments.lcov).map_err(|error| {
        format!(
            "{}: {error}. Write it first: cargo llvm-cov nextest --workspace --lcov --output-path lcov.info",
            arguments.lcov.display()
        )
    })?;
    let root = std::fs::canonicalize(&arguments.root).map_err(|error| error.to_string())?;
    let coverage = Coverage::parse(&lcov, &root);
    let options = Options {
        root,
        include: arguments.include.clone(),
        gate: arguments.gate.clone(),
    };
    let scored = score(&options, &coverage)?;
    let failures = failing(&scored, arguments.threshold);
    if arguments.json {
        println!("{}", json(&scored, arguments.threshold));
    } else {
        let shown: Vec<_> = match arguments.mode {
            Mode::Top => scored.iter().take(arguments.top).collect(),
            Mode::Report => scored.iter().collect(),
            Mode::Fail => failures.clone(),
        };
        println!("{}", table(&shown, arguments.threshold));
        println!(
            "\n{} functions in {} gated files; {} over CRAP {} (gated: {}).",
            scored.len(),
            scored
                .iter()
                .filter(|scored| scored.gated)
                .map(|scored| &scored.file)
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            scored.iter().filter(|scored| scored.crap > arguments.threshold).count(),
            arguments.threshold,
            failures.len()
        );
    }
    Ok(if arguments.mode == Mode::Fail && !failures.is_empty() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(raw: &[&str]) -> Result<Arguments, String> {
        arguments(raw.iter().map(ToString::to_string))
    }

    #[test]
    fn arguments_parse() {
        let defaults = parsed(&[]).unwrap();
        assert_eq!(defaults.mode, Mode::Top);
        assert_eq!(defaults.gate, GATE);
        let given = parsed(&[
            "--fail",
            "--threshold",
            "12.5",
            "--gate",
            "x/**",
            "--json",
            "--top",
            "3",
        ])
        .unwrap();
        assert_eq!(given.mode, Mode::Fail);
        assert!((given.threshold - 12.5).abs() < f64::EPSILON);
        assert_eq!(given.gate, ["x/**"]);
        assert!(given.json);
        assert_eq!(given.top, 3);
        assert!(parsed(&["--threshold"]).is_err());
        assert!(parsed(&["--threshold", "x"]).is_err());
        assert!(parsed(&["--bogus"]).is_err());
    }

    #[test]
    fn a_missing_lcov_file_says_how_to_write_it() {
        let error = run(["--lcov".to_owned(), "/nonexistent/lcov.info".to_owned()]).unwrap_err();
        assert!(error.contains("cargo llvm-cov"), "{error}");
    }
}
