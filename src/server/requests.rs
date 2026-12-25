//! This module gives the features of the server, and sends each request to the module that
//! calculates its response.

use std::path::{Path, PathBuf};
use std::time::Duration;

use ide::Cancellable;
use lsp_server::{ErrorCode, Request};
use lsp_types::{Position, TextDocumentIdentifier};
use serde_json::{Value, json};

use super::official::Official;
use super::world::{Target, Text, World};
use super::{Client, calls, complete, edits, hints, hover, navigate, symbols, tokens};
use crate::antt::library::Home;
use crate::position::Encoding;

/// The maximum time that a hover waits for the checker.
const PATIENCE: Duration = Duration::from_millis(700);

pub type Refusal = (ErrorCode, String);

pub fn capabilities(encoding: Encoding) -> Value {
    let encoding = if encoding == Encoding::Utf8 {
        "utf-8"
    } else {
        "utf-16"
    };
    json!({
        "capabilities": {
            "positionEncoding": encoding,
            "textDocumentSync": {"openClose": true, "change": 2, "save": true},
            "hoverProvider": true,
            "definitionProvider": true,
            "declarationProvider": true,
            "typeDefinitionProvider": true,
            "implementationProvider": true,
            "referencesProvider": true,
            "documentHighlightProvider": true,
            "documentSymbolProvider": true,
            "workspaceSymbolProvider": true,
            "callHierarchyProvider": true,
            "foldingRangeProvider": true,
            "selectionRangeProvider": true,
            "inlayHintProvider": true,
            "renameProvider": {"prepareProvider": true},
            "completionProvider": {"triggerCharacters": [".", ":", "\\"]},
            "signatureHelpProvider": {"triggerCharacters": ["(", ",", "<"]},
            "semanticTokensProvider": {"legend": tokens::legend(), "full": true, "range": true},
            "workspace": {"workspaceFolders": {"supported": true, "changeNotifications": true}},
            "experimental": {"libraryFolder": true},
        },
        "serverInfo": {"name": "rattle-analyzer", "version": env!("CARGO_PKG_VERSION")},
    })
}

/// The file and the position of a request.
struct About {
    path: PathBuf,
    offset: u32,
}

fn about(world: &World, params: &Value) -> Option<About> {
    let document: TextDocumentIdentifier =
        serde_json::from_value(params["textDocument"].clone()).ok()?;
    let position: Position = serde_json::from_value(params["position"].clone()).unwrap_or_default();
    let path = world.names.path(&document.uri)?;
    let offset = world.lines(&path, |text, lines| {
        lines.offset(text, position, world.encoding)
    })?;
    Some(About { path, offset })
}

/// Gives the locations of the definition. If the editor supports it, a location has the range of
/// the full declaration.
fn links(
    world: &World,
    client: Client,
    origin: Option<&lsp_types::Range>,
    targets: &[Target],
) -> Value {
    if !client.takes_links {
        return locations(world, targets);
    }
    let link = |it: &Target| {
        let whole = world.location(&it.path, &it.whole)?;
        let name = world.location(&it.path, &it.name)?;
        let mut link = json!({"targetUri": whole.uri, "targetRange": whole.range, "targetSelectionRange": name.range});
        if let Some(origin) = origin {
            link["originSelectionRange"] = json!(origin);
        }
        Some(link)
    };
    targets.iter().filter_map(link).collect()
}

/// Gives the folder of the standard library, or `null` if the server did not find a copy of Rattle.
fn library_folder(world: &World) -> Value {
    let folder = world.workspace.rattle.as_ref().map(|it| it.join("library"));
    // The editor can give a folder that does not hold Rattle.
    folder
        .filter(|it| it.join("core/src/lib.rt").is_file())
        .and_then(|it| world.names.uri(&it))
        .map_or(Value::Null, |uri| json!({"uri": uri}))
}

fn locations(world: &World, targets: &[Target]) -> Value {
    json!(
        targets
            .iter()
            .filter_map(|it| world.location(&it.path, &it.name))
            .collect::<Vec<_>>()
    )
}

fn range(
    world: &World,
    path: &Path,
    place: &crate::antt::syntax::Place,
) -> Option<lsp_types::Range> {
    world.lines(path, |text, lines| lines.range(text, place, world.encoding))
}

/// Calculates the response of a request.
///
/// # Errors
///
/// The outer error tells that the workspace changed before the server had the response.
pub fn answer(
    world: World,
    request: &Request,
    client: Client,
    official: &Official,
) -> Cancellable<Result<Value, Refusal>> {
    let params = &request.params;
    let world = &world;
    // These requests are about a workspace, or about data from a previous response.
    match request.method.as_str() {
        "workspace/symbol" => {
            return Ok(Ok(json!(symbols::workspace(
                world,
                params["query"].as_str().unwrap_or_default()
            )?)));
        }
        "rattle-analyzer/libraryFolder" => return Ok(Ok(library_folder(world))),
        "callHierarchy/incomingCalls" | "callHierarchy/outgoingCalls" => {
            let item = json!({"textDocument": {"uri": params["item"]["uri"]}, "position": params["item"]["selectionRange"]["start"]});
            let Some(About { path, offset }) = about(world, &item) else {
                return Ok(Ok(Value::Null));
            };
            return Ok(Ok(match request.method.as_str() {
                "callHierarchy/incomingCalls" => json!(calls::incoming(world, &path, offset)?),
                _ => json!(calls::outgoing(world, &path, offset)?),
            }));
        }
        _ => {}
    }
    // A file that is not in the workspace has an empty response. This is not an error of the
    // editor.
    let Some(About { path, offset }) = about(world, params) else {
        return Ok(Ok(Value::Null));
    };
    let Some(text) = world.text(&path) else {
        return Ok(Ok(Value::Null));
    };
    let value = match request.method.as_str() {
        "textDocument/hover" => {
            let shown = hover::hover(world, &path, offset)?;
            let checked = exact(world, &text, &path, params, official);
            return Ok(Ok(merged(shown, checked, |it| range(world, &path, it))));
        }
        "textDocument/definition" => {
            let (origin, targets) = navigate::definition(world, &path, offset)?;
            links(
                world,
                client,
                origin.and_then(|it| range(world, &path, &it)).as_ref(),
                &targets,
            )
        }
        "textDocument/declaration" => links(
            world,
            client,
            None,
            &navigate::declaration(world, &path, offset)?,
        ),
        "textDocument/typeDefinition" => links(
            world,
            client,
            None,
            &navigate::type_definition(world, &path, offset)?,
        ),
        "textDocument/implementation" => links(
            world,
            client,
            None,
            &navigate::implementation(world, &path, offset)?,
        ),
        "textDocument/references" => {
            let with_declaration = params["context"]["includeDeclaration"]
                .as_bool()
                .unwrap_or(true);
            let found = navigate::references(world, &path, offset)?;
            let targets: Vec<Target> = found
                .into_iter()
                .filter(|it| with_declaration || !it.is_declaration)
                .map(|it| it.target)
                .collect();
            locations(world, &targets)
        }
        "textDocument/documentHighlight" => {
            let found = navigate::highlights(world, &path, offset)?;
            let shown = found.iter().filter_map(|it| {
                Some(
                    json!({"range": range(world, &path, &it.0)?, "kind": if it.1 { 3 } else { 2 }}),
                )
            });
            shown.collect()
        }
        "textDocument/documentSymbol" => json!(symbols::document(world, &text)?),
        "textDocument/foldingRange" => json!(symbols::folds(world, &text)?),
        "textDocument/selectionRange" => {
            let positions: Vec<Position> =
                serde_json::from_value(params["positions"].clone()).unwrap_or_default();
            let mut found = Vec::new();
            for position in positions {
                let offset = world
                    .lines(&path, |text, lines| {
                        lines.offset(text, position, world.encoding)
                    })
                    .unwrap_or(0);
                found.push(symbols::selection(world, &text, offset)?);
            }
            json!(found)
        }
        "textDocument/semanticTokens/full" => colors(world, &path, &text, None)?,
        "textDocument/semanticTokens/range" => colors(world, &path, &text, Some(&params["range"]))?,
        "textDocument/inlayHint" => json!(hints::hints(
            world,
            &text,
            &within(world, &path, &params["range"])
        )?),
        "textDocument/completion" => {
            let trigger = params["context"]["triggerCharacter"]
                .as_str()
                .and_then(|it| it.chars().next());
            json!({"isIncomplete": false, "items": complete::complete(world, &path, offset, client.has_snippets, trigger)?})
        }
        "textDocument/signatureHelp" => json!(complete::signature(world, &path, offset)?),
        "textDocument/prepareCallHierarchy" => json!(calls::prepare(world, &path, offset)?),
        "textDocument/prepareRename" => match edits::prepare(world, &path, offset)? {
            Ok(place) => json!(range(world, &path, &place)),
            Err(error) => return Ok(Err((ErrorCode::InvalidParams, error))),
        },
        "textDocument/rename" => match edits::rename(
            world,
            &path,
            offset,
            params["newName"].as_str().unwrap_or_default(),
        )? {
            Ok(edit) => json!(edit),
            Err(error) => return Ok(Err((ErrorCode::InvalidParams, error))),
        },
        // LSP does not have this request. An editor uses it to show marks adjacent to the names of
        // a file.
        "rattle-analyzer/proofLinks" => {
            let found = navigate::proof_links(world, &path)?;
            found.iter().filter_map(|(name, targets)| Some(json!({"range": range(world, &path, name)?, "targets": locations(world, targets)}))).collect()
        }
        method => {
            return Ok(Err((
                ErrorCode::MethodNotFound,
                format!("rattle-analyzer doesn't answer {method}"),
            )));
        }
    };
    Ok(Ok(value))
}

fn within(world: &World, path: &Path, range: &Value) -> crate::antt::syntax::Place {
    let range: lsp_types::Range = serde_json::from_value(range.clone()).unwrap_or_default();
    world
        .lines(path, |text, lines| {
            lines.offset(text, range.start, world.encoding)
                ..lines.offset(text, range.end, world.encoding)
        })
        .unwrap_or(0..0)
}

fn colors(world: &World, path: &Path, text: &Text, range: Option<&Value>) -> Cancellable<Value> {
    let within = range.map(|it| within(world, path, it));
    let found = tokens::colored(world, text, within.as_ref())?;
    let data = world
        .lines(path, |text, lines| {
            tokens::encoded(&found, text, lines, world.encoding)
        })
        .unwrap_or_default();
    Ok(json!(lsp_types::SemanticTokens {
        result_id: None,
        data
    }))
}

/// Gives the hover of the checker, for a file that it checks.
fn exact(
    world: &World,
    text: &Text,
    path: &Path,
    params: &Value,
    official: &Official,
) -> Option<Value> {
    let Text::Antt(at) = text else { return None };
    if !matches!(world.antt.file(*at).home, Home::Project(_)) {
        return None;
    }
    let mut position: Position = serde_json::from_value(params["position"].clone()).ok()?;
    if world.encoding == Encoding::Utf8 {
        position = world.lines(path, |text, lines| {
            lines.position(
                text,
                lines.offset(text, position, Encoding::Utf8),
                Encoding::Utf16,
            )
        })?;
    }
    official.ask("textDocument/hover", path, position, PATIENCE)
}

/// The types of the checker come first. This server adds the module. It also adds the comment of
/// the declaration if the checker gives none.
fn merged(
    shown: Option<hover::Shown>,
    checked: Option<Value>,
    range: impl Fn(&crate::antt::syntax::Place) -> Option<lsp_types::Range>,
) -> Value {
    let exact = checked
        .as_ref()
        .and_then(|it| it["contents"]["value"].as_str())
        .filter(|it| !it.trim().is_empty());
    let own_range = shown.as_ref().and_then(|it| it.at.as_ref()).and_then(range);
    let (value, range) = match (exact, shown) {
        (Some(exact), Some(shown)) => {
            let docs = shown
                .text
                .split_once("\n\n---\n\n")
                .map(|it| it.1)
                .filter(|it| !exact.contains(it.trim()));
            let module = shown
                .text
                .starts_with("```antt\n")
                .then(|| shown.text.split("\n```\n\n```").next())
                .flatten()
                .filter(|it| *it != shown.text);
            let mut text = module.map_or(String::new(), |it| format!("{it}\n```\n\n"));
            text.push_str(exact);
            if let Some(docs) = docs {
                text.push_str("\n\n---\n\n");
                text.push_str(docs);
            }
            (text, json!(own_range))
        }
        (Some(exact), None) => (
            exact.to_owned(),
            checked
                .as_ref()
                .map_or(Value::Null, |it| it["range"].clone()),
        ),
        (None, Some(shown)) => (shown.text, json!(own_range)),
        (None, None) => return Value::Null,
    };
    let mut hover = json!({"contents": {"kind": "markdown", "value": value}});
    if !range.is_null() {
        hover["range"] = range;
    }
    hover
}
