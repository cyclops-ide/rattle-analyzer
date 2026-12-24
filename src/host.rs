//! This module gives rust-analyzer the crates of a workspace and the views of its files.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rayon::prelude::*;
use triomphe::Arc as TArc;

use base_db::{
    CrateGraphBuilder, CrateName, CrateOrigin, CrateWorkspaceData, DependencyBuilder, Env, FileSet,
    LangCrateOrigin, SourceRoot, target::TargetData,
};
use cfg::CfgOptions;
use hir::ChangeWithProcMacros;
use ide::{AnalysisHost, Edition};
use paths::{AbsPathBuf, Utf8PathBuf};
use vfs::{FileId, VfsPath};

use crate::position::Lines;
use crate::translate::{Forms, Role, Site, find_forms, translate};
use crate::view::View;
use crate::workspace::Workspace;

pub struct File {
    pub path: PathBuf,
    pub source: Arc<str>,
    pub lines: Lines,
    pub view: View,
    pub site: Site,
    pub is_library: bool,
    /// No other file can get the number, because rust-analyzer continues to know it.
    pub is_gone: bool,
}

impl File {
    fn new(path: PathBuf, source: Arc<str>, site: Site, is_library: bool, forms: &Forms) -> File {
        let view = translate(&source, &site, forms);
        File {
            path,
            lines: Lines::new(&source),
            source,
            view,
            site,
            is_library,
            is_gone: false,
        }
    }
}

/// The files of a workspace. rust-analyzer identifies each file by its number.
#[derive(Clone, Default)]
pub struct Files {
    pub all: Vec<Arc<File>>,
    pub ids: HashMap<PathBuf, FileId>,
}

impl Files {
    pub fn get(&self, id: FileId) -> &File {
        &self.all[id.index() as usize]
    }

    pub fn at(&self, path: &Path) -> Option<(FileId, &File)> {
        let id = *self.ids.get(path)?;
        Some((id, self.get(id))).filter(|it| !it.1.is_gone)
    }
}

/// A workspace with the text of each file, from the disk or from the editor, and with its view.
pub struct Loaded {
    pub workspace: Workspace,
    files: Vec<File>,
    forms: Forms,
}

pub struct Host {
    pub analysis: AnalysisHost,
    pub files: Arc<Files>,
    pub workspace: Arc<Workspace>,
    pub forms: Arc<Forms>,
}

/// Rust finds a module in `name.rs`. Thus a `.rt` file gets that name in rust-analyzer.
fn rust_path(path: &Path) -> VfsPath {
    VfsPath::new_virtual_path(path.with_extension("rs").to_string_lossy().into_owned())
}

fn symbol(text: &str) -> intern::Symbol {
    intern::Symbol::intern(text)
}

/// Gives the role of a file of the library, and its module, for example `std::path::buffer`.
fn library_site(library: Option<&Path>, path: &Path) -> (Role, String) {
    let project = (Role::Project, String::new());
    let Some(Ok(inside)) = library.map(|it| path.strip_prefix(it)) else {
        return project;
    };
    let inside = inside.with_extension("").to_string_lossy().into_owned();
    let Some((krate, module)) = inside.split_once("/src/") else {
        return project;
    };
    if krate.contains("/tests/") || krate.ends_with("/tests") {
        return project;
    }
    let name = krate.rsplit('/').next().unwrap_or(krate);
    let role = match (krate, module) {
        ("core", "lib") => Role::CoreRoot,
        ("core", "prelude") => Role::CorePrelude,
        ("std", "prelude") => Role::StdPrelude,
        (name, "lib") if !name.contains('/') => Role::LibraryRoot,
        _ => Role::Library,
    };
    let module = module.trim_end_matches("/mod");
    (
        role,
        if module == "lib" {
            name.to_owned()
        } else {
            format!("{name}::{}", module.replace('/', "::"))
        },
    )
}

/// Finds the files in the Rust dialect: each file with the attribute of the Rust dialect, its
/// submodules, and each `.rs` file.
fn dialects(texts: &[(PathBuf, Arc<str>)], roots: &HashSet<&Path>) -> HashSet<PathBuf> {
    let own = |text: &str| {
        let at = text.find("#![dialect(")?;
        Some(text[at..].starts_with("#![dialect(Rust)"))
    };
    let known: HashMap<&Path, Option<bool>> = texts
        .iter()
        .map(|(path, text)| (path.as_path(), own(text)))
        .collect();
    let is_dialect = |path: &Path| {
        if path.extension().is_some_and(|it| it == "rs") {
            return true;
        }
        let mut path = path.to_owned();
        loop {
            match known.get(path.as_path()) {
                Some(Some(own)) => return *own,
                _ if roots.contains(path.as_path()) => return false,
                _ => {}
            }
            let Some(folder) = path.parent().map(Path::to_owned) else {
                return false;
            };
            let above = [
                folder.with_extension("rt"),
                folder.join("mod.rt"),
                folder.join("lib.rt"),
                folder.join("main.rt"),
            ];
            let Some(next) = above
                .into_iter()
                .find(|it| *it != path && known.contains_key(it.as_path()))
            else {
                return false;
            };
            path = next;
        }
    };
    texts
        .iter()
        .map(|(path, _)| path)
        .filter(|path| is_dialect(path))
        .cloned()
        .collect()
}

impl Loaded {
    pub fn paths(&self) -> impl ParallelIterator<Item = &PathBuf> {
        self.files.par_iter().map(|it| &it.path)
    }

    pub fn read(workspace: Workspace, open: &HashMap<PathBuf, Arc<str>>) -> Loaded {
        let mut paths = workspace.files();
        // If there is an `a.rt` and an `a.rs`, the module is `a.rt`.
        paths.sort_by_key(|path| {
            (
                path.with_extension(""),
                path.extension().is_some_and(|it| it == "rs"),
            )
        });
        paths.dedup_by_key(|path| path.with_extension(""));
        let read = |path: PathBuf| {
            let text = open
                .get(&path)
                .cloned()
                .or_else(|| std::fs::read_to_string(&path).ok().map(Into::into))?;
            Some((path, text))
        };
        let texts: Vec<(PathBuf, Arc<str>)> = paths.into_par_iter().filter_map(read).collect();
        let library = workspace.rattle.as_ref().map(|it| it.join("library"));
        let mut forms = Forms::default();
        for (path, text) in &texts {
            let (role, module) = library_site(library.as_deref(), path);
            if role != Role::Project {
                find_forms(text, &module, &mut forms);
            }
        }
        let roots: HashSet<&Path> = workspace
            .crates
            .iter()
            .map(|it| it.root.as_path())
            .collect();
        let dialects = dialects(&texts, &roots);
        let files = texts
            .into_par_iter()
            .map(|(path, text)| {
                let (role, module) = library_site(library.as_deref(), &path);
                let is_rust = path.extension().is_some_and(|it| it == "rs");
                let site = Site {
                    role,
                    module,
                    is_dialect: dialects.contains(&path),
                    is_rust,
                };
                let is_library = library.as_ref().is_some_and(|it| path.starts_with(it));
                File::new(path, text, site, is_library, &forms)
            })
            .collect();
        Loaded {
            workspace,
            files,
            forms,
        }
    }
}

impl Default for Host {
    fn default() -> Host {
        Host {
            analysis: AnalysisHost::new(None),
            files: Arc::default(),
            workspace: Arc::default(),
            forms: Arc::default(),
        }
    }
}

impl Host {
    pub fn load(workspace: Workspace) -> Host {
        let mut host = Host::default();
        host.apply(Loaded::read(workspace, &HashMap::new()));
        host
    }

    /// Replaces the workspace. A file keeps its number.
    pub fn apply(&mut self, loaded: Loaded) {
        let mut change = ChangeWithProcMacros::default();
        let mut files = Files::clone(&self.files);
        let mut seen = HashSet::new();
        for file in loaded.files {
            let id = *files
                .ids
                .entry(file.path.clone())
                .or_insert_with(|| FileId::from_raw(files.all.len() as u32));
            let at = id.index() as usize;
            seen.insert(at);
            let old = files.all.get(at);
            if old.is_none_or(|old| old.is_gone || old.view.text != file.view.text) {
                change.change_file(id, Some(file.view.text.clone()));
            }
            match files.all.get_mut(at) {
                Some(old) => *old = Arc::new(file),
                None => files.all.push(Arc::new(file)),
            }
        }
        for (at, file) in files.all.iter_mut().enumerate() {
            if !file.is_gone && !seen.contains(&at) {
                change.change_file(FileId::from_raw(at as u32), None);
                let mut gone = File::new(
                    file.path.clone(),
                    "".into(),
                    Site::default(),
                    file.is_library,
                    &Forms::default(),
                );
                gone.is_gone = true;
                *file = Arc::new(gone);
            }
        }
        self.files = Arc::new(files);
        self.workspace = Arc::new(loaded.workspace);
        self.forms = Arc::new(loaded.forms);
        change.set_roots(self.source_roots());
        change.set_crate_graph(self.crate_graph());
        self.analysis.apply_change(change);
    }

    /// Replaces the text of one file. The result is `false` if the edit has an effect on other
    /// files. Then the caller must load the workspace again.
    pub fn edit(&mut self, path: &Path, source: Arc<str>) -> bool {
        let Some((id, old)) = self.files.at(path) else {
            return false;
        };
        if old.source == source {
            return true;
        }
        let attribute = |text: &str| {
            text.find("#![dialect(")
                .map(|at| text[at..].starts_with("#![dialect(Rust)"))
        };
        let is_same = attribute(&old.source) == attribute(&source);
        let file = File::new(
            path.to_owned(),
            source,
            old.site.clone(),
            old.is_library,
            &self.forms,
        );
        let mut change = ChangeWithProcMacros::default();
        change.change_file(id, Some(file.view.text.clone()));
        Arc::make_mut(&mut self.files).all[id.index() as usize] = Arc::new(file);
        self.analysis.apply_change(change);
        is_same
    }

    fn source_roots(&self) -> Vec<SourceRoot> {
        let (mut local, mut library) = (FileSet::default(), FileSet::default());
        for (at, file) in self.files.all.iter().enumerate().filter(|it| !it.1.is_gone) {
            let set = if file.is_library {
                &mut library
            } else {
                &mut local
            };
            set.insert(FileId::from_raw(at as u32), rust_path(&file.path));
        }
        vec![
            SourceRoot::new_local(local),
            SourceRoot::new_library(library),
        ]
    }

    fn crate_graph(&self) -> CrateGraphBuilder {
        let mut graph = CrateGraphBuilder::default();
        let data = TArc::new(CrateWorkspaceData {
            target: target(),
            toolchain: None,
        });
        let folder = TArc::new(AbsPathBuf::assert(Utf8PathBuf::from("/")));
        let mut ids = HashMap::new();
        for (at, info) in self.workspace.crates.iter().enumerate() {
            let Some((root, _)) = self.files.at(&info.root) else {
                continue;
            };
            let mut options = CfgOptions::default();
            for atom in ["test", "unix", "debug_assertions", "panic_abort"] {
                options.insert_atom(symbol(atom));
            }
            for (key, value) in [
                ("target_arch", "x86_64"),
                ("target_os", "linux"),
                ("target_family", "unix"),
                ("target_pointer_width", "64"),
                ("target_endian", "little"),
                ("panic", "abort"),
            ] {
                options.insert_key_value(symbol(key), symbol(value));
            }
            for feature in &info.features {
                options.insert_key_value(symbol("feature"), symbol(feature));
            }
            let edition = match info.edition.as_deref() {
                Some("2015") => Edition::Edition2015,
                Some("2018") => Edition::Edition2018,
                Some("2021") => Edition::Edition2021,
                _ => Edition::Edition2024,
            };
            let origin = match (info.is_library, info.name.as_str()) {
                (true, "core") => CrateOrigin::Lang(LangCrateOrigin::Core),
                (true, "alloc") => CrateOrigin::Lang(LangCrateOrigin::Alloc),
                (true, "std") => CrateOrigin::Lang(LangCrateOrigin::Std),
                (true, name) => CrateOrigin::Library {
                    repo: None,
                    name: symbol(name),
                },
                (false, name) => CrateOrigin::Local {
                    repo: None,
                    name: Some(symbol(name)),
                },
            };
            // Without this feature, rust-analyzer does not read the `#[lang]` attributes of the
            // crate.
            let mut attributes = if info.is_library {
                vec!["feature(lang_items)".to_owned()]
            } else {
                Vec::new()
            };
            if info.is_library && info.name == "core" {
                attributes.push("no_core".to_owned());
            }
            let id = graph.add_crate_root(
                root,
                edition,
                Some(CrateName::normalize_dashes(&info.name).into()),
                None,
                options,
                None,
                Env::default(),
                origin,
                attributes,
                base_db::TargetKind::Lib {
                    is_proc_macro: false,
                },
                folder.clone(),
                data.clone(),
            );
            ids.insert(at, id);
        }
        for (at, info) in self.workspace.crates.iter().enumerate() {
            let Some(from) = ids.get(&at) else { continue };
            for dep in &info.deps {
                let Some(to) = ids.get(dep) else { continue };
                let dep = &self.workspace.crates[*dep];
                let is_sysroot =
                    dep.is_library && matches!(dep.name.as_str(), "core" | "alloc" | "std");
                let name = CrateName::normalize_dashes(&dep.name);
                if let Err(error) = graph.add_dep(
                    *from,
                    DependencyBuilder::with_prelude(name, *to, true, is_sysroot),
                ) {
                    eprintln!(
                        "rattle-analyzer: {} can't depend on {}: {error}",
                        info.name, dep.name
                    );
                }
            }
        }
        graph
    }
}

/// Rattle compiles only for Linux on `x86_64`.
fn target() -> Result<TargetData, base_db::target::TargetLoadError> {
    Ok(TargetData {
        arch: base_db::target::Arch::Other,
        data_layout:
            "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128".into(),
    })
}
