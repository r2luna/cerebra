//! The CRAP gate (docs/crap.md, ADR 0012 D11): crap4j's Change Risk Anti-Patterns score of each
//! Rust function, from its `McCabe` complexity (counted over the `syn` AST) and its line coverage
//! (from the lcov file `cargo llvm-cov` writes):
//!
//! ```text
//! CRAP(f) = complexity(f)² × (1 − coverage(f))³ + complexity(f)
//! ```

pub mod complexity;
pub mod glob;
pub mod lcov;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub use complexity::{Unit, units};
pub use lcov::Coverage;

/// The threshold above which a gated function fails.
pub const THRESHOLD: f64 = 30.0;

/// One function's score.
#[derive(Debug, Clone, PartialEq)]
pub struct Scored {
    /// The file, relative to the root.
    pub file: String,
    pub unit: Unit,
    /// The share of its instrumented lines that ran, from 0 to 1; `None` when the file has no
    /// coverage data (it isn't compiled into the tests).
    pub coverage: Option<f64>,
    pub crap: f64,
    /// Whether the gate applies to it.
    pub gated: bool,
}

/// crap4j's score.
#[must_use]
pub fn crap(complexity: u32, coverage: f64) -> f64 {
    let complexity = f64::from(complexity);
    complexity.powi(2) * (1.0 - coverage).powi(3) + complexity
}

/// What to score.
#[derive(Debug, Clone)]
pub struct Options {
    pub root: PathBuf,
    pub include: Vec<String>,
    pub gate: Vec<String>,
}

/// Every function of the included files, scored with `coverage`, worst first.
///
/// # Errors
///
/// A file can't be read or parsed.
pub fn score(options: &Options, coverage: &Coverage) -> Result<Vec<Scored>, String> {
    let mut scored = Vec::new();
    for file in files(&options.root, &options.include) {
        let source = std::fs::read_to_string(options.root.join(&file)).map_err(|error| format!("{file}: {error}"))?;
        let units = units(&source).map_err(|error| format!("{file}: {error}"))?;
        let lines = coverage.file(&file);
        let gated = options.gate.iter().any(|pattern| glob::matches(pattern, &file));
        scored.extend(units.into_iter().map(|unit| {
            let covered = lines.map(|lines| lcov::share(lines, unit.start, unit.end));
            Scored {
                crap: crap(unit.complexity, covered.unwrap_or(0.0)),
                coverage: covered,
                gated: gated && covered.is_some(),
                file: file.clone(),
                unit,
            }
        }));
    }
    scored.sort_by(|a, b| b.crap.total_cmp(&a.crap).then_with(|| a.file.cmp(&b.file)));
    Ok(scored)
}

/// The `.rs` files under `root` that match an `include` glob, relative and sorted; `target`
/// and hidden directories are skipped.
#[must_use]
pub fn files(root: &Path, include: &[String]) -> Vec<String> {
    let mut found = Vec::new();
    walk(root, root, &mut found);
    found.retain(|file| include.iter().any(|pattern| glob::matches(pattern, file)));
    found.sort();
    found
}

fn walk(root: &Path, directory: &Path, found: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name == "target" || name == "node_modules" {
            continue;
        }
        if path.is_dir() {
            walk(root, &path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs")
            && let Ok(relative) = path.strip_prefix(root)
        {
            found.push(relative.to_string_lossy().replace('\\', "/"));
        }
    }
}

/// The gated functions over `threshold`.
#[must_use]
pub fn failing(scored: &[Scored], threshold: f64) -> Vec<&Scored> {
    scored
        .iter()
        .filter(|scored| scored.gated && scored.crap > threshold)
        .collect()
}

/// A plain-text table of `scored`.
#[must_use]
pub fn table(scored: &[&Scored], threshold: f64) -> String {
    let mut lines = vec![format!(
        "{:>8}  {:>4}  {:>6}  {:<5}  function",
        "CRAP", "CC", "cover", "gate"
    )];
    for scored in scored {
        let cover = scored
            .coverage
            .map_or_else(|| "  n/a".to_owned(), |coverage| format!("{:>5.1}%", coverage * 100.0));
        let gate = match (scored.gated, scored.crap > threshold) {
            (true, true) => "FAIL",
            (true, false) => "ok",
            (false, _) => "-",
        };
        lines.push(format!(
            "{:>8.1}  {:>4}  {cover}  {gate:<5}  {}:{} {}",
            scored.crap, scored.unit.complexity, scored.file, scored.unit.start, scored.unit.name
        ));
    }
    lines.join("\n")
}

/// `scored` as JSON: a versioned summary and every function.
#[must_use]
pub fn json(scored: &[Scored], threshold: f64) -> serde_json::Value {
    let functions: Vec<serde_json::Value> = scored
        .iter()
        .map(|scored| {
            serde_json::json!({
                "file": scored.file,
                "line": scored.unit.start,
                "end": scored.unit.end,
                "name": scored.unit.name,
                "complexity": scored.unit.complexity,
                "coverage": scored.coverage,
                "crap": scored.crap,
                "gated": scored.gated,
                "failing": scored.gated && scored.crap > threshold,
            })
        })
        .collect();
    let by_file: BTreeMap<&str, usize> = scored.iter().fold(BTreeMap::new(), |mut files, scored| {
        *files.entry(scored.file.as_str()).or_default() += 1;
        files
    });
    serde_json::json!({
        "schema": "cerebra.crap/1",
        "threshold": threshold,
        "files": by_file.len(),
        "functions": functions.len(),
        "failing": failing(scored, threshold).len(),
        "results": functions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_score_is_crap4j_s() {
        assert!((crap(1, 1.0) - 1.0).abs() < f64::EPSILON);
        assert!((crap(5, 0.0) - 30.0).abs() < f64::EPSILON);
        assert!((crap(10, 0.5) - 22.5).abs() < f64::EPSILON);
        // A fully covered function is never above its complexity.
        assert!((crap(40, 1.0) - 40.0).abs() < f64::EPSILON);
    }

    fn sample() -> Vec<Scored> {
        let unit = |name: &str, complexity| Unit {
            name: name.to_owned(),
            start: 1,
            end: 3,
            complexity,
        };
        vec![
            Scored {
                file: "crates/a/src/lib.rs".into(),
                unit: unit("risky", 8),
                coverage: Some(0.0),
                crap: crap(8, 0.0),
                gated: true,
            },
            Scored {
                file: "examples/x.rs".into(),
                unit: unit("loose", 8),
                coverage: Some(0.0),
                crap: crap(8, 0.0),
                gated: false,
            },
        ]
    }

    #[test]
    fn only_gated_functions_fail() {
        let scored = sample();
        let failing = failing(&scored, THRESHOLD);
        assert_eq!(failing.len(), 1);
        assert_eq!(failing[0].unit.name, "risky");
        let table = table(&scored.iter().collect::<Vec<_>>(), THRESHOLD);
        assert!(
            table.contains("FAIL") && table.contains("examples/x.rs:1 loose"),
            "{table}"
        );
        let json = json(&scored, THRESHOLD);
        assert_eq!(json["schema"], "cerebra.crap/1");
        assert_eq!(json["failing"], 1);
        assert_eq!(json["results"][1]["failing"], false);
    }
}
