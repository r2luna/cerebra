//! `cerebra:install`: give an application's coding agents Cerebra's skill (ADR 0012 D10).
//!
//! It writes the skill into `.agents/skills/cerebra/`, where Laravel Rust's own skills live in a
//! new application, and keeps a short Cerebra section in the application's `AGENTS.md`,
//! between markers, so running it again replaces the section instead of adding another.

use std::path::{Path, PathBuf};

/// The skill's files, relative to `.agents/skills/cerebra/`.
const FILES: &[(&str, &str)] = &[
    ("SKILL.md", include_str!("../../skills/cerebra/SKILL.md")),
    (
        "references/macros.md",
        include_str!("../../skills/cerebra/references/macros.md"),
    ),
];

const START: &str = "<!-- cerebra:start -->";
const END: &str = "<!-- cerebra:end -->";

/// The section of `AGENTS.md`, between its markers.
const SECTION: &str = "## Cerebra

This application writes its business logic with [Cerebra](https://docs.rs/cerebra): procedures,
actions and queries. Load the `cerebra` skill (`.agents/skills/cerebra/SKILL.md`) before adding
or changing one.

- Map what exists: `cargo run -- cerebra:show -vv`, or `cerebra:show --json` for the machine-readable
  registry (`\"schema\": \"cerebra.registry/1\"`).
- Generate, don't hand-write, new items: `make:procedure`, `make:action`, `make:query`.
- Secrets are `cerebra::SensitiveString` or `cerebra::Sensitive<T>`, never a plain `String`.
- Run `cerebra:install` again after upgrading Cerebra to refresh the skill.";

/// What happened to a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Change {
    Created,
    Updated,
    Unchanged,
}

/// Install the skill and the `AGENTS.md` section under `base`.
///
/// # Errors
///
/// A file can't be read or written.
pub(crate) fn install(base: &Path) -> std::io::Result<Vec<(PathBuf, Change)>> {
    let directory = PathBuf::from(".agents/skills/cerebra");
    let mut changes = Vec::new();
    for (file, contents) in FILES {
        let path = directory.join(file);
        changes.push((path.clone(), write(&base.join(&path), contents)?));
    }
    let agents = PathBuf::from("AGENTS.md");
    let existing = std::fs::read_to_string(base.join(&agents)).unwrap_or_default();
    changes.push((agents.clone(), write(&base.join(&agents), &with_section(&existing))?));
    Ok(changes)
}

/// Write `contents` to `path` if it differs.
fn write(path: &Path, contents: &str) -> std::io::Result<Change> {
    let change = match std::fs::read_to_string(path) {
        Ok(existing) if existing == contents => return Ok(Change::Unchanged),
        Ok(_) => Change::Updated,
        Err(_) => Change::Created,
    };
    std::fs::create_dir_all(path.parent().unwrap_or(path))?;
    std::fs::write(path, contents)?;
    Ok(change)
}

/// `agents` with Cerebra's section, between its markers: replaced where it is, or appended.
pub(crate) fn with_section(agents: &str) -> String {
    let block = format!("{START}\n{SECTION}\n{END}\n");
    if let (Some(start), Some(end)) = (agents.find(START), agents.find(END))
        && start < end
    {
        let after = &agents[end + END.len()..];
        let after = after.strip_prefix('\n').unwrap_or(after);
        return format!("{}{block}{after}", &agents[..start]);
    }
    if agents.trim().is_empty() {
        return block;
    }
    format!("{}\n\n{block}", agents.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_section_is_added_once_and_replaced() {
        let added = with_section("# App\n\nRules.\n");
        assert!(
            added.starts_with("# App\n\nRules.\n\n<!-- cerebra:start -->\n## Cerebra"),
            "{added}"
        );
        assert_eq!(with_section(&added), added, "idempotent");
        let stale = added.replace("## Cerebra", "## Old Cerebra");
        assert_eq!(with_section(&stale), added, "replaced");
        assert_eq!(with_section(added.trim_end()), added, "a section at the very end");
        let followed = format!("{added}\n## Later\n");
        assert_eq!(with_section(&followed), followed);
        assert_eq!(with_section(""), format!("{START}\n{SECTION}\n{END}\n"));
        // Markers in the wrong order aren't a section: one is appended.
        let reversed = format!("{END}\n{START}\n");
        assert!(with_section(&reversed).ends_with(&format!("{START}\n{SECTION}\n{END}\n")));
    }
}
