//! This module gives the completions at a position, and the signature of the call there.

use std::collections::HashSet;
use std::path::Path;

use hir::PrefixKind;
use ide::{
    CallableSnippets, Cancellable, CompletionConfig, CompletionFieldsToResolve,
    CompletionItemKind as Offered, RaFixtureConfig, SymbolKind,
};
use ide_db::SnippetCap;
use ide_db::imports::insert_use::{ImportGranularity, InsertUseConfig};
use lsp_types::{
    CompletionItem, CompletionItemKind, CompletionItemLabelDetails, CompletionItemTag,
    CompletionTextEdit, Documentation, InsertTextFormat, MarkupContent, MarkupKind,
    ParameterInformation, ParameterLabel, SignatureHelp, SignatureInformation, TextEdit,
};

use super::clause;
use super::hover::rattle;
use super::navigate::position;
use super::world::{Text, World, shown_name, span};
use crate::antt::library::{FileAt, Home, Scope, Thing};
use crate::antt::names::{Meaning, Name};
use crate::antt::syntax::{Kind, Place};
use crate::clauses::{Role, clauses};
use crate::position::{Encoding, Lines};

fn config(has_snippets: bool) -> CompletionConfig<'static> {
    CompletionConfig {
        enable_postfix_completions: has_snippets,
        // rust-analyzer adds an import to the view, and the start of the view is different from the
        // start of the source.
        enable_imports_on_the_fly: false,
        enable_self_on_the_fly: true,
        enable_auto_iter: false,
        enable_auto_await: false,
        enable_auto_dyn: false,
        enable_private_editable: false,
        enable_term_search: false,
        enable_turbofish: true,
        term_search_fuel: 0,
        full_function_signatures: false,
        callable: has_snippets.then_some(CallableSnippets::FillArguments),
        add_colons_to_module: false,
        add_semicolon_to_unit: false,
        snippet_cap: SnippetCap::new(has_snippets),
        insert_use: InsertUseConfig {
            granularity: ImportGranularity::Crate,
            enforce_granularity: false,
            prefix_kind: PrefixKind::Plain,
            group: true,
            skip_glob_imports: true,
        },
        prefer_no_std: false,
        prefer_prelude: true,
        prefer_absolute: false,
        snippets: Vec::new(),
        limit: Some(400),
        fields_to_resolve: CompletionFieldsToResolve::empty(),
        exclude_flyimport: Vec::new(),
        exclude_traits: &[],
        ra_fixture: RaFixtureConfig::default(),
    }
}

pub fn complete(
    world: &World,
    path: &Path,
    offset: u32,
    has_snippets: bool,
    trigger: Option<char>,
) -> Cancellable<Vec<CompletionItem>> {
    match world.text(path) {
        Some(Text::Code(id, file)) => {
            if let Some(clause) = clause::clause_at(file, offset) {
                return in_clause(world, id, file, &clause, offset);
            }
            // rust-analyzer gives no completion at a position that only Rattle has, for example the
            // name of a function.
            if matches!(trigger, Some(':')) && !file.source[..offset as usize].ends_with("::") {
                return Ok(Vec::new());
            }
            let Some(place) = position(file, id, offset) else {
                return Ok(Vec::new());
            };
            let items = world
                .analysis
                .completions(&config(has_snippets), place, trigger)?
                .unwrap_or_default();
            let shown = |item: ide::CompletionItem| {
                let name = item.label.primary.as_str();
                if name.starts_with("__")
                    || name.contains("rust_shims")
                    || !item.import_to_add.is_empty()
                {
                    return None;
                }
                let mut edits: Vec<TextEdit> = Vec::new();
                for edit in &item.text_edit {
                    let place = file.view.exact_to_source(span(edit.delete))?;
                    edits.push(TextEdit {
                        range: file.lines.range(&file.source, &place, world.encoding),
                        new_text: edit.insert.replace(crate::translate::DIALECT_SUFFIX, ""),
                    });
                }
                // The name at the caret is the name of the item.
                let main = item
                    .text_edit
                    .iter()
                    .position(|it| it.delete.contains_inclusive(place.offset))?;
                let main = edits.remove(main);
                Some(CompletionItem {
                    label: shown_name(name).to_owned(),
                    label_details: Some(CompletionItemLabelDetails {
                        detail: item.label.detail_left.as_deref().map(rattle),
                        description: item.label.detail_right.as_deref().map(rattle),
                    }),
                    kind: Some(offered_kind(item.kind)),
                    detail: item.detail.as_deref().map(rattle),
                    documentation: item
                        .documentation
                        .as_ref()
                        .map(|it| markdown(it.as_str().to_owned())),
                    tags: item.deprecated.then(|| vec![CompletionItemTag::DEPRECATED]),
                    sort_text: Some(format!("{:08x}", u32::MAX - item.relevance.score())),
                    filter_text: Some(shown_name(&item.lookup).to_owned()),
                    insert_text_format: Some(if item.is_snippet {
                        InsertTextFormat::SNIPPET
                    } else {
                        InsertTextFormat::PLAIN_TEXT
                    }),
                    text_edit: Some(CompletionTextEdit::Edit(main)),
                    additional_text_edits: (!edits.is_empty()).then_some(edits),
                    ..CompletionItem::default()
                })
            };
            Ok(items.into_iter().filter_map(shown).collect())
        }
        Some(Text::Antt(at)) => {
            let walked = world.antt.walked(at);
            let lines = Lines::new(&walked.text);
            let mut offer = Offer::new(&walked.text, &lines, offset, world.encoding);
            let file = world.antt.file(at);
            offer.all(
                world,
                &world.antt.scope(at),
                &file.home,
                &walked.names,
                &[],
                Some(at),
            )?;
            Ok(offer.found)
        }
        None => Ok(Vec::new()),
    }
}

fn in_clause(
    world: &World,
    id: vfs::FileId,
    file: &crate::host::File,
    clause: &crate::clauses::Clause,
    offset: u32,
) -> Cancellable<Vec<CompletionItem>> {
    let read = clause::read(world, id, file, &clauses(&file.source), clause)?;
    let mut offer = Offer::new(&file.source, &file.lines, offset, world.encoding);
    let home = Home::Crate(read.krate.as_str().into());
    if clause.role == Role::Import {
        offer.all(world, &Scope::default(), &home, &[], &[], None)?;
    } else {
        offer.all(world, &read.scope, &home, &read.names, &read.outers, None)?;
    }
    Ok(offer.found)
}

fn markdown(value: String) -> Documentation {
    Documentation::MarkupContent(MarkupContent {
        kind: MarkupKind::Markdown,
        value,
    })
}

fn offered_kind(kind: Offered) -> CompletionItemKind {
    match kind {
        Offered::Binding => CompletionItemKind::VARIABLE,
        Offered::BuiltinType | Offered::InferredType => CompletionItemKind::STRUCT,
        Offered::Keyword => CompletionItemKind::KEYWORD,
        Offered::Snippet | Offered::Expression => CompletionItemKind::SNIPPET,
        Offered::UnresolvedReference => CompletionItemKind::REFERENCE,
        Offered::SymbolKind(kind) => match kind {
            SymbolKind::Function | SymbolKind::Macro | SymbolKind::ProcMacro => {
                CompletionItemKind::FUNCTION
            }
            SymbolKind::Method => CompletionItemKind::METHOD,
            SymbolKind::Field => CompletionItemKind::FIELD,
            SymbolKind::Const | SymbolKind::Static | SymbolKind::ConstParam => {
                CompletionItemKind::CONSTANT
            }
            SymbolKind::Struct
            | SymbolKind::Union
            | SymbolKind::TypeAlias
            | SymbolKind::Impl
            | SymbolKind::SelfType => CompletionItemKind::STRUCT,
            SymbolKind::Enum => CompletionItemKind::ENUM,
            SymbolKind::Variant => CompletionItemKind::ENUM_MEMBER,
            SymbolKind::Trait => CompletionItemKind::INTERFACE,
            SymbolKind::Module | SymbolKind::CrateRoot | SymbolKind::ToolModule => {
                CompletionItemKind::MODULE
            }
            SymbolKind::TypeParam | SymbolKind::LifetimeParam => CompletionItemKind::TYPE_PARAMETER,
            _ => CompletionItemKind::VARIABLE,
        },
    }
}

/// The words of AnTT that start or connect terms and declarations.
const WORDS: &[&str] = &[
    "abbrev",
    "as",
    "axiom",
    "com",
    "coe",
    "data",
    "deriving",
    "do",
    "elim",
    "from",
    "hcom",
    "in",
    "infix",
    "infixl",
    "infixr",
    "let",
    "mod",
    "module",
    "mutual",
    "open",
    "pub",
    "record",
    "ruleset",
    "Type",
    "unfold",
    "unfoldable",
    "unfolding",
    "use",
    "where",
    "λ",
];

/// The keys for a symbol, after a backslash.
const SYMBOLS: &[(&str, &str)] = &[
    ("->", "→"),
    ("to", "→"),
    ("<-", "←"),
    ("from", "←"),
    ("mapsto", "↦"),
    ("|->", "↦"),
    ("<->", "↔"),
    ("iff", "↔"),
    ("=>", "⇒"),
    ("lambda", "λ"),
    ("lam", "λ"),
    ("forall", "∀"),
    ("all", "∀"),
    ("exists", "∃"),
    ("ex", "∃"),
    ("times", "×"),
    ("x", "×"),
    ("sum", "Σ"),
    ("Sigma", "Σ"),
    ("prod", "∏"),
    ("==", "≡"),
    ("equiv", "≡"),
    ("simeq", "≃"),
    ("cong", "≅"),
    ("approx", "≈"),
    ("sim", "∼"),
    ("neq", "≢"),
    ("ne", "≠"),
    ("le", "≤"),
    ("<=", "≤"),
    ("ge", "≥"),
    (">=", "≥"),
    ("and", "∧"),
    ("wedge", "∧"),
    ("or", "∨"),
    ("vee", "∨"),
    ("not", "¬"),
    ("neg", "¬"),
    ("top", "⊤"),
    ("bot", "⊥"),
    ("in", "∈"),
    ("notin", "∉"),
    ("sub", "⊆"),
    ("subset", "⊂"),
    ("union", "∪"),
    ("cup", "∪"),
    ("inter", "∩"),
    ("cap", "∩"),
    ("empty", "∅"),
    ("uplus", "⊎"),
    ("oplus", "⊕"),
    ("otimes", "⊗"),
    ("sqcup", "⊔"),
    ("lub", "⊔"),
    ("sqcap", "⊓"),
    ("glb", "⊓"),
    ("sqsubseteq", "⊑"),
    ("circ", "∘"),
    ("o", "∘"),
    ("comp", "∘"),
    ("cdot", "·"),
    (".", "·"),
    ("bullet", "•"),
    ("::", "∷"),
    ("star", "⋆"),
    ("minus", "∸"),
    (".-", "∸"),
    ("inv", "⁻¹"),
    ("-1", "⁻¹"),
    ("nat", "ℕ"),
    ("bN", "ℕ"),
    ("int", "ℤ"),
    ("bZ", "ℤ"),
    ("bQ", "ℚ"),
    ("bR", "ℝ"),
    ("bB", "𝔹"),
    ("bool", "𝔹"),
    ("bI", "𝕀"),
    ("I", "𝕀"),
    ("bF", "𝔽"),
    ("F", "𝔽"),
    ("ell", "ℓ"),
    ("alpha", "α"),
    ("beta", "β"),
    ("gamma", "γ"),
    ("delta", "δ"),
    ("epsilon", "ε"),
    ("zeta", "ζ"),
    ("eta", "η"),
    ("theta", "θ"),
    ("iota", "ι"),
    ("kappa", "κ"),
    ("mu", "μ"),
    ("nu", "ν"),
    ("xi", "ξ"),
    ("pi", "π"),
    ("rho", "ρ"),
    ("sigma", "σ"),
    ("tau", "τ"),
    ("phi", "φ"),
    ("chi", "χ"),
    ("psi", "ψ"),
    ("omega", "ω"),
    ("Gamma", "Γ"),
    ("Delta", "Δ"),
    ("Theta", "Θ"),
    ("Lambda", "Λ"),
    ("Xi", "Ξ"),
    ("Pi", "Π"),
    ("Phi", "Φ"),
    ("Psi", "Ψ"),
    ("Omega", "Ω"),
    ("0", "₀"),
    ("1", "₁"),
    ("2", "₂"),
    ("3", "₃"),
    ("4", "₄"),
    ("5", "₅"),
    ("6", "₆"),
    ("7", "₇"),
    ("8", "₈"),
    ("9", "₉"),
    ("^0", "⁰"),
    ("^1", "¹"),
    ("^2", "²"),
    ("^3", "³"),
    ("^n", "ⁿ"),
    ("'", "′"),
    ("prime", "′"),
    ("<", "⟨"),
    ("langle", "⟨"),
    (">", "⟩"),
    ("rangle", "⟩"),
    ("[[", "⟦"),
    ("]]", "⟧"),
    ("{{", "⦃"),
    ("}}", "⦄"),
    ("lfloor", "⌊"),
    ("rfloor", "⌋"),
    ("lceil", "⌈"),
    ("rceil", "⌉"),
    ("vdash", "⊢"),
    ("|-", "⊢"),
    ("models", "⊨"),
    ("infty", "∞"),
    ("dots", "…"),
    ("_", "◌"),
    ("hole", "◌"),
    ("square", "□"),
    ("qed", "∎"),
];

struct Offer<'a> {
    text: &'a str,
    offset: u32,
    /// The word that the completion replaces.
    word: Place,
    lines: &'a Lines,
    encoding: Encoding,
    seen: HashSet<String>,
    found: Vec<CompletionItem>,
}

impl<'a> Offer<'a> {
    fn new(text: &'a str, lines: &'a Lines, offset: u32, encoding: Encoding) -> Offer<'a> {
        let is_part = |it: char| antt_elab::token::is_name_char(it) && it != '.';
        let start = text[..offset as usize]
            .char_indices()
            .rev()
            .take_while(|it| is_part(it.1))
            .last()
            .map_or(offset, |it| it.0 as u32);
        Offer {
            text,
            offset,
            word: start..offset,
            lines,
            encoding,
            seen: HashSet::new(),
            found: Vec::new(),
        }
    }

    fn put(
        &mut self,
        name: &str,
        kind: CompletionItemKind,
        detail: Option<String>,
        docs: Option<String>,
        rank: u8,
    ) {
        if !self.seen.insert(name.to_owned()) {
            return;
        }
        let edit = TextEdit {
            range: self.lines.range(self.text, &self.word, self.encoding),
            new_text: name.to_owned(),
        };
        self.found.push(CompletionItem {
            label: name.to_owned(),
            kind: Some(kind),
            detail,
            documentation: docs.map(markdown),
            sort_text: Some(format!("{rank}{name}")),
            text_edit: Some(CompletionTextEdit::Edit(edit)),
            ..CompletionItem::default()
        });
    }

    /// Gives the text from the backslash to the caret, for example `\to`.
    fn symbols(&mut self) -> bool {
        let line = self.text[..self.offset as usize]
            .rfind('\n')
            .map_or(0, |it| it + 1);
        let Some(start) = self.text[line..self.offset as usize]
            .rfind('\\')
            .map(|it| it + line)
        else {
            return false;
        };
        if self.text[start..self.offset as usize].contains(char::is_whitespace) {
            return false;
        }
        let range = self
            .lines
            .range(self.text, &(start as u32..self.offset), self.encoding);
        for (written, symbol) in SYMBOLS {
            self.found.push(CompletionItem {
                label: format!("\\{written}"),
                label_details: Some(CompletionItemLabelDetails {
                    detail: Some(format!(" {symbol}")),
                    description: None,
                }),
                kind: Some(CompletionItemKind::TEXT),
                filter_text: Some(format!("\\{written}")),
                text_edit: Some(CompletionTextEdit::Edit(TextEdit {
                    range,
                    new_text: (*symbol).to_owned(),
                })),
                ..CompletionItem::default()
            });
        }
        true
    }

    fn thing(&mut self, world: &World, name: &str, thing: &Thing, rank: u8) {
        let (kind, detail, docs) = match thing {
            Thing::Module(at) => (
                CompletionItemKind::MODULE,
                Some(world.antt.module_name(*at)),
                None,
            ),
            Thing::Folder(path) => (CompletionItemKind::MODULE, Some(path.join(".")), None),
            Thing::Tactic(word) => (
                CompletionItemKind::KEYWORD,
                None,
                crate::antt::tactics::tactic(word).map(|it| it.1.to_owned()),
            ),
            Thing::Code { krate, module, .. } => (
                CompletionItemKind::FUNCTION,
                Some(format!("Rattle.{krate}.{module}")),
                None,
            ),
            Thing::Item(at, item) => {
                let item = &world.antt.file(*at).outline.items[*item as usize];
                let kind = match item.kind {
                    Kind::Data => CompletionItemKind::ENUM,
                    Kind::Constructor => CompletionItemKind::ENUM_MEMBER,
                    Kind::Record => CompletionItemKind::STRUCT,
                    Kind::Field => CompletionItemKind::FIELD,
                    Kind::Block => CompletionItemKind::MODULE,
                    Kind::Ruleset | Kind::Bundle => CompletionItemKind::CONSTANT,
                    Kind::Definition | Kind::Abbreviation | Kind::Axiom => {
                        CompletionItemKind::FUNCTION
                    }
                };
                (kind, Some(world.antt.module_name(*at)), None)
            }
        };
        // A text writes an operator without the marks for its operands.
        let written = name.trim_matches('◌');
        if !written.is_empty() {
            self.put(written, kind, detail, docs, rank);
        }
    }

    fn members(&mut self, world: &World, of: &Thing) -> Cancellable<()> {
        match of {
            Thing::Module(at) => {
                for (name, thing) in world.antt.exports(*at).iter() {
                    self.thing(world, name, thing, 1);
                }
                for child in &world.antt.file(*at).outline.children {
                    if let Some(module) = world.antt.child(*at, &child.name) {
                        self.thing(world, &child.name, &Thing::Module(module), 2);
                    }
                }
            }
            Thing::Item(at, item) => {
                let items = &world.antt.file(*at).outline.items;
                for (number, inner) in items
                    .iter()
                    .enumerate()
                    .filter(|it| it.1.parent == Some(*item))
                {
                    self.thing(world, &inner.name, &Thing::Item(*at, number as u32), 1);
                }
            }
            Thing::Folder(path) if path.len() == 1 && &*path[0] == "Rattle" => {
                for krate in &world.workspace.crates {
                    self.put(&krate.name, CompletionItemKind::MODULE, None, None, 1);
                }
            }
            Thing::Folder(path) => {
                let names: &[&str] = match path.len() {
                    2 => &["crate", "specs", "types", "contracts"],
                    _ => &["proofs", "needs", "given"],
                };
                for name in names.iter().filter(|_| &*path[0] == "Rattle") {
                    self.put(name, CompletionItemKind::MODULE, None, None, 1);
                }
            }
            Thing::Code {
                krate,
                module,
                name: None,
            } => {
                let table = world.links.table(world, krate)?;
                let suffix = if matches!(&**module, "needs" | "given") {
                    format!("-{module}")
                } else {
                    String::new()
                };
                for (name, is_function) in table.names() {
                    if is_function == suffix.is_empty() {
                        continue;
                    }
                    let kind = if is_function {
                        CompletionItemKind::FUNCTION
                    } else {
                        CompletionItemKind::STRUCT
                    };
                    self.put(
                        &format!("{name}{suffix}"),
                        kind,
                        Some(format!("Rattle.{krate}.{module}")),
                        None,
                        1,
                    );
                }
            }
            Thing::Code { .. } | Thing::Tactic(_) => {}
        }
        Ok(())
    }

    fn all(
        &mut self,
        world: &World,
        scope: &Scope,
        home: &Home,
        names: &[Name],
        outers: &[clause::Outer],
        file: Option<FileAt>,
    ) -> Cancellable<()> {
        if self.symbols() {
            return Ok(());
        }
        let before = &self.text[..self.word.start as usize];
        if let Some(before) = before.strip_suffix('.') {
            let start = before
                .char_indices()
                .rev()
                .take_while(|it| antt_elab::token::is_name_char(it.1) || it.1 == '.')
                .last()
                .map_or(before.len(), |it| it.0);
            let path: Vec<Box<str>> = before[start..]
                .split('.')
                .filter(|it| !it.is_empty())
                .map(Into::into)
                .collect();
            let is_value = outers
                .iter()
                .any(|it| Some(&*it.name) == path.first().map(|it| &**it));
            if !path.is_empty() && !is_value {
                let thing = world.antt.in_scope(scope, home, &path);
                let is_term = matches!(
                    thing.as_ref().and_then(|it| world.antt.kind(it)),
                    Some(Kind::Definition | Kind::Axiom | Kind::Constructor)
                );
                if let Some(thing) = thing.filter(|_| !is_term) {
                    return self.members(world, &thing);
                }
            }
            // After a value come the fields of the records that this text can use.
            for thing in scope.names.values().chain(
                &file
                    .map(|it| self.own_records(world, it))
                    .unwrap_or_default(),
            ) {
                if let Thing::Item(at, item) = thing
                    && world.antt.kind(thing) == Some(Kind::Record)
                {
                    let items = &world.antt.file(*at).outline.items;
                    for field in items
                        .iter()
                        .filter(|it| it.parent == Some(*item) && it.kind == Kind::Field)
                    {
                        self.put(
                            &field.name,
                            CompletionItemKind::FIELD,
                            Some(items[*item as usize].name.to_string()),
                            None,
                            1,
                        );
                    }
                }
            }
            return Ok(());
        }
        let line = before.rfind('\n').map_or(0, |it| it + 1);
        let line = before[line..]
            .trim_start()
            .trim_start_matches("pub ")
            .trim_start_matches("{ ");
        if line.starts_with("from ") && !line.contains(" use ")
            || matches!(line.trim_end(), "use" | "open")
        {
            for krate in ["Rattle", "Prim"] {
                self.put(krate, CompletionItemKind::MODULE, None, None, 1);
            }
            for project in &world.antt.projects {
                self.put(&project.name, CompletionItemKind::MODULE, None, None, 2);
            }
            return Ok(());
        }
        // After `from a.b use` come the names of the module.
        if let Some((module, _)) = line
            .strip_prefix("from ")
            .and_then(|it| it.split_once(" use "))
        {
            let path: Vec<Box<str>> = module.trim().split('.').map(Into::into).collect();
            if let Some(thing) = world.antt.path(home, &path) {
                self.members(world, &thing)?;
            }
            return Ok(());
        }
        for outer in outers {
            self.put(&outer.name, CompletionItemKind::VARIABLE, None, None, 0);
        }
        // These are the variables of the declaration before the caret.
        let around = file.and_then(|at| {
            world
                .antt
                .file(at)
                .outline
                .items
                .iter()
                .filter(|it| it.whole.start <= self.offset && self.offset <= it.whole.end + 1)
                .map(|it| it.whole.start)
                .max()
        });
        let start = self.word.start;
        for name in names
            .iter()
            .filter(|it| it.at.end < start && around.is_none_or(|around| around <= it.at.start))
        {
            if let Meaning::Local(place) = &name.meaning
                && *place == name.at
            {
                self.put(
                    &self.text[place.start as usize..place.end as usize],
                    CompletionItemKind::VARIABLE,
                    None,
                    None,
                    0,
                );
            }
        }
        for (name, thing) in &scope.names {
            self.thing(world, name, thing, 1);
        }
        for (name, docs) in crate::antt::tactics::all()
            .filter(|it| it.0.chars().all(|it| it.is_alphanumeric() || it == '_'))
        {
            self.put(
                name,
                CompletionItemKind::KEYWORD,
                None,
                Some(docs.to_owned()),
                2,
            );
        }
        for word in WORDS {
            self.put(word, CompletionItemKind::KEYWORD, None, None, 3);
        }
        Ok(())
    }

    fn own_records(&self, world: &World, at: FileAt) -> Vec<Thing> {
        let items = &world.antt.file(at).outline.items;
        items
            .iter()
            .enumerate()
            .filter(|it| it.1.kind == Kind::Record)
            .map(|it| Thing::Item(at, it.0 as u32))
            .collect()
    }
}

pub fn signature(world: &World, path: &Path, offset: u32) -> Cancellable<Option<SignatureHelp>> {
    let Some(Text::Code(id, file)) = world.text(path) else {
        return Ok(None);
    };
    if clause::clause_at(file, offset).is_some() {
        return Ok(None);
    }
    let Some(place) = position(file, id, offset) else {
        return Ok(None);
    };
    let Some(help) = world.analysis.signature_help(place)? else {
        return Ok(None);
    };
    let parameters = help
        .parameter_labels()
        .map(|it| ParameterInformation {
            label: ParameterLabel::Simple(rattle(it)),
            documentation: None,
        })
        .collect();
    let active = help.active_parameter.map(|it| it as u32);
    let information = SignatureInformation {
        label: rattle(&help.signature),
        documentation: help.doc.as_ref().map(|it| markdown(it.as_str().to_owned())),
        parameters: Some(parameters),
        active_parameter: active,
    };
    Ok(Some(SignatureHelp {
        signatures: vec![information],
        active_signature: Some(0),
        active_parameter: active,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_symbol_is_typed_once() {
        let mut names: Vec<&str> = SYMBOLS.iter().map(|it| it.0).collect();
        names.sort_unstable();
        let count = names.len();
        names.dedup();
        assert_eq!(names.len(), count);
    }

    #[test]
    fn every_word_is_a_word_of_antt() {
        for word in WORDS {
            assert!(
                antt_elab::token::Rw::lookup(word).is_some() || *word == "from",
                "{word}"
            );
        }
        // Each replacement is one token of a term, an operand or a bracket.
        assert!(SYMBOLS.iter().all(|it| !it.1.is_ascii()));
    }
}
