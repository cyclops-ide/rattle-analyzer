//! This module finds the crates of a workspace in its Bazel files. It does not run Bazel.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Target {
    pub rule: String,
    pub name: String,
    /// The folder of the Bazel file.
    pub folder: PathBuf,
    /// The labels, with the text of the file.
    pub deps: Vec<String>,
    pub test_deps: Vec<String>,
    pub root: Option<String>,
    /// The target that an `alias` replaces. If the alias has a `select`, this is its default
    /// target.
    pub actual: Option<String>,
    pub features: Vec<String>,
    pub edition: Option<String>,
    pub uses_core: bool,
}

/// Gives the calls of rules in a Bazel file.
pub fn targets(folder: &Path, text: &str) -> Vec<Target> {
    let mut found = Vec::new();
    let bytes = text.as_bytes();
    let mut line_start = 0;
    while line_start < bytes.len() {
        let line = &text[line_start..];
        let word = line
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(line.len());
        if word > 0 && line[word..].starts_with('(') {
            let start = line_start + word;
            let end = close(bytes, start);
            let arguments = arguments(&text[start + 1..end.max(start + 1)]);
            if let Some(name) = arguments
                .get("name")
                .and_then(|it| strings(it).into_iter().next())
            {
                let list = |key: &str| arguments.get(key).map(|it| strings(it)).unwrap_or_default();
                found.push(Target {
                    rule: line[..word].to_owned(),
                    name,
                    folder: folder.to_owned(),
                    deps: list("deps"),
                    test_deps: list("test_deps"),
                    root: list("root").into_iter().next(),
                    actual: {
                        let all = list("actual");
                        let default = all
                            .iter()
                            .position(|it| it == "//conditions:default")
                            .and_then(|at| all.get(at + 1));
                        default.or(all.first()).cloned()
                    },
                    features: list("crate_features"),
                    edition: list("crate_edition").into_iter().next(),
                    uses_core: arguments
                        .get("uses_core")
                        .is_none_or(|it| it.trim() != "False"),
                });
            }
            line_start = end;
        }
        line_start += text[line_start..]
            .find('\n')
            .map_or(text.len(), |at| at + 1);
    }
    found
}

/// Goes to the end of a comment or a string that starts at this position.
fn skip(bytes: &[u8], at: usize) -> usize {
    match bytes[at] {
        b'#' => bytes[at..]
            .iter()
            .position(|b| *b == b'\n')
            .map_or(bytes.len(), |n| at + n),
        quote @ (b'"' | b'\'') => {
            let mut end = at + 1;
            while end < bytes.len() && bytes[end] != quote {
                end += if bytes[end] == b'\\' { 2 } else { 1 };
            }
            (end + 1).min(bytes.len())
        }
        _ => at + 1,
    }
}

fn close(bytes: &[u8], open: usize) -> usize {
    let (mut depth, mut at) = (0, open);
    while at < bytes.len() {
        match bytes[at] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    return at;
                }
            }
            _ => {}
        }
        at = skip(bytes, at);
    }
    bytes.len()
}

fn arguments(text: &str) -> BTreeMap<&str, &str> {
    let bytes = text.as_bytes();
    let (mut found, mut depth, mut at, mut start) = (BTreeMap::new(), 0, 0, 0);
    let mut add = |part: &'_ str, range: std::ops::Range<usize>| {
        let _ = part;
        let part = &text[range];
        if let Some((key, value)) = part.split_once('=') {
            let key = key.trim().rsplit('\n').next().unwrap_or("").trim();
            if key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                found.insert(key, value);
            }
        }
    };
    while at < bytes.len() {
        match bytes[at] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => {
                add("", start..at);
                start = at + 1;
            }
            _ => {}
        }
        at = skip(bytes, at).min(bytes.len());
    }
    add("", start..bytes.len());
    found
}

fn strings(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let (mut found, mut at) = (Vec::new(), 0);
    while at < bytes.len() {
        let end = skip(bytes, at);
        if matches!(bytes[at], b'"' | b'\'') && end > at + 1 {
            found.push(text[at + 1..end - 1].to_owned());
        }
        at = end;
    }
    found
}

/// Gives the parts of a label: its Bazel module, the folder below the root of that module, and the
/// name of the target.
pub fn label<'a>(label: &'a str, package: &'a str) -> (Option<&'a str>, String, String) {
    let (module, rest) = match label.strip_prefix('@') {
        Some(rest) => {
            let rest = rest.trim_start_matches('@');
            let (module, path) = rest.split_once("//").unwrap_or((rest, ""));
            (Some(module), format!("//{path}"))
        }
        None => (None, label.to_owned()),
    };
    let (path, name) = match rest.strip_prefix("//") {
        Some(path) => match path.split_once(':') {
            Some((path, name)) => (path.to_owned(), name.to_owned()),
            None => (
                path.to_owned(),
                path.rsplit('/').next().unwrap_or(path).to_owned(),
            ),
        },
        None => (package.to_owned(), rest.trim_start_matches(':').to_owned()),
    };
    (module, path, name)
}

pub fn normalize(path: &Path) -> PathBuf {
    let mut parts = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                parts.pop();
            }
            Component::CurDir => {}
            part => parts.push(part),
        }
    }
    parts
}
