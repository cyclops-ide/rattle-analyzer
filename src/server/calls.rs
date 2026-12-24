//! This module finds the callers of a function and the functions that it calls.

use std::path::Path;

use ide::{CallHierarchyConfig, CallItem, Cancellable, RaFixtureConfig};
use lsp_types::{CallHierarchyIncomingCall, CallHierarchyItem, CallHierarchyOutgoingCall};

use super::navigate::{Found, find};
use super::symbols::symbol_kind;
use super::world::{World, shown_name, span};

const CONFIG: CallHierarchyConfig<'_> = CallHierarchyConfig {
    exclude_tests: false,
    ra_fixture: RaFixtureConfig::default(),
};

fn item(world: &World, target: &ide::NavigationTarget) -> Option<CallHierarchyItem> {
    let place = world.target(target)?;
    let whole = world.location(&place.path, &place.whole)?;
    Some(CallHierarchyItem {
        name: shown_name(target.name.as_str()).to_owned(),
        kind: target
            .kind
            .map_or(lsp_types::SymbolKind::FUNCTION, symbol_kind),
        tags: None,
        detail: target
            .container_name
            .as_ref()
            .map(|it| it.as_str().to_owned()),
        uri: whole.uri,
        range: whole.range,
        selection_range: world.location(&place.path, &place.name)?.range,
        data: None,
    })
}

pub fn prepare(world: &World, path: &Path, offset: u32) -> Cancellable<Vec<CallHierarchyItem>> {
    let Found::Code(position) = find(world, path, offset)? else {
        return Ok(Vec::new());
    };
    let found = world.analysis.call_hierarchy(position, &CONFIG)?;
    Ok(found
        .iter()
        .flat_map(|it| &it.info)
        .filter_map(|it| item(world, it))
        .collect())
}

fn ranges(world: &World, call: &CallItem) -> Vec<lsp_types::Range> {
    let range = |it: &ide::FileRange| {
        let file = world.files.get(it.file_id);
        let place = file.view.exact_to_source(span(it.range))?;
        Some(file.lines.range(&file.source, &place, world.encoding))
    };
    call.ranges.iter().filter_map(range).collect()
}

pub fn incoming(
    world: &World,
    path: &Path,
    offset: u32,
) -> Cancellable<Vec<CallHierarchyIncomingCall>> {
    let Found::Code(position) = find(world, path, offset)? else {
        return Ok(Vec::new());
    };
    let calls = world
        .analysis
        .incoming_calls(&CONFIG, position)?
        .unwrap_or_default();
    let shown = |it: &CallItem| {
        Some(CallHierarchyIncomingCall {
            from: item(world, &it.target)?,
            from_ranges: ranges(world, it),
        })
    };
    Ok(calls
        .iter()
        .filter_map(shown)
        .filter(|it| !it.from_ranges.is_empty())
        .collect())
}

pub fn outgoing(
    world: &World,
    path: &Path,
    offset: u32,
) -> Cancellable<Vec<CallHierarchyOutgoingCall>> {
    let Found::Code(position) = find(world, path, offset)? else {
        return Ok(Vec::new());
    };
    let calls = world
        .analysis
        .outgoing_calls(&CONFIG, position)?
        .unwrap_or_default();
    let shown = |it: &CallItem| {
        Some(CallHierarchyOutgoingCall {
            to: item(world, &it.target)?,
            from_ranges: ranges(world, it),
        })
    };
    Ok(calls
        .iter()
        .filter_map(shown)
        .filter(|it| !it.from_ranges.is_empty())
        .collect())
}
