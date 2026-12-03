//! The module declarations of a Rust source file, read well enough for the generators to follow
//! a crate's own layout: `#[path = ".."]` modules and inline `mod x { .. }` modules
//! (ADR 0009 D2).
//!
//! This is not a parser. It skips comments, strings and character literals, matches braces, and
//! records every `mod name;` and `mod name { .. }` whose enclosing braces are all inline modules,
//! with the `#[path]` attribute just before it. That is all the generators need, and anything it
//! can't read with certainty is reported, so the generator refuses instead of guessing.

use std::fmt::Write as _;

/// How a module is declared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum How {
    /// `mod name;`, loaded from the usual file.
    File,
    /// `#[path = ".."] mod name;`, loaded from that file.
    Path(String),
    /// `#[cfg_attr(.., path = ..)] mod name;`, whose file depends on the build configuration,
    /// or a path the scanner can't read with certainty.
    ConditionalPath,
    /// `mod name { .. }`, with the byte offsets of its braces, and the `#[path]` that sets its
    /// directory, if any.
    Inline {
        open: usize,
        close: usize,
        path: Option<PathAttribute>,
    },
}

/// One module declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Declared {
    /// The inline modules it is declared in, outermost first.
    pub(crate) scope: Vec<String>,
    pub(crate) name: String,
    pub(crate) how: How,
    /// The byte offset where the item starts: its first outer attribute or doc comment, else
    /// its first word (`pub`, `mod`).
    start: usize,
    /// The byte offset of its `;`, or of its closing `}`.
    end: usize,
}

/// The module declarations of a file.
#[derive(Debug, Default)]
pub(crate) struct Scan {
    pub(crate) declared: Vec<Declared>,
}

/// `contents` with a leading shebang line (`#!` not followed by `[`, which starts an inner
/// attribute) blanked out, at the same byte offsets: the scanner would read a `/*` or a `"` in
/// it as the start of a comment or a string that never ends (found by the `modules` fuzz target).
fn without_shebang(contents: &str) -> String {
    let shebang = contents
        .strip_prefix("#!")
        .is_some_and(|rest| !rest.trim_start().starts_with('['));
    let line = if shebang {
        contents.find('\n').unwrap_or(contents.len())
    } else {
        0
    };
    format!("{}{}", " ".repeat(line), &contents[line..])
}

/// Read `contents`.
pub(crate) fn scan(contents: &str) -> Scan {
    let unshebanged = without_shebang(contents);
    let contents = unshebanged.as_str();
    let chars: Vec<(usize, char)> = contents.char_indices().collect();
    let at = |index: usize| chars.get(index).map(|&(_, character)| character);
    let offset = |index: usize| chars.get(index).map_or(contents.len(), |&(offset, _)| offset);
    let mut scan = Scan::default();
    // `None` for a brace that isn't an inline module's; the index of its declaration otherwise.
    let mut stack: Vec<Option<usize>> = Vec::new();
    let mut pending: Option<PathAttribute> = None;
    // Where the item being read starts, once something of it has been read.
    let mut item: Option<usize> = None;
    let mut index = 0;
    while let Some(character) = at(index) {
        let next = at(index + 1);
        match character {
            '/' if next == Some('/') => {
                // `///` (not `////`) is an outer doc comment: part of the next item.
                if at(index + 2) == Some('/') && at(index + 3) != Some('/') {
                    item.get_or_insert(offset(index));
                }
                while at(index).is_some_and(|character| character != '\n') {
                    index += 1;
                }
            }
            '/' if next == Some('*') => {
                if at(index + 2) == Some('*') && at(index + 3) != Some('*') && at(index + 3) != Some('/') {
                    item.get_or_insert(offset(index));
                }
                index = block_comment(&chars, index);
            }
            '"' => index = string(&chars, index + 1),
            '\'' => index = character_literal(&chars, index),
            '#' if next == Some('[') || (next == Some('!') && at(index + 2) == Some('[')) => {
                let inner = next == Some('!');
                if !inner {
                    item.get_or_insert(offset(index));
                }
                let start = if inner { index + 3 } else { index + 2 };
                let end = closing_bracket(&chars, start);
                let attribute: String = chars[start..end.min(chars.len())]
                    .iter()
                    .map(|&(_, character)| character)
                    .collect();
                if let Some(path) = path_attribute(&attribute) {
                    pending = Some(path);
                }
                index = end + 1;
            }
            '{' => {
                stack.push(None);
                pending = None;
                item = None;
                index += 1;
            }
            '}' => {
                if let Some(Some(declared)) = stack.pop() {
                    let declared = &mut scan.declared[declared];
                    declared.end = offset(index);
                    if let How::Inline { close, .. } = &mut declared.how {
                        *close = offset(index);
                    }
                }
                pending = None;
                item = None;
                index += 1;
            }
            ';' => {
                pending = None;
                item = None;
                index += 1;
            }
            character if character == 'r' || character == 'b' => {
                item.get_or_insert(offset(index));
                let raw = raw_string(&chars, index);
                index = if raw > index { raw } else { word(&chars, index) };
            }
            character if character.is_alphabetic() || character == '_' => {
                let start = *item.get_or_insert(offset(index));
                let end = word(&chars, index);
                let is_mod = chars[index..end]
                    .iter()
                    .map(|&(_, character)| character)
                    .eq("mod".chars());
                index = if is_mod {
                    let mut state = State {
                        scan: &mut scan,
                        stack: &mut stack,
                        pending: &mut pending,
                        item: &mut item,
                    };
                    state.declaration(&chars, contents, end, start)
                } else {
                    end
                };
            }
            _ => index += 1,
        }
    }
    scan
}

/// What `scan` keeps while it reads.
struct State<'s> {
    scan: &'s mut Scan,
    /// `None` for a brace that isn't an inline module's; its declaration's index otherwise.
    stack: &'s mut Vec<Option<usize>>,
    pending: &'s mut Option<PathAttribute>,
    item: &'s mut Option<usize>,
}

impl State<'_> {
    /// Record the declaration after a `mod` keyword that ends at `start`, of an item that starts
    /// at `item`, and return the index to read on from. Only declarations whose enclosing braces
    /// are all inline modules count.
    fn declaration(&mut self, chars: &[(usize, char)], contents: &str, start: usize, item: usize) -> usize {
        let offset = |index: usize| chars.get(index).map_or(contents.len(), |&(offset, _)| offset);
        let (name, after) = declared_name(chars, start);
        let Some(name) = name else {
            return start;
        };
        let in_modules = self.stack.iter().all(Option::is_some);
        let scope: Vec<String> = self
            .stack
            .iter()
            .flatten()
            .map(|&declared| self.scan.declared[declared].name.clone())
            .collect();
        let path = self.pending.take();
        *self.item = None;
        match chars.get(after).map(|&(_, character)| character) {
            Some(';') => {
                if in_modules {
                    let how = match path {
                        Some(PathAttribute::Path(path)) => How::Path(path),
                        Some(PathAttribute::Unknown) => How::ConditionalPath,
                        None => How::File,
                    };
                    self.scan.declared.push(Declared {
                        scope,
                        name,
                        how,
                        start: item,
                        end: offset(after),
                    });
                }
                after + 1
            }
            Some('{') => {
                let declared = in_modules.then(|| {
                    self.scan.declared.push(Declared {
                        scope,
                        name,
                        how: How::Inline {
                            open: offset(after),
                            close: contents.len(),
                            path,
                        },
                        start: item,
                        end: contents.len(),
                    });
                    self.scan.declared.len() - 1
                });
                self.stack.push(declared);
                after + 1
            }
            _ => after,
        }
    }
}

/// The index after a block comment starting at `start`, nested comments included.
fn block_comment(chars: &[(usize, char)], start: usize) -> usize {
    let mut depth = 0;
    let mut index = start;
    while index < chars.len() {
        let pair = (chars[index].1, chars.get(index + 1).map(|&(_, character)| character));
        match pair {
            ('/', Some('*')) => {
                depth += 1;
                index += 2;
            }
            ('*', Some('/')) => {
                depth -= 1;
                index += 2;
                if depth == 0 {
                    return index;
                }
            }
            _ => index += 1,
        }
    }
    index
}

/// The index after a string whose contents start at `start`.
fn string(chars: &[(usize, char)], start: usize) -> usize {
    let mut index = start;
    while index < chars.len() {
        match chars[index].1 {
            '\\' => index += 2,
            '"' => return index + 1,
            _ => index += 1,
        }
    }
    index
}

/// The index after a raw string (`r".."`, `r#".."#`, `br".."`) starting at `start`, or `start`
/// when there's none there. `scan` only calls it at the start of a word.
fn raw_string(chars: &[(usize, char)], start: usize) -> usize {
    let at = |index: usize| chars.get(index).map(|&(_, character)| character);
    let mut index = start;
    if at(index) == Some('b') {
        index += 1;
    }
    if at(index) != Some('r') {
        return start;
    }
    index += 1;
    let hashes = (index..chars.len()).take_while(|&index| at(index) == Some('#')).count();
    index += hashes;
    if at(index) != Some('"') {
        return start;
    }
    index += 1;
    while index < chars.len() {
        if at(index) == Some('"') && (1..=hashes).all(|offset| at(index + offset) == Some('#')) {
            return index + 1 + hashes;
        }
        index += 1;
    }
    index
}

/// The index after a character literal at `start`, or after the quote of a lifetime.
fn character_literal(chars: &[(usize, char)], start: usize) -> usize {
    let at = |index: usize| chars.get(index).map(|&(_, character)| character);
    match at(start + 1) {
        Some('\\') => (start + 3..chars.len())
            .find(|&index| at(index) == Some('\''))
            .map_or(chars.len(), |index| index + 1),
        Some(_) if at(start + 2) == Some('\'') => start + 3,
        _ => start + 1,
    }
}

/// The index of the `]` closing an attribute whose contents start at `start`.
fn closing_bracket(chars: &[(usize, char)], start: usize) -> usize {
    let mut depth = 1;
    let mut index = start;
    while index < chars.len() {
        match chars[index].1 {
            '"' => {
                index = string(chars, index + 1);
                continue;
            }
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return index;
                }
            }
            _ => {}
        }
        index += 1;
    }
    index
}

/// The index after the identifier starting at `start`.
fn word(chars: &[(usize, char)], start: usize) -> usize {
    (start..chars.len())
        .find(|&index| !(chars[index].1.is_alphanumeric() || chars[index].1 == '_'))
        .unwrap_or(chars.len())
}

/// The module name after `mod`, raw identifiers unwrapped, and the index of the first character
/// after it that isn't whitespace.
fn declared_name(chars: &[(usize, char)], start: usize) -> (Option<String>, usize) {
    let skip = |mut index: usize| {
        while chars
            .get(index)
            .is_some_and(|&(_, character)| character.is_whitespace())
        {
            index += 1;
        }
        index
    };
    let mut index = skip(start);
    if chars.get(index).map(|&(_, character)| character) == Some('r')
        && chars.get(index + 1).map(|&(_, character)| character) == Some('#')
    {
        index += 2;
    }
    let end = word(chars, index);
    if end == index {
        return (None, index);
    }
    let name: String = chars[index..end].iter().map(|&(_, character)| character).collect();
    (Some(name), skip(end))
}

/// What an attribute says about the file of the module after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PathAttribute {
    /// `#[path = ".."]`, or a raw string.
    Path(String),
    /// A path that can't be read with certainty: set by `cfg_attr`, with escapes, or not a
    /// string literal.
    Unknown,
}

/// The path an attribute gives a module's file, if it gives one.
fn path_attribute(attribute: &str) -> Option<PathAttribute> {
    let attribute = attribute.trim();
    if let Some(rest) = attribute.strip_prefix("path") {
        let value = rest.trim_start().strip_prefix('=')?.trim();
        return Some(literal(value).map_or(PathAttribute::Unknown, PathAttribute::Path));
    }
    (attribute.starts_with("cfg_attr") && attribute.contains("path")).then_some(PathAttribute::Unknown)
}

/// The value of a string literal without escapes, `".."`, or of a raw one, `r".."` or
/// `r#".."#`.
fn literal(text: &str) -> Option<String> {
    if let Some(quoted) = text.strip_prefix('"') {
        let value = quoted.strip_suffix('"')?;
        return (!value.contains(['\\', '"'])).then(|| value.to_owned());
    }
    let raw = text.strip_prefix('r')?;
    let hashes = raw.len() - raw.trim_start_matches('#').len();
    let fence = "#".repeat(hashes);
    let value = raw[hashes..].strip_prefix('"')?.strip_suffix(&format!("\"{fence}"))?;
    Some(value.to_owned())
}

impl Scan {
    /// How `name` is declared in `scope`, or `None`. A module declared more than once, as
    /// `#[cfg]` variants are, is an error: its file depends on the build.
    pub(crate) fn find(&self, scope: &[String], name: &str) -> Result<Option<&How>, String> {
        let mut found = self
            .declared
            .iter()
            .filter(|declared| declared.scope == scope && declared.name == name);
        let first = found.next();
        if found.next().is_some() {
            return Err(
                "more than once, as `#[cfg]` variants do, so which file holds it depends on the build".to_owned(),
            );
        }
        Ok(first.map(|declared| &declared.how))
    }

    /// `contents` with `pub mod name;` declared in `scope`: in alphabetical order within the
    /// scope's last run of `mod name;` items, as rustfmt keeps them, or else at the scope's end.
    /// It goes before a whole item or after one, its attributes and doc comments included, so it
    /// never takes over another item's attribute.
    pub(crate) fn insert(&self, contents: &str, scope: &[String], name: &str) -> String {
        let line = format!("pub mod {name};");
        let mut lines: Vec<String> = contents.lines().map(ToOwned::to_owned).collect();
        let (first, last, block) = match self.block(contents, scope) {
            None => (0, lines.len(), None),
            Some((open, close)) => {
                let open_line = line_of(contents, open);
                let close_line = line_of(contents, close);
                if open_line == close_line {
                    return single_line(contents, open, close, &line);
                }
                (open_line + 1, close_line, Some(open_line))
            }
        };
        let indent = |text: &str| text[..text.len() - text.trim_start().len()].to_owned();
        // `mod name;` items of the scope, as their first and last lines, in source order.
        let items: Vec<(usize, usize, &str)> = self
            .declared
            .iter()
            .filter(|declared| declared.scope == scope && !matches!(declared.how, How::Inline { .. }))
            .map(|declared| {
                (
                    line_of(contents, declared.start),
                    line_of(contents, declared.end),
                    declared.name.as_str(),
                )
            })
            .collect();
        let run_start = (1..items.len())
            .rev()
            .find(|&index| items[index].0 != items[index - 1].1 + 1)
            .unwrap_or(0);
        let run = &items[run_start.min(items.len())..];
        let (index, indent) = if let Some(&(_, end, _)) = run.last() {
            match run.iter().find(|&&(_, _, existing)| existing > name) {
                Some(&(start, _, _)) => (start, indent(&lines[start])),
                None => (end + 1, indent(&lines[run[run.len() - 1].0])),
            }
        } else {
            let inner = (first..last)
                .find(|&index| !lines[index].trim().is_empty())
                .map(|index| indent(&lines[index]));
            let outer = block.map(|open| format!("{}    ", indent(&lines[open])));
            (last, inner.or(outer).unwrap_or_default())
        };
        lines.insert(index, format!("{indent}{line}"));
        let mut updated = lines.join("\n");
        updated.push('\n');
        updated
    }

    /// The braces of the inline module at `scope`, or `None` for the file itself.
    fn block(&self, contents: &str, scope: &[String]) -> Option<(usize, usize)> {
        let (name, outer) = scope.split_last()?;
        self.declared.iter().find_map(|declared| match declared.how {
            How::Inline { open, close, .. } if declared.scope == outer && &declared.name == name => {
                Some((open, close.min(contents.len())))
            }
            _ => None,
        })
    }
}

/// The line holding byte `offset`.
fn line_of(contents: &str, offset: usize) -> usize {
    contents[..offset].matches('\n').count()
}

/// `mod x { .. }` on one line, opened on its own lines with `line` declared inside.
fn single_line(contents: &str, open: usize, close: usize, line: &str) -> String {
    let start = contents[..open].rfind('\n').map_or(0, |index| index + 1);
    let outer: String = contents[start..]
        .chars()
        .take_while(|character| character.is_whitespace() && *character != '\n')
        .collect();
    let inside = contents[open + 1..close].trim();
    let mut body = String::from("\n");
    if !inside.is_empty() {
        let _ = writeln!(body, "{outer}    {inside}");
    }
    let _ = write!(body, "{outer}    {line}\n{outer}");
    let mut updated = format!("{}{body}{}", &contents[..=open], &contents[close..]);
    if !updated.ends_with('\n') {
        updated.push('\n');
    }
    updated
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(contents: &str, scope: &[&str], name: &str) -> Result<Option<How>, String> {
        let scope: Vec<String> = scope.iter().map(|segment| (*segment).to_owned()).collect();
        scan(contents).find(&scope, name).map(Option::<&How>::cloned)
    }

    /// A shebang line is no comment and no string: what follows it is read (fuzz `modules`).
    #[test]
    fn a_shebang_line_is_skipped() {
        let contents = "#!/*S?6633-&66\npub mod actions;\n";
        assert!(matches!(scan(contents).find(&[], "actions"), Ok(Some(_))));
        let inserted = scan("#!/*S?66\n").insert("#!/*S?66\n", &[], "u6");
        assert!(matches!(scan(&inserted).find(&[], "u6"), Ok(Some(_))), "{inserted}");
        // An inner attribute isn't a shebang.
        let attribute = "#![allow(dead_code)]\npub mod actions;\n";
        assert!(matches!(scan(attribute).find(&[], "actions"), Ok(Some(_))));
        assert_eq!(without_shebang(attribute), attribute);
        assert_eq!(without_shebang("#!/usr/bin/env run"), " ".repeat(18));
    }

    #[test]
    fn declarations_are_found_by_scope() {
        let source = r##"
//! mod not_this; /* mod nor_this; */
#![allow(dead_code)]
/* outer /* nested mod hidden; */ still a comment */
const TEXT: &str = "mod in_a_string;";
const RAW: &str = r#"mod in_a_raw_string { }"#;
const BYTES: &[u8] = br"mod bytes;";
const BRACE: char = '{';
const ESCAPED: char = '\'';
fn lifetime<'a>(value: &'a str) -> &'a str { mod in_a_function; value }
#[path = "custom/logic.rs"]
pub(crate) mod logic;
#[cfg_attr(test, path = "fake.rs")]
mod faked;
#[cfg(unix)]
mod twice;
#[cfg(not(unix))]
mod twice;
pub mod r#type;
pub mod app {
    //! Inline.
    pub mod actions;
    mod nested {
        #[path = "here.rs"] mod here;
    }
}
mod plain;
"##;
        assert_eq!(
            found(source, &[], "logic"),
            Ok(Some(How::Path("custom/logic.rs".to_owned())))
        );
        assert_eq!(found(source, &[], "faked"), Ok(Some(How::ConditionalPath)));
        assert!(found(source, &[], "twice").unwrap_err().contains("more than once"));
        assert_eq!(found(source, &[], "type"), Ok(Some(How::File)));
        assert!(matches!(found(source, &[], "app"), Ok(Some(How::Inline { .. }))));
        assert_eq!(found(source, &["app"], "actions"), Ok(Some(How::File)));
        assert_eq!(
            found(source, &["app", "nested"], "here"),
            Ok(Some(How::Path("here.rs".to_owned())))
        );
        assert_eq!(found(source, &[], "plain"), Ok(Some(How::File)));
        for hidden in [
            "not_this",
            "nor_this",
            "hidden",
            "in_a_string",
            "in_a_raw_string",
            "bytes",
            "in_a_function",
            "actions",
        ] {
            assert_eq!(found(source, &[], hidden), Ok(None), "{hidden}");
        }
    }

    #[allow(
        clippy::cognitive_complexity,
        reason = "one assertion per case: each `assert!` expands to a branch"
    )]
    #[test]
    fn attributes_that_aren_t_paths_are_ignored() {
        assert_eq!(path_attribute("derive(Debug)"), None);
        assert_eq!(path_attribute("path"), None);
        assert_eq!(
            path_attribute("path = other"),
            Some(PathAttribute::Unknown),
            "not a literal"
        );
        assert_eq!(
            path_attribute(r#"path = "a\\b.rs""#),
            Some(PathAttribute::Unknown),
            "escapes aren't read"
        );
        assert_eq!(found("#[doc = \"]\"] mod x;", &[], "x"), Ok(Some(How::File)));
        assert_eq!(
            found("#[path = \"x.rs\"] fn f() {} mod x;", &[], "x"),
            Ok(Some(How::File))
        );
        assert_eq!(found("mod", &[], "mod"), Ok(None), "no name");
        assert_eq!(found("mod x", &[], "x"), Ok(None), "unfinished");
        assert_eq!(found("mod x {", &[], "x").map(|how| how.is_some()), Ok(true));
        assert_eq!(found("'\\u{7b}' mod x;", &[], "x"), Ok(Some(How::File)));
        assert_eq!(found("\"unterminated", &[], "x"), Ok(None));
        assert_eq!(found("/* unterminated", &[], "x"), Ok(None));
        assert_eq!(found("r#\"unterminated", &[], "x"), Ok(None));
        assert_eq!(found("#[path = \"x\"", &[], "x"), Ok(None));
        assert_eq!(found("'\\''", &[], "x"), Ok(None));
        assert_eq!(found("r\"\" b'x' br#\"\"# rb mod x;", &[], "x"), Ok(Some(How::File)));
        assert_eq!(found("'\\", &[], "x"), Ok(None));
        assert_eq!(
            found("\"a \\\" mod y;\" mod x;", &[], "x"),
            Ok(Some(How::File)),
            "an escaped quote"
        );
        assert_eq!(found("\"a \\\" mod y;\" mod x;", &[], "y"), Ok(None));
        assert_eq!(found("0b1010; mod x;", &[], "x"), Ok(Some(How::File)));
        assert_eq!(
            found("#[cases([1, 2])]\n#[path = \"p.rs\"]\nmod x;", &[], "x"),
            Ok(Some(How::Path("p.rs".to_owned()))),
            "nested brackets"
        );
    }

    /// Review majors: a new declaration never takes over another item's attribute, multi-line,
    /// separated by a blank line, or a doc comment; inline `#[path]` and raw-string paths are
    /// read.
    #[test]
    fn items_keep_their_attributes() {
        let insert = |source: &str, name: &str| scan(source).insert(source, &[], name);
        let source = "#[cfg(\n    any()\n)]\npub mod zed;\n";
        assert_eq!(
            insert(source, "actions"),
            "pub mod actions;\n#[cfg(\n    any()\n)]\npub mod zed;\n"
        );
        let source = "pub mod a;\n#[cfg(test)]\n\npub mod zed;\n";
        assert_eq!(
            insert(source, "b"),
            "pub mod a;\npub mod b;\n#[cfg(test)]\n\npub mod zed;\n"
        );
        let source = "pub mod a;\n/// Docs.\n/** More. */\npub mod zed;\n";
        assert_eq!(
            insert(source, "b"),
            "pub mod a;\npub mod b;\n/// Docs.\n/** More. */\npub mod zed;\n"
        );
        let source = "#[cfg(test)]\npub mod a;\n";
        assert_eq!(
            insert(source, "b"),
            "#[cfg(test)]\npub mod a;\npub mod b;\n",
            "after the item"
        );
        let source = "//// Not a doc comment.\n/**/\npub mod a;\n";
        assert_eq!(
            insert(source, "b"),
            "//// Not a doc comment.\n/**/\npub mod a;\npub mod b;\n"
        );

        let source = "#[path = \"relocated\"]\npub mod logic {}\n";
        assert_eq!(
            found(source, &[], "logic"),
            Ok(Some(How::Inline {
                open: source.find('{').unwrap(),
                close: source.find('}').unwrap(),
                path: Some(PathAttribute::Path("relocated".to_owned())),
            }))
        );
        let source = "#[path = r#\"relocated/actions.rs\"#]\npub mod actions;\nmod b {}\n#[path = r\"x.rs\"] mod c;\n";
        assert_eq!(
            found(source, &[], "actions"),
            Ok(Some(How::Path("relocated/actions.rs".to_owned())))
        );
        assert_eq!(found(source, &[], "c"), Ok(Some(How::Path("x.rs".to_owned()))));
        assert!(matches!(
            found(source, &[], "b"),
            Ok(Some(How::Inline { path: None, .. }))
        ));
        assert_eq!(literal("r#\"x\""), None, "an unclosed raw string");
        assert_eq!(literal("x"), None);
    }

    #[test]
    fn declarations_go_in_order_in_their_scope() {
        let source = "pub mod a;\npub mod c;\n\nfn main() {}\n";
        assert_eq!(
            scan(source).insert(source, &[], "b"),
            "pub mod a;\npub mod b;\npub mod c;\n\nfn main() {}\n"
        );
        assert_eq!(scan("").insert("", &[], "x"), "pub mod x;\n");
        let source = "#[path = \"l.rs\"]\npub mod logic;\npub mod procedures;\n";
        assert_eq!(
            scan(source).insert(source, &[], "actions"),
            "pub mod actions;\n#[path = \"l.rs\"]\npub mod logic;\npub mod procedures;\n",
            "before the whole item, never between an attribute and its declaration"
        );
        assert_eq!(
            scan("fn f() {}").insert("fn f() {}", &[], "z"),
            "fn f() {}\npub mod z;\n"
        );

        let source = "pub mod a;\npub mod app {\n    pub mod m;\n    pub mod z;\n    fn f() {\n        mod q;\n    }\n}\npub mod y;\n";
        assert_eq!(
            scan(source).insert(source, &["app".to_owned()], "n"),
            "pub mod a;\npub mod app {\n    pub mod m;\n    pub mod n;\n    pub mod z;\n    fn f() {\n        mod q;\n    }\n}\npub mod y;\n"
        );
        assert_eq!(
            scan(source).insert(source, &[], "b"),
            "pub mod a;\npub mod app {\n    pub mod m;\n    pub mod z;\n    fn f() {\n        mod q;\n    }\n}\npub mod b;\npub mod y;\n",
            "the inline module's lines aren't the file's"
        );

        let source = "pub mod app {\n    //! Inline.\n}\n";
        assert_eq!(
            scan(source).insert(source, &["app".to_owned()], "actions"),
            "pub mod app {\n    //! Inline.\n    pub mod actions;\n}\n"
        );
        let source = "  pub mod app {\n}";
        assert_eq!(
            scan(source).insert(source, &["app".to_owned()], "actions"),
            "  pub mod app {\n      pub mod actions;\n}\n"
        );
        let source = "    pub mod app {}";
        assert_eq!(
            scan(source).insert(source, &["app".to_owned()], "actions"),
            "    pub mod app {\n        pub mod actions;\n    }\n"
        );
        let source = "//! Root.\n  mod app {}\n";
        assert_eq!(
            scan(source).insert(source, &["app".to_owned()], "c"),
            "//! Root.\n  mod app {\n      pub mod c;\n  }\n"
        );
        let source = "mod app { mod b; }\n";
        assert_eq!(
            scan(source).insert(source, &["app".to_owned()], "c"),
            "mod app {\n    mod b;\n    pub mod c;\n}\n"
        );
        let source = "mod outer {\n    mod app {\n    }\n}\n";
        let scope = ["outer".to_owned(), "app".to_owned()];
        assert_eq!(
            scan(source).insert(source, &scope, "c"),
            "mod outer {\n    mod app {\n        pub mod c;\n    }\n}\n"
        );
    }
}
