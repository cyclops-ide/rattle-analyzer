//! This module holds a snapshot of all the data of the server. A request reads only its snapshot.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ide::{Analysis, Cancellable, NavigationTarget, RootDatabase, TextRange, TextSize};
use lsp_types::{Location, Uri};
use rayon::iter::ParallelIterator as _;
use vfs::FileId;

use super::links::Links;
use crate::antt::library::{FileAt, Library};
use crate::antt::syntax::Place;
use crate::host::{File, Files};
use crate::position::{Encoding, Lines};
use crate::workspace::Workspace;

pub struct World {
    pub analysis: Analysis,
    pub db: RootDatabase,
    pub files: Arc<Files>,
    pub workspace: Arc<Workspace>,
    pub antt: Arc<Library>,
    pub links: Arc<Links>,
    pub names: Arc<Names>,
    pub encoding: Encoding,
}

/// A location in the text of a file.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Target {
    pub path: PathBuf,
    /// The range of the full declaration.
    pub whole: Place,
    /// The range of its name.
    pub name: Place,
}

/// The text of a request.
pub enum Text<'a> {
    Code(FileId, &'a File),
    Antt(FileAt),
}

pub fn span(range: TextRange) -> Range<u32> {
    range.start().into()..range.end().into()
}

pub fn text_range(range: &Range<u32>) -> TextRange {
    TextRange::new(TextSize::new(range.start), TextSize::new(range.end))
}

/// The suffix that the translator adds to a method of the Rust dialect.
pub fn shown_name(name: &str) -> &str {
    name.strip_suffix(crate::translate::DIALECT_SUFFIX)
        .unwrap_or(name)
}

impl World {
    pub fn text(&self, path: &Path) -> Option<Text<'_>> {
        if let Some((id, file)) = self.files.at(path) {
            return Some(Text::Code(id, file));
        }
        self.antt.ids.get(path).map(|at| Text::Antt(*at))
    }

    /// Gives the text of a file and its lines.
    pub fn lines<R>(&self, path: &Path, with: impl FnOnce(&str, &Lines) -> R) -> Option<R> {
        if let Some((_, file)) = self.files.at(path) {
            return Some(with(&file.source, &file.lines));
        }
        let text = self.antt.read(path)?;
        Some(with(&text, &Lines::new(&text)))
    }

    pub fn location(&self, path: &Path, place: &Place) -> Option<Location> {
        let range = self.lines(path, |text, lines| lines.range(text, place, self.encoding))?;
        Some(Location {
            uri: self.names.uri(path)?,
            range,
        })
    }

    /// Gives the location in the source of a target of rust-analyzer. The result is `None` for text
    /// that only the view has.
    pub fn target(&self, target: &NavigationTarget) -> Option<Target> {
        let file = self.files.get(target.file_id);
        if file.is_gone {
            return None;
        }
        let name = target.focus_range.unwrap_or(target.full_range);
        let name = match target.focus_range {
            Some(focus) => file
                .view
                .exact_to_source(span(focus))
                .or_else(|| file.view.range_to_source(span(focus))),
            // The target of a module is its full file.
            None if name.len() == TextSize::new(file.view.text.len() as u32) => Some(0..0),
            None => file
                .view
                .range_to_source(span(name))
                .map(|it| it.start..it.start),
        }?;
        let whole = file
            .view
            .range_to_source(span(target.full_range))
            .filter(|it| it.start <= name.start && name.end <= it.end);
        Some(Target {
            path: file.path.clone(),
            whole: whole.unwrap_or_else(|| name.clone()),
            name,
        })
    }

    pub fn targets<'a>(
        &self,
        targets: impl IntoIterator<Item = &'a NavigationTarget>,
    ) -> Vec<Target> {
        let mut found: Vec<Target> = Vec::new();
        for target in targets.into_iter().filter_map(|it| self.target(it)) {
            if !found.contains(&target) {
                found.push(target);
            }
        }
        found
    }

    /// Gives the location of an AnTT item or an AnTT module.
    pub fn antt_target(&self, at: FileAt, item: Option<u32>) -> Target {
        let file = self.antt.file(at);
        let item = item.map(|it| &file.outline.items[it as usize]);
        let (whole, name) = item.map_or((0..0, 0..0), |it| (it.whole.clone(), it.at.clone()));
        Target {
            path: file.path.clone(),
            whole,
            name,
        }
    }

    /// Calculates the first data of the analysis for these files. If the project has a small number
    /// of crates, it uses all of them.
    pub fn warm(&self, open: &[PathBuf], threads: usize) -> Cancellable<()> {
        const SMALL: usize = 120;
        let scope = self.with_db(|db| {
            let own = self
                .workspace
                .crates
                .iter()
                .filter(|it| !it.is_library)
                .map(|it| it.root.as_path());
            let mut files: Vec<&Path> = own.take(SMALL + 1).collect();
            if files.len() > SMALL {
                files.clear();
            }
            files.extend(open.iter().map(PathBuf::as_path));
            let sema = hir::Semantics::new(db);
            let mut scope: Vec<hir::Crate> = Vec::new();
            for (id, _) in files.into_iter().filter_map(|it| self.files.at(it)) {
                for krate in sema.file_to_module_defs(id).map(|it| it.krate(db)) {
                    if !scope.contains(&krate) {
                        scope.push(krate);
                    }
                }
            }
            let mut at = 0;
            while at < scope.len() {
                for dep in scope[at].dependencies(db) {
                    if !scope.contains(&dep.krate) {
                        scope.push(dep.krate);
                    }
                }
                at += 1;
            }
            scope
                .into_iter()
                .map(Into::into)
                .collect::<Vec<ide::Crate>>()
        })?;
        self.analysis.parallel_prime_caches(&scope, threads, |_| {})
    }

    /// Runs a function that reads the database. If the workspace changes, the function stops, the
    /// same as a request.
    pub fn with_db<R>(&self, read: impl FnOnce(&RootDatabase) -> R) -> Cancellable<R> {
        ide_db::base_db::salsa::Cancelled::catch(std::panic::AssertUnwindSafe(|| {
            hir::attach_db(&self.db, || read(&self.db))
        }))
    }
}

/// Gives the path of a `file:` address.
pub fn path_of(uri: &Uri) -> Option<PathBuf> {
    let text = uri.as_str().strip_prefix("file://")?;
    let path = &text[text.find('/')?..];
    let mut bytes = Vec::with_capacity(path.len());
    let mut left = path.bytes();
    while let Some(byte) = left.next() {
        if byte != b'%' {
            bytes.push(byte);
            continue;
        }
        let digit = |it: Option<u8>| char::from(it?).to_digit(16);
        bytes.push((digit(left.next())? * 16 + digit(left.next())?) as u8);
    }
    Some(PathBuf::from(String::from_utf8(bytes).ok()?))
}

pub fn uri(path: &Path) -> Option<Uri> {
    let mut text = String::from("file://");
    for byte in path.to_str()?.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            text.push(char::from(byte));
        } else {
            text.push_str(&format!("%{byte:02X}"));
        }
    }
    text.parse().ok()
}

/// The paths that the editor uses for its files. A path with a symbolic link is different from the
/// real path.
#[derive(Clone, Debug, Default)]
pub struct Names {
    /// Each folder of the workspace: its real path, and the path that the editor uses.
    roots: Vec<(PathBuf, PathBuf)>,
    open: HashMap<PathBuf, Uri>,
    known: Arc<Known>,
}

/// The files of the workspace by their real paths. The library of Rattle contains links, thus a
/// file can have more than one path.
pub type Known = HashMap<PathBuf, Vec<PathBuf>>;

pub fn known<'a>(paths: impl rayon::iter::ParallelIterator<Item = &'a PathBuf>) -> Known {
    let real: Vec<(PathBuf, &PathBuf)> = paths
        .map(|it| (std::fs::canonicalize(it).unwrap_or_else(|_| it.clone()), it))
        .collect();
    let mut found = Known::new();
    for (real, path) in real {
        found.entry(real).or_default().push(path.clone());
    }
    found
}

impl Names {
    pub fn add_root(&mut self, written: &Path) -> PathBuf {
        let real = std::fs::canonicalize(written).unwrap_or_else(|_| written.to_owned());
        if real != written {
            self.roots.push((real.clone(), written.to_owned()));
        }
        real
    }

    /// Replaces the files after the server loads the workspace again.
    pub fn learn(&mut self, known: Known) {
        self.known = Arc::new(known);
    }

    /// Gives the path that the workspace uses for an address.
    pub fn path(&self, address: &Uri) -> Option<PathBuf> {
        let path = path_of(address)?;
        let path = self
            .roots
            .iter()
            .find_map(|(real, written)| Some(real.join(path.strip_prefix(written).ok()?)))
            .unwrap_or(path);
        let real = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        match self.known.get(&real) {
            Some(known) if !known.contains(&path) => known.first().cloned(),
            Some(_) => Some(path),
            None => Some(real),
        }
    }

    /// Gives the path for a file that is open in the editor. Subsequent responses use the address
    /// of the editor.
    pub fn open(&mut self, address: &Uri) -> Option<PathBuf> {
        let real = self.path(address)?;
        self.open.insert(real.clone(), address.clone());
        Some(real)
    }

    pub fn close(&mut self, path: &Path) {
        self.open.remove(path);
    }

    pub fn uri(&self, path: &Path) -> Option<Uri> {
        if let Some(open) = self.open.get(path) {
            return Some(open.clone());
        }
        let written = self
            .roots
            .iter()
            .find_map(|(real, written)| Some(written.join(path.strip_prefix(real).ok()?)));
        uri(written.as_deref().unwrap_or(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_keeps_every_character_of_a_path() {
        let path = Path::new("/a b/λ#?%/x.rt");
        let address = uri(path).unwrap();
        assert_eq!(address.as_str(), "file:///a%20b/%CE%BB%23%3F%25/x.rt");
        assert_eq!(path_of(&address).as_deref(), Some(path));
    }
}
