//! This module renames an item in the code, in clauses, in specs and in proofs.

use std::collections::HashMap;
use std::path::Path;

use ide::{Cancellable, FileSystemEdit, RenameConfig};
use lsp_types::{
    DocumentChangeOperation, DocumentChanges, OneOf, OptionalVersionedTextDocumentIdentifier,
    RenameFile, ResourceOp, TextDocumentEdit, TextEdit, Uri, WorkspaceEdit,
};

use super::navigate::{Found, find, references};
use super::world::{Text, World, span};
use crate::antt::library::Thing;
use crate::antt::syntax::Place;

type Refused<T> = Cancellable<Result<T, String>>;

/// Gives the range of the name to change.
pub fn prepare(world: &World, path: &Path, offset: u32) -> Refused<Place> {
    Ok(match find(world, path, offset)? {
        Found::Code(position) => match world.analysis.prepare_rename(position)? {
            Ok(range) => world
                .files
                .get(position.file_id)
                .view
                .exact_to_source(span(range.range))
                .ok_or_else(|| "This name can't change.".to_owned()),
            Err(error) => Err(error.to_string()),
        },
        Found::Thing(Thing::Item(..), at) | Found::Local(_, at) => Ok(at),
        Found::Field(targets, at) if targets.len() == 1 => Ok(at),
        Found::Field(..) => Err("Several records have a field of this name.".into()),
        Found::Thing(Thing::Code { .. }, _) => {
            Err("Rename the code's own declaration instead.".into())
        }
        Found::Thing(..) => Err("This name can't change.".into()),
        Found::Nothing => Err("There is no name here.".into()),
    })
}

pub fn rename(world: &World, path: &Path, offset: u32, new_name: &str) -> Refused<WorkspaceEdit> {
    let place = match prepare(world, path, offset)? {
        Ok(place) => place,
        Err(error) => return Ok(Err(error)),
    };
    let old = world
        .lines(path, |text, _| {
            text[place.start as usize..place.end as usize].to_owned()
        })
        .unwrap_or_default();
    let mut edits: HashMap<std::path::PathBuf, Vec<(Place, String)>> = HashMap::new();
    let mut moves = Vec::new();
    let found = find(world, path, offset)?;
    if let Found::Code(position) = found {
        let config = RenameConfig {
            prefer_no_std: false,
            prefer_prelude: true,
            prefer_absolute: false,
            show_conflicts: false,
        };
        let change = match world.analysis.rename(position, new_name, &config)? {
            Ok(change) => change,
            Err(error) => return Ok(Err(error.to_string())),
        };
        for (id, (edit, _)) in &change.source_file_edits {
            let file = world.files.get(*id);
            for it in edit {
                let Some(at) = file.view.exact_to_source(span(it.delete)) else {
                    return Ok(Err(format!(
                        "{} names it in a place that can't change.",
                        file.path.display()
                    )));
                };
                edits
                    .entry(file.path.clone())
                    .or_default()
                    .push((at, it.insert.clone()));
            }
        }
        for it in &change.file_system_edits {
            if let FileSystemEdit::MoveFile { src, dst } = it {
                let from = &world.files.get(*src).path;
                let to =
                    world.files.get(dst.anchor).path.parent().map(|it| {
                        crate::bazel::normalize(&it.join(dst.path.replace(".rs", ".rt")))
                    });
                moves.extend(to.map(|to| (from.clone(), to)));
            }
        }
    }
    // Clauses, specs and proofs can have the name as a part of a longer name, for example
    // `small-below-requires`.
    for it in references(world, path, offset)? {
        let written = world
            .lines(&it.target.path, |text, _| {
                text[it.target.name.start as usize..it.target.name.end as usize].to_owned()
            })
            .unwrap_or_default();
        let own = edits.entry(it.target.path.clone()).or_default();
        if own
            .iter()
            .any(|(at, _)| at.start < it.target.name.end && it.target.name.start < at.end)
        {
            continue;
        }
        let renamed = written
            .split('-')
            .map(|part| if part == old { new_name } else { part })
            .collect::<Vec<_>>()
            .join("-");
        // An alias of the item, for example `self`, does not change.
        if renamed != written {
            own.push((it.target.name, renamed));
        }
    }
    let mut operations = Vec::new();
    for (path, mut places) in edits.into_iter().filter(|it| !it.1.is_empty()) {
        places.sort_by_key(|it| (it.0.start, it.0.end));
        places.dedup();
        let Some(uri) = world.names.uri(&path) else {
            continue;
        };
        let text_edits = world.lines(&path, |text, lines| {
            places
                .iter()
                .map(|(at, new_text)| {
                    OneOf::Left(TextEdit {
                        range: lines.range(text, at, world.encoding),
                        new_text: new_text.clone(),
                    })
                })
                .collect()
        });
        operations.push(DocumentChangeOperation::Edit(TextDocumentEdit {
            text_document: OptionalVersionedTextDocumentIdentifier { uri, version: None },
            edits: text_edits.unwrap_or_default(),
        }));
    }
    for (from, to) in moves {
        let (Some(old_uri), Some(new_uri)): (Option<Uri>, Option<Uri>) =
            (world.names.uri(&from), world.names.uri(&to))
        else {
            continue;
        };
        operations.push(DocumentChangeOperation::Op(ResourceOp::Rename(
            RenameFile {
                old_uri,
                new_uri,
                options: None,
                annotation_id: None,
            },
        )));
    }
    if let Some(Text::Antt(_)) = world.text(path)
        && (new_name.is_empty()
            || new_name.contains(['.', '(', ')', '{', '}', ';', ','])
            || new_name.contains(char::is_whitespace))
    {
        return Ok(Err(format!("`{new_name}` is no name.")));
    }
    Ok(Ok(WorkspaceEdit {
        document_changes: Some(DocumentChanges::Operations(operations)),
        ..WorkspaceEdit::default()
    }))
}
