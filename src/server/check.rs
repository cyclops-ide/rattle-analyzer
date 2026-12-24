//! This module finds the problems of a file.

use ide::{AssistResolveStrategy, Cancellable, DiagnosticCode, DiagnosticsConfig, Severity};
use lsp_types::{Diagnostic, DiagnosticSeverity, DiagnosticTag, NumberOrString};
use vfs::FileId;

use super::hover::rattle;
use super::world::{Text, World, span};
use crate::antt::library::Home;
use crate::antt::syntax::{Place, Problem};
use crate::clauses::{self, Role, clauses};
use crate::host::File;
use crate::position::Lines;

pub const SOURCE: &str = "rattle-analyzer";

/// The checks of rust-analyzer that are also correct for Rattle. They find no error in the code of
/// Rattle, which compiles (`rattle-analyzer faults`). The other checks use rules that only Rust
/// has, or data that the view does not have.
pub const HOLDS: &[&str] = &[
    "E0004", // a `match` without a pattern for a value
    "E0005", // a `let` without a pattern for a value
    "E0023", // a pattern with an incorrect number of fields
    "E0054", // a cast to `bool`
    "E0062", // two values for one field
    "E0067", // an assignment to an expression that is not a variable
    "E0268", // a `break` that is not in a loop
    "E0529", // a slice pattern for a value that is not a slice
    "E0572", // a `return` that is not in a function
    "E0583", // a module without a file
    "E0604", // a cast to `char`
    "E0728", // an `await` that is not in an `async`
    "undeclared-label",
];

pub fn config() -> DiagnosticsConfig {
    let mut config = DiagnosticsConfig::test_sample();
    config.disable_experimental = true;
    config.style_lints = false;
    config
}

fn diagnostic(range: lsp_types::Range, message: String) -> Diagnostic {
    Diagnostic {
        range,
        severity: Some(DiagnosticSeverity::ERROR),
        source: Some(SOURCE.to_owned()),
        message,
        ..Diagnostic::default()
    }
}

pub fn check(world: &World, text: &Text) -> Cancellable<Vec<Diagnostic>> {
    match text {
        Text::Code(id, file) => code(world, *id, file),
        Text::Antt(at) => {
            let file = world.antt.file(*at);
            // The checker of AnTT gives more data about these problems.
            if matches!(file.home, Home::Project(_)) {
                return Ok(Vec::new());
            }
            let source = &world.antt.walked(*at).text;
            let lines = Lines::new(source);
            Ok(file
                .outline
                .problems
                .iter()
                .map(|it| problem(world, it, &it.at, source, &lines))
                .collect())
        }
    }
}

fn problem(world: &World, it: &Problem, at: &Place, source: &str, lines: &Lines) -> Diagnostic {
    // An editor cannot show an empty range. Thus the range includes the next character.
    let end = if at.start < at.end {
        at.end
    } else {
        source[at.end as usize..]
            .chars()
            .next()
            .map_or(at.end, |it| at.end + it.len_utf8() as u32)
    };
    diagnostic(
        lines.range(source, &(at.start..end), world.encoding),
        it.message.clone(),
    )
}

fn code(world: &World, id: FileId, file: &File) -> Cancellable<Vec<Diagnostic>> {
    let mut found = Vec::new();
    let config = config();
    // rust-analyzer checks the files of Rust. This server does not do it again.
    if file.site.is_rust {
        return Ok(found);
    }
    let range = |at: &Place| file.lines.range(&file.source, at, world.encoding);
    let errors = world.analysis.syntax_diagnostics(&config, id)?;
    for it in errors.iter().take(20) {
        let place = span(it.range.range);
        let start = file
            .view
            .nearest_in_view(file.view.to_source(place.start).unwrap_or(0));
        let at = file
            .view
            .range_to_source(place.clone())
            .or_else(|| file.view.range_to_source(start..start + 1))
            .unwrap_or(0..0);
        found.push(diagnostic(range(&at), it.message.clone()));
    }
    for it in world
        .analysis
        .semantic_diagnostics(&config, AssistResolveStrategy::None, id)?
    {
        let name = code_name(&it.code);
        if !HOLDS.contains(&name) || it.range.file_id != id {
            continue;
        }
        let Some(at) = file.view.exact_to_source(span(it.range.range)) else {
            continue;
        };
        let severity = match it.severity {
            Severity::Error => DiagnosticSeverity::ERROR,
            Severity::Warning => DiagnosticSeverity::WARNING,
            Severity::WeakWarning => DiagnosticSeverity::HINT,
            Severity::Allow => continue,
        };
        found.push(Diagnostic {
            severity: Some(severity),
            code: Some(NumberOrString::String(name.to_owned())),
            tags: it.unused.then(|| vec![DiagnosticTag::UNNECESSARY]),
            ..diagnostic(range(&at), rattle(&it.message))
        });
    }
    for clause in clauses(&file.source) {
        let problems = match clause.role {
            Role::Import => clauses::import(&file.source, &clause).problems,
            Role::Term => {
                let (parsed, _) = clauses::parse_term(&file.source, &clause);
                let moved = |it: &Problem| Problem {
                    at: clauses::term_to_source(&clause, &it.at),
                    message: it.message.clone(),
                };
                parsed.problems.iter().map(moved).collect()
            }
        };
        for it in problems {
            let start = it.at.start.clamp(clause.text.start, clause.text.end);
            let at = start..it.at.end.clamp(start, clause.text.end);
            found.push(problem(world, &it, &at, &file.source, &file.lines));
        }
    }
    Ok(found)
}

pub fn code_name(code: &DiagnosticCode) -> &'static str {
    match code {
        DiagnosticCode::SyntaxError => "syntax-error",
        DiagnosticCode::RustcHardError(name)
        | DiagnosticCode::RustcLint(name)
        | DiagnosticCode::Clippy(name)
        | DiagnosticCode::Ra(name, _)
        | DiagnosticCode::RaLint(name, _) => name,
    }
}
