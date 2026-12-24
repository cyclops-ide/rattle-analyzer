//! This module gives the symbols of a file and of a workspace, and the folding ranges of a file.

use ide::{
    Cancellable, FileRange, FileStructureConfig, FoldKind, Query, StructureNodeKind, SymbolKind,
};
use lsp_types::{
    DocumentSymbol, FoldingRange, FoldingRangeKind, SelectionRange, SymbolInformation,
    SymbolKind as Symbol, SymbolTag,
};
use vfs::FileId;

use super::world::{Text, World, shown_name, span, text_range};
use crate::antt::library::FileAt;
use crate::antt::syntax::{self, Kind, Place};
use crate::clauses::{Role, clauses};
use crate::host::File;
use crate::lexer::{self, Kind as Lexeme};

pub fn symbol_kind(kind: SymbolKind) -> Symbol {
    match kind {
        SymbolKind::Function
        | SymbolKind::Macro
        | SymbolKind::ProcMacro
        | SymbolKind::BuiltinAttr
        | SymbolKind::Attribute
        | SymbolKind::Derive
        | SymbolKind::DeriveHelper => Symbol::FUNCTION,
        SymbolKind::Method => Symbol::METHOD,
        SymbolKind::CrateRoot => Symbol::PACKAGE,
        SymbolKind::Module | SymbolKind::ToolModule => Symbol::MODULE,
        SymbolKind::Struct | SymbolKind::Union => Symbol::STRUCT,
        SymbolKind::Enum => Symbol::ENUM,
        SymbolKind::Variant => Symbol::ENUM_MEMBER,
        SymbolKind::Trait => Symbol::INTERFACE,
        SymbolKind::TypeAlias | SymbolKind::TypeParam | SymbolKind::SelfType => {
            Symbol::TYPE_PARAMETER
        }
        SymbolKind::Field => Symbol::FIELD,
        SymbolKind::Static | SymbolKind::Const | SymbolKind::ConstParam => Symbol::CONSTANT,
        SymbolKind::Impl => Symbol::OBJECT,
        SymbolKind::Local
        | SymbolKind::SelfParam
        | SymbolKind::LifetimeParam
        | SymbolKind::ValueParam
        | SymbolKind::Label
        | SymbolKind::InlineAsmRegOrRegClass => Symbol::VARIABLE,
    }
}

pub fn antt_kind(kind: Kind) -> Symbol {
    match kind {
        Kind::Definition | Kind::Abbreviation | Kind::Axiom => Symbol::FUNCTION,
        Kind::Data => Symbol::ENUM,
        Kind::Constructor => Symbol::ENUM_MEMBER,
        Kind::Record => Symbol::STRUCT,
        Kind::Field => Symbol::FIELD,
        Kind::Ruleset | Kind::Bundle => Symbol::CONSTANT,
        Kind::Block => Symbol::MODULE,
    }
}

/// A symbol with byte offsets.
struct Node {
    name: String,
    detail: Option<String>,
    kind: Symbol,
    whole: Place,
    at: Place,
    parent: Option<usize>,
    is_deprecated: bool,
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Gives the end of the head of a declaration. The body, the `where` or the first clause starts
/// there.
pub fn head_end(source: &str, start: u32, end: u32) -> u32 {
    let mut depth = 0i32;
    let mut last = b' ';
    for token in lexer::lex(&source[start as usize..end as usize]) {
        let word = &source[start as usize..end as usize][token.range()];
        match token.kind {
            Lexeme::Punct(b'(' | b'[' | b'<') => depth += 1,
            Lexeme::Punct(b'>') if last == b'-' || last == b'=' => {}
            Lexeme::Punct(b')' | b']' | b'>') => depth -= 1,
            Lexeme::Punct(b'{' | b';') if depth <= 0 => return start + token.start,
            Lexeme::Ident
                if depth <= 0
                    && (word == "where" || matches!(word, "requires" | "ensures" | "ghost")) =>
            {
                return start + token.start;
            }
            Lexeme::Ident if depth <= 0 && lexer::CONTEXTUAL_CLAUSES.contains(&word) => {
                return start + token.start;
            }
            _ => {}
        }
        last = if let Lexeme::Punct(byte) = token.kind {
            byte
        } else {
            b' '
        };
    }
    end
}

/// Gives the name of an impl without its type parameters, for example
/// `impl Iterator for Rows<R> as Lines`.
fn impl_name(source: &str, whole: &Place) -> Option<String> {
    let text = &source[whole.start as usize..whole.end as usize];
    let tokens = lexer::lex(text);
    let first = tokens.iter().position(|it| &text[it.range()] == "impl")?;
    let mut start = tokens[first].end;
    if tokens
        .get(first + 1)
        .is_some_and(|it| it.kind == Lexeme::Punct(b'<'))
    {
        let (mut depth, mut last) = (0, b' ');
        for token in &tokens[first + 1..] {
            match token.kind {
                Lexeme::Punct(b'<') => depth += 1,
                Lexeme::Punct(b'>') if last != b'-' => depth -= 1,
                _ => {}
            }
            last = if let Lexeme::Punct(byte) = token.kind {
                byte
            } else {
                b' '
            };
            if depth == 0 {
                start = token.end;
                break;
            }
        }
    }
    let end = head_end(source, whole.start + start, whole.end);
    Some(format!(
        "impl {}",
        one_line(&source[(whole.start + start) as usize..end as usize])
    ))
}

fn code_nodes(world: &World, id: FileId, file: &File) -> Cancellable<Vec<Node>> {
    let structure = world.analysis.file_structure(
        &FileStructureConfig {
            exclude_locals: true,
        },
        id,
    )?;
    let mut nodes: Vec<Node> = Vec::with_capacity(structure.len());
    // If only the view has a node, its children go to its parent.
    let mut numbers: Vec<Option<usize>> = Vec::with_capacity(structure.len());
    for it in structure {
        let parent = it.parent.and_then(|parent| numbers[parent]);
        let whole = file.view.range_to_source(span(it.node_range));
        let at = file
            .view
            .exact_to_source(span(it.navigation_range))
            .or_else(|| file.view.range_to_source(span(it.navigation_range)));
        let (Some(whole), Some(at)) = (whole, at) else {
            numbers.push(parent);
            continue;
        };
        let at = if whole.start <= at.start && at.end <= whole.end {
            at
        } else {
            whole.start..whole.start
        };
        let kind = match it.kind {
            StructureNodeKind::SymbolKind(kind) => symbol_kind(kind),
            StructureNodeKind::ExternBlock | StructureNodeKind::Region => Symbol::NAMESPACE,
        };
        let mut name = shown_name(&it.label).to_owned();
        let mut detail = it.detail;
        match it.kind {
            StructureNodeKind::SymbolKind(SymbolKind::Impl) => {
                name = impl_name(&file.source, &whole).unwrap_or(name)
            }
            StructureNodeKind::SymbolKind(SymbolKind::Function | SymbolKind::Method)
                if detail.is_some() =>
            {
                let end = head_end(&file.source, at.end, whole.end);
                detail = Some(format!(
                    "fn{}",
                    one_line(&file.source[at.end as usize..end as usize])
                ));
            }
            _ => {}
        }
        // Two items of the view can refer to one item of the source.
        if let Some(same) = nodes
            .iter()
            .position(|it| it.at == at && it.kind == kind && it.name == name && at.start < at.end)
        {
            numbers.push(Some(same));
            continue;
        }
        numbers.push(Some(nodes.len()));
        nodes.push(Node {
            name,
            detail,
            kind,
            whole,
            at,
            parent,
            is_deprecated: it.deprecated,
        });
    }
    if !file.site.is_rust {
        ghosts(file, &mut nodes);
    }
    Ok(nodes)
}

/// Adds the ghost members of structs, traits and impls.
fn ghosts(file: &File, nodes: &mut Vec<Node>) {
    let known = nodes.len();
    for clause in clauses(&file.source)
        .into_iter()
        .filter(|it| it.role == Role::Term)
    {
        let Some(at) = clause.name.clone().filter(|_| {
            &file.source[clause.keyword.start as usize..clause.keyword.end as usize] == "ghost"
        }) else {
            continue;
        };
        let around = |it: &&(usize, &Node)| {
            it.1.whole.start < clause.whole.start && clause.whole.end <= it.1.whole.end
        };
        let owner = nodes[..known]
            .iter()
            .enumerate()
            .filter(|it| around(&it))
            .min_by_key(|it| it.1.whole.end - it.1.whole.start);
        let Some((owner, node)) = owner else { continue };
        if !matches!(
            node.kind,
            Symbol::STRUCT
                | Symbol::ENUM
                | Symbol::ENUM_MEMBER
                | Symbol::INTERFACE
                | Symbol::OBJECT
        ) {
            continue;
        }
        let name = file.source[at.start as usize..at.end as usize].to_owned();
        if let Some(same) = nodes[known..].iter_mut().find(|it| it.at == at) {
            same.whole.end = same.whole.end.max(clause.whole.end);
            continue;
        }
        let detail = one_line(&file.source[clause.text.start as usize..clause.text.end as usize]);
        nodes.push(Node {
            name,
            detail: Some(detail),
            kind: Symbol::PROPERTY,
            whole: clause.whole,
            at,
            parent: Some(owner),
            is_deprecated: false,
        });
    }
}

fn antt_nodes(world: &World, at: FileAt, text: &str) -> Vec<Node> {
    let outline = &world.antt.file(at).outline;
    let mut nodes: Vec<Node> = Vec::new();
    for item in &outline.items {
        let signature = text
            .get(item.signature.start as usize..item.signature.end as usize)
            .map(one_line);
        nodes.push(Node {
            name: item.name.to_string(),
            detail: signature,
            kind: antt_kind(item.kind),
            whole: item.whole.start.min(item.at.start)..item.whole.end.max(item.at.end),
            at: item.at.clone(),
            parent: item.parent.map(|it| it as usize),
            is_deprecated: false,
        });
    }
    let modules = outline.children.iter().map(|it| Node {
        name: it.name.to_string(),
        detail: Some("mod".into()),
        kind: Symbol::MODULE,
        whole: it.at.clone(),
        at: it.at.clone(),
        parent: None,
        is_deprecated: false,
    });
    nodes.extend(modules);
    nodes
}

pub fn document(world: &World, text: &Text) -> Cancellable<Vec<DocumentSymbol>> {
    match text {
        Text::Code(id, file) => {
            let nodes = code_nodes(world, *id, file)?;
            Ok(tree(nodes, |it| {
                file.lines.range(&file.source, it, world.encoding)
            }))
        }
        Text::Antt(at) => {
            let source = world.antt.walked(*at).text.clone();
            let lines = crate::position::Lines::new(&source);
            Ok(tree(antt_nodes(world, *at, &source), |it| {
                lines.range(&source, it, world.encoding)
            }))
        }
    }
}

/// The maximum nesting depth of a response. The code that writes a response, and the editor that
/// reads it, use one stack frame for each level.
const NESTING: usize = 50;

fn tree(nodes: Vec<Node>, range: impl Fn(&Place) -> lsp_types::Range) -> Vec<DocumentSymbol> {
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    let mut roots = Vec::new();
    // The parent and the depth of each node. A node below the limit goes to a parent above the
    // limit.
    let mut above: Vec<(Option<usize>, usize)> = Vec::with_capacity(nodes.len());
    for (at, node) in nodes.iter().enumerate() {
        let parent = match node.parent.filter(|it| *it < at) {
            Some(parent) if above[parent].1 + 1 < NESTING => Some(parent),
            Some(parent) => above[parent].0,
            None => None,
        };
        above.push((parent, parent.map_or(0, |it| above[it].1 + 1)));
        match parent {
            Some(parent) => children[parent].push(at),
            None => roots.push(at),
        }
    }
    fn build(
        at: usize,
        nodes: &[Node],
        children: &[Vec<usize>],
        range: &dyn Fn(&Place) -> lsp_types::Range,
    ) -> DocumentSymbol {
        let node = &nodes[at];
        let mut inside: Vec<DocumentSymbol> = children[at]
            .iter()
            .map(|it| build(*it, nodes, children, range))
            .collect();
        inside.sort_by_key(|it| (it.range.start, it.selection_range.start));
        #[allow(deprecated)]
        DocumentSymbol {
            name: if node.name.is_empty() {
                "_".into()
            } else {
                node.name.clone()
            },
            detail: node.detail.clone(),
            kind: node.kind,
            tags: node.is_deprecated.then(|| vec![SymbolTag::DEPRECATED]),
            deprecated: None,
            range: range(&node.whole),
            selection_range: range(&node.at),
            children: (!inside.is_empty()).then_some(inside),
        }
    }
    let mut found: Vec<DocumentSymbol> = roots
        .iter()
        .map(|it| build(*it, &nodes, &children, &range))
        .collect();
    found.sort_by_key(|it| (it.range.start, it.selection_range.start));
    found
}

const LIMIT: usize = 256;

/// Tells how near a name is to a query. A smaller number is better. An uppercase letter of the
/// query must be in the name.
fn fit(name: &str, query: &str) -> Option<u32> {
    let has_case = query.chars().any(char::is_uppercase);
    let folded: String;
    let name = if has_case {
        name
    } else {
        folded = name.to_lowercase();
        &folded
    };
    if name == query {
        return Some(0);
    }
    if name.starts_with(query) {
        return Some(1);
    }
    if name.contains(query) {
        return Some(2);
    }
    let mut left = name.chars();
    query
        .chars()
        .all(|it| left.any(|char| char == it))
        .then_some(3)
}

pub fn workspace(world: &World, query: &str) -> Cancellable<Vec<SymbolInformation>> {
    let mut found: Vec<((u32, usize), SymbolInformation)> = Vec::new();
    let mut put = |rank: (u32, usize),
                   name: String,
                   kind: Symbol,
                   container: Option<String>,
                   location: Option<lsp_types::Location>| {
        if let Some(location) = location {
            #[allow(deprecated)]
            found.push((
                rank,
                SymbolInformation {
                    name,
                    kind,
                    tags: None,
                    deprecated: None,
                    location,
                    container_name: container,
                },
            ));
        }
    };
    // `flow::Table` refers to a name in a module. AnTT writes it with a dot.
    let last = query.rsplit([':', '.']).next().unwrap_or(query);
    let mut ask = Query::new(query.replace('.', "::"));
    ask.exclude_imports();
    for target in world.analysis.symbol_search(ask, LIMIT)? {
        let name = target.name.as_str();
        if name.starts_with("__")
            || name == "rust_shims"
            || target
                .container_name
                .as_ref()
                .is_some_and(|it| it.as_str() == "rust_shims")
        {
            continue;
        }
        let Some(place) = world.target(&target) else {
            continue;
        };
        let name = shown_name(name);
        let kind = target.kind.map_or(Symbol::VARIABLE, symbol_kind);
        let container = target
            .container_name
            .as_ref()
            .map(|it| it.as_str().to_owned());
        put(
            (fit(name, last).unwrap_or(4), name.len()),
            name.to_owned(),
            kind,
            container,
            world.location(&place.path, &place.name),
        );
    }
    let path: Vec<&str> = query
        .split([':', '.'])
        .filter(|it| !it.is_empty())
        .collect();
    let mut hits: Vec<(u32, usize, FileAt, u32)> = Vec::new();
    if let Some((last, before)) = path.split_last() {
        for (at, file) in world.antt.files.iter().enumerate() {
            for (number, item) in file.outline.items.iter().enumerate() {
                if let Some(rank) = fit(&item.name, last) {
                    hits.push((rank, item.name.len(), at as FileAt, number as u32));
                }
            }
        }
        hits.sort_unstable();
        let hits = hits.into_iter().filter(|it| {
            before.is_empty() || world.antt.module_name(it.2).contains(&before.join("."))
        });
        for (rank, length, at, number) in hits.take(LIMIT) {
            let file = world.antt.file(at);
            let item = &file.outline.items[number as usize];
            put(
                (rank, length),
                item.name.to_string(),
                antt_kind(item.kind),
                Some(world.antt.module_name(at)),
                world.location(&file.path, &item.at),
            );
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name.cmp(&b.1.name)));
    Ok(found.into_iter().map(|it| it.1).collect())
}

pub fn folds(world: &World, text: &Text) -> Cancellable<Vec<FoldingRange>> {
    let mut found: Vec<(Place, Option<FoldingRangeKind>)> = Vec::new();
    let fold = |found: Vec<(Place, Option<FoldingRangeKind>)>,
                source: &str,
                lines: &crate::position::Lines| {
        let mut ranges: Vec<FoldingRange> = Vec::new();
        for (place, kind) in found {
            let range = lines.range(source, &place, world.encoding);
            if range.start.line < range.end.line {
                ranges.push(FoldingRange {
                    start_line: range.start.line,
                    start_character: Some(range.start.character),
                    end_line: range.end.line,
                    end_character: Some(range.end.character),
                    kind,
                    collapsed_text: None,
                });
            }
        }
        ranges.sort_by_key(|it| {
            (
                it.start_line,
                it.start_character,
                std::cmp::Reverse(it.end_line),
            )
        });
        ranges.dedup_by(|a, b| {
            (a.start_line, a.end_line) == (b.start_line, b.end_line)
                && a.start_character == b.start_character
        });
        ranges
    };
    match text {
        Text::Code(id, file) => {
            for it in world.analysis.folding_ranges(*id, false)? {
                let kind = match it.kind {
                    FoldKind::Comment => Some(FoldingRangeKind::Comment),
                    FoldKind::Imports => Some(FoldingRangeKind::Imports),
                    FoldKind::Region => Some(FoldingRangeKind::Region),
                    _ => None,
                };
                found.extend(
                    file.view
                        .range_to_source(span(it.range))
                        .map(|it| (it, kind)),
                );
            }
            if !file.site.is_rust {
                found.extend(
                    clauses(&file.source)
                        .into_iter()
                        .map(|it| (it.text.start - 1..it.text.end + 1, None)),
                );
            }
            Ok(fold(found, &file.source, &file.lines))
        }
        Text::Antt(at) => {
            let source = world.antt.walked(*at).text.clone();
            let lines = crate::position::Lines::new(&source);
            let line_end = |offset: u32| {
                source[offset as usize..]
                    .find('\n')
                    .map_or(source.len() as u32, |it| offset + it as u32)
            };
            for item in &world.antt.file(*at).outline.items {
                // An editor continues to show the first line.
                found.push((line_end(item.whole.start)..item.whole.end, None));
            }
            let mut comment: Option<Place> = None;
            let mut start = 0u32;
            for line in source.split_inclusive('\n') {
                let end = start + line.trim_end().len() as u32;
                if line.trim_start().starts_with("--") {
                    comment = Some(comment.map_or(start, |it| it.start)..end);
                } else if let Some(place) = comment.take() {
                    found.push((
                        line_end(place.start).min(place.end)..place.end,
                        Some(FoldingRangeKind::Comment),
                    ));
                }
                start += line.len() as u32;
            }
            let uses = &world.antt.file(*at).outline.uses;
            if let (Some(first), Some(last)) = (uses.first(), uses.last()) {
                found.push((
                    line_end(first.whole().start)..last.whole().end,
                    Some(FoldingRangeKind::Imports),
                ));
            }
            found.retain(|it| it.0.start < it.0.end);
            Ok(fold(found, &source, &lines))
        }
    }
}

/// Gives the ranges around an offset, from the smallest to the largest: a word, its brackets and
/// its declaration.
fn antt_selections(text: &str, offset: u32) -> Vec<Place> {
    let parsed = syntax::parse(text);
    let mut found = Vec::new();
    let mut open: Vec<u32> = Vec::new();
    for at in 0..parsed.tokens.len() as u32 {
        let token = antt_elab::token::TokIx(at);
        let (kind, place) = (
            parsed.tokens.kind(token),
            syntax::place(parsed.tokens.span(token)),
        );
        if place.start < place.end && place.start <= offset && offset <= place.end {
            found.push(place.clone());
        }
        if kind.opens_bracket() {
            open.push(place.start);
        } else if kind.closes_bracket()
            && let Some(start) = open.pop()
            && start <= offset
            && offset <= place.end
        {
            if start < offset && offset < place.end {
                found.push(start + 1..place.start);
            }
            found.push(start..place.end);
        }
    }
    found
}

pub fn selection(world: &World, text: &Text, offset: u32) -> Cancellable<SelectionRange> {
    let mut places: Vec<Place>;
    let (source, lines);
    match text {
        Text::Code(id, file) => {
            source = file.source.clone();
            lines = file.lines.clone();
            places = Vec::new();
            let mut at = file.view.nearest_in_view(offset);
            let clause = super::clause::clause_at(file, offset);
            if let Some(clause) = &clause {
                let inside = &source[clause.text.start as usize..clause.text.end as usize];
                let shift = clause.text.start;
                places.extend(
                    antt_selections(inside, offset - shift)
                        .into_iter()
                        .map(|it| it.start + shift..it.end + shift),
                );
                places.push(clause.text.clone());
                places.push(clause.whole.clone());
                at = file.view.nearest_in_view(clause.whole.start);
            }
            let mut range = at..at;
            loop {
                let next = span(world.analysis.extend_selection(FileRange {
                    file_id: *id,
                    range: text_range(&range),
                })?);
                if next == range {
                    break;
                }
                places.extend(file.view.range_to_source(next.clone()));
                range = next;
            }
        }
        Text::Antt(at) => {
            source = world.antt.walked(*at).text.clone();
            lines = crate::position::Lines::new(&source);
            places = antt_selections(&source, offset);
            let items = &world.antt.file(*at).outline.items;
            places.extend(
                items
                    .iter()
                    .filter(|it| it.whole.start <= offset && offset <= it.whole.end)
                    .map(|it| it.whole.clone()),
            );
        }
    }
    places.push(0..source.len() as u32);
    places.retain(|it| it.start <= offset && offset <= it.end);
    places.sort_by_key(|it| it.end - it.start);
    let mut nested: Vec<Place> = Vec::new();
    for place in places {
        if nested
            .last()
            .is_none_or(|it| place.start <= it.start && it.end <= place.end && place != *it)
        {
            nested.push(place);
        }
    }
    let mut found: Option<SelectionRange> = None;
    let whole = nested.len().saturating_sub(1);
    let near = nested.iter().take(whole.min(NESTING));
    for place in near.chain(nested.last()).rev() {
        found = Some(SelectionRange {
            range: lines.range(&source, place, world.encoding),
            parent: found.map(Box::new),
        });
    }
    Ok(found.expect("the whole text is there"))
}
