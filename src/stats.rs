//! This module measures how much of the code of a workspace the server can read.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use hir::Semantics;
use ide_db::RootDatabase;
use syntax::{AstNode, ast};
use vfs::FileId;

use crate::host::{Files, Host};

#[derive(Default)]
struct Count {
    exprs: usize,
    unknown: usize,
    names: usize,
    unresolved: usize,
    reasons: HashMap<String, (usize, String)>,
}

impl Count {
    fn miss(&mut self, kind: &str, name: &str, place: impl FnOnce() -> String) {
        self.unresolved += 1;
        self.reasons
            .entry(format!("{kind} {name}"))
            .or_insert_with(|| (0, place()))
            .0 += 1;
    }
}

pub fn run(host: &Host, only: &Path, limit: usize) {
    let chosen: Vec<usize> = (0..host.files.all.len())
        .filter(|at| host.files.all[*at].path.starts_with(only))
        .collect();
    let threads = std::env::var("RATTLE_STATS_THREADS")
        .ok()
        .and_then(|it| it.parse().ok())
        .unwrap_or(16);
    let next = AtomicUsize::new(0);
    let total = Mutex::new(Count::default());
    let db = host.analysis.raw_database();
    let files = &host.files;
    std::thread::scope(|scope| {
        for _ in 0..threads {
            let db = db.clone();
            let (next, total, chosen) = (&next, &total, &chosen);
            std::thread::Builder::new()
                .stack_size(64 << 20)
                .spawn_scoped(scope, move || {
                    let mut count = Count::default();
                    while let Some(at) = chosen.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            hir::attach_db(&db, || measure(files, &db, *at, &mut count));
                        }));
                        if done.is_err() {
                            eprintln!("panic in {}", files.all[*at].path.display());
                        }
                    }
                    let mut total = total.lock().unwrap();
                    total.exprs += count.exprs;
                    total.unknown += count.unknown;
                    total.names += count.names;
                    total.unresolved += count.unresolved;
                    for (reason, (n, place)) in count.reasons {
                        total.reasons.entry(reason).or_insert((0, place)).0 += n;
                    }
                })
                .unwrap();
        }
    });
    let total = total.into_inner().unwrap();
    let share = |bad: usize, all: usize| 100.0 * (all - bad) as f64 / all.max(1) as f64;
    println!("{} files", chosen.len());
    println!(
        "expressions with a known type: {:.2}% of {}",
        share(total.unknown, total.exprs),
        total.exprs
    );
    println!(
        "names that resolve: {:.2}% of {}",
        share(total.unresolved, total.names),
        total.names
    );
    let mut reasons: Vec<_> = total.reasons.into_iter().collect();
    reasons.sort_by_key(|(_, (n, _))| std::cmp::Reverse(*n));
    for (reason, (n, place)) in reasons.into_iter().take(limit) {
        println!("{n:6} {reason:40} {place}");
    }
}

fn measure(files: &Files, db: &RootDatabase, at: usize, count: &mut Count) {
    let file = &files.all[at];
    let sema = Semantics::new(db);
    let tree = sema.parse_guess_edition(FileId::from_raw(at as u32));
    let place = |node: &syntax::SyntaxNode| {
        let start = u32::from(node.text_range().start());
        let source = file.view.to_source(start).unwrap_or(0) as usize;
        let line = file.source.as_bytes()[..source.min(file.source.len())]
            .iter()
            .filter(|b| **b == b'\n')
            .count()
            + 1;
        format!("{}:{line}", file.path.display())
    };
    for node in tree.syntax().descendants() {
        if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
            count.names += 1;
            if sema.resolve_method_call(&call).is_none() {
                let name = call
                    .name_ref()
                    .map(|it| it.text().to_string())
                    .unwrap_or_default();
                let known = call
                    .receiver()
                    .and_then(|it| sema.type_of_expr(&it))
                    .is_some_and(|it| !it.original.is_unknown());
                count.miss(
                    if known { "method" } else { "method of unknown" },
                    &name,
                    || place(&node),
                );
            }
        } else if let Some(field) = ast::FieldExpr::cast(node.clone()) {
            count.names += 1;
            if sema.resolve_field(&field).is_none()
                && field
                    .name_ref()
                    .is_some_and(|it| it.as_tuple_field().is_none())
            {
                let name = field
                    .name_ref()
                    .map(|it| it.text().to_string())
                    .unwrap_or_default();
                count.miss("field", &name, || place(&node));
            }
        } else if let Some(path) = ast::Path::cast(node.clone()) {
            if node
                .ancestors()
                .any(|it| ast::Attr::can_cast(it.kind()) || ast::TokenTree::can_cast(it.kind()))
            {
                continue;
            }
            count.names += 1;
            if sema.resolve_path(&path).is_none() {
                count.miss(
                    "path",
                    &path
                        .syntax()
                        .text()
                        .to_string()
                        .chars()
                        .take(38)
                        .collect::<String>(),
                    || place(&node),
                );
            }
        }
        if let Some(expr) = ast::Expr::cast(node.clone()) {
            count.exprs += 1;
            if sema
                .type_of_expr(&expr)
                .is_none_or(|it| it.original.contains_unknown())
            {
                count.unknown += 1;
            }
        }
    }
}

/// Prints the data about each expression that starts on a line, and the problems near that line.
pub fn look(host: &Host, at: usize, line: usize) {
    use hir::HirDisplay;
    let db = host.analysis.raw_database();
    let file = &host.files.all[at];
    let line_of = |offset: u32| {
        let source = file.view.to_source(offset).unwrap_or(0) as usize;
        file.source.as_bytes()[..source.min(file.source.len())]
            .iter()
            .filter(|b| **b == b'\n')
            .count()
            + 1
    };
    println!("== {}:{line} {:?}", file.path.display(), file.site);
    hir::attach_db(db, || {
        let sema = Semantics::new(db);
        let tree = sema.parse_guess_edition(FileId::from_raw(at as u32));
        let krate = sema.first_crate(FileId::from_raw(at as u32));
        let Some(krate) = krate else {
            return println!("in no crate");
        };
        let display = hir::DisplayTarget::from_crate(db, krate.into());
        for expr in tree.syntax().descendants().filter_map(ast::Expr::cast) {
            if line_of(expr.syntax().text_range().start().into()) != line {
                continue;
            }
            let ty = sema
                .type_of_expr(&expr)
                .map(|it| it.original.display(db, display).to_string());
            let text: String = expr.syntax().text().to_string().chars().take(60).collect();
            println!("  {ty:?}  {text}");
            if let ast::Expr::MethodCallExpr(call) = &expr {
                println!(
                    "    resolves to {:?}",
                    sema.resolve_method_call(call).map(|it| it.name(db))
                );
                if sema.resolve_method_call(call).is_none()
                    && let Some(receiver) = call.receiver().and_then(|it| sema.type_of_expr(&it))
                {
                    let name = call
                        .name_ref()
                        .map(|it| it.text().to_string())
                        .unwrap_or_default();
                    for ty in receiver.original.autoderef(db) {
                        for one in hir::Impl::all_for_type(db, ty.clone()) {
                            for item in one.items(db) {
                                if let hir::AssocItem::Function(def) = item
                                    && def.name(db).as_str() == name
                                {
                                    let place = hir::HasSource::source(def, db).map(|it| {
                                        let id = it.file_id.original_file(db).file_id(db);
                                        format!(
                                            "{}@{}",
                                            host.files.get(id).path.display(),
                                            u32::from(it.value.syntax().text_range().start())
                                        )
                                    });
                                    println!(
                                        "      {} has {} in {:?} {place:?}",
                                        ty.display(db, display),
                                        def.display(db, display),
                                        one.trait_(db).map(|it| it.name(db))
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
        let mut found = Vec::new();
        if let Some(module) = sema.file_to_module_def(FileId::from_raw(at as u32)) {
            module.diagnostics(db, &mut found, false);
        }
        let mut seen = std::collections::BTreeSet::new();
        for one in &found {
            let text = format!("{one:?}");
            let kind = text.split(['(', ' ']).next().unwrap_or_default().to_owned();
            let range = text.split("value: ").nth(1).and_then(|it| {
                it.split(|c: char| !c.is_ascii_digit())
                    .find(|it| !it.is_empty())
            });
            let near = text
                .split("range: ")
                .filter_map(|it| it.split("..").next()?.parse::<u32>().ok())
                .next();
            let place = near
                .or_else(|| range.and_then(|it| it.parse().ok()))
                .map_or(0, line_of);
            if place.abs_diff(line) < 3 {
                seen.insert((place, kind));
            }
        }
        for (place, kind) in seen {
            println!("  ! {place} {kind}");
        }
    });
}

/// Counts the names in AnTT files that have a definition, and prints the names that do not have
/// one.
pub fn antt(library: &crate::antt::library::Library, parts: &[String]) {
    use crate::antt::names::Meaning;
    use rayon::prelude::*;
    let limit = parts.last().and_then(|it| it.parse().ok()).unwrap_or(30);
    let parts: Vec<&String> = parts
        .iter()
        .filter(|it| it.parse::<usize>().is_err())
        .collect();
    let chosen: Vec<u32> = (0..library.files.len() as u32)
        .filter(|at| {
            parts.is_empty()
                || parts.iter().any(|part| {
                    library
                        .file(*at)
                        .path
                        .to_string_lossy()
                        .contains(part.as_str())
                })
        })
        .collect();
    let problems: Vec<_> = chosen
        .iter()
        .flat_map(|at| {
            library
                .file(*at)
                .outline
                .problems
                .iter()
                .map(move |it| (*at, it))
        })
        .collect();
    println!("{} files, {} problems", chosen.len(), problems.len());
    for (at, problem) in problems.iter().take(limit) {
        println!(
            "  {}:{:?} {}",
            library.file(*at).path.display(),
            problem.at,
            problem.message.lines().next().unwrap_or("")
        );
    }
    type Missed = Vec<(String, String)>;
    let counted: Vec<(usize, usize, usize, Missed)> = chosen
        .par_iter()
        .map(|at| {
            let walked = library.walked(*at);
            let (mut local, mut found, mut fields, mut missing) = (0, 0, 0, Vec::new());
            for name in &walked.names {
                match &name.meaning {
                    Meaning::Local(_) | Meaning::Outer(_) | Meaning::Level(_) => local += 1,
                    Meaning::Field(_) => fields += 1,
                    _ if library.thing(*at, name).is_some() => found += 1,
                    _ => missing.push((
                        walked.text[name.at.start as usize..name.at.end as usize].to_owned(),
                        format!(
                            "{}:{}",
                            library.file(*at).path.display(),
                            walked.text[..name.at.start as usize].matches('\n').count() + 1
                        ),
                    )),
                }
            }
            (local, found, fields, missing)
        })
        .collect();
    let (mut local, mut found, mut fields, mut missing) =
        (0, 0, 0, HashMap::<String, (usize, String)>::new());
    for (a, b, c, names) in counted {
        (local, found, fields) = (local + a, found + b, fields + c);
        for (name, place) in names {
            missing.entry(name).or_insert((0, place)).0 += 1;
        }
    }
    let lost: usize = missing.values().map(|it| it.0).sum();
    println!(
        "variables {local}, found {found}, fields {fields}, lost {lost} ({:.3}%)",
        100.0 * lost as f64 / (found + lost).max(1) as f64
    );
    let mut missing: Vec<_> = missing.into_iter().collect();
    missing.sort_by_key(|(_, (count, _))| std::cmp::Reverse(*count));
    for (name, (count, place)) in missing.iter().take(limit) {
        println!("  {count:6} {name}   {place}");
    }
}

/// Shows the errors that the checks of rust-analyzer find in code that compiles, by their error
/// code. Each of these errors is incorrect.
pub fn faults(host: &Host, only: &Path, limit: usize) {
    let chosen: Vec<usize> = (0..host.files.all.len())
        .filter(|at| {
            host.files.all[*at].path.starts_with(only) && !host.files.all[*at].site.is_rust
        })
        .collect();
    let next = AtomicUsize::new(0);
    let files = &host.files;
    let total = Mutex::new(HashMap::<&str, Vec<String>>::new());
    let mut config = crate::server::check::config();
    config.disable_experimental = false;
    std::thread::scope(|scope| {
        for _ in 0..16 {
            let analysis = host.analysis.analysis();
            let (next, total, chosen, config) = (&next, &total, &chosen, &config);
            std::thread::Builder::new()
                .stack_size(64 << 20)
                .spawn_scoped(scope, move || {
                    while let Some(at) = chosen.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let file = &files.all[*at];
                        let id = FileId::from_raw(*at as u32);
                        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            analysis.semantic_diagnostics(
                                config,
                                ide::AssistResolveStrategy::None,
                                id,
                            )
                        }));
                        let Ok(Ok(found)) = done else {
                            eprintln!("panic in {}", file.path.display());
                            continue;
                        };
                        for it in found.iter().filter(|it| it.range.file_id == id) {
                            let place =
                                u32::from(it.range.range.start())..u32::from(it.range.range.end());
                            let Some(place) = file.view.exact_to_source(place) else {
                                continue;
                            };
                            let line =
                                file.source[..place.start as usize].matches('\n').count() + 1;
                            let text = format!(
                                "{}:{line}: {}{}",
                                file.path.display(),
                                it.message.lines().next().unwrap_or_default(),
                                if it.experimental {
                                    " (experimental)"
                                } else {
                                    ""
                                }
                            );
                            total
                                .lock()
                                .unwrap()
                                .entry(crate::server::check::code_name(&it.code))
                                .or_default()
                                .push(text);
                        }
                    }
                })
                .expect("a thread starts");
        }
    });
    let mut total: Vec<_> = total.into_inner().unwrap().into_iter().collect();
    total.sort_by_key(|it| std::cmp::Reverse(it.1.len()));
    println!("{} files", chosen.len());
    for (code, places) in total {
        println!("{:6} {code}", places.len());
        for place in places
            .iter()
            .step_by((places.len() / limit.max(1)).max(1))
            .take(limit)
        {
            println!("         {place}");
        }
    }
}
