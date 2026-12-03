//! Line coverage from an lcov file, as `cargo llvm-cov --lcov` writes it: `SF:` opens a file,
//! `DA:<line>,<hits>` gives a line's hits, `end_of_record` closes it.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

/// Each file's instrumented lines and their hits, by path relative to the root.
#[derive(Debug, Default)]
pub struct Coverage {
    files: HashMap<String, BTreeMap<usize, u64>>,
}

impl Coverage {
    /// Parse `lcov`, making each `SF:` path relative to `root`.
    #[must_use]
    pub fn parse(lcov: &str, root: &Path) -> Self {
        let root = root.to_string_lossy().replace('\\', "/");
        let root = root.trim_end_matches('/');
        let mut coverage = Self::default();
        let mut current: Option<String> = None;
        for line in lcov.lines() {
            if let Some(path) = line.strip_prefix("SF:") {
                let path = path.replace('\\', "/");
                let relative = path
                    .strip_prefix(root)
                    .map_or(path.as_str(), |rest| rest.trim_start_matches('/'));
                current = Some(relative.to_owned());
            } else if let (Some(file), Some(data)) = (&current, line.strip_prefix("DA:")) {
                if let Some((line, hits)) = hit(data) {
                    let lines = coverage.files.entry(file.clone()).or_default();
                    *lines.entry(line).or_default() += hits;
                }
            } else if line == "end_of_record" {
                current = None;
            }
        }
        coverage
    }

    /// The lines of `file`, if the lcov has it.
    #[must_use]
    pub fn file(&self, file: &str) -> Option<&BTreeMap<usize, u64>> {
        self.files.get(file)
    }
}

/// `<line>,<hits>[,<checksum>]`.
fn hit(data: &str) -> Option<(usize, u64)> {
    let mut parts = data.split(',');
    let line = parts.next()?.trim().parse().ok()?;
    let hits = parts.next()?.trim().parse().ok()?;
    Some((line, hits))
}

/// The share of the instrumented lines from `start` to `end` that ran; a span without any
/// instrumented line has nothing to cover, so counts as covered.
#[must_use]
pub fn share(lines: &BTreeMap<usize, u64>, start: usize, end: usize) -> f64 {
    let (ran, total) = lines
        .range(start..=end)
        .fold((0_u32, 0_u32), |(ran, total), (_, hits)| {
            (ran + u32::from(*hits > 0), total + 1)
        });
    if total == 0 {
        1.0
    } else {
        f64::from(ran) / f64::from(total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LCOV: &str = "TN:\nSF:/repo/crates/a/src/lib.rs\nFN:1,f\nDA:1,3\nDA:2,0\nDA:3,1\nDA:x,1\nLF:3\nend_of_record\n\
                        SF:/elsewhere/b.rs\nDA:7,0,abc\nend_of_record\nDA:9,1\n";

    #[test]
    fn files_are_relative_to_the_root() {
        let coverage = Coverage::parse(LCOV, Path::new("/repo/"));
        let lines = coverage.file("crates/a/src/lib.rs").expect("the file");
        assert_eq!(lines.len(), 3, "the malformed line is skipped");
        assert!((share(lines, 1, 3) - 2.0 / 3.0).abs() < 1e-9);
        assert!((share(lines, 2, 2)).abs() < 1e-9);
        assert!((share(lines, 10, 20) - 1.0).abs() < 1e-9, "nothing instrumented");
        assert!(
            coverage.file("/elsewhere/b.rs").is_some(),
            "outside the root, kept as is"
        );
        assert!(coverage.file("b.rs").is_none());
    }
}
