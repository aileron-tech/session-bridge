//! Finding requirement ids in one tracked file (REQ-044 Trace rules). Pure.
//!
//! A test is annotated by a comment naming requirement ids:
//! - Rust: a `/* ... */` comment directly before a function whose attributes
//!   (other attributes may come between) include `#[test]`, `#[tokio::test]`
//!   or any `#[...::test]`;
//! - `qa/domains/*.ts`: a member `<name>: async (ctx) =>` of a domain, with a
//!   comment directly before it or inside its body before its first step;
//! - `*.test.ts`: a `test(` or `it(` call, with a comment directly before it
//!   or inside it.
//!
//! The ids in such a comment are test references; every other id in the
//! file is a code reference. A test with no such comment is a G-2 site.
use super::{RefKind, Reference, Scan, TestSite};
use crate::requirements::ReqId;
use std::collections::BTreeSet;

/// The requirement ids named on `line`: `REQ-` and at least 3 digits, not
/// part of a longer word, and not a label's (`REQ-051 #6`).
pub fn ids(line: &str) -> Vec<ReqId> {
    let bytes = line.as_bytes();
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(pos) = line[at..].find("REQ-") {
        let start = at + pos;
        let digits = bytes[start + 4..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count();
        let before_ok = start == 0 || !is_word(bytes[start - 1]);
        let end = start + 4 + digits;
        let after_ok = end == bytes.len() || !is_word(bytes[end]);
        // `REQ-051 #6` is a label (A-1, AC-30): shown to readers, never a
        // reference, so a test annotated only so stays unannotated (G-2).
        let label =
            bytes[end..].starts_with(b" #") && bytes.get(end + 2).is_some_and(u8::is_ascii_digit);
        if before_ok
            && after_ok
            && !label
            && (3..=9).contains(&digits)
            && let Ok(n) = line[start + 4..end].parse::<u32>()
        {
            found.push(ReqId(n));
        }
        at = start + 4;
    }
    found
}
fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

/// The scan of the tracked file `path` (relative, `/`-separated) with the
/// content `text`.
pub fn scan_file(path: &str, text: &str) -> Scan {
    // An id inside a Rust string literal (a test fixture, a message) is
    // neither an annotation nor a code reference.
    let blanked;
    let text = if path.ends_with(".rs") {
        blanked = blank_rust_strings(text);
        blanked.as_str()
    } else {
        text
    };
    let lines: Vec<&str> = text.lines().collect();
    let mut tests = Tests::default();
    if path.ends_with(".rs") {
        rust_tests(&lines, &mut tests);
    } else if path.starts_with("qa/domains/") && path.ends_with(".ts") {
        member_tests(&lines, &mut tests);
    } else if path.ends_with(".test.ts") {
        call_tests(&lines, &mut tests);
    }
    let mut refs = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let kind = if tests.annotation.contains(&i) {
            RefKind::Test
        } else {
            RefKind::Code
        };
        for id in ids(line) {
            refs.push(Reference {
                file: path.to_owned(),
                line: i as u32 + 1,
                id,
                kind,
            });
        }
    }
    let unannotated = tests
        .unannotated
        .into_iter()
        .map(|(i, name)| TestSite {
            file: path.to_owned(),
            line: i as u32 + 1,
            name,
        })
        .collect();
    Scan { refs, unannotated }
}

/// `text` with the contents of every Rust string literal (plain, byte, raw
/// with any number of `#`) and char literal turned into spaces, newlines
/// kept so line numbers stay; comments and code are left as they are.
pub fn blank_rust_strings(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let blank = |c: char| if c == '\n' { '\n' } else { ' ' };
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        let prev_word = i > 0 && word(chars[i - 1]);
        // A line comment, to its end.
        if c == '/' && next == Some('/') {
            while i < chars.len() && chars[i] != '\n' {
                out.push(chars[i]);
                i += 1;
            }
            continue;
        }
        // A block comment, nested as Rust nests them.
        if c == '/' && next == Some('*') {
            let mut depth = 0;
            while i < chars.len() {
                if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                    depth += 1;
                    out.push_str("/*");
                    i += 2;
                } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    out.push_str("*/");
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    out.push(chars[i]);
                    i += 1;
                }
            }
            continue;
        }
        // A raw string: r"..", r#".."#, br#".."#.
        let raw_at = if c == 'r' && !prev_word {
            Some(i + 1)
        } else if c == 'b' && next == Some('r') && !prev_word {
            Some(i + 2)
        } else {
            None
        };
        if let Some(mut j) = raw_at {
            let mut hashes = 0;
            while chars.get(j) == Some(&'#') {
                hashes += 1;
                j += 1;
            }
            if chars.get(j) == Some(&'"') {
                out.extend(&chars[i..=j]);
                i = j + 1;
                let closes = |at: usize| {
                    chars.get(at) == Some(&'"')
                        && (1..=hashes).all(|k| chars.get(at + k) == Some(&'#'))
                };
                while i < chars.len() && !closes(i) {
                    out.push(blank(chars[i]));
                    i += 1;
                }
                let end = (i + 1 + hashes).min(chars.len());
                out.extend(&chars[i.min(chars.len())..end]);
                i = end;
                continue;
            }
        }
        // A string or a byte string.
        if c == '"' || (c == 'b' && next == Some('"') && !prev_word) {
            let open = if c == 'b' { 2 } else { 1 };
            out.extend(&chars[i..i + open]);
            i += open;
            while i < chars.len() && chars[i] != '"' {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    out.push(' ');
                    out.push(blank(chars[i + 1]));
                    i += 2;
                } else {
                    out.push(blank(chars[i]));
                    i += 1;
                }
            }
            if i < chars.len() {
                out.push('"');
                i += 1;
            }
            continue;
        }
        // A char literal ('"', '\'', '\u{..}'); a lifetime is left alone.
        if c == '\'' {
            let end = if next == Some('\\') {
                (i + 3..(i + 14).min(chars.len())).find(|&k| chars[k] == '\'')
            } else if chars.get(i + 2) == Some(&'\'') {
                Some(i + 2)
            } else {
                None
            };
            if let Some(end) = end {
                out.push('\'');
                out.extend((i + 1..end).map(|k| blank(chars[k])));
                out.push('\'');
                i = end + 1;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

/// The test annotations of a file: the comment lines that annotate a test,
/// and the tests without one (line index, name).
#[derive(Default)]
struct Tests {
    annotation: BTreeSet<usize>,
    unannotated: Vec<(usize, String)>,
}
impl Tests {
    /// Records the test at `line` named `name`, annotated by those of
    /// `comments` that name an id.
    fn add(&mut self, lines: &[&str], line: usize, name: String, comments: &[usize]) {
        let naming: Vec<usize> = comments
            .iter()
            .copied()
            .filter(|c| !ids(lines[*c]).is_empty())
            .collect();
        if naming.is_empty() {
            self.unannotated.push((line, name));
        } else {
            self.annotation.extend(naming);
        }
    }
}

fn is_comment(trimmed: &str) -> bool {
    trimmed.starts_with("//") || trimmed.starts_with("/*") || trimmed.starts_with('*')
}

/// The comment lines directly above `line`, and (Rust) the attributes among
/// them, walking up until a line that is neither.
fn above(lines: &[&str], line: usize, attributes: bool) -> (Vec<usize>, Vec<String>) {
    let mut comments = Vec::new();
    let mut attrs = Vec::new();
    let mut i = line;
    let mut in_block = false;
    while i > 0 {
        i -= 1;
        let t = lines[i].trim();
        if in_block {
            comments.push(i);
            if t.contains("/*") {
                in_block = false;
            }
        } else if t.ends_with("*/") {
            comments.push(i);
            in_block = !t.contains("/*");
        } else if t.starts_with("//") {
            comments.push(i);
        } else if attributes && t.starts_with("#[") {
            attrs.push(t.to_owned());
        } else {
            break;
        }
    }
    (comments, attrs)
}

/// Whether a Rust attribute marks a test: `#[test]`, `#[tokio::test]`, any
/// `#[...::test]`, with or without arguments.
fn is_test_attr(attr: &str) -> bool {
    let inner = attr.trim_start_matches("#[");
    let path: String = inner
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == ':')
        .collect();
    path == "test" || path.ends_with("::test")
}

/// The function a Rust line declares, if any.
fn rust_fn(trimmed: &str) -> Option<String> {
    let mut rest = trimmed;
    for prefix in [
        "pub(crate) ",
        "pub(super) ",
        "pub ",
        "async ",
        "unsafe ",
        "const ",
    ] {
        if let Some(r) = rest.strip_prefix(prefix) {
            rest = r;
        }
    }
    let rest = rest.strip_prefix("async ").unwrap_or(rest);
    let name: String = rest
        .strip_prefix("fn ")?
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    (!name.is_empty()).then_some(name)
}

fn rust_tests(lines: &[&str], tests: &mut Tests) {
    for (i, line) in lines.iter().enumerate() {
        let Some(name) = rust_fn(line.trim()) else {
            continue;
        };
        let (comments, attrs) = above(lines, i, true);
        if attrs.iter().any(|a| is_test_attr(a)) {
            // Block comments only: a `//` line is not an annotation.
            let blocks: Vec<usize> = comments
                .into_iter()
                .filter(|c| !lines[*c].trim().starts_with("//"))
                .collect();
            tests.add(lines, i, name, &blocks);
        }
    }
}

/// A domain member `<name>: async (<param>) =>`, by name.
fn qa_member(line: &str) -> Option<String> {
    let t = line.trim();
    let (key, rest) = t.split_once(':')?;
    let key = key.trim().trim_matches('"').trim_matches('\'');
    let valid = !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '-'));
    let rest = rest.trim_start().strip_prefix("async")?.trim_start();
    let params = rest.strip_prefix('(')?;
    let (param, after) = params.split_once(')')?;
    let single = !param.contains(',');
    (valid && single && after.trim_start().starts_with("=>")).then(|| key.to_owned())
}

fn member_tests(lines: &[&str], tests: &mut Tests) {
    let members: Vec<(usize, String)> = lines
        .iter()
        .enumerate()
        .filter_map(|(i, l)| qa_member(l).map(|n| (i, n)))
        .collect();
    for (k, (i, name)) in members.iter().enumerate() {
        let (mut comments, _) = above(lines, *i, false);
        let end = members.get(k + 1).map_or(lines.len(), |(n, _)| *n);
        let next_above = above_next(lines, members.get(k + 1));
        for (j, line) in lines.iter().enumerate().take(end).skip(i + 1) {
            if line.contains("ctx.step(") {
                break;
            }
            if is_comment(line.trim()) && !next_above.contains(&j) {
                comments.push(j);
            }
        }
        tests.add(lines, *i, name.clone(), &comments);
    }
}

/// The comment lines directly above the next test, which annotate that one.
fn above_next(lines: &[&str], next: Option<&(usize, String)>) -> BTreeSet<usize> {
    next.map(|(n, _)| above(lines, *n, false).0.into_iter().collect())
        .unwrap_or_default()
}

/// A `test(` or `it(` call (also `.only`, `.skip`, `.each`), by its title.
fn ts_test(line: &str) -> Option<String> {
    let t = line.trim();
    let rest = t.strip_prefix("test").or_else(|| t.strip_prefix("it"))?;
    let rest = match rest.strip_prefix('.') {
        Some(r) => r.trim_start_matches(|c: char| c.is_alphanumeric()),
        None => rest,
    };
    let rest = rest.strip_prefix('(')?.trim_start();
    let quote = rest
        .chars()
        .next()
        .filter(|c| matches!(c, '"' | '\'' | '`'))?;
    let title: String = rest[1..].chars().take_while(|c| *c != quote).collect();
    Some(title)
}

fn call_tests(lines: &[&str], tests: &mut Tests) {
    let sites: Vec<(usize, String)> = lines
        .iter()
        .enumerate()
        .filter_map(|(i, l)| ts_test(l).map(|n| (i, n)))
        .collect();
    for (k, (i, name)) in sites.iter().enumerate() {
        let (mut comments, _) = above(lines, *i, false);
        let end = sites.get(k + 1).map_or(lines.len(), |(n, _)| *n);
        // Inside the call: its body up to the next test; a comment there
        // directly before that next test belongs to the next one.
        let next_above = above_next(lines, sites.get(k + 1));
        for (j, line) in lines.iter().enumerate().take(end).skip(i + 1) {
            if is_comment(line.trim()) && !next_above.contains(&j) {
                comments.push(j);
            }
        }
        tests.add(lines, *i, name.clone(), &comments);
    }
}
