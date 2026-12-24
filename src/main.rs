mod antt;
mod bazel;
mod clauses;
mod host;
mod lexer;
mod position;
mod server;
mod stats;
mod translate;
mod view;
mod workspace;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

const USAGE: &str = "\
A language server for Rattle and AnTT, over standard input and output.

Usage:
  rattle-analyzer                          start the language server
  rattle-analyzer parse FOLDER             the files whose Rust text has a syntax error
  rattle-analyzer stats FOLDER [PART...]   how many expressions have a type, and names a definition
  rattle-analyzer faults FOLDER PART...    the errors that the checks of rust-analyzer find
  rattle-analyzer antt FOLDER [PART...]    the names of AnTT without a definition
  rattle-analyzer view FOLDER FILE         the Rust text of a file
  rattle-analyzer look FOLDER FILE:LINE... the names of a line
  rattle-analyzer crates FOLDER            the crates and their dependencies
  rattle-analyzer --version";

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_env("RATTLE_LOG"))
        .with_writer(std::io::stderr)
        .init();
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let done = match arguments.first().map(String::as_str) {
        None | Some("--stdio") => return on_a_deep_stack(server::run),
        // The checker of AnTT is a part of this program. It reads the arguments.
        Some("lsp") => return antt_cli::run(None),
        Some("--version" | "-V") => {
            println!("rattle-analyzer {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some("--help" | "-h") => {
            println!("{USAGE}");
            Ok(())
        }
        Some(command) => measure(command, &arguments[1..]),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(2)
        }
    }
}

/// Runs a function with a large stack. The primary thread has a small stack on some systems, and
/// the parsers use one stack frame for each level of the text.
fn on_a_deep_stack(run: fn() -> ExitCode) -> ExitCode {
    let thread = std::thread::Builder::new()
        .stack_size(antt::THREAD_STACK)
        .spawn(run);
    match thread.map(|it| it.join()) {
        Ok(Ok(code)) => code,
        _ => ExitCode::FAILURE,
    }
}

fn real(path: &str) -> Result<PathBuf, String> {
    std::fs::canonicalize(path).map_err(|error| format!("{path}: {error}"))
}

/// Runs a command that measures how much of a project the server can read.
fn measure(command: &str, arguments: &[String]) -> Result<(), String> {
    let known = ["parse", "stats", "faults", "antt", "view", "look", "crates"];
    let Some((folder, rest)) = arguments.split_first().filter(|_| known.contains(&command)) else {
        return Err(USAGE.to_owned());
    };
    let root = real(folder)?;
    let start = Instant::now();
    let discover = || workspace::Workspace::discover(std::slice::from_ref(&root), &[], None);
    match command {
        "parse" => parse(&root),
        "crates" => {
            let workspace = discover();
            for info in &workspace.crates {
                let name = |dep: &usize| workspace.crates[*dep].name.as_str();
                let deps: Vec<&str> = info.deps.iter().map(name).collect();
                println!("{} {} {deps:?}", info.name, info.root.display());
            }
        }
        "antt" => {
            rayon::ThreadPoolBuilder::new()
                .stack_size(antt::THREAD_STACK)
                .build_global()
                .map_err(|error| error.to_string())?;
            let workspace = discover();
            let roots = std::slice::from_ref(&root);
            let library = antt::library::Library::load(roots, &[], &workspace, &Default::default());
            let (files, projects) = (library.files.len(), library.projects.len());
            println!(
                "{files} files, {projects} projects, loaded in {:?}",
                start.elapsed()
            );
            stats::antt(&library, rest);
        }
        _ => {
            let host = host::Host::load(discover());
            let at = |path: &str| {
                let path = real(path)?;
                let mut files = host.files.all.iter();
                let found =
                    files.position(|it| std::fs::canonicalize(&it.path).is_ok_and(|it| it == path));
                found.ok_or_else(|| format!("{}: not in the workspace", path.display()))
            };
            match command {
                "stats" => {
                    let (crates, files) = (host.workspace.crates.len(), host.files.all.len());
                    println!(
                        "{crates} crates, {files} files, loaded in {:?}",
                        start.elapsed()
                    );
                    let limit = rest.last().and_then(|it| it.parse().ok()).unwrap_or(40);
                    let is_part = |it: &&String| it.parse::<usize>().is_err();
                    let parts: Vec<&String> = rest.iter().filter(is_part).collect();
                    if parts.is_empty() {
                        stats::run(&host, &root, limit);
                    }
                    for part in parts {
                        println!("== {part}");
                        stats::run(&host, &root.join(part), limit);
                    }
                }
                "faults" => {
                    for part in rest {
                        println!("== {part}");
                        stats::faults(&host, &root.join(part), 4);
                    }
                }
                "view" => {
                    let file = rest.first().ok_or(USAGE)?;
                    print!("{}", host.files.all[at(file)?].view.text);
                }
                _ => {
                    for place in rest {
                        let line = place.rsplit_once(':');
                        let line = line.and_then(|(file, line)| Some((file, line.parse().ok()?)));
                        let (file, line) = line.ok_or(USAGE)?;
                        stats::look(&host, at(file)?, line);
                    }
                }
            }
            // The database is large. The end of the process releases its memory more quickly.
            std::process::exit(0);
        }
    }
    Ok(())
}

fn files(root: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|it| it.is_dir()) {
            files(&path, found);
        } else if path.extension().is_some_and(|it| it == "rt") {
            found.push(path);
        }
    }
}

fn parse(root: &Path) {
    let mut found = Vec::new();
    files(root, &mut found);
    let forms = translate::Forms::default();
    let mut bad = 0;
    let mut kinds = std::collections::BTreeMap::<String, usize>::new();
    for path in &found {
        let source = match std::fs::read_to_string(path) {
            Ok(source) => source,
            Err(error) => {
                println!("{}: {error}", path.display());
                continue;
            }
        };
        let view = translate::translate(&source, &translate::Site::default(), &forms);
        let parse = syntax::SourceFile::parse(&view.text, parser::Edition::Edition2024);
        let errors = parse.errors();
        if let Some(error) = errors.first() {
            bad += 1;
            *kinds.entry(error.to_string()).or_default() += 1;
            let at = u32::from(error.range().start()) as usize;
            let line = view.text[..at.min(view.text.len())].matches('\n').count() + 1;
            println!(
                "{}:{line}: {error} ({} in all)",
                path.display(),
                errors.len()
            );
        }
    }
    println!("{} files, {bad} with errors\n{kinds:#?}", found.len());
}
