//! Path globs for `--include` and `--gate`: `**` matches any number of path segments, `*` any
//! text within one segment, `?` one character; paths use `/`.

/// Whether `path` matches `pattern`.
#[must_use]
pub fn matches(pattern: &str, path: &str) -> bool {
    let pattern: Vec<&str> = pattern.split('/').filter(|part| !part.is_empty()).collect();
    let path: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    segments(&pattern, &path)
}

fn segments(pattern: &[&str], path: &[&str]) -> bool {
    match (pattern.split_first(), path.split_first()) {
        (None, None) => true,
        (Some((&"**", rest)), _) => {
            segments(rest, path) || path.split_first().is_some_and(|(_, tail)| segments(pattern, tail))
        }
        (Some((first, rest)), Some((name, tail))) => segment(first, name) && segments(rest, tail),
        _ => false,
    }
}

/// One segment against one name, with `*` and `?`.
fn segment(pattern: &str, name: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let name: Vec<char> = name.chars().collect();
    characters(&pattern, &name)
}

fn characters(pattern: &[char], name: &[char]) -> bool {
    match (pattern.split_first(), name.split_first()) {
        (None, None) => true,
        (Some(('*', rest)), _) => {
            characters(rest, name) || name.split_first().is_some_and(|(_, tail)| characters(pattern, tail))
        }
        (Some(('?', rest)), Some((_, tail))) => characters(rest, tail),
        (Some((first, rest)), Some((character, tail))) => first == character && characters(rest, tail),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn globs_match_paths() {
        assert!(matches("crates/cerebra/src/**", "crates/cerebra/src/lib.rs"));
        assert!(matches("crates/cerebra/src/**", "crates/cerebra/src/console/run.rs"));
        assert!(!matches("crates/cerebra/src/**", "crates/cerebra/tests/run.rs"));
        assert!(matches("crates/*/src/**/*.rs", "crates/cerebra-macros/src/action.rs"));
        assert!(matches("**/*.rs", "examples/demo-app/src/lib.rs"));
        assert!(!matches("**/*.rs", "README.md"));
        assert!(matches("examples/**", "examples/a/b/c.rs"));
        assert!(matches("src/?.rs", "src/a.rs"));
        assert!(!matches("src/?.rs", "src/ab.rs"));
        assert!(!matches("src/lib.rs", "src"));
    }
}
