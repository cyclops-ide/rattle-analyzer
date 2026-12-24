//! This module finds definitions, implementations, references and proofs, in the code and in AnTT.

use std::path::Path;

use ide::{
    Cancellable, FilePosition, FindAllRefsConfig, GotoDefinitionConfig, GotoImplementationConfig,
    HighlightRelatedConfig, RaFixtureConfig, ReferenceCategory, TextSize,
};
use vfs::FileId;

use super::clause::{self, name_at};
use super::world::{Target, Text, World, span};
use crate::antt::library::{FileAt, Home, Thing};
use crate::antt::names::{Meaning, Name};
use crate::antt::syntax::Place;
use crate::clauses::clauses;
use crate::host::File;

/// The name at a position, in one of the two languages.
pub enum Found {
    /// A name of the code, with its position in the view.
    Code(FilePosition),
    /// A name in AnTT text.
    Thing(Thing, Place),
    /// A variable or a parameter.
    Local(Target, Place),
    /// A field of a record that the server does not know.
    Field(Vec<Target>, Place),
    Nothing,
}

pub fn position(file: &File, id: FileId, offset: u32) -> Option<FilePosition> {
    let offset = file.view.to_view(offset)?;
    Some(FilePosition {
        file_id: id,
        offset: TextSize::new(offset),
    })
}

pub fn find(world: &World, path: &Path, offset: u32) -> Cancellable<Found> {
    match world.text(path) {
        Some(Text::Code(id, file)) => {
            if let Some(clause) = clause::clause_at(file, offset) {
                let read = clause::read(world, id, file, &clauses(&file.source), &clause)?;
                let Some(name) = read.name_at(offset) else {
                    return Ok(Found::Nothing);
                };
                let at = name.at.clone();
                return Ok(match &name.meaning {
                    Meaning::Outer(outer) => read.outers[*outer as usize]
                        .target
                        .clone()
                        .map_or(Found::Nothing, |it| Found::Local(it, at)),
                    Meaning::Local(place) | Meaning::Level(place) => {
                        Found::Local(own(path, place), at)
                    }
                    Meaning::Field(field) => {
                        Found::Field(fields(world, Some(&read.krate), field, None)?, at)
                    }
                    _ => read
                        .thing(world, name)
                        .map_or(Found::Nothing, |it| Found::Thing(it, at)),
                });
            }
            Ok(position(file, id, offset).map_or(Found::Nothing, Found::Code))
        }
        Some(Text::Antt(at)) => {
            let walked = world.antt.walked(at);
            let Some(name) = name_at(&walked.names, offset) else {
                return Ok(Found::Nothing);
            };
            let place = name.at.clone();
            Ok(match &name.meaning {
                Meaning::Local(to) | Meaning::Level(to) => Found::Local(own(path, to), place),
                Meaning::Field(field) => Found::Field(fields(world, None, field, Some(at))?, place),
                _ => world
                    .antt
                    .thing(at, name)
                    .map_or(Found::Nothing, |it| Found::Thing(it, place)),
            })
        }
        None => Ok(Found::Nothing),
    }
}

fn own(path: &Path, place: &Place) -> Target {
    Target {
        path: path.to_owned(),
        whole: place.clone(),
        name: place.clone(),
    }
}

/// Finds the fields with a name in the records that the file can use. If there are none, it finds
/// the fields of all records.
fn fields(
    world: &World,
    krate: Option<&str>,
    name: &str,
    from: Option<FileAt>,
) -> Cancellable<Vec<Target>> {
    if name.starts_with(|it: char| it.is_ascii_digit()) {
        return Ok(Vec::new());
    }
    if let Some(krate) = krate.filter(|it| !it.is_empty()) {
        let table = world.links.table(world, krate)?;
        if !table.fields(name).is_empty() {
            return Ok(table.fields(name).to_vec());
        }
    }
    let all = world.antt.fields(name);
    let imports = from.map(|it| world.antt.imports(it)).unwrap_or_default();
    let is_near = |thing: &&Thing| matches!(thing, Thing::Item(file, _) if imports.contains(file));
    let near: Vec<&Thing> = all.iter().filter(is_near).collect();
    let chosen = if near.is_empty() {
        all.iter().collect()
    } else {
        near
    };
    let mut found = Vec::new();
    for thing in chosen {
        found.extend(target_of(world, thing)?);
    }
    Ok(found)
}

/// Gives the range of the definition of an AnTT name.
pub fn target_of(world: &World, thing: &Thing) -> Cancellable<Option<Target>> {
    Ok(match thing {
        Thing::Item(file, item) => Some(world.antt_target(*file, Some(*item))),
        Thing::Module(file) => Some(world.antt_target(*file, None)),
        Thing::Code {
            krate,
            name: Some(name),
            ..
        } => world.links.table(world, krate)?.find(name).cloned(),
        // A generated module refers to the crate.
        Thing::Code {
            krate, name: None, ..
        } => crate_root(world, krate),
        Thing::Folder(path) => path.get(1).and_then(|it| crate_root(world, it)),
        Thing::Tactic(_) => None,
    })
}

fn crate_root(world: &World, krate: &str) -> Option<Target> {
    let info = world.workspace.crates.iter().find(|it| it.name == krate)?;
    Some(Target {
        path: info.root.clone(),
        whole: 0..0,
        name: 0..0,
    })
}

pub fn definition(
    world: &World,
    path: &Path,
    offset: u32,
) -> Cancellable<(Option<Place>, Vec<Target>)> {
    Ok(match find(world, path, offset)? {
        Found::Code(position) => {
            let config = GotoDefinitionConfig {
                ra_fixture: RaFixtureConfig::default(),
            };
            let Some(found) = world.analysis.goto_definition(position, &config)? else {
                return Ok((None, Vec::new()));
            };
            let origin = world
                .files
                .get(position.file_id)
                .view
                .exact_to_source(span(found.range));
            (origin, world.targets(&found.info))
        }
        Found::Thing(thing, at) => (Some(at), target_of(world, &thing)?.into_iter().collect()),
        Found::Local(target, at) => (Some(at), vec![target]),
        Found::Field(targets, at) => (Some(at), targets),
        Found::Nothing => (None, Vec::new()),
    })
}

/// Finds the implementations of an item of a trait, and the proofs of a function.
pub fn implementation(world: &World, path: &Path, offset: u32) -> Cancellable<Vec<Target>> {
    let found = find(world, path, offset)?;
    let mut targets = Vec::new();
    if let Found::Code(position) = &found {
        let config = GotoImplementationConfig {
            filter_adjacent_derive_implementations: true,
        };
        if let Some(found) = world.analysis.goto_implementation(&config, *position)? {
            targets = world.targets(&found.info);
        }
    }
    for target in declared(world, &found)? {
        for proof in proofs(world, &target)? {
            if !targets.contains(&proof) {
                targets.push(proof);
            }
        }
    }
    Ok(targets)
}

pub fn type_definition(world: &World, path: &Path, offset: u32) -> Cancellable<Vec<Target>> {
    let Found::Code(position) = find(world, path, offset)? else {
        return Ok(Vec::new());
    };
    Ok(world
        .analysis
        .goto_type_definition(position)?
        .map(|it| world.targets(&it.info))
        .unwrap_or_default())
}

/// Gives the item of the trait for an item of an impl. For a different item, it gives the
/// definition.
pub fn declaration(world: &World, path: &Path, offset: u32) -> Cancellable<Vec<Target>> {
    if let Found::Code(position) = find(world, path, offset)? {
        let config = GotoDefinitionConfig {
            ra_fixture: RaFixtureConfig::default(),
        };
        let targets = world
            .analysis
            .goto_declaration(position, &config)?
            .map(|it| world.targets(&it.info))
            .unwrap_or_default();
        if !targets.is_empty() {
            return Ok(targets);
        }
    }
    Ok(definition(world, path, offset)?.1)
}

/// Finds each range in this file that refers to the same item. The result also tells if the range
/// writes to the item.
pub fn highlights(world: &World, path: &Path, offset: u32) -> Cancellable<Vec<(Place, bool)>> {
    let found = find(world, path, offset)?;
    let mut places: Vec<(Place, bool)> = Vec::new();
    let own_targets = declared(world, &found)?;
    match world.text(path) {
        Some(Text::Code(id, file)) => {
            // In the code, the range starts at the name, or at the parameter that a clause uses.
            let start = match &found {
                Found::Code(position) => Some(*position),
                _ => own_targets
                    .iter()
                    .find(|it| it.path == path && it.name.start < it.name.end)
                    .and_then(|it| position(file, id, it.name.start)),
            };
            if let Some(start) = start.filter(|it| {
                !matches!(found, Found::Local(..))
                    || clause::clause_at(file, file.view.to_source(it.offset.into()).unwrap_or(0))
                        .is_none()
            }) {
                let config = HighlightRelatedConfig {
                    references: true,
                    exit_points: true,
                    break_points: true,
                    closure_captures: true,
                    yield_points: true,
                    branch_exit_points: true,
                };
                for it in world
                    .analysis
                    .highlight_related(config, start)?
                    .unwrap_or_default()
                {
                    places.extend(
                        file.view
                            .exact_to_source(span(it.range))
                            .map(|at| (at, it.category.contains(ReferenceCategory::WRITE))),
                    );
                }
            }
            for target in &own_targets {
                places.extend(
                    clause_uses(world, id, file, target)?
                        .into_iter()
                        .map(|it| (it.target.name, false)),
                );
            }
            if let Found::Thing(thing, at) = &found {
                places.push((at.clone(), false));
                let all = clauses(&file.source);
                for clause in &all {
                    let read = clause::read(world, id, file, &all, clause)?;
                    places.extend(
                        read.names
                            .iter()
                            .filter(|it| read.thing(world, it).as_ref() == Some(thing))
                            .map(|it| (it.at.clone(), false)),
                    );
                }
            }
        }
        Some(Text::Antt(at)) => {
            let walked = world.antt.walked(at);
            for name in &walked.names {
                let is_same = match (&found, &name.meaning) {
                    (Found::Local(target, _), Meaning::Local(it) | Meaning::Level(it)) => {
                        *it == target.name
                    }
                    (Found::Field(_, place), Meaning::Field(_)) => {
                        walked.text[name.at.start as usize..name.at.end as usize]
                            == walked.text[place.start as usize..place.end as usize]
                    }
                    (Found::Thing(thing, _), _) => {
                        world.antt.thing(at, name).as_ref() == Some(thing)
                    }
                    _ => false,
                };
                if is_same {
                    places.push((name.at.clone(), false));
                }
            }
        }
        None => {}
    }
    places.sort_by_key(|it| (it.0.start, it.0.end, !it.1));
    places.dedup_by(|a, b| a.0 == b.0);
    Ok(places)
}

/// Gives the declarations of the name at a position.
fn declared(world: &World, found: &Found) -> Cancellable<Vec<Target>> {
    Ok(match found {
        Found::Code(position) => {
            let config = GotoDefinitionConfig {
                ra_fixture: RaFixtureConfig::default(),
            };
            world
                .analysis
                .goto_definition(*position, &config)?
                .map(|it| world.targets(&it.info))
                .unwrap_or_default()
        }
        Found::Thing(thing, _) => target_of(world, thing)?.into_iter().collect(),
        Found::Local(target, _) => vec![target.clone()],
        Found::Field(targets, _) if targets.len() == 1 => targets.clone(),
        _ => Vec::new(),
    })
}

/// The range of a name, with `true` if it is the declaration.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Reference {
    pub target: Target,
    pub is_declaration: bool,
}

pub fn references(world: &World, path: &Path, offset: u32) -> Cancellable<Vec<Reference>> {
    let found = find(world, path, offset)?;
    let mut references = match &found {
        Found::Code(position) => code_references(world, *position)?,
        Found::Thing(thing @ (Thing::Item(..) | Thing::Module(_)), _) => {
            antt_references(world, thing)?
        }
        Found::Thing(thing, _) => match target_of(world, thing)? {
            Some(target) => references_of_code(world, &target)?,
            None => Vec::new(),
        },
        // This can be a field of the code or a field of a record. A request can use only one of
        // them.
        Found::Field(targets, _) => match targets.as_slice() {
            [target] => match world.text(&target.path) {
                Some(Text::Code(..)) => references_of_code(world, target)?,
                Some(Text::Antt(at)) => {
                    let items = &world.antt.file(at).outline.items;
                    match items.iter().position(|it| it.at == target.name) {
                        Some(item) => antt_references(world, &Thing::Item(at, item as u32))?,
                        None => Vec::new(),
                    }
                }
                None => Vec::new(),
            },
            _ => Vec::new(),
        },
        Found::Local(target, _) => match world.text(&target.path) {
            Some(Text::Code(id, file)) => {
                // The variable can be a variable of the code or of the AnTT text.
                let mut all = match position(file, id, target.name.start) {
                    Some(position) if clause::clause_at(file, target.name.start).is_none() => {
                        code_references(world, position)?
                    }
                    _ => clause_uses(world, id, file, target)?,
                };
                all.dedup();
                all
            }
            Some(Text::Antt(at)) => {
                let walked = world.antt.walked(at);
                let is_same = |name: &&Name| matches!(&name.meaning, Meaning::Local(it) | Meaning::Level(it) if *it == target.name);
                walked
                    .names
                    .iter()
                    .filter(is_same)
                    .map(|it| Reference {
                        is_declaration: it.at == target.name,
                        target: own(&target.path, &it.at),
                    })
                    .collect()
            }
            None => Vec::new(),
        },
        Found::Nothing => Vec::new(),
    };
    references.sort_by(|a, b| {
        (&a.target.path, a.target.name.start, !a.is_declaration).cmp(&(
            &b.target.path,
            b.target.name.start,
            !b.is_declaration,
        ))
    });
    references.dedup_by(|a, b| a.target.path == b.target.path && a.target.name == b.target.name);
    Ok(references)
}

fn references_of_code(world: &World, target: &Target) -> Cancellable<Vec<Reference>> {
    let Some(Text::Code(id, file)) = world.text(&target.path) else {
        return Ok(Vec::new());
    };
    match position(file, id, target.name.start) {
        Some(position) if target.name.start < target.name.end => code_references(world, position),
        _ => Ok(Vec::new()),
    }
}

/// Finds the references to an item of the code: in the code, in the clauses around it, in specs and
/// in proofs.
fn code_references(world: &World, position: FilePosition) -> Cancellable<Vec<Reference>> {
    let config = FindAllRefsConfig {
        search_scope: None,
        ra_fixture: RaFixtureConfig::default(),
        exclude_imports: false,
        exclude_tests: false,
    };
    let mut found = Vec::new();
    let mut declarations: Vec<Target> = Vec::new();
    for result in world
        .analysis
        .find_all_refs(position, &config)?
        .into_iter()
        .flatten()
    {
        if let Some(target) = result.declaration.and_then(|it| world.target(&it.nav)) {
            declarations.push(target.clone());
            found.push(Reference {
                target,
                is_declaration: true,
            });
        }
        for (id, ranges) in result.references {
            let file = world.files.get(id);
            for (range, _) in ranges {
                if let Some(place) = file.view.exact_to_source(span(range)) {
                    found.push(Reference {
                        target: own(&file.path, &place),
                        is_declaration: false,
                    });
                }
            }
        }
    }
    for target in &declarations {
        if let Some(Text::Code(id, file)) = world.text(&target.path) {
            found.extend(clause_uses(world, id, file, target)?);
            found.extend(
                uses_in_antt(world, target, false)?
                    .into_iter()
                    .map(|(at, place)| Reference {
                        target: own(&world.antt.file(at).path, &place),
                        is_declaration: false,
                    }),
            );
        }
    }
    Ok(found)
}

/// Finds the names in the clauses of a file that refer to a parameter, a field or an item of the
/// code.
fn clause_uses(
    world: &World,
    id: FileId,
    file: &File,
    target: &Target,
) -> Cancellable<Vec<Reference>> {
    let mut found = Vec::new();
    let word = clause::text_of(file, &target.name);
    let all = clauses(&file.source);
    for clause in all
        .iter()
        .filter(|it| file.source[it.text.start as usize..it.text.end as usize].contains(&word))
    {
        let read = clause::read(world, id, file, &all, clause)?;
        for name in &read.names {
            let is_same = match &name.meaning {
                Meaning::Outer(outer) => read.outers[*outer as usize]
                    .target
                    .as_ref()
                    .is_some_and(|it| it.name == target.name),
                Meaning::Local(place) | Meaning::Level(place) => *place == target.name,
                Meaning::Scope(_) | Meaning::Use(..) => match read.thing(world, name) {
                    Some(thing @ Thing::Code { .. }) => {
                        target_of(world, &thing)?.as_ref() == Some(target)
                    }
                    _ => false,
                },
                _ => false,
            };
            if is_same {
                found.push(Reference {
                    is_declaration: name.at == target.name,
                    target: own(&file.path, &name.at),
                });
            }
        }
    }
    Ok(found)
}

/// Tells if a generated module holds the proof obligations of a function or their proofs. The other
/// modules contain the types of the code. Thus a lemma that uses a type of such a module is not a
/// proof of the code.
fn asks(module: &str) -> bool {
    matches!(module, "needs" | "goals" | "given" | "assembly")
}

/// Finds the names in AnTT files that refer to an item of the code. If `is_proof` is `true`, it
/// finds only proof obligations in the files of the same crate.
fn uses_in_antt(
    world: &World,
    target: &Target,
    is_proof: bool,
) -> Cancellable<Vec<(FileAt, Place)>> {
    let Some(Text::Code(_, file)) = world.text(&target.path) else {
        return Ok(Vec::new());
    };
    let word = clause::text_of(file, &target.name);
    let Some(krate) = clause::crate_of(world, file).filter(|_| !word.is_empty()) else {
        return Ok(Vec::new());
    };
    let table = world.links.table(world, &krate)?;
    // A variable or a field has no name in a generated module.
    if !table.has(target) {
        return Ok(Vec::new());
    }
    let module = format!("Rattle.{krate}.");
    let mut found = Vec::new();
    for at in world
        .antt
        .files_with(&word, is_proof.then_some(krate.as_str()))
    {
        let walked = world.antt.walked(at);
        if !walked.text.contains(&module) {
            continue;
        }
        for name in &walked.names {
            let written = &walked.text[name.at.start as usize..name.at.end as usize];
            if !written.contains(&word)
                || matches!(
                    name.meaning,
                    Meaning::Local(_) | Meaning::Field(_) | Meaning::Level(_)
                )
            {
                continue;
            }
            if let Some(Thing::Code {
                krate: of,
                module,
                name: Some(code),
            }) = world.antt.thing(at, name)
                && *of == *krate
                && (!is_proof || asks(&module))
                && table.find(&code) == Some(target)
            {
                found.push((at, name.at.clone()));
            }
        }
    }
    Ok(found)
}

fn antt_references(world: &World, thing: &Thing) -> Cancellable<Vec<Reference>> {
    let declaration = target_of(world, thing)?;
    let mut found: Vec<Reference> = world
        .antt
        .references(thing)
        .into_iter()
        .map(|(at, place)| {
            let path = &world.antt.file(at).path;
            let is_declaration = declaration
                .as_ref()
                .is_some_and(|it| it.path == *path && it.name == place);
            Reference {
                target: own(path, &place),
                is_declaration,
            }
        })
        .collect();
    // These are the clauses that refer to the item.
    let word: String = match thing {
        Thing::Item(file, item) => world.antt.file(*file).outline.items[*item as usize]
            .name
            .split('◌')
            .max_by_key(|it| it.len())
            .unwrap_or_default()
            .to_owned(),
        Thing::Module(at) => world
            .antt
            .module_name(*at)
            .rsplit('.')
            .next()
            .unwrap_or_default()
            .to_owned(),
        _ => return Ok(found),
    };
    let finder = memchr::memmem::Finder::new(word.as_bytes());
    for (number, file) in world.files.all.iter().enumerate() {
        if file.is_gone || file.site.is_rust || finder.find(file.source.as_bytes()).is_none() {
            continue;
        }
        let all = clauses(&file.source);
        for clause in &all {
            if finder
                .find(&file.source.as_bytes()[clause.text.start as usize..clause.text.end as usize])
                .is_none()
            {
                continue;
            }
            let read = clause::read(world, FileId::from_raw(number as u32), file, &all, clause)?;
            for name in &read.names {
                if read.thing(world, name).as_ref() == Some(thing) {
                    found.push(Reference {
                        target: own(&file.path, &name.at),
                        is_declaration: false,
                    });
                }
            }
        }
    }
    Ok(found)
}

/// Finds the proofs and the invariants of a function. The signature of such a declaration contains
/// a proof obligation of the function.
pub fn proofs(world: &World, target: &Target) -> Cancellable<Vec<Target>> {
    let mut found = Vec::new();
    for (at, place) in uses_in_antt(world, target, true)? {
        let file = world.antt.file(at);
        if world.antt.part(file) != Some("proofs") {
            continue;
        }
        let item = file
            .outline
            .items
            .iter()
            .position(|it| it.signature.start <= place.start && place.end <= it.signature.end);
        if let Some(item) = item {
            let proof = world.antt_target(at, Some(item as u32));
            if !found.contains(&proof) {
                found.push(proof);
            }
        }
    }
    Ok(found)
}

/// Gives the links between code and proofs in a file. In code, each function has a link to its
/// proofs. In a file of proofs, each proof has a link to its function. The links are the same as
/// the links of [`proofs`], but one search finds all of them.
pub fn proof_links(world: &World, path: &Path) -> Cancellable<Vec<(Place, Vec<Target>)>> {
    let mut found: Vec<(Place, Vec<Target>)> = Vec::new();
    match world.text(path) {
        Some(Text::Antt(at)) => {
            for (item, target) in proved(world, at)? {
                add_link(&mut found, world.antt_target(at, Some(item)).name, target);
            }
        }
        Some(Text::Code(_, file)) => {
            let Some(krate) = clause::crate_of(world, file) else {
                return Ok(found);
            };
            for at in world
                .antt
                .files_with(&format!("Rattle.{krate}."), Some(&krate))
            {
                for (item, target) in proved(world, at)? {
                    if target.path == path {
                        add_link(&mut found, target.name, world.antt_target(at, Some(item)));
                    }
                }
            }
        }
        None => {}
    }
    found.sort_by_key(|it| it.0.start);
    Ok(found)
}

fn add_link(links: &mut Vec<(Place, Vec<Target>)>, name: Place, target: Target) {
    match links.iter_mut().find(|it| it.0 == name) {
        Some((_, targets)) if targets.contains(&target) => {}
        Some((_, targets)) => targets.push(target),
        None => links.push((name, vec![target])),
    }
}

/// Gives each item of a file of proofs with the code that has its proof obligation. The code is in
/// the same crate.
fn proved(world: &World, at: FileAt) -> Cancellable<Vec<(u32, Target)>> {
    let file = world.antt.file(at);
    let mut found = Vec::new();
    let Home::Crate(own) = &file.home else {
        return Ok(found);
    };
    if world.antt.part(file) != Some("proofs") {
        return Ok(found);
    }
    let table = world.links.table(world, own)?;
    for name in &world.antt.walked(at).names {
        if matches!(
            name.meaning,
            Meaning::Local(_) | Meaning::Field(_) | Meaning::Level(_)
        ) {
            continue;
        }
        let Some(item) =
            file.outline.items.iter().position(|it| {
                it.signature.start <= name.at.start && name.at.end <= it.signature.end
            })
        else {
            continue;
        };
        if let Some(Thing::Code {
            krate,
            module,
            name: Some(code),
        }) = world.antt.thing(at, name)
            && *krate == **own
            && asks(&module)
            && let Some(target) = table.find(&code).filter(|it| table.has(it))
        {
            found.push((item as u32, target.clone()));
        }
    }
    Ok(found)
}
