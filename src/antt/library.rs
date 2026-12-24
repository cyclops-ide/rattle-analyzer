//! This module holds the AnTT libraries of a workspace. It gives the module of each file and the
//! definition of each name.
//!
//! There are two types of library. A project file, `antt-project.json`, gives the name of a library
//! and mounts other libraries. A crate of Rattle has no project file. Its `specs/`, `proofs/` and
//! `lemmas/` are modules below `Rattle.CRATE`. The generated modules are also there. No file has
//! the text of a generated module, thus its names refer to the code.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use rayon::prelude::*;

use super::names::{self, Known, Meaning, Name};
use super::syntax::{self, Kind, Outline, Parsed, Use};
use crate::workspace::Workspace;

pub type FileAt = u32;
type Path0 = [Box<str>];

/// The definition of a name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Thing {
    Module(FileAt),
    Item(FileAt, u32),
    /// An item of a generated module, for example `Rattle.CRATE.types.item-Impl`. It has the name
    /// of the crate, the module, and the name in the module if the path has one.
    Code {
        krate: Box<str>,
        module: Box<str>,
        name: Option<Box<str>>,
    },
    /// `Rattle`, `Rattle.CRATE` or `Rattle.CRATE.crate`. No file declares them.
    Folder(Vec<Box<str>>),
    /// A name that the elaborator of AnTT declares.
    Tactic(&'static str),
}

/// The location of a file in the libraries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Home {
    /// A module of a project, by its index in [`Library::projects`].
    Project(usize),
    /// A file in `specs/`, `proofs/` or `lemmas/` of a crate.
    Crate(Box<str>),
    /// A module that the AnTT program contains.
    BuiltIn,
    /// A file that is not in the folder of a library.
    Loose,
}

pub struct AnttFile {
    pub path: PathBuf,
    pub home: Home,
    /// The path of the module from the root of its library. The path of the root is empty.
    pub module: Vec<Box<str>>,
    pub outline: Arc<Outline>,
}

#[derive(Clone, Debug)]
pub struct Project {
    pub name: Box<str>,
    pub file: PathBuf,
    pub src: PathBuf,
    pub mounts: Vec<(Box<str>, PathBuf)>,
}

#[derive(Default)]
pub struct Library {
    pub files: Vec<Arc<AnttFile>>,
    pub ids: HashMap<PathBuf, FileAt>,
    pub projects: Vec<Project>,
    by_folder: HashMap<PathBuf, usize>,
    /// The project of each name that the AnTT files of a crate can import.
    of_crates: HashMap<Box<str>, usize>,
    modules: HashMap<(Key, Vec<Box<str>>), FileAt>,
    crates: HashMap<Box<str>, PathBuf>,
    /// The texts from the editor.
    open: HashMap<PathBuf, Arc<str>>,
    scopes: Mutex<HashMap<FileAt, Arc<Scope>>>,
    exports: Mutex<HashMap<FileAt, Arc<Table>>>,
    walked: RwLock<HashMap<FileAt, Arc<Walked>>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
    Project(usize),
    Crate(Box<str>, &'static str),
    BuiltIn,
}

pub type Table = HashMap<Box<str>, Thing>;

/// The names that the text of a file can write without a path.
#[derive(Default)]
pub struct Scope {
    pub names: Table,
    /// The names of operators, by their parts. For example, `≡` gives `◌≡◌`.
    parts: HashMap<Box<str>, Vec<Box<str>>>,
}

impl Scope {
    fn new(names: Table) -> Scope {
        let mut parts: HashMap<Box<str>, Vec<Box<str>>> = HashMap::new();
        for name in names.keys().filter(|it| it.contains('◌')) {
            for part in name.split('◌').filter(|it| !it.is_empty()) {
                parts.entry(part.into()).or_default().push(name.clone());
            }
        }
        for all in parts.values_mut() {
            all.sort();
        }
        Scope { names, parts }
    }

    /// Finds a name, or a part of an operator. The text can write an operator with some of its
    /// operand positions: `◌++` is `◌++◌`.
    pub fn get(&self, name: &str) -> Option<&Thing> {
        if let Some(found) = self.names.get(name) {
            return Some(found);
        }
        let part = name.trim_matches('◌');
        self.parts.get(part).and_then(|all| self.names.get(&all[0]))
    }
}

/// The text of a file, with the meaning of each of its names.
pub struct Walked {
    pub text: Arc<str>,
    pub names: Vec<Name>,
}

const SKIPPED: [&str; 3] = [".git", ".jj", "node_modules"];

fn walk(
    folder: &Path,
    excluded: &[PathBuf],
    files: &mut Vec<PathBuf>,
    projects: &mut Vec<PathBuf>,
) {
    if excluded.iter().any(|it| it == folder) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let (path, Ok(kind)) = (entry.path(), entry.file_type()) else {
            continue;
        };
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if kind.is_dir() {
            let is_output = name.starts_with("bazel-")
                || SKIPPED.contains(&&*name)
                || name == "target" && path.join("CACHEDIR.TAG").exists();
            if !is_output {
                walk(&path, excluded, files, projects);
            }
        } else if name == "antt-project.json" {
            projects.push(path);
        } else if name.ends_with(".antt") && !name.ends_with(".core.antt") {
            files.push(path);
        }
    }
}

fn read_project(file: &Path) -> Option<Project> {
    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
    let folder = file.parent()?;
    let real = |path: PathBuf| {
        std::fs::canonicalize(&path).unwrap_or_else(|_| crate::bazel::normalize(&path))
    };
    let mounts = json["mounts"].as_object().into_iter().flatten();
    Some(Project {
        name: json["name"].as_str()?.into(),
        file: file.to_owned(),
        src: real(folder.join(json["src"].as_str().unwrap_or("src"))),
        mounts: mounts
            .filter_map(|(name, at)| Some((name.as_str().into(), real(folder.join(at.as_str()?)))))
            .collect(),
    })
}

/// Gives the path of the module below the folder of its library. For example, `Data/Vec.antt` and
/// `Data/Vec/Lib.antt` are `Data.Vec`.
fn module_path(inside: &Path) -> Vec<Box<str>> {
    let mut path: Vec<Box<str>> = inside
        .with_extension("")
        .components()
        .map(|it| it.as_os_str().to_string_lossy().into())
        .collect();
    if path.last().is_some_and(|it| &**it == "Lib") {
        path.pop();
    }
    path
}

/// Writes the modules that the AnTT program contains into files, because an editor can open only a
/// file.
fn built_in(folder: &Path) -> Vec<(PathBuf, Vec<Box<str>>)> {
    let mut texts: Vec<(Vec<&str>, &str)> = vec![
        (vec![], antt_elab::session::PRIM_SRC),
        (vec!["Axiom"], antt_elab::session::AXIOM_SRC),
        (vec!["Derive"], antt_elab::session::DERIVE_SRC),
    ];
    for extension in antt_native::ALL {
        for module in extension
            .module()
            .into_iter()
            .chain(extension.children().iter().copied())
        {
            let path = module.name.strip_prefix("Prim.").unwrap_or(module.name);
            // One module is in the core format, and no person writes that format.
            if path.ends_with(".core") {
                continue;
            }
            texts.push((path.split('.').collect(), module.source));
        }
    }
    let mut found = Vec::new();
    for (module, text) in texts {
        let file = folder.join(if module.is_empty() {
            "Prim.antt".to_owned()
        } else {
            format!("Prim/{}.antt", module.join("/"))
        });
        if std::fs::read_to_string(&file).ok().as_deref() != Some(text) {
            let written = file
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&file, text));
            if written.is_err() {
                continue;
            }
        }
        found.push((file, module.into_iter().map(Into::into).collect()));
    }
    found
}

/// Gives the folder for the files that the server writes. It is not in a project.
///
/// Without a home folder, the result is `None`. The folder for temporary files is not safe, because
/// a different user can write there.
fn cache_folder() -> Option<PathBuf> {
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    let base = match std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from) {
        Some(folder) if folder.is_absolute() => Some(folder),
        _ if cfg!(target_os = "macos") => home().map(|it| it.join("Library/Caches")),
        _ => home().map(|it| it.join(".cache")),
    };
    let base = base.filter(|it| it.is_absolute())?;
    Some(base.join("rattle-analyzer").join(env!("CARGO_PKG_VERSION")))
}

impl Library {
    pub fn load(
        roots: &[PathBuf],
        excluded: &[PathBuf],
        workspace: &Workspace,
        open: &HashMap<PathBuf, Arc<str>>,
    ) -> Library {
        let mut folders: Vec<PathBuf> = roots
            .iter()
            .map(|it| std::fs::canonicalize(it).unwrap_or_else(|_| it.clone()))
            .collect();
        if let Some(rattle) = &workspace.rattle {
            // These are the libraries that the specs of a crate import, and the libraries of AnTT.
            for part in [
                "library",
                "logic",
                "antt/lib",
                "antt/port",
                "compiler/base",
                "compiler/lemmas",
            ] {
                if let Ok(folder) = std::fs::canonicalize(rattle.join(part))
                    && !folders.iter().any(|it| folder.starts_with(it))
                {
                    folders.push(folder);
                }
            }
        }
        let (mut files, mut projects) = (Vec::new(), Vec::new());
        for folder in &folders {
            walk(folder, excluded, &mut files, &mut projects);
        }
        files.sort();
        files.dedup();
        projects.sort();
        projects.dedup();

        let mut library = Library {
            open: open.clone(),
            ..Library::default()
        };
        library.projects = projects
            .par_iter()
            .filter_map(|it| read_project(it))
            .collect();
        for (at, project) in library.projects.iter().enumerate() {
            if let Some(folder) = project.file.parent() {
                library.by_folder.insert(folder.to_owned(), at);
            }
        }
        library.of_crates = library.for_crates(workspace.rattle.as_deref());
        let sources: HashMap<&Path, usize> = library
            .projects
            .iter()
            .enumerate()
            .map(|(at, it)| (it.src.as_path(), at))
            .collect();
        let mut crates: HashMap<&Path, Box<str>> = HashMap::new();
        for info in &workspace.crates {
            crates
                .entry(&info.folder)
                .or_insert_with(|| info.name.as_str().into());
            library
                .crates
                .entry(info.name.as_str().into())
                .or_insert_with(|| info.folder.clone());
        }
        let home = |path: &Path| -> (Home, Vec<Box<str>>, Option<&'static str>) {
            for folder in path.ancestors().skip(1) {
                if let Some(at) = sources.get(folder) {
                    return (
                        Home::Project(*at),
                        module_path(path.strip_prefix(folder).unwrap_or(path)),
                        None,
                    );
                }
                let part = ["specs", "proofs", "lemmas"]
                    .into_iter()
                    .find(|it| folder.ends_with(it));
                if let (Some(part), Some(name)) =
                    (part, folder.parent().and_then(|it| crates.get(it)))
                {
                    return (
                        Home::Crate(name.clone()),
                        module_path(path.strip_prefix(folder).unwrap_or(path)),
                        Some(part),
                    );
                }
            }
            (
                Home::Loose,
                module_path(Path::new(path.file_name().unwrap_or_default())),
                None,
            )
        };
        let homes: Vec<_> = files.iter().map(|it| home(it)).collect();
        let outlines: Vec<Arc<Outline>> = files
            .par_iter()
            .map(|path| Arc::new(syntax::outline(&library.read(path).unwrap_or_default())))
            .collect();
        for ((path, (home, module, part)), outline) in files.into_iter().zip(homes).zip(outlines) {
            let key = match &home {
                Home::Project(at) => Some(Key::Project(*at)),
                Home::Crate(name) => part.map(|part| Key::Crate(name.clone(), part)),
                _ => None,
            };
            library.add(
                AnttFile {
                    path,
                    home,
                    module,
                    outline,
                },
                key,
            );
        }
        for (path, module) in cache_folder().map(|it| built_in(&it)).unwrap_or_default() {
            let outline = Arc::new(syntax::outline(
                &std::fs::read_to_string(&path).unwrap_or_default(),
            ));
            library.add(
                AnttFile {
                    path,
                    home: Home::BuiltIn,
                    module,
                    outline,
                },
                Some(Key::BuiltIn),
            );
        }
        library
    }

    fn add(&mut self, file: AnttFile, key: Option<Key>) {
        let at = self.files.len() as FileAt;
        if let Some(key) = key {
            self.modules.entry((key, file.module.clone())).or_insert(at);
        }
        self.ids.insert(file.path.clone(), at);
        self.files.push(Arc::new(file));
    }

    /// The logic of Rattle is first. The library of its generated modules gives its name. Then each
    /// other project comes by its name.
    fn for_crates(&self, rattle: Option<&Path>) -> HashMap<Box<str>, usize> {
        let mut found: HashMap<Box<str>, usize> = HashMap::new();
        let first = ["logic/generated", "compiler/lemmas"]
            .iter()
            .filter_map(|it| self.by_folder.get(&rattle?.join(it)));
        let mut left: Vec<usize> = first.copied().collect();
        let mut seen: HashSet<usize> = left.iter().copied().collect();
        while let Some(at) = left.pop() {
            let project = &self.projects[at];
            found.entry(project.name.clone()).or_insert(at);
            for (name, folder) in &project.mounts {
                if let Some(mounted) = self.by_folder.get(folder) {
                    found.entry(name.clone()).or_insert(*mounted);
                    if seen.insert(*mounted) {
                        left.push(*mounted);
                    }
                }
            }
        }
        for (at, project) in self.projects.iter().enumerate() {
            found.entry(project.name.clone()).or_insert(at);
        }
        found
    }

    pub fn read(&self, path: &Path) -> Option<Arc<str>> {
        self.open
            .get(path)
            .cloned()
            .or_else(|| std::fs::read_to_string(path).ok().map(Into::into))
    }

    pub fn file(&self, at: FileAt) -> &AnttFile {
        &self.files[at as usize]
    }

    /// Gives the library after an edit of one text. The data of the other files does not change.
    pub fn with_text(&self, path: &Path, text: Option<Arc<str>>) -> Option<Library> {
        let at = *self.ids.get(path)?;
        let mut open = self.open.clone();
        match text {
            Some(text) => open.insert(path.to_owned(), text),
            None => open.remove(path),
        };
        let mut next = Library {
            files: self.files.clone(),
            ids: self.ids.clone(),
            projects: self.projects.clone(),
            by_folder: self.by_folder.clone(),
            of_crates: self.of_crates.clone(),
            modules: self.modules.clone(),
            crates: self.crates.clone(),
            open,
            ..Library::default()
        };
        let file = self.file(at);
        let outline = Arc::new(syntax::outline(&next.read(path).unwrap_or_default()));
        next.files[at as usize] = Arc::new(AnttFile {
            path: file.path.clone(),
            home: file.home.clone(),
            module: file.module.clone(),
            outline,
        });
        Some(next)
    }

    /// Gives the name that an import uses for the module of a file.
    pub fn module_name(&self, at: FileAt) -> String {
        let file = self.file(at);
        let mut path: Vec<&str> = match &file.home {
            Home::Project(project) => vec![&self.projects[*project].name],
            Home::BuiltIn => vec!["Prim"],
            Home::Loose => vec![],
            Home::Crate(name) => {
                let folder = self.crates.get(name);
                let inside = folder
                    .and_then(|it| file.path.strip_prefix(it).ok())
                    .and_then(|it| it.components().next());
                match inside.map(|it| it.as_os_str().to_string_lossy()).as_deref() {
                    Some("proofs") => vec!["Rattle", name, "crate", "proofs"],
                    Some("lemmas") => vec!["Rattle", name, "specs", "Lemmas"],
                    _ => vec!["Rattle", name, "specs"],
                }
            }
        };
        path.extend(file.module.iter().map(|it| &**it));
        path.join(".")
    }

    /// Gives the root module of the `specs/` of a crate. A clause calls it `specs`.
    pub fn specs(&self, krate: &str) -> Option<FileAt> {
        self.module(Key::Crate(krate.into(), "specs"), &[])
    }

    /// Gives the module with the names that each clause can use.
    pub fn prelude(&self) -> Option<FileAt> {
        let at = *self.of_crates.get("RattleGenerated")?;
        self.module(Key::Project(at), &["Prelude".into()])
    }

    fn module(&self, key: Key, path: &Path0) -> Option<FileAt> {
        self.modules.get(&(key, path.to_vec())).copied()
    }

    /// Finds the module with the longest path at the start of a path. The result also gives the
    /// number of its names.
    fn module_of(&self, from: &Home, path: &Path0) -> Option<(Thing, usize)> {
        let first = path.first()?;
        let longest = |key: Key, skip: usize| {
            (skip..=path.len()).rev().find_map(|end| {
                self.module(key.clone(), &path[skip..end])
                    .map(|at| (Thing::Module(at), end))
            })
        };
        if &**first == "Prim" {
            // `Prim.Native` is not a module, but its children are modules.
            let is_folder = path.len() == 2 && &*path[1] == "Native";
            return if is_folder {
                Some((Thing::Folder(path.to_vec()), 2))
            } else {
                longest(Key::BuiltIn, 1)
            };
        }
        if &**first == "Rattle"
            && !matches!(from, Home::Project(at) if self.mounted(*at, first).is_some())
        {
            let folder = |end: usize| (Thing::Folder(path[..end].to_vec()), end);
            let Some(krate) = path.get(1) else {
                return Some(folder(1));
            };
            let Some(part) = path.get(2) else {
                return Some(folder(2));
            };
            let code = |module: &str, end: usize| {
                (
                    Thing::Code {
                        krate: krate.clone(),
                        module: module.into(),
                        name: None,
                    },
                    end,
                )
            };
            return match &**part {
                "specs" => {
                    let lemmas = path
                        .get(3)
                        .is_some_and(|it| &**it == "Lemmas")
                        .then(|| longest(Key::Crate(krate.clone(), "lemmas"), 4))
                        .flatten();
                    let specs = longest(Key::Crate(krate.clone(), "specs"), 3);
                    match (lemmas, specs) {
                        (Some(lemmas), Some(specs)) => {
                            Some(if lemmas.1 > specs.1 { lemmas } else { specs })
                        }
                        (lemmas, specs) => lemmas.or(specs),
                    }
                }
                "crate" => match path.get(3).map(|it| &**it) {
                    Some("proofs") => longest(Key::Crate(krate.clone(), "proofs"), 4),
                    Some(module) => Some(code(module, 4)),
                    None => Some(folder(3)),
                },
                module => Some(code(module, 3)),
            };
        }
        let project = match from {
            Home::Project(at) => self
                .mounted(*at, first)
                .or_else(|| (self.projects[*at].name == *first).then_some(*at)),
            _ => self.of_crates.get(first).copied(),
        };
        longest(Key::Project(project?), 1)
    }

    fn mounted(&self, project: usize, name: &str) -> Option<usize> {
        let (_, folder) = self.projects[project]
            .mounts
            .iter()
            .find(|(it, _)| &**it == name)?;
        self.by_folder.get(folder).copied()
    }

    /// Gives the module of a `mod` line.
    pub fn child(&self, at: FileAt, name: &str) -> Option<FileAt> {
        let file = self.file(at);
        let mut path = file.module.clone();
        path.push(name.into());
        let key = match &file.home {
            Home::Project(project) => Key::Project(*project),
            Home::BuiltIn => Key::BuiltIn,
            Home::Loose => return None,
            Home::Crate(krate) => {
                let part = self.part(file)?;
                let inside = self.module(Key::Crate(krate.clone(), part), &path);
                // `specs/Lemmas.antt` contains the list of the files of `lemmas/`.
                return inside.or_else(|| {
                    let below = (part == "specs"
                        && file.module.first().is_some_and(|it| &**it == "Lemmas"))
                    .then(|| &path[1..])?;
                    self.module(Key::Crate(krate.clone(), "lemmas"), below)
                });
            }
        };
        self.module(key, &path)
    }

    /// Gives the folder of a crate that holds a file.
    pub fn part(&self, file: &AnttFile) -> Option<&'static str> {
        let Home::Crate(krate) = &file.home else {
            return None;
        };
        let inside = file.path.strip_prefix(self.crates.get(krate)?).ok()?;
        ["specs", "proofs", "lemmas"]
            .into_iter()
            .find(|it| inside.starts_with(it))
    }

    /// Gives the definition of `a.b.c` without the scope of the file.
    pub fn path(&self, from: &Home, path: &Path0) -> Option<Thing> {
        let (mut thing, mut done) = self.module_of(from, path)?;
        while done < path.len() {
            thing = self.member(&thing, &path[done])?;
            done += 1;
        }
        Some(thing)
    }

    /// Finds the name `name` in a module, a data type or a block.
    pub fn member(&self, of: &Thing, name: &str) -> Option<Thing> {
        match of {
            Thing::Module(at) => {
                let exports = self.exports(*at);
                exports
                    .get(name)
                    .cloned()
                    .or_else(|| self.child(*at, name).map(Thing::Module))
            }
            Thing::Item(file, item) => {
                let items = &self.file(*file).outline.items;
                let found = items
                    .iter()
                    .position(|it| it.parent == Some(*item) && &*it.name == name)?;
                Some(Thing::Item(*file, found as u32))
            }
            Thing::Code {
                krate,
                module,
                name: None,
            } => Some(Thing::Code {
                krate: krate.clone(),
                module: module.clone(),
                name: Some(name.into()),
            }),
            Thing::Code { .. } | Thing::Tactic(_) => None,
            Thing::Folder(path) => {
                let mut path = path.clone();
                path.push(name.into());
                self.module_of(&Home::Loose, &path)
                    .filter(|it| it.1 == path.len())
                    .map(|it| it.0)
            }
        }
    }

    /// Gives the public names of a module.
    pub fn exports(&self, at: FileAt) -> Arc<Table> {
        self.exports_within(at, &mut Vec::new()).0
    }

    /// Gives the table, and tells if a cycle of imports stopped the search.
    fn exports_within(&self, at: FileAt, above: &mut Vec<FileAt>) -> (Arc<Table>, bool) {
        if let Some(found) = self.exports.lock().unwrap().get(&at) {
            return (found.clone(), false);
        }
        if above.contains(&at) {
            return (Arc::default(), true);
        }
        above.push(at);
        let (table, is_cut) = self.table(at, true, above);
        above.pop();
        let table = Arc::new(table);
        if !is_cut {
            self.exports.lock().unwrap().insert(at, table.clone());
        }
        (table, is_cut)
    }

    /// Gives the names that a file declares and imports: all of them, or only the public names.
    fn table(&self, at: FileAt, only_public: bool, above: &mut Vec<FileAt>) -> (Table, bool) {
        let file = self.file(at);
        let mut table = Table::new();
        let mut is_cut = false;
        for (number, item) in file.outline.items.iter().enumerate() {
            let is_inside = match item.kind {
                Kind::Field => true,
                Kind::Constructor => false,
                _ => item.parent.is_some(),
            };
            if is_inside {
                continue;
            }
            // A private name is also a good result if there is no other declaration.
            let thing = Thing::Item(at, number as u32);
            if item.is_public || !only_public {
                table.insert(item.name.clone(), thing);
            } else {
                table.entry(item.name.clone()).or_insert(thing);
            }
        }
        for child in file.outline.children.iter() {
            if let Some(module) = self.child(at, &child.name) {
                table
                    .entry(child.name.clone())
                    .or_insert(Thing::Module(module));
            }
        }
        let lines = file
            .outline
            .uses
            .iter()
            .filter(|it| it.is_public || !only_public);
        let (globs, named): (Vec<&Use>, Vec<&Use>) = lines.partition(|it| it.is_glob);
        for line in named {
            if let (Some(name), Some(thing)) = (
                line.local(),
                self.line(at, line, line.path.len(), above, &mut is_cut),
            ) {
                table.insert(name.into(), thing);
            }
        }
        for line in globs {
            if let Some(Thing::Module(module)) =
                self.line(at, line, line.path.len(), above, &mut is_cut)
            {
                let (brought, was_cut) = self.exports_within(module, above);
                is_cut |= was_cut;
                for (name, thing) in brought.iter() {
                    table.entry(name.clone()).or_insert_with(|| thing.clone());
                }
            }
        }
        (table, is_cut)
    }

    /// Gives the definition of the first `depth` names in the path of a `use` line.
    fn line(
        &self,
        at: FileAt,
        line: &Use,
        depth: usize,
        above: &mut Vec<FileAt>,
        is_cut: &mut bool,
    ) -> Option<Thing> {
        let path: Vec<Box<str>> = line.path[..depth].iter().map(|it| it.0.clone()).collect();
        let file = self.file(at);
        let child = (!line.is_rooted)
            .then(|| self.child(at, path.first()?))
            .flatten();
        let (mut thing, mut done) = match child {
            Some(child) => (Thing::Module(child), 1),
            None => match self.module_of(&file.home, &path) {
                Some(found) => found,
                // A path can start with a name that a different line imports.
                None => {
                    let first = path.first()?;
                    let other = file.outline.uses.iter().find(|it| {
                        it.path.len() > 1 && it.local() == Some(first) && !std::ptr::eq(*it, line)
                    })?;
                    if above.len() > 64 {
                        return None;
                    }
                    (self.line(at, other, other.path.len(), above, is_cut)?, 1)
                }
            },
        };
        while done < path.len() {
            let name = &path[done];
            thing = match &thing {
                Thing::Module(module) => {
                    let (exports, was_cut) = self.exports_within(*module, above);
                    *is_cut |= was_cut;
                    exports
                        .get(name)
                        .cloned()
                        .or_else(|| self.child(*module, name).map(Thing::Module))?
                }
                other => self.member(other, name)?,
            };
            done += 1;
        }
        Some(thing)
    }

    /// Gives the names that a file can write without a path: its declarations, its imports, and the
    /// names of `Prim`.
    pub fn scope(&self, at: FileAt) -> Arc<Scope> {
        if let Some(found) = self.scopes.lock().unwrap().get(&at) {
            return found.clone();
        }
        let (mut table, _) = self.table(at, false, &mut vec![at]);
        self.add_prim(&mut table);
        let scope = Arc::new(Scope::new(table));
        self.scopes.lock().unwrap().insert(at, scope.clone());
        scope
    }

    fn add_prim(&self, table: &mut Table) {
        for module in [vec![], vec!["Derive".into()]] {
            if let Some(prim) = self.module(Key::BuiltIn, &module) {
                for (name, thing) in self.exports(prim).iter() {
                    table.entry(name.clone()).or_insert_with(|| thing.clone());
                }
            }
        }
    }

    /// Gives the names that a clause of a crate can write. The names of the `ghost` imports around
    /// the clause are also in the result.
    pub fn clause_scope(&self, krate: &str, imports: &[Outline]) -> Scope {
        let mut table = Table::new();
        let home = Home::Crate(krate.into());
        for line in imports.iter().flat_map(|it| &it.uses) {
            let path: Vec<Box<str>> = line.path.iter().map(|it| it.0.clone()).collect();
            let Some(thing) = self.path(&home, &path) else {
                continue;
            };
            match (line.local(), &thing) {
                (Some(name), _) => _ = table.insert(name.into(), thing),
                (None, Thing::Module(module)) => {
                    for (name, thing) in self.exports(*module).iter() {
                        table.entry(name.clone()).or_insert_with(|| thing.clone());
                    }
                }
                _ => {}
            }
        }
        if let Some(specs) = self.specs(krate) {
            table.entry("specs".into()).or_insert(Thing::Module(specs));
        }
        table.entry("types".into()).or_insert(Thing::Code {
            krate: krate.into(),
            module: "types".into(),
            name: None,
        });
        if let Some(prelude) = self.prelude() {
            for (name, thing) in self.exports(prelude).iter() {
                table.entry(name.clone()).or_insert_with(|| thing.clone());
            }
        }
        self.add_prim(&mut table);
        Scope::new(table)
    }

    pub fn kind(&self, thing: &Thing) -> Option<Kind> {
        match thing {
            Thing::Item(file, item) => Some(self.file(*file).outline.items[*item as usize].kind),
            _ => None,
        }
    }

    /// Gives each name of a file with its meaning.
    pub fn walked(&self, at: FileAt) -> Arc<Walked> {
        if let Some(found) = self.walked.read().unwrap().get(&at) {
            return found.clone();
        }
        let file = self.file(at);
        let text = self.read(&file.path).unwrap_or_default();
        let parsed = syntax::parse(&text);
        let scope = self.scope(at);
        let mut names = names::names(
            &parsed,
            &file.outline,
            &Seen {
                library: self,
                scope: &scope,
            },
        );
        self.find_fields(&mut names, &scope, &file.home);
        let walked = Arc::new(Walked { text, names });
        self.walked.write().unwrap().insert(at, walked.clone());
        walked
    }

    /// Gives each name in the text of a clause with its meaning. Some of these names refer to the
    /// parameters of the code.
    pub fn walk_term(
        &self,
        parsed: &Parsed,
        scope: &Scope,
        locals: Vec<(Box<str>, Meaning)>,
    ) -> Vec<Name> {
        let mut names = names::names_of_term(
            parsed,
            locals,
            &Seen {
                library: self,
                scope,
            },
        );
        self.find_fields(&mut names, scope, &Home::Loose);
        names
    }

    /// `a.b` is a field if `a` is a value, and a declaration if `a` is a module.
    fn find_fields(&self, names: &mut [Name], scope: &Scope, home: &Home) {
        for name in names {
            if let Meaning::Scope(path) = &name.meaning
                && let Some((last, before)) = path.split_last()
                && (1..=before.len()).any(|end| {
                    let thing = self.in_scope(scope, home, &before[..end]);
                    matches!(
                        thing.and_then(|it| self.kind(&it)),
                        Some(
                            Kind::Definition | Kind::Abbreviation | Kind::Axiom | Kind::Constructor
                        )
                    )
                })
            {
                name.meaning = Meaning::Field(last.clone());
            }
        }
    }

    /// Gives the definition of a name of a file. The name is not a variable of its declaration.
    pub fn thing(&self, at: FileAt, name: &Name) -> Option<Thing> {
        match &name.meaning {
            Meaning::Local(_) | Meaning::Outer(_) | Meaning::Level(_) | Meaning::Field(_) => None,
            Meaning::Declared(text) => {
                let own = |it: &&Thing| matches!(it, Thing::Item(file, _) if *file == at);
                let scope = self.scope(at);
                scope
                    .get(text)
                    .filter(own)
                    .cloned()
                    .or_else(|| self.own_item(at, text, &name.at))
            }
            Meaning::Scope(path) => self.in_scope(&self.scope(at), &self.file(at).home, path),
            Meaning::Use(line, depth) => {
                let line = &self.file(at).outline.uses[*line as usize];
                self.line(at, line, *depth as usize + 1, &mut Vec::new(), &mut false)
            }
            Meaning::Alias(line) => {
                let line = &self.file(at).outline.uses[*line as usize];
                self.line(at, line, line.path.len(), &mut Vec::new(), &mut false)
            }
            Meaning::Child(child) => self
                .child(at, &self.file(at).outline.children[*child as usize].name)
                .map(Thing::Module),
        }
    }

    /// Gives the definition of a path in a scope.
    pub fn in_scope(&self, scope: &Scope, home: &Home, path: &Path0) -> Option<Thing> {
        let first = path.first()?;
        let Some(start) = scope.get(first) else {
            let tactic = super::tactics::tactic(first).filter(|_| path.len() == 1);
            return tactic
                .map(|it| Thing::Tactic(it.0))
                .or_else(|| self.path(home, path));
        };
        let mut thing = start.clone();
        for name in &path[1..] {
            thing = self.member(&thing, name)?;
        }
        Some(thing)
    }

    /// Finds a declaration that is not in the scope, for example the field of a record or a
    /// declaration in a block with a name.
    fn own_item(&self, at: FileAt, name: &str, place: &syntax::Place) -> Option<Thing> {
        let items = &self.file(at).outline.items;
        let mut found = items
            .iter()
            .enumerate()
            .filter(|(_, it)| &*it.name == name || is_part(&it.name, name));
        let exact = found.clone().find(|(_, it)| it.at == *place);
        let around = found
            .clone()
            .find(|(_, it)| it.whole.start <= place.start && place.end <= it.whole.end);
        exact
            .or(around)
            .or(found.next())
            .map(|(item, _)| Thing::Item(at, item as u32))
    }

    /// Finds the fields with a name after a dot. If the file imports no record with such a field,
    /// the result has the fields of all records.
    pub fn fields(&self, name: &str) -> Vec<Thing> {
        let mut found = Vec::new();
        for (at, file) in self.files.iter().enumerate() {
            for (number, item) in file.outline.items.iter().enumerate() {
                if item.kind == Kind::Field && &*item.name == name {
                    found.push(Thing::Item(at as FileAt, number as u32));
                }
            }
        }
        found
    }

    /// Gives the files that a file imports, from the modules on its lines.
    pub fn imports(&self, at: FileAt) -> Vec<FileAt> {
        let file = self.file(at);
        let mut found = vec![at];
        for line in &file.outline.uses {
            for depth in 1..=line.path.len() {
                if let Some(Thing::Module(module) | Thing::Item(module, _)) =
                    self.line(at, line, depth, &mut Vec::new(), &mut false)
                {
                    found.push(module);
                }
            }
        }
        found.sort_unstable();
        found.dedup();
        found
    }

    /// Gives the files that contain a word: all of them, or only the files of a crate. A file
    /// without the word cannot have the name of the item.
    pub fn files_with(&self, word: &str, krate: Option<&str>) -> Vec<FileAt> {
        let finder = memchr::memmem::Finder::new(word.as_bytes());
        (0..self.files.len() as FileAt)
            .into_par_iter()
            .filter(|at| {
                krate.is_none_or(
                    |krate| matches!(&self.file(*at).home, Home::Crate(name) if **name == *krate),
                )
            })
            .filter(|at| {
                let path = &self.file(*at).path;
                match self.open.get(path) {
                    Some(text) => finder.find(text.as_bytes()).is_some(),
                    None => std::fs::read(path).is_ok_and(|text| finder.find(&text).is_some()),
                }
            })
            .collect()
    }

    /// Finds each name that refers to a definition. The declaration and its clauses are in the
    /// result.
    pub fn references(&self, thing: &Thing) -> Vec<(FileAt, syntax::Place)> {
        let word: Box<str> = match thing {
            Thing::Item(file, item) => {
                let name = &self.file(*file).outline.items[*item as usize].name;
                name.split('◌')
                    .max_by_key(|it| it.len())
                    .unwrap_or(name)
                    .into()
            }
            Thing::Module(at) => match self.module_name(*at).rsplit('.').next() {
                // In a clause and in an import, the name of the folder identifies these modules.
                Some(last) => last.into(),
                None => return Vec::new(),
            },
            Thing::Code {
                name: Some(name), ..
            } => name.clone(),
            _ => return Vec::new(),
        };
        let is_field = self.kind(thing) == Some(Kind::Field);
        let mut found: Vec<(FileAt, syntax::Place)> = self
            .files_with(&word, None)
            .into_par_iter()
            .flat_map_iter(|at| {
                let walked = self.walked(at);
                let sees = !is_field
                    || matches!(thing, Thing::Item(file, _) if self.imports(at).contains(file));
                let places: Vec<_> = walked
                    .names
                    .iter()
                    .filter(|name| match &name.meaning {
                        Meaning::Field(field) => is_field && sees && **field == *word,
                        // An alias is a different name for the same definition.
                        Meaning::Alias(_) => false,
                        _ => self.thing(at, name).as_ref() == Some(thing),
                    })
                    .map(|name| (at, name.at.clone()))
                    .collect();
                places
            })
            .collect();
        found.sort_by_key(|(at, place)| (*at, place.start));
        found.dedup();
        found
    }
}

pub fn is_part(operator: &str, part: &str) -> bool {
    operator.contains('◌')
        && operator
            .split('◌')
            .any(|it| it == part.trim_matches('◌') && !it.is_empty())
}

struct Seen<'a> {
    library: &'a Library,
    scope: &'a Scope,
}

impl Known for Seen<'_> {
    fn is_constructor(&self, name: &str) -> bool {
        self.scope.get(name).is_some_and(|it| match it {
            Thing::Code { name, .. } => name.as_ref().is_some_and(|it| {
                it.rsplit('-')
                    .next()
                    .is_some_and(|it| it.starts_with(char::is_uppercase))
            }),
            it => self.library.kind(it) == Some(Kind::Constructor),
        })
    }

    fn is_part(&self, name: &str) -> bool {
        self.scope.parts.contains_key(name) && !self.scope.names.contains_key(name)
    }
}
