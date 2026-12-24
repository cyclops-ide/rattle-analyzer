//! This module finds the crates and the files that the server reads: those of the workspace, and
//! those of the library of Rattle.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::bazel::{self, Target};

#[derive(Clone, Debug)]
pub struct CrateInfo {
    pub name: String,
    pub root: PathBuf,
    /// The folder of the crate, which holds `src`, `specs` and `proofs`.
    pub folder: PathBuf,
    pub deps: Vec<usize>,
    pub features: Vec<String>,
    pub edition: Option<String>,
    pub is_library: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Workspace {
    pub crates: Vec<CrateInfo>,
    /// The folder that contains the `library` folder of Rattle, if there is one.
    pub rattle: Option<PathBuf>,
}

const SKIPPED: [&str; 5] = [".git", ".jj", "node_modules", "proofs", "specs"];

/// Tells if a tool wrote the folder, for example the `target` folder of Cargo. The source of Rattle
/// also has folders with these names.
fn is_output(folder: &Path, name: &str) -> bool {
    name.starts_with("bazel-")
        || SKIPPED.contains(&name)
        || name == "target" && folder.join("CACHEDIR.TAG").exists()
}

fn bazel_files(folder: &Path, excluded: &[PathBuf], found: &mut Vec<PathBuf>) {
    if excluded.iter().any(|it| it == folder) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let (Ok(kind), name) = (entry.file_type(), entry.file_name()) else {
            continue;
        };
        let name = name.to_string_lossy();
        if kind.is_dir() && !is_output(&entry.path(), &name) {
            bazel_files(&entry.path(), excluded, found);
        } else if name == "BUILD.bazel" || name == "BUILD" {
            found.push(entry.path());
        }
    }
}

/// Finds the folder of Rattle for a workspace. This is the workspace, the path of its
/// `local_path_override`, or the folder that Bazel fetched.
pub fn find_rattle(root: &Path) -> Option<PathBuf> {
    let is_rattle = |folder: &Path| folder.join("library/core/src/lib.rt").is_file();
    for folder in root.ancestors() {
        for candidate in [folder.to_owned(), folder.join("rattle")] {
            if is_rattle(&candidate) {
                return Some(candidate);
            }
        }
        if let Ok(module) = std::fs::read_to_string(folder.join("MODULE.bazel"))
            && let Some(at) = module.find("local_path_override")
            && module[at..].contains("\"rattle\"")
            && let Some(path) = module[at..]
                .split("path")
                .nth(2)
                .and_then(|it| it.split('"').nth(1))
        {
            let candidate = bazel::normalize(&folder.join(path));
            if is_rattle(&candidate) {
                return Some(candidate);
            }
        }
        for link in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            if link.file_name().to_string_lossy().starts_with("bazel-") {
                for name in ["rattle+", "rattle~", "rattle"] {
                    let candidate = link.path().join("external").join(name);
                    if is_rattle(&candidate) {
                        return Some(candidate);
                    }
                }
            }
        }
    }
    None
}

impl Workspace {
    pub fn discover(roots: &[PathBuf], excluded: &[PathBuf], rattle: Option<PathBuf>) -> Workspace {
        let real = |path: PathBuf| std::fs::canonicalize(&path).unwrap_or(path);
        let rattle = rattle
            .or_else(|| roots.iter().find_map(|root| find_rattle(root)))
            .map(real);
        let mut folders: Vec<PathBuf> = roots.iter().cloned().map(real).collect();
        if let Some(rattle) = &rattle
            && !folders.iter().any(|root| rattle.starts_with(root))
        {
            folders.push(rattle.join("library"));
        }
        let mut files = Vec::new();
        for folder in &folders {
            bazel_files(folder, excluded, &mut files);
        }
        files.sort();
        files.dedup();

        let library = rattle.as_ref().map(|it| it.join("library"));
        let mut workspace = Workspace {
            crates: Vec::new(),
            rattle,
        };
        let mut by_label: HashMap<(PathBuf, String), usize> = HashMap::new();
        let mut by_root: HashMap<PathBuf, usize> = HashMap::new();
        let mut targets: Vec<Target> = Vec::new();
        let mut aliases: HashMap<(PathBuf, String), String> = HashMap::new();
        for file in files {
            let Ok(text) = std::fs::read_to_string(&file) else {
                continue;
            };
            let folder = file.parent().unwrap_or(Path::new("/"));
            let mut declared = bazel::targets(folder, &text);
            // A macro of a project can also declare a crate. But only a rule of Rattle has a name
            // that the server knows.
            declared.sort_by_key(|target| {
                !matches!(target.rule.as_str(), "rattle_library" | "rattle_binary")
            });
            for target in declared {
                if target.rule == "alias"
                    && let Some(actual) = target.actual
                {
                    aliases.insert((target.folder, target.name), actual);
                    continue;
                }
                let Some(root) = root_file(&target) else {
                    continue;
                };
                // Two rules with the same root are one crate, for example `app` and `app.o3`.
                let at = *by_root
                    .entry(root.clone())
                    .or_insert(workspace.crates.len());
                by_label.insert((target.folder.clone(), target.name.clone()), at);
                if at < workspace.crates.len() {
                    continue;
                }
                workspace.crates.push(CrateInfo {
                    name: target
                        .name
                        .split('.')
                        .next()
                        .unwrap_or(&target.name)
                        .replace('-', "_"),
                    root,
                    folder: target.folder.clone(),
                    deps: Vec::new(),
                    features: target.features.clone(),
                    edition: target.edition.clone(),
                    is_library: library
                        .as_ref()
                        .is_some_and(|library| target.folder.starts_with(library)),
                });
                targets.push(target);
            }
        }
        for root in folders.iter().filter(|root| library.as_ref() != Some(root)) {
            for (folder, file) in loose_crates(root) {
                if by_root.contains_key(&file) {
                    continue;
                }
                by_root.insert(file.clone(), workspace.crates.len());
                let name = folder
                    .file_name()
                    .map(|it| it.to_string_lossy().replace('-', "_"))
                    .unwrap_or_default();
                workspace.crates.push(CrateInfo {
                    name,
                    root: file,
                    folder: folder.clone(),
                    deps: Vec::new(),
                    features: Vec::new(),
                    edition: None,
                    is_library: false,
                });
                targets.push(Target {
                    folder,
                    uses_core: true,
                    ..Target::default()
                });
            }
        }
        let std = library
            .as_ref()
            .and_then(|it| by_label.get(&(it.join("std"), "std".to_owned())).copied());
        let core = library
            .as_ref()
            .and_then(|it| by_label.get(&(it.join("core"), "core".to_owned())).copied());
        let mut test_deps = Vec::with_capacity(targets.len());
        let mut module_roots: HashMap<PathBuf, PathBuf> = HashMap::new();
        for (at, target) in targets.iter().enumerate() {
            let module = module_roots
                .entry(target.folder.clone())
                .or_insert_with(|| module_root(&target.folder))
                .clone();
            let package = target
                .folder
                .strip_prefix(&module)
                .unwrap_or(Path::new(""))
                .to_string_lossy()
                .into_owned();
            let find = |dep: &String| {
                let (owner, path, name) = bazel::label(dep, &package);
                let base = if owner.is_some() {
                    workspace.rattle.clone()
                } else {
                    Some(module.clone())
                };
                let base = base?;
                let mut key = (base.join(path), name);
                for _ in 0..8 {
                    let Some(actual) = aliases.get(&key) else {
                        break;
                    };
                    let package = key
                        .0
                        .strip_prefix(&base)
                        .unwrap_or(Path::new(""))
                        .to_string_lossy()
                        .into_owned();
                    let (_, path, name) = bazel::label(actual, &package);
                    key = (base.join(path), name);
                }
                by_label.get(&key).copied()
            };
            let mut deps: Vec<usize> = if target.uses_core {
                core.into_iter().collect()
            } else {
                Vec::new()
            };
            if target.rule.is_empty() {
                deps.extend(std);
            }
            deps.extend(target.deps.iter().filter_map(find));
            let for_tests: Vec<usize> = target.test_deps.iter().filter_map(find).collect();
            deps.sort_unstable();
            deps.dedup();
            deps.retain(|dep| *dep != at);
            workspace.crates[at].deps = deps;
            test_deps.push(for_tests);
        }
        workspace.drop_cycles();
        // Only the tests of a crate use these crates. Such a crate can depend on the crate. Then it
        // cannot be a dependency of the crate, because that makes a cycle.
        for (at, deps) in test_deps.into_iter().enumerate() {
            for dep in deps {
                if !workspace.reaches(dep, at) && !workspace.crates[at].deps.contains(&dep) {
                    workspace.crates[at].deps.push(dep);
                }
            }
        }
        workspace
    }

    fn reaches(&self, from: usize, to: usize) -> bool {
        let (mut seen, mut left) = (HashSet::from([from]), vec![from]);
        while let Some(at) = left.pop() {
            if at == to {
                return true;
            }
            left.extend(
                self.crates[at]
                    .deps
                    .iter()
                    .copied()
                    .filter(|dep| seen.insert(*dep)),
            );
        }
        false
    }

    /// Bazel does not accept a cycle, but the text of the files can have one during an edit.
    fn drop_cycles(&mut self) {
        fn visit(at: usize, crates: &mut [CrateInfo], state: &mut [u8]) {
            state[at] = 1;
            for dep in crates[at].deps.clone() {
                match state[dep] {
                    0 => visit(dep, crates, state),
                    1 => crates[at].deps.retain(|it| *it != dep),
                    _ => {}
                }
            }
            state[at] = 2;
        }
        let mut state = vec![0; self.crates.len()];
        for at in 0..self.crates.len() {
            if state[at] == 0 {
                visit(at, &mut self.crates, &mut state);
            }
        }
    }

    /// Gives the source files in the folders of the crate roots.
    pub fn files(&self) -> Vec<PathBuf> {
        let mut seen = HashSet::new();
        let mut found = Vec::new();
        for info in &self.crates {
            if let Some(folder) = info.root.parent()
                && seen.insert(folder.to_owned())
            {
                source_files(folder, &mut found, 0);
            }
        }
        found.sort();
        found.dedup();
        found
    }
}

/// Finds the crates in a folder that no rule declares: `src/main.rt` or `src/lib.rt` in a folder
/// without a `BUILD.bazel`.
fn loose_crates(root: &Path) -> Vec<(PathBuf, PathBuf)> {
    fn visit(folder: &Path, depth: usize, found: &mut Vec<(PathBuf, PathBuf)>) {
        let is_declared = ["BUILD.bazel", "BUILD"]
            .iter()
            .any(|name| folder.join(name).is_file());
        if !is_declared
            && let Some(file) = ["src/lib.rt", "src/main.rt"]
                .iter()
                .map(|it| folder.join(it))
                .find(|it| it.is_file())
        {
            found.push((folder.to_owned(), file));
            return;
        }
        let Ok(entries) = std::fs::read_dir(folder) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if depth < 12
                && entry.file_type().is_ok_and(|it| it.is_dir())
                && !is_output(&entry.path(), &name.to_string_lossy())
            {
                visit(&entry.path(), depth + 1, found);
            }
        }
    }
    let mut found = Vec::new();
    visit(root, 0, &mut found);
    found.sort();
    found
}

fn module_root(folder: &Path) -> PathBuf {
    folder
        .ancestors()
        .find(|it| {
            ["MODULE.bazel", "WORKSPACE", "WORKSPACE.bazel", "REPO.bazel"]
                .iter()
                .any(|name| it.join(name).is_file())
        })
        .unwrap_or(folder)
        .to_owned()
}

fn root_file(target: &Target) -> Option<PathBuf> {
    let candidates: Vec<String> = match &target.root {
        Some(root) => vec![root.trim_start_matches(':').to_owned()],
        None => {
            let stems: &[&str] = match target.rule.as_str() {
                "rattle_library" => &["src/lib"],
                "rattle_binary" => &["src/main"],
                "alias" | "filegroup" | "test_suite" | "rattle_test" | "theorem_test"
                | "config_setting" | "rattle_logic" | "logic" | "checked_logic"
                | "antt_library" | "antt_own_library" | "choice" => &[],
                _ => &["src/main", "src/lib"],
            };
            stems
                .iter()
                .flat_map(|stem| [format!("{stem}.rt"), format!("{stem}.rs")])
                .collect()
        }
    };
    candidates
        .iter()
        .map(|it| target.folder.join(it))
        .find(|it| it.is_file())
}

/// Reads the target of a symbolic link too, because the folders of the library have links to other
/// code.
fn source_files(folder: &Path, found: &mut Vec<PathBuf>, depth: usize) {
    if depth > 24 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(data) = std::fs::metadata(&path) else {
            continue;
        };
        if data.is_dir() {
            source_files(&path, found, depth + 1);
        } else if path.extension().is_some_and(|it| it == "rt" || it == "rs") {
            found.push(path);
        }
    }
}
