//! This module gives the meaning of the AnTT text in a Rattle file. Some of its names refer to the
//! code around it.

use std::ops::Range;

use hir::{ScopeDef, Semantics};
use ide::{Cancellable, RootDatabase, TryToNav};
use syntax::ast::{HasGenericParams as _, HasName as _};
use syntax::{AstNode, SyntaxNode, TextSize, ast};
use vfs::FileId;

use super::world::{Target, World, span};
use crate::antt::library::{Home, Scope, Thing};
use crate::antt::names::{Meaning, Name};
use crate::antt::syntax::Outline;
use crate::clauses::{self, Clause, Role};
use crate::host::File;

/// A variable of the code that a clause can use.
#[derive(Clone, Debug)]
pub struct Outer {
    pub name: String,
    pub target: Option<Target>,
}

/// The names in the AnTT text of a file, with their ranges in the file.
#[derive(Default)]
pub struct Read {
    pub krate: String,
    pub names: Vec<Name>,
    pub outers: Vec<Outer>,
    pub scope: Scope,
    /// The import, if the text is not a term.
    pub import: Option<Outline>,
}

/// The words that a contract can use, other than its parameters.
pub const WORDS: &[(&str, &str)] = &[
    ("result", "What the function returns."),
    (
        "io",
        "The system calls: `io.old` at the call, `io.new` since then, and `io.log` all of them.",
    ),
    ("this-call", "The call that the clause is about."),
    (
        "this-clauses",
        "What the function's other clauses and its crate's marks say.",
    ),
    ("this_target", "The machine that the crate is compiled for."),
];

/// Gives the crate of a file. The folder of the crate contains the file.
pub fn crate_of(world: &World, file: &File) -> Option<String> {
    let crates = &world.workspace.crates;
    let inside = crates.iter().filter(|it| {
        it.root
            .parent()
            .is_some_and(|folder| file.path.starts_with(folder))
    });
    inside
        .max_by_key(|it| it.root.components().count())
        .map(|it| it.name.clone())
}

pub fn clause_at(file: &File, offset: u32) -> Option<Clause> {
    if file.site.is_rust || !file.source.contains('{') {
        return None;
    }
    clauses::clauses(&file.source)
        .into_iter()
        .find(|it| it.text.start <= offset && offset <= it.text.end)
}

/// Reads one clause of a file.
pub fn read(
    world: &World,
    id: FileId,
    file: &File,
    all: &[Clause],
    clause: &Clause,
) -> Cancellable<Read> {
    let krate = crate_of(world, file).unwrap_or_default();
    if clause.role == Role::Import {
        let outline = clauses::import(&file.source, clause);
        let mut names = Vec::new();
        for (at, line) in outline.uses.iter().enumerate() {
            names.extend(line.path.iter().enumerate().map(|(depth, it)| Name {
                at: it.1.clone(),
                meaning: Meaning::Use(at as u32, depth as u32),
            }));
            names.extend(line.alias.iter().map(|it| Name {
                at: it.1.clone(),
                meaning: Meaning::Alias(at as u32),
            }));
        }
        names.sort_by_key(|it| (it.at.start, it.at.end));
        names.dedup_by(|a, b| a.at == b.at);
        return Ok(Read {
            krate,
            names,
            outers: Vec::new(),
            scope: Scope::default(),
            import: Some(outline),
        });
    }
    let imports: Vec<Outline> = imports_around(file, all, clause);
    let scope = world.antt.clause_scope(&krate, &imports);
    let outers = world.with_db(|db| outers(world, db, id, file, all, clause))?;
    let locals = outers
        .iter()
        .enumerate()
        .map(|(at, it)| (it.name.as_str().into(), Meaning::Outer(at as u32)))
        .collect();
    let (parsed, _) = clauses::parse_term(&file.source, clause);
    let mut names = world.antt.walk_term(&parsed, &scope, locals);
    names.retain_mut(|name| {
        name.at = clauses::term_to_source(clause, &name.at);
        if let Meaning::Local(place) | Meaning::Level(place) = &mut name.meaning {
            *place = clauses::term_to_source(clause, place);
        }
        name.at.start >= clause.text.start
    });
    Ok(Read {
        krate,
        names,
        outers,
        scope,
        import: None,
    })
}

/// Gives the `ghost` imports that a clause can use: those of its block and of the blocks around it.
fn imports_around(file: &File, all: &[Clause], clause: &Clause) -> Vec<Outline> {
    let depths = |place: u32| {
        // Gives the open braces at a position, by their offsets.
        let mut open = Vec::new();
        for token in crate::lexer::lex(&file.source[..place as usize]) {
            match token.kind {
                crate::lexer::Kind::Punct(b'{') => open.push(token.start),
                crate::lexer::Kind::Punct(b'}') => _ = open.pop(),
                _ => {}
            }
        }
        open
    };
    let own = depths(clause.whole.start);
    let mut found: Vec<Outline> = Vec::new();
    for import in all.iter().filter(|it| it.role == Role::Import) {
        let around = depths(import.whole.start);
        if own.starts_with(&around) {
            found.push(clauses::import(&file.source, import));
        }
    }
    // The imports of the smallest block are first.
    found.reverse();
    found
}

/// Gives the variables of the code around a clause: parameters, local variables or fields.
fn outers(
    world: &World,
    db: &RootDatabase,
    id: FileId,
    file: &File,
    all: &[Clause],
    clause: &Clause,
) -> Vec<Outer> {
    let sema = Semantics::new(db);
    let root = sema.parse_guess_edition(id);
    let at = TextSize::new(file.view.nearest_in_view(clause.whole.start));
    let mut found: Vec<Outer> = Vec::new();
    let add = |found: &mut Vec<Outer>, name: String, target: Option<Target>| {
        if !found.iter().any(|it| it.name == name) {
            found.push(Outer { name, target });
        }
    };
    let place = |range: syntax::TextRange| {
        let name = file.view.exact_to_source(span(range))?;
        Some(Target {
            path: file.path.clone(),
            whole: name.clone(),
            name,
        })
    };
    let token = root
        .syntax()
        .token_at_offset(at)
        .right_biased()
        .or_else(|| root.syntax().last_token());
    let around: Vec<SyntaxNode> = token.iter().flat_map(|it| it.parent_ancestors()).collect();
    let function = around.iter().find_map(|it| ast::Fn::cast(it.clone()));
    let in_body = |it: &ast::Fn| {
        it.body()
            .is_some_and(|body| body.syntax().text_range().start() < at)
    };
    // Gives the names in scope at the clause. For a clause of the signature, it gives the names at
    // the start of the body.
    let scope_at = match &function {
        Some(it) if !in_body(it) => it.body().map(|body| {
            (
                body.syntax().clone(),
                body.syntax().text_range().start() + TextSize::new(1),
            )
        }),
        _ => around.first().map(|it| (it.clone(), at)),
    };
    if let Some((node, at)) = scope_at
        && let Some(scope) = sema.scope_at_offset(&node, at)
    {
        scope.process_all_names(&mut |name, def| {
            let target = match def {
                ScopeDef::Local(local) => local
                    .primary_source(db)
                    .name()
                    .and_then(|it| sema.original_range_opt(it.value.syntax()))
                    .and_then(|it| place(it.range)),
                ScopeDef::GenericParam(param) => param
                    .try_to_nav(&sema)
                    .and_then(|it| world.target(&it.call_site)),
                _ => return,
            };
            add(
                &mut found,
                name.as_str().trim_start_matches("r#").to_owned(),
                target,
            );
        });
    }
    if let Some(function) = &function {
        for param in function.param_list().into_iter().flat_map(|it| it.params()) {
            for name in param
                .pat()
                .into_iter()
                .flat_map(|it| it.syntax().descendants())
                .filter_map(ast::IdentPat::cast)
                .filter_map(|it| it.name())
            {
                add(
                    &mut found,
                    name.text().to_string(),
                    place(name.syntax().text_range()),
                );
            }
        }
        if let Some(own) = function.param_list().and_then(|it| it.self_param()) {
            add(
                &mut found,
                "self".into(),
                own.name().and_then(|it| place(it.syntax().text_range())),
            );
        }
        for param in function
            .generic_param_list()
            .into_iter()
            .flat_map(|it| it.generic_params())
        {
            if let Some(name) = match &param {
                ast::GenericParam::ConstParam(it) => it.name(),
                ast::GenericParam::TypeParam(it) => it.name(),
                ast::GenericParam::LifetimeParam(_) => None,
            } {
                add(
                    &mut found,
                    name.text().to_string(),
                    place(name.syntax().text_range()),
                );
            }
        }
        let result = function
            .ret_type()
            .and_then(|it| place(it.syntax().text_range()));
        add(&mut found, "result".into(), result);
    }
    // A clause of a closure can use the parameters and the result of that closure.
    if let Some(closure) = around
        .iter()
        .find_map(|it| ast::ClosureExpr::cast(it.clone()))
    {
        for name in closure
            .param_list()
            .into_iter()
            .flat_map(|it| {
                it.syntax()
                    .descendants()
                    .filter_map(ast::IdentPat::cast)
                    .collect::<Vec<_>>()
            })
            .filter_map(|it| it.name())
        {
            found.retain(|it| it.name != *name.text());
            add(
                &mut found,
                name.text().to_string(),
                place(name.syntax().text_range()),
            );
        }
    }
    if let Some(record) = around.iter().find_map(|it| ast::Struct::cast(it.clone()))
        && let Some(ast::FieldList::RecordFieldList(fields)) = record.field_list()
    {
        for name in fields.fields().filter_map(|it| it.name()) {
            add(
                &mut found,
                name.text().to_string(),
                place(name.syntax().text_range()),
            );
        }
    }
    // The view does not contain ghost parameters and ghost members.
    let block = around.iter().find(|it| {
        ast::Struct::can_cast(it.kind())
            || ast::Impl::can_cast(it.kind())
            || ast::Trait::can_cast(it.kind())
    });
    for owner in [function.as_ref().map(|it| it.syntax()), block]
        .into_iter()
        .flatten()
    {
        let Some(range) = file.view.range_to_source(span(owner.text_range())) else {
            continue;
        };
        for ghost in all
            .iter()
            .filter(|it| range.start <= it.whole.start && it.whole.end <= range.end)
        {
            if let Some(name) = ghost.name.clone().filter(|_| {
                &file.source[ghost.keyword.start as usize..ghost.keyword.end as usize] == "ghost"
            }) {
                let target = Target {
                    path: file.path.clone(),
                    whole: ghost.whole.clone(),
                    name: name.clone(),
                };
                add(
                    &mut found,
                    file.source[name.start as usize..name.end as usize].to_owned(),
                    Some(target),
                );
            }
        }
    }
    for (word, _) in WORDS {
        add(&mut found, (*word).to_owned(), None);
    }
    found
}

impl Read {
    pub fn name_at(&self, offset: u32) -> Option<&Name> {
        name_at(&self.names, offset)
    }

    pub fn thing(&self, world: &World, name: &Name) -> Option<Thing> {
        let home = Home::Crate(self.krate.as_str().into());
        match &name.meaning {
            Meaning::Scope(path) => world.antt.in_scope(&self.scope, &home, path),
            Meaning::Use(line, depth) => {
                let line = &self.import.as_ref()?.uses[*line as usize];
                let path: Vec<Box<str>> = line.path[..=*depth as usize]
                    .iter()
                    .map(|it| it.0.clone())
                    .collect();
                world.antt.path(&home, &path)
            }
            Meaning::Alias(line) => {
                let line = &self.import.as_ref()?.uses[*line as usize];
                let path: Vec<Box<str>> = line.path.iter().map(|it| it.0.clone()).collect();
                world.antt.path(&home, &path)
            }
            _ => None,
        }
    }
}

/// Gives the name at a position, or the name immediately before it.
pub fn name_at(names: &[Name], offset: u32) -> Option<&Name> {
    let end = names.partition_point(|it| it.at.start <= offset);
    names[..end]
        .iter()
        .rev()
        .take(4)
        .find(|it| offset < it.at.end)
        .or_else(|| {
            names[..end]
                .iter()
                .rev()
                .take(4)
                .find(|it| offset == it.at.end)
        })
}

pub fn text_of(file: &File, range: &Range<u32>) -> String {
    file.source
        .get(range.start as usize..range.end as usize)
        .unwrap_or_default()
        .to_owned()
}
