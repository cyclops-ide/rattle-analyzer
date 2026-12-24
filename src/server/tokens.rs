//! This module gives the semantic tokens of a file. rust-analyzer gives those of the code. This
//! server gives those of clauses, specs and proofs.

use antt_elab::token::{TokIx, TokKind, Trivium};
use ide::{Cancellable, FileRange, HighlightConfig, HlMod, HlTag, RaFixtureConfig, SymbolKind};
use lsp_types::{SemanticToken, SemanticTokenModifier, SemanticTokenType, SemanticTokensLegend};
use vfs::FileId;

use super::clause;
use super::world::{Text, World, span, text_range};
use crate::antt::library::{FileAt, Library, Thing};
use crate::antt::names::{Meaning, Name};
use crate::antt::syntax::{self, Item, Kind, Parsed, Place};
use crate::clauses::{self, Role, clauses};
use crate::host::File;
use crate::lexer;
use crate::position::{Encoding, Lines};

/// The token types have the names of rust-analyzer, because the themes of editors know those names.
const TYPES: &[&str] = &[
    "attribute",
    "attributeBracket",
    "boolean",
    "builtinAttribute",
    "builtinType",
    "char",
    "comment",
    "const",
    "constParameter",
    "derive",
    "deriveHelper",
    "enum",
    "enumMember",
    "escapeSequence",
    "formatSpecifier",
    "function",
    "interface",
    "invalidEscapeSequence",
    "keyword",
    "label",
    "lifetime",
    "macro",
    "macroBang",
    "method",
    "namespace",
    "number",
    "operator",
    "parameter",
    "procMacro",
    "property",
    "punctuation",
    "selfKeyword",
    "selfTypeKeyword",
    "static",
    "string",
    "struct",
    "toolModule",
    "typeAlias",
    "typeParameter",
    "union",
    "unresolvedReference",
    "variable",
];

/// The token modifiers of rust-analyzer, in the sequence of [`HlMod`].
const MODIFIERS: &[(HlMod, &str)] = &[
    (HlMod::Associated, "associated"),
    (HlMod::Async, "async"),
    (HlMod::Attribute, "attribute"),
    (HlMod::Callable, "callable"),
    (HlMod::Const, "constant"),
    (HlMod::Consuming, "consuming"),
    (HlMod::ControlFlow, "controlFlow"),
    (HlMod::CrateRoot, "crateRoot"),
    (HlMod::DefaultLibrary, "defaultLibrary"),
    (HlMod::Definition, "declaration"),
    (HlMod::Deprecated, "deprecated"),
    (HlMod::Documentation, "documentation"),
    (HlMod::Injected, "injected"),
    (HlMod::IntraDocLink, "intraDocLink"),
    (HlMod::Library, "library"),
    (HlMod::Macro, "macro"),
    (HlMod::Mutable, "mutable"),
    (HlMod::ProcMacro, "procMacro"),
    (HlMod::Public, "public"),
    (HlMod::Reference, "reference"),
    (HlMod::Static, "static"),
    (HlMod::Trait, "trait"),
    (HlMod::Unsafe, "unsafe"),
];

pub fn legend() -> SemanticTokensLegend {
    SemanticTokensLegend {
        token_types: TYPES.iter().map(|it| SemanticTokenType::new(it)).collect(),
        token_modifiers: MODIFIERS
            .iter()
            .map(|it| SemanticTokenModifier::new(it.1))
            .collect(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Colored {
    pub at: Place,
    pub kind: &'static str,
    pub modifiers: u32,
}

fn modifier(name: HlMod) -> u32 {
    MODIFIERS
        .iter()
        .position(|it| it.0 == name)
        .map_or(0, |at| 1 << at)
}

/// Gives the name of rust-analyzer for a tag. Punctuation and most operators have no token, thus
/// they keep the color of the grammar.
fn kind_of(tag: HlTag) -> Option<&'static str> {
    Some(match tag {
        HlTag::Symbol(kind) => match kind {
            SymbolKind::Attribute => "attribute",
            SymbolKind::BuiltinAttr => "builtinAttribute",
            SymbolKind::Const => "const",
            SymbolKind::ConstParam => "constParameter",
            SymbolKind::CrateRoot | SymbolKind::Module => "namespace",
            SymbolKind::Derive => "derive",
            SymbolKind::DeriveHelper => "deriveHelper",
            SymbolKind::Enum => "enum",
            SymbolKind::Field => "property",
            SymbolKind::Function => "function",
            SymbolKind::Method => "method",
            SymbolKind::Impl | SymbolKind::TypeAlias => "typeAlias",
            SymbolKind::InlineAsmRegOrRegClass => "keyword",
            SymbolKind::Label => "label",
            SymbolKind::LifetimeParam => "lifetime",
            SymbolKind::Local => "variable",
            SymbolKind::Macro => "macro",
            SymbolKind::ProcMacro => "procMacro",
            SymbolKind::SelfParam => "selfKeyword",
            SymbolKind::SelfType => "selfTypeKeyword",
            SymbolKind::Static => "static",
            SymbolKind::Struct => "struct",
            SymbolKind::ToolModule => "toolModule",
            SymbolKind::Trait => "interface",
            SymbolKind::TypeParam => "typeParameter",
            SymbolKind::Union => "union",
            SymbolKind::ValueParam => "parameter",
            SymbolKind::Variant => "enumMember",
        },
        HlTag::AttributeBracket => "attributeBracket",
        HlTag::BoolLiteral => "boolean",
        HlTag::BuiltinType => "builtinType",
        HlTag::ByteLiteral | HlTag::NumericLiteral => "number",
        HlTag::CharLiteral => "char",
        HlTag::Comment => "comment",
        HlTag::EscapeSequence => "escapeSequence",
        HlTag::FormatSpecifier => "formatSpecifier",
        HlTag::InvalidEscapeSequence => "invalidEscapeSequence",
        HlTag::Keyword => "keyword",
        HlTag::StringLiteral => "string",
        HlTag::UnresolvedReference => "unresolvedReference",
        HlTag::None | HlTag::Operator(_) | HlTag::Punctuation(_) => return None,
    })
}

const CONFIG: HighlightConfig<'_> = HighlightConfig {
    strings: true,
    comments: true,
    punctuation: false,
    specialize_punctuation: false,
    operator: false,
    specialize_operator: false,
    inject_doc_comment: true,
    macro_bang: true,
    syntactic_name_ref_highlighting: false,
    ra_fixture: RaFixtureConfig::default(),
};

/// Gives the tokens of a file in sequence. They do not overlap.
pub fn colored(world: &World, text: &Text, within: Option<&Place>) -> Cancellable<Vec<Colored>> {
    let mut found = match text {
        Text::Code(id, file) => code(world, *id, file, within)?,
        Text::Antt(at) => antt(world, *at),
    };
    if let Some(within) = within {
        found.retain(|it| it.at.start < within.end && within.start < it.at.end);
    }
    found.retain(|it| it.at.start < it.at.end);
    found.sort_by_key(|it| (it.at.start, it.at.end));
    let mut end = 0;
    found.retain(|it| {
        let is_free = it.at.start >= end;
        end = end.max(it.at.end);
        is_free
    });
    Ok(found)
}

/// Gives the words of Rattle that the view removes or replaces.
const WORDS: &[&str] = &[
    "asm", "do", "final", "finally", "level", "logic", "pin", "const", "ghost", "impl", "as", "fn",
];

fn code(
    world: &World,
    id: FileId,
    file: &File,
    within: Option<&Place>,
) -> Cancellable<Vec<Colored>> {
    let highlights = match within {
        Some(within) => {
            let range = file.view.nearest_in_view(within.start)
                ..file
                    .view
                    .nearest_in_view(within.end)
                    .max(file.view.nearest_in_view(within.start));
            world.analysis.highlight_range(
                CONFIG,
                FileRange {
                    file_id: id,
                    range: text_range(&range),
                },
            )?
        }
        None => world.analysis.highlight(CONFIG, id)?,
    };
    let mut found = Vec::with_capacity(highlights.len());
    for it in highlights {
        let (Some(kind), Some(at)) = (
            kind_of(it.highlight.tag),
            file.view.exact_to_source(span(it.range)),
        ) else {
            continue;
        };
        let modifiers = it
            .highlight
            .mods
            .iter()
            .map(modifier)
            .fold(0, |all, it| all | it);
        found.push(Colored {
            at,
            kind,
            modifiers,
        });
    }
    if file.site.is_rust {
        return Ok(found);
    }
    for token in lexer::lex(&file.source) {
        let word = &file.source[token.range()];
        let is_dropped =
            || file.view.to_view(token.start).is_none() || file.view.to_view(token.end).is_none();
        if token.kind == lexer::Kind::Ident && WORDS.contains(&word) && is_dropped() {
            found.push(Colored {
                at: token.start..token.end,
                kind: "keyword",
                modifiers: 0,
            });
        }
    }
    let all = clauses(&file.source);
    for clause in &all {
        if within.is_some_and(|it| clause.whole.end < it.start || it.end < clause.whole.start) {
            continue;
        }
        found.extend(clause.words.iter().map(|at| Colored {
            at: at.clone(),
            kind: "keyword",
            modifiers: 0,
        }));
        if let Some(name) = &clause.name {
            let is_member =
                &file.source[clause.keyword.start as usize..clause.keyword.end as usize] == "ghost";
            let kind = if is_member { "property" } else { "label" };
            found.push(Colored {
                at: name.clone(),
                kind,
                modifiers: modifier(HlMod::Definition),
            });
        }
        let read = clause::read(world, id, file, &all, clause)?;
        for name in &read.names {
            let word = &file.source[name.at.start as usize..name.at.end as usize];
            let thing = read.thing(world, name);
            found.extend(color(&world.antt, name, thing, word, None));
        }
        let inside = clause.text.start as usize..clause.text.end as usize;
        if clause.role == Role::Import {
            // The parser accepts only a first line without indentation.
            let lead =
                file.source[inside.clone()].len() - file.source[inside.clone()].trim_start().len();
            let parsed = syntax::parse(&file.source[inside.start + lead..inside.end]);
            let shift = (inside.start + lead) as u32;
            marks(&parsed, |at| {
                found.push(Colored {
                    at: at.0.start + shift..at.0.end + shift,
                    kind: at.1,
                    modifiers: 0,
                })
            });
        } else {
            let (parsed, _) = clauses::parse_term(&file.source, clause);
            marks(&parsed, |at| {
                let place = clauses::term_to_source(clause, &at.0);
                if place.start >= clause.text.start && place.end <= clause.text.end {
                    found.push(Colored {
                        at: place,
                        kind: at.1,
                        modifiers: 0,
                    });
                }
            });
        }
    }
    Ok(found)
}

fn antt(world: &World, at: FileAt) -> Vec<Colored> {
    let library = &world.antt;
    let walked = library.walked(at);
    let mut found = Vec::with_capacity(walked.names.len());
    for name in &walked.names {
        let word = &walked.text[name.at.start as usize..name.at.end as usize];
        found.extend(color(
            library,
            name,
            library.thing(at, name),
            word,
            Some(at),
        ));
    }
    marks(&syntax::parse(&walked.text), |it| {
        found.push(Colored {
            at: it.0,
            kind: it.1,
            modifiers: 0,
        })
    });
    found
}

/// Gives the words, the numbers and the comments of an AnTT text.
fn marks(parsed: &Parsed, mut put: impl FnMut((Place, &'static str))) {
    let tokens = &parsed.tokens;
    for at in 0..tokens.len() as u32 {
        let token = TokIx(at);
        let kind = match tokens.kind(token) {
            TokKind::Rw(word) if word.is_wordlike() && word.spelling() != "_" => Some("keyword"),
            TokKind::Numeral(_) | TokKind::BigNumeral | TokKind::ProjNum(_) => Some("number"),
            TokKind::Text | TokKind::SyntaxBody => Some("string"),
            TokKind::Hole | TokKind::NamedHole | TokKind::HoleOpen | TokKind::HoleClose => {
                Some("unresolvedReference")
            }
            _ => None,
        };
        if let Some(kind) = kind {
            put((syntax::place(tokens.span(token)), kind));
        }
        for trivium in tokens.leading(token).iter().chain(tokens.trailing(token)) {
            if let Trivium::Comment(span) = trivium {
                put((syntax::place(*span), "comment"));
            }
        }
    }
}

fn color(
    library: &Library,
    name: &Name,
    thing: Option<Thing>,
    word: &str,
    file: Option<FileAt>,
) -> Option<Colored> {
    let mut modifiers = 0;
    let kind = match &name.meaning {
        Meaning::Local(place) => {
            modifiers |= if *place == name.at {
                modifier(HlMod::Definition)
            } else {
                0
            };
            "variable"
        }
        Meaning::Outer(_) => "parameter",
        Meaning::Level(_) => "typeParameter",
        Meaning::Field(_) => "property",
        _ => match thing? {
            Thing::Module(_) | Thing::Folder(_) | Thing::Code { name: None, .. } => "namespace",
            Thing::Tactic(_) => "macro",
            Thing::Code {
                module,
                name: Some(name),
                ..
            } => match &*module {
                _ if name.contains('-')
                    && name
                        .rsplit('-')
                        .next()
                        .is_some_and(|it| it.starts_with(char::is_uppercase)) =>
                {
                    "struct"
                }
                "types" => "struct",
                _ => "function",
            },
            Thing::Item(at, number) => {
                let item = &library.file(at).outline.items[number as usize];
                if file == Some(at) && item.at == name.at {
                    modifiers |= modifier(HlMod::Definition);
                }
                item_kind(item)
            }
        },
    };
    // An operator keeps the color of the grammar.
    let is_symbol = !word.chars().any(char::is_alphanumeric);
    Some(Colored {
        at: name.at.clone(),
        kind: if is_symbol && kind != "variable" {
            "operator"
        } else {
            kind
        },
        modifiers,
    })
}

fn item_kind(item: &Item) -> &'static str {
    match item.kind {
        Kind::Data => "enum",
        Kind::Constructor => "enumMember",
        Kind::Record => "struct",
        Kind::Field => "property",
        Kind::Block => "namespace",
        Kind::Ruleset | Kind::Bundle => "static",
        Kind::Axiom => "const",
        Kind::Definition | Kind::Abbreviation if item.gives_type => "typeAlias",
        Kind::Definition | Kind::Abbreviation => "function",
    }
}

/// Encodes the tokens for the protocol. A token that continues after the end of a line stops there.
pub fn encoded(
    found: &[Colored],
    text: &str,
    lines: &Lines,
    encoding: Encoding,
) -> Vec<SemanticToken> {
    let (mut line, mut column) = (0, 0);
    let mut tokens = Vec::with_capacity(found.len());
    for it in found {
        let kind = TYPES.iter().position(|name| *name == it.kind).unwrap_or(0) as u32;
        let mut start = it.at.start;
        for part in text[it.at.start as usize..it.at.end as usize].split_inclusive('\n') {
            let written = part.trim_end_matches(['\n', '\r']);
            if !written.is_empty() {
                let at = lines.position(text, start, encoding);
                let length = match encoding {
                    Encoding::Utf8 => written.len() as u32,
                    Encoding::Utf16 => written.chars().map(|it| it.len_utf16() as u32).sum(),
                };
                let delta_start = if at.line == line {
                    at.character - column
                } else {
                    at.character
                };
                tokens.push(SemanticToken {
                    delta_line: at.line - line,
                    delta_start,
                    length,
                    token_type: kind,
                    token_modifiers_bitset: it.modifiers,
                });
                (line, column) = (at.line, at.character);
            }
            start += part.len() as u32;
        }
    }
    tokens
}
