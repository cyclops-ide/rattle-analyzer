//! This module gives the declarations and the imports of one AnTT text, from its syntax only.

use std::ops::Range;

use antt_elab::cst::{ConDecl, Cst, Decl, DeclId, FieldDecl, Mark};
use antt_elab::span::Span;
use antt_elab::token::{TokIx, Tokens, segments};
use antt_terms::StackBudget;

pub type Place = Range<u32>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Definition,
    Abbreviation,
    Axiom,
    Data,
    Constructor,
    Record,
    Field,
    Ruleset,
    /// `unfolding K = (f, g)`
    Bundle,
    /// `mod X where`, in a file.
    Block,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub name: Box<str>,
    pub kind: Kind,
    /// The range of the name in the signature or the head.
    pub at: Place,
    /// The range of the declaration, with its marks and its clauses.
    pub whole: Place,
    /// The range that a reader must see to use the item: the signature, or the head of a data type
    /// or a record.
    pub signature: Place,
    /// The comment lines immediately before the item.
    pub docs: Option<Place>,
    /// The data type, the record or the block that contains the item.
    pub parent: Option<u32>,
    pub is_public: bool,
    /// `true` if the item is a type or gives a type. Its signature tells this:
    /// `IsSmall : ℕ → Type`.
    pub gives_type: bool,
}

/// One name that a `use` line imports, or all the names of a module.
#[derive(Clone, Debug)]
pub struct Use {
    pub path: Vec<(Box<str>, Place)>,
    /// `from a.b use *`
    pub is_glob: bool,
    pub alias: Option<(Box<str>, Place)>,
    /// `true` if the line starts with `package.`. Then its path starts at the libraries.
    pub is_rooted: bool,
    pub is_public: bool,
}

impl Use {
    /// Gives the name that the line adds to the scope.
    pub fn local(&self) -> Option<&str> {
        match &self.alias {
            Some((name, _)) => Some(name),
            None if self.is_glob => None,
            None => self.path.last().map(|(name, _)| &**name),
        }
    }

    pub fn whole(&self) -> Place {
        let start = self.path.first().map_or(0, |it| it.1.start);
        start
            ..self
                .alias
                .as_ref()
                .or(self.path.last())
                .map_or(start, |it| it.1.end)
    }
}

/// `mod Child`
#[derive(Clone, Debug)]
pub struct Child {
    pub name: Box<str>,
    pub at: Place,
}

#[derive(Clone, Debug)]
pub struct Problem {
    pub at: Place,
    pub message: String,
}

#[derive(Clone, Debug, Default)]
pub struct Outline {
    pub items: Vec<Item>,
    pub uses: Vec<Use>,
    pub children: Vec<Child>,
    /// The cause for which AnTT cannot parse a range of the text.
    pub problems: Vec<Problem>,
}

/// A text with its syntax tree. Spaces replace each declaration that AnTT cannot parse. Thus `text`
/// has the length of the source.
pub struct Parsed {
    pub text: String,
    pub tokens: Tokens,
    pub tree: Cst,
    pub problems: Vec<Problem>,
}

pub fn place(span: Span) -> Place {
    span.start..span.end
}

/// The maximum number of times that the parser reads a text. Before each new time, the parser
/// removes one declaration.
const REPAIRS: usize = 24;

pub fn parse(source: &str) -> Parsed {
    let stack = StackBudget::at_thread_entry(super::STACK);
    let mut text = source.to_owned();
    let mut problems = Vec::new();
    for _ in 0..REPAIRS {
        match antt_elab::parse_file(&text, stack) {
            Ok((tokens, tree)) => {
                return Parsed {
                    text,
                    tokens,
                    tree,
                    problems,
                };
            }
            Err(error) => {
                let at = place(error.span);
                problems.push(Problem {
                    at: at.clone(),
                    message: error.message.to_string(),
                });
                if !blank_declaration(&mut text, at.start as usize) {
                    break;
                }
            }
        }
    }
    let (tokens, tree) = antt_elab::parse_file("", stack).expect("an empty file parses");
    Parsed {
        text: String::new(),
        tokens,
        tree,
        problems,
    }
}

/// Replaces one declaration with spaces: the lines from its start, at or before `at`, to the start
/// of the next declaration.
fn blank_declaration(text: &mut String, at: usize) -> bool {
    let starts = |line: &str| {
        line.chars().next().is_some_and(|it| !it.is_whitespace()) && !line.starts_with("--")
    };
    let at = at.min(text.len());
    let (mut from, mut to, mut offset) = (0, text.len(), 0);
    let lines: Vec<(usize, &str)> = text
        .split_inclusive('\n')
        .map(|line| {
            offset += line.len();
            (offset - line.len(), line)
        })
        .collect();
    let mut at_line = lines
        .partition_point(|(start, _)| *start <= at)
        .saturating_sub(1);
    // If the end of a line is missing, the parser frequently gives the error at the start of the
    // next line.
    if lines
        .get(at_line)
        .is_some_and(|(start, line)| *start == at && starts(line))
        && at_line > 0
    {
        let before = lines[..at_line]
            .iter()
            .rposition(|(_, line)| !line.trim().is_empty() && !line.starts_with("--"));
        at_line = before.unwrap_or(at_line);
    }
    for (start, line) in &lines[..(at_line + 1).min(lines.len())] {
        if starts(line) {
            from = *start;
        }
    }
    for (start, line) in &lines[(at_line + 1).min(lines.len())..] {
        if starts(line) {
            to = *start;
            break;
        }
    }
    if text[from..to].trim().is_empty() {
        return false;
    }
    let blank: String = text[from..to]
        .bytes()
        .map(|it| if it == b'\n' { '\n' } else { ' ' })
        .collect();
    text.replace_range(from..to, &blank);
    true
}

pub fn outline(source: &str) -> Outline {
    let parsed = parse(source);
    outline_of(&parsed, source)
}

pub fn outline_of(parsed: &Parsed, source: &str) -> Outline {
    let mut reader = Reader {
        parsed,
        source,
        found: Outline {
            problems: parsed.problems.clone(),
            ..Outline::default()
        },
    };
    reader.block(&parsed.tree.file, None);
    reader.found
}

struct Reader<'a> {
    parsed: &'a Parsed,
    source: &'a str,
    found: Outline,
}

#[derive(Clone, Copy, Default)]
struct Marks {
    first: Option<TokIx>,
    is_public: bool,
    is_abbreviation: bool,
    is_axiom: bool,
}

impl Reader<'_> {
    fn at(&self, token: TokIx) -> Place {
        place(self.parsed.tokens.span(token))
    }

    fn name(&self, token: TokIx) -> Box<str> {
        self.parsed.tokens.text(&self.parsed.text, token).into()
    }

    fn end_of(&self, decl: DeclId) -> u32 {
        // A layout token has the position of the next token. That range can include a comment.
        let mut last = self.parsed.tree.last_of_a_decl(decl);
        while self.parsed.tokens.kind(last).is_virtual() && last.0 > 0 {
            last = TokIx(last.0 - 1);
        }
        self.at(last).end
    }

    fn block(&mut self, decls: &[DeclId], parent: Option<u32>) {
        // The item of the previous signature. The next clauses are its clauses.
        let mut open: Option<u32> = None;
        for decl in decls {
            open = self.declaration(*decl, parent, Marks::default(), open);
        }
    }

    fn push(
        &mut self,
        name: TokIx,
        kind: Kind,
        whole: Place,
        signature: Place,
        parent: Option<u32>,
        marks: Marks,
    ) -> u32 {
        let docs = docs_above(self.source, whole.start);
        let gives_type = {
            let text = &self.source[signature.start as usize..signature.end as usize];
            let result = text.rsplit(['→', ':']).next().unwrap_or_default();
            result.split_whitespace().next() == Some("Type")
        };
        let item = Item {
            name: self.name(name),
            kind,
            at: self.at(name),
            whole,
            signature,
            docs,
            parent,
            is_public: marks.is_public,
            gives_type,
        };
        self.found.items.push(item);
        self.found.items.len() as u32 - 1
    }

    fn declaration(
        &mut self,
        id: DeclId,
        parent: Option<u32>,
        mut marks: Marks,
        open: Option<u32>,
    ) -> Option<u32> {
        let tree = &self.parsed.tree;
        let first = marks.first.unwrap_or_else(|| tree.first_of_a_decl(id));
        let start = self.at(first).start;
        let whole = start..self.end_of(id).max(start);
        match tree.decl(id) {
            Decl::Marked { kw, mark, inner } => {
                marks.first = marks.first.or(Some(*kw));
                match mark {
                    Mark::Pub => marks.is_public = true,
                    Mark::Abbreviation => marks.is_abbreviation = true,
                    Mark::Axiom => marks.is_axiom = true,
                    Mark::Unfoldable | Mark::Pattern | Mark::Instance => {}
                }
                self.declaration(*inner, parent, marks, open)
            }
            Decl::Sig { name, .. } => {
                let kind = match marks {
                    Marks { is_axiom: true, .. } => Kind::Axiom,
                    Marks {
                        is_abbreviation: true,
                        ..
                    } => Kind::Abbreviation,
                    _ => Kind::Definition,
                };
                Some(self.push(*name, kind, whole.clone(), whole, parent, marks))
            }
            Decl::Def { .. } | Decl::Unfolding { .. } => {
                if let Some(item) = open {
                    let item = &mut self.found.items[item as usize];
                    item.whole.end = item.whole.end.max(whole.end);
                }
                open
            }
            Decl::Data(data) => {
                let head = whole.start..self.at(tree.expr_toks(data.ty).1).end;
                let (name, constructors) = (data.name, &data.cons.items);
                let item = self.push(name, Kind::Data, whole, head, parent, marks);
                for constructor in constructors {
                    if let ConDecl::Con { names, ty, .. } = constructor {
                        let end = self.at(tree.expr_toks(*ty).1).end;
                        for name in names {
                            let whole = self.at(names[0]).start..end;
                            self.push(
                                *name,
                                Kind::Constructor,
                                whole.clone(),
                                whole,
                                Some(item),
                                marks,
                            );
                        }
                    }
                }
                None
            }
            Decl::Record(record) => {
                let head = whole.start..self.at(tree.expr_toks(record.ty).1).end;
                let (name, fields) = (record.name, &record.fields.items);
                let item = self.push(name, Kind::Record, whole, head, parent, marks);
                for field in fields {
                    if let FieldDecl::Field { name, ty, .. } = field {
                        let whole = self.at(*name).start..self.at(tree.expr_toks(*ty).1).end;
                        self.push(*name, Kind::Field, whole.clone(), whole, Some(item), marks);
                    }
                }
                None
            }
            Decl::Mutual(body) => {
                let items = body.items.clone();
                self.block(&items, parent);
                None
            }
            Decl::Module {
                name,
                body,
                underscore,
                kw,
                ..
            } => {
                let items = body.items.clone();
                let inner = match (name, underscore) {
                    (Some(name), Some(_)) => {
                        let head = whole.start..self.at(*name).end.max(self.at(*kw).end);
                        Some(self.push(*name, Kind::Block, whole, head, parent, marks))
                    }
                    _ => parent,
                };
                // The declarations of the file are not in the line of the header.
                self.block(&items, inner);
                None
            }
            Decl::Use(line) => {
                for leaf in line.leaves(marks.is_public, false) {
                    self.leaf(&leaf);
                }
                None
            }
            Decl::Mod { name, .. } => {
                let child = Child {
                    name: self.name(*name),
                    at: self.at(*name),
                };
                self.found.children.push(child);
                None
            }
            Decl::Ruleset { name, .. } => {
                self.push(*name, Kind::Ruleset, whole.clone(), whole, parent, marks);
                None
            }
            Decl::Bundle { name, .. } => {
                self.push(*name, Kind::Bundle, whole.clone(), whole, parent, marks);
                None
            }
            Decl::Fixity(_) | Decl::Open(_) => open,
        }
    }

    fn leaf(&mut self, leaf: &antt_elab::cst::UseLeaf) {
        let (text, tokens) = (&self.parsed.text, &self.parsed.tokens);
        let is_glob = leaf.glob(text, tokens);
        let mut path: Vec<(Box<str>, Place)> = Vec::new();
        for token in leaf.groups.iter().chain([&leaf.path]) {
            let span = tokens.span(*token);
            path.extend(segments(text, span).map(|it| (it.text.into(), place(it.span))));
        }
        if is_glob && path.last().is_some_and(|it| &*it.0 == "*") {
            path.pop();
        }
        self.found.uses.push(Use {
            path,
            is_glob,
            alias: leaf.alias.map(|it| (self.name(it), self.at(it))),
            is_rooted: leaf.rooted(text, tokens),
            is_public: leaf.public,
        });
    }
}

/// Gives the comment lines immediately before `start`. If there is an empty line between them, the
/// result is empty.
fn docs_above(source: &str, start: u32) -> Option<Place> {
    let line = source[..start as usize].rfind('\n').map_or(0, |it| it + 1);
    let mut from = line;
    while from > 0 {
        let above = source[..from - 1].rfind('\n').map_or(0, |it| it + 1);
        let text = source[above..from - 1].trim_start();
        if !text.starts_with("--") {
            break;
        }
        from = above;
    }
    (from < line).then(|| from as u32..(line - 1) as u32)
}

/// Gives the text of a comment as Markdown.
pub fn comment(text: &str) -> String {
    let line = |line: &str| {
        let line = line.trim_start().trim_start_matches('-');
        line.strip_prefix(' ').unwrap_or(line).to_owned()
    };
    text.lines().map(line).collect::<Vec<_>>().join("\n")
}
