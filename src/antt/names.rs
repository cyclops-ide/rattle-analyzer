//! This module gives the meaning of each name in one AnTT text, from that text only.
//!
//! AnTT resolves a name before it knows a type. Thus this module does not elaborate the text. A
//! field after a dot is different: this module gives only its name.

use antt_elab::cst::{
    AnnotatedPat, Binder, Cof, ConDecl, Cst, Decl, DeclId, Dim, Expr, ExprId, FieldDecl, Item,
    LamBinder, LetLhs, Level, LevelParams, Line, RecField, Stmt, TypedBinder,
};
use antt_elab::token::{TokIx, TokKind, Tokens, segments};

use super::syntax::{Parsed, Place, place};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Meaning {
    /// A variable. The position is that of its binder. The binder also has an entry, with its
    /// position.
    Local(Place),
    /// A variable of the code around the text, by its number.
    Outer(u32),
    /// The name of a level or of a dimension. It has no type.
    Level(Place),
    /// The name of a declaration, at the declaration or at a clause.
    Declared(Box<str>),
    /// A name from the scope of the module, or the start of a path: `specs`, and then
    /// `specs.IsDone`.
    Scope(Vec<Box<str>>),
    /// `.f` after a value, or a label of a record.
    Field(Box<str>),
    /// A name of a `use` line or a `mod` line. It has the number of the line in the outline, and
    /// the length of the path to this name.
    Use(u32, u32),
    Alias(u32),
    Child(u32),
}

#[derive(Clone, Debug)]
pub struct Name {
    pub at: Place,
    pub meaning: Meaning,
}

/// The data about other names that this module gets from its caller.
pub trait Known {
    /// Tells if a name in a pattern is a constructor. A constructor is not a binder.
    fn is_constructor(&self, name: &str) -> bool;
    /// Tells if a word is a part of an operator. For example, `∷` is a part of `◌∷◌`.
    fn is_part(&self, name: &str) -> bool;
}

pub struct Walk<'a> {
    text: &'a str,
    tokens: &'a Tokens,
    tree: &'a Cst,
    known: &'a dyn Known,
    scope: Vec<(Box<str>, Meaning)>,
    pub names: Vec<Name>,
}

pub fn names(parsed: &Parsed, outline: &super::syntax::Outline, known: &dyn Known) -> Vec<Name> {
    let mut walk = Walk {
        text: &parsed.text,
        tokens: &parsed.tokens,
        tree: &parsed.tree,
        known,
        scope: Vec::new(),
        names: Vec::new(),
    };
    // The line of the header binds its parameters for the full file.
    if let Some(Decl::Module { levels, params, .. }) = parsed.tree.module_line() {
        walk.levels(levels.as_ref());
        walk.telescope(params);
    }
    walk.block(&parsed.tree.file);
    let mut names = walk.names;
    for (at, line) in outline.uses.iter().enumerate() {
        names.extend(
            line.path
                .iter()
                .enumerate()
                .map(|(depth, (_, place))| Name {
                    at: place.clone(),
                    meaning: Meaning::Use(at as u32, depth as u32),
                }),
        );
        names.extend(line.alias.iter().map(|(_, place)| Name {
            at: place.clone(),
            meaning: Meaning::Alias(at as u32),
        }));
    }
    names.extend(outline.children.iter().enumerate().map(|(at, child)| Name {
        at: child.at.clone(),
        meaning: Meaning::Child(at as u32),
    }));
    names.sort_by_key(|name| (name.at.start, name.at.end));
    // The text writes the paths of one group one time, but each name of the group has them.
    names.dedup_by(|a, b| a.at == b.at);
    names
}

/// Gives the names of one term. `scope` is the scope at its start.
pub fn names_of_term(
    parsed: &Parsed,
    scope: Vec<(Box<str>, Meaning)>,
    known: &dyn Known,
) -> Vec<Name> {
    let mut walk = Walk {
        text: &parsed.text,
        tokens: &parsed.tokens,
        tree: &parsed.tree,
        known,
        scope,
        names: Vec::new(),
    };
    for decl in &parsed.tree.file {
        if let Decl::Def { body, .. } = parsed.tree.decl(*decl) {
            walk.expr(*body);
        }
    }
    let mut names = walk.names;
    names.sort_by_key(|name| (name.at.start, name.at.end));
    names
}

impl Walk<'_> {
    fn at(&self, token: TokIx) -> Place {
        place(self.tokens.span(token))
    }

    fn text(&self, token: TokIx) -> Box<str> {
        self.tokens.text(self.text, token).into()
    }

    fn put(&mut self, at: Place, meaning: Meaning) {
        self.names.push(Name { at, meaning });
    }

    fn bind(&mut self, token: TokIx) {
        if self.tokens.kind(token) == TokKind::Name && &*self.text(token) != "_" {
            let meaning = Meaning::Local(self.at(token));
            self.put(self.at(token), meaning.clone());
            self.scope.push((self.text(token), meaning));
        }
    }

    fn bind_level(&mut self, token: TokIx) {
        let meaning = Meaning::Level(self.at(token));
        self.put(self.at(token), meaning.clone());
        self.scope.push((self.text(token), meaning));
    }

    fn levels(&mut self, levels: Option<&LevelParams>) {
        for name in levels.into_iter().flat_map(|it| &it.names) {
            self.bind_level(*name);
        }
        for bound in levels.into_iter().flat_map(|it| &it.bounds) {
            self.level(&bound.least);
        }
    }

    fn within(&mut self, inside: impl FnOnce(&mut Self)) {
        let depth = self.scope.len();
        inside(self);
        self.scope.truncate(depth);
    }

    /// Adds a name in a term or a type. `a.b.c` gives one name for each of its parts.
    fn used(&mut self, token: TokIx) {
        let span = self.tokens.span(token);
        let parts: Vec<(Box<str>, Place)> = segments(self.text, span)
            .map(|it| (it.text.into(), place(it.span)))
            .collect();
        let Some((first, at)) = parts.first() else {
            return;
        };
        let local = self
            .scope
            .iter()
            .rev()
            .find(|(name, _)| name == first || super::library::is_part(name, first))
            .map(|(_, meaning)| meaning.clone());
        match local {
            Some(meaning) => {
                self.put(at.clone(), meaning);
                for (name, at) in &parts[1..] {
                    self.put(at.clone(), Meaning::Field(name.clone()));
                }
            }
            None => {
                for depth in 1..=parts.len() {
                    let path = parts[..depth].iter().map(|it| it.0.clone()).collect();
                    self.put(parts[depth - 1].1.clone(), Meaning::Scope(path));
                }
            }
        }
    }

    fn field(&mut self, token: TokIx) {
        let at = self.at(token);
        let name = self.text(token);
        let (name, at) = match name.strip_prefix('.') {
            Some(name) => (name.into(), at.start + 1..at.end),
            None => (name, at),
        };
        self.put(at, Meaning::Field(name));
    }

    fn block(&mut self, decls: &[DeclId]) {
        self.within(|walk| walk.declarations(decls));
    }

    /// The levels of a signature are also in the scope of its clauses.
    fn declarations(&mut self, decls: &[DeclId]) {
        let mut levels: Option<&LevelParams> = None;
        for decl in decls {
            let mut id = *decl;
            while let Decl::Marked { inner, .. } = self.tree.decl(id) {
                id = *inner;
            }
            match self.tree.decl(id) {
                Decl::Sig { levels: own, .. } => levels = own.as_ref(),
                Decl::Def { .. } | Decl::Unfolding { .. } => {}
                _ => levels = None,
            }
            self.within(|walk| {
                if matches!(walk.tree.decl(id), Decl::Def { .. }) {
                    for name in levels.into_iter().flat_map(|it| &it.names) {
                        let meaning = Meaning::Level(walk.at(*name));
                        walk.scope.push((walk.text(*name), meaning));
                    }
                }
                walk.declaration(*decl);
            });
            // The names of an `open` line are in the scope of the subsequent declarations.
            if let Decl::Open(open) = self.tree.decl(id) {
                for item in &open.using.items {
                    let bound = item.local();
                    self.scope
                        .push((self.text(bound), Meaning::Local(self.at(bound))));
                }
            }
        }
    }

    fn declaration(&mut self, id: DeclId) {
        let tree = self.tree;
        match tree.decl(id) {
            Decl::Marked { inner, .. } => self.declaration(*inner),
            Decl::Sig {
                name, levels, ty, ..
            } => {
                self.declared(*name);
                self.within(|walk| {
                    walk.levels(levels.as_ref());
                    walk.expr(*ty);
                });
            }
            Decl::Def { lhs, body, wh, .. } => self.within(|walk| {
                walk.head(*lhs);
                // In this clause, a declaration in `where` replaces a declaration of the file with
                // the same name.
                if let Some(block) = wh {
                    for token in tree_declares(tree, &block.items) {
                        let meaning = Meaning::Local(walk.at(token));
                        walk.scope.push((walk.text(token), meaning));
                    }
                    walk.block(&block.items);
                }
                walk.expr(*body);
            }),
            Decl::Data(data) => {
                self.declared(data.name);
                self.within(|walk| {
                    walk.levels(data.levels.as_ref());
                    walk.telescope(&data.params);
                    walk.expr(data.ty);
                    for constructor in &data.cons.items {
                        if let ConDecl::Con { names, ty, .. } = constructor {
                            for name in names {
                                walk.declared(*name);
                            }
                            walk.expr(*ty);
                        }
                    }
                });
            }
            Decl::Record(record) => {
                self.declared(record.name);
                self.within(|walk| {
                    walk.levels(record.levels.as_ref());
                    walk.telescope(&record.params);
                    walk.expr(record.ty);
                    for field in &record.fields.items {
                        if let FieldDecl::Field {
                            name, alias, ty, ..
                        } = field
                        {
                            walk.expr(*ty);
                            walk.declared(*name);
                            match alias {
                                Some((_, alias)) => walk.bind(*alias),
                                // In the subsequent fields, the name of a field refers to that
                                // field.
                                None => walk
                                    .scope
                                    .push((walk.text(*name), Meaning::Local(walk.at(*name)))),
                            }
                        }
                    }
                });
            }
            Decl::Mutual(body) => {
                self.declarations(&body.items);
            }
            Decl::Module {
                underscore,
                name,
                levels,
                params,
                body,
                ..
            } => {
                // A header without the underscore is the header of the file. Its declarations are
                // declarations of the file. If an import comes before the header, they are in the
                // header.
                if let Some(name) = name.filter(|_| underscore.is_some()) {
                    self.declared(name);
                }
                self.within(|walk| {
                    walk.levels(levels.as_ref());
                    walk.telescope(params);
                    walk.declarations(&body.items);
                });
            }
            Decl::Open(open) => {
                self.expr(open.value);
                for item in &open.using.items {
                    self.field(item.name);
                    let bound = item.local();
                    let meaning = Meaning::Local(self.at(bound));
                    if item.alias.is_some() {
                        self.put(self.at(bound), meaning);
                    }
                }
            }
            Decl::Ruleset { name, list, .. } => {
                self.declared(*name);
                self.expr(*list);
            }
            Decl::Unfolding { names, .. } => {
                for name in names {
                    self.used(*name);
                }
            }
            Decl::Bundle { name, names, .. } => {
                self.declared(*name);
                for name in names {
                    self.used(*name);
                }
            }
            Decl::Fixity(fixity) => {
                for name in &fixity.names {
                    self.used(*name);
                }
            }
            Decl::Use(_) | Decl::Mod { .. } => {}
        }
    }

    fn declared(&mut self, token: TokIx) {
        let name = self.text(token);
        // A name in a `where` block is only for its clause.
        let meaning = match self.scope.iter().rev().find(|(it, _)| *it == name) {
            Some((_, Meaning::Local(at))) if *at == self.at(token) => Meaning::Local(at.clone()),
            _ => Meaning::Declared(name),
        };
        self.put(self.at(token), meaning);
    }

    /// Reads the left side of a clause: the function and its patterns.
    fn head(&mut self, lhs: ExprId) {
        let tree = self.tree;
        let Expr::Seq(items) = tree.expr(lhs) else {
            return self.pattern(lhs);
        };
        // The left side is `f x y`, or `x + y` if `+` is a part of an operator. A constructor in it
        // has parentheses.
        let infix = items.iter().skip(1).find_map(|item| match item {
            Item::Name(token) => {
                let name = self.text(*token);
                (self.is_operator(&name) && !self.known.is_constructor(&name)).then_some(*token)
            }
            _ => None,
        });
        for (at, item) in items.iter().enumerate() {
            match item {
                Item::Name(token) | Item::QName(token)
                    if Some(*token) == infix || (at == 0 && infix.is_none()) =>
                {
                    let name = self.text(*token);
                    let meaning = match self.scope.iter().rev().find(|(it, _)| *it == name) {
                        Some((_, Meaning::Local(at))) => Meaning::Local(at.clone()),
                        _ => Meaning::Declared(name),
                    };
                    self.put(self.at(*token), meaning);
                }
                item => self.pattern_item(item),
            }
        }
    }

    fn is_operator(&self, name: &str) -> bool {
        name.chars()
            .all(|it| !it.is_alphanumeric() && !"_'".contains(it))
            || self.known.is_part(name)
    }

    fn pattern(&mut self, pattern: ExprId) {
        let tree = self.tree;
        match tree.expr(pattern) {
            Expr::Seq(items) => {
                for item in items {
                    self.pattern_item(item);
                }
            }
            // In `(c → ih)`, `c` is a function field of a constructor, and `ih` is the result of
            // the induction for it.
            Expr::Arrow { dom, cod, .. } => {
                self.pattern(*dom);
                self.pattern(*cod);
            }
            _ => self.expr(pattern),
        }
    }

    fn pattern_item(&mut self, item: &Item) {
        match item {
            Item::Name(token) => {
                let name = self.text(*token);
                if self.known.is_constructor(&name) || self.is_operator(&name) {
                    self.used(*token);
                } else {
                    self.bind(*token);
                }
            }
            Item::Paren { inner, .. } => self.pattern(*inner),
            Item::Tuple { elems, .. } | Item::List { elems, .. } => {
                for elem in elems {
                    self.pattern(*elem);
                }
            }
            Item::NamedArg { name, val, .. } => {
                self.field(*name);
                self.pattern(*val);
            }
            Item::InstancePun { name, .. } => self.bind(*name),
            Item::Levels { levels, .. } => {
                for level in levels {
                    match level {
                        Level::Var(token) => self.bind(*token),
                        level => self.level(level),
                    }
                }
            }
            Item::RecordLit { fields, .. } => {
                for field in fields {
                    self.field(field.name);
                    self.pattern(field.val);
                }
            }
            item => self.item(item),
        }
    }

    fn telescope(&mut self, binders: &[Binder]) {
        for binder in binders {
            match binder {
                Binder::Typed(typed) | Binder::Implicit(typed) => self.typed(typed),
                Binder::Cof { cof, .. } => self.cof(cof),
            }
        }
    }

    fn typed(&mut self, binder: &TypedBinder) {
        self.expr(binder.ty);
        for name in &binder.names {
            self.bind(*name);
        }
    }

    fn lambda(&mut self, binder: &LamBinder) {
        match binder {
            LamBinder::Name(token) => self.bind(*token),
            LamBinder::Underscore(_) => {}
            LamBinder::Implicit { name, rename, .. } => match rename {
                Some((_, renamed)) => {
                    self.field(*name);
                    self.bind(*renamed);
                }
                None => self.bind(*name),
            },
            LamBinder::Typed(typed) => self.typed(typed),
            LamBinder::Tuple { elems, .. } => {
                for elem in elems {
                    self.pattern(*elem);
                }
            }
            LamBinder::Record { fields, .. } => self.record_pattern(fields),
            LamBinder::Annotated { pat, ty, .. } => {
                self.expr(*ty);
                if let AnnotatedPat::Record { fields, .. } = pat {
                    self.record_pattern(fields);
                } else {
                    for part in pat.parts() {
                        self.pattern(part);
                    }
                }
            }
        }
    }

    fn record_pattern(&mut self, fields: &[RecField]) {
        for field in fields {
            self.field(field.name);
            self.pattern(field.val);
        }
    }

    fn let_lhs(&mut self, lhs: &LetLhs) {
        match lhs {
            LetLhs::Name(token) | LetLhs::Instance(token) => self.bind(*token),
            LetLhs::Tuple { elems, .. } => {
                for elem in elems {
                    self.pattern(*elem);
                }
            }
            LetLhs::Record { fields, .. } => self.record_pattern(fields),
        }
    }

    fn expr(&mut self, expr: ExprId) {
        let tree = self.tree;
        match tree.expr(expr) {
            Expr::Seq(items) => self.items(items),
            Expr::Lam { binders, body, .. } => self.within(|walk| {
                for binder in binders {
                    walk.lambda(binder);
                }
                walk.expr(*body);
            }),
            Expr::Let {
                lhs, ty, val, body, ..
            } => self.within(|walk| {
                if let Some((_, ty)) = ty {
                    walk.expr(*ty);
                }
                walk.expr(*val);
                walk.let_lhs(lhs);
                walk.expr(*body);
            }),
            Expr::Unfold { names, body, .. } => {
                for name in names {
                    self.used(*name);
                }
                self.expr(*body);
            }
            Expr::Do(block) => self.within(|walk| {
                for statement in &block.items {
                    match statement {
                        Stmt::Bind { binder, val, .. } => {
                            walk.expr(*val);
                            walk.lambda(binder);
                        }
                        Stmt::Let { lhs, ty, val, .. } => {
                            if let Some((_, ty)) = ty {
                                walk.expr(*ty);
                            }
                            walk.expr(*val);
                            walk.let_lhs(lhs);
                        }
                        Stmt::Expr(expr) => walk.expr(*expr),
                    }
                }
            }),
            Expr::Pi { binders, cod, .. } => self.within(|walk| {
                walk.telescope(binders);
                walk.expr(*cod);
            }),
            Expr::Arrow { dom, cod, .. } => {
                self.expr(*dom);
                self.expr(*cod);
            }
        }
    }

    /// Reads a sequence. In it, `(x : A) ×` binds `x` for the subsequent terms.
    fn items(&mut self, items: &[Item]) {
        self.within(|walk| {
            for item in items {
                match item {
                    Item::SigmaBinder { binder, .. } => walk.typed(binder),
                    item => walk.item(item),
                }
            }
        });
    }

    fn item(&mut self, item: &Item) {
        match item {
            Item::Name(token) | Item::QName(token) => self.used(*token),
            Item::Proj(token) => self.field(*token),
            Item::Paren { inner, .. } | Item::Action { inner, .. } | Item::Tail(inner) => {
                self.expr(*inner)
            }
            Item::HoleFilled { inner, .. } => {
                if let Some(inner) = inner {
                    self.expr(*inner);
                }
            }
            Item::Tuple { elems, .. } | Item::List { elems, .. } => {
                for elem in elems {
                    self.expr(*elem);
                }
            }
            Item::CofParen { cof, .. } | Item::CofBrack { cof, .. } => self.cof(cof),
            Item::Sys(system) => {
                for face in &system.faces {
                    self.cof(&face.cof);
                    self.expr(face.body);
                }
            }
            Item::NamedArg { name, val, .. } => {
                self.field(*name);
                self.expr(*val);
            }
            Item::Levels { levels, .. } => {
                for level in levels {
                    self.level(level);
                }
            }
            Item::InstancePun { name, .. } => self.used(*name),
            Item::RecordLit { fields, .. } => self.fields(fields),
            Item::RecordUpdate { of, fields, .. } => {
                self.expr(*of);
                self.fields(fields);
            }
            Item::RecTy { fields, .. } => self.within(|walk| {
                for field in fields {
                    walk.expr(field.val);
                    walk.bind(field.binder());
                }
            }),
            Item::Type { level, .. } => self.level(level),
            Item::SigmaBinder { binder, .. } => self.typed(binder),
            Item::Coe {
                r, s, line, body, ..
            } => {
                self.expr(*r);
                self.expr(*s);
                self.line(line);
                self.expr(*body);
            }
            Item::Hcom {
                r, s, cap, tubes, ..
            } => {
                self.expr(*r);
                self.expr(*s);
                self.expr(*cap);
                self.tubes(tubes);
            }
            Item::Com {
                r,
                s,
                line,
                cap,
                tubes,
                ..
            } => {
                self.expr(*r);
                self.expr(*s);
                self.line(line);
                self.expr(*cap);
                self.tubes(tubes);
            }
            Item::Elim {
                scrut,
                motives,
                cases,
                ..
            } => {
                if let Some(scrut) = scrut {
                    self.expr(*scrut);
                }
                for motive in motives.iter().flat_map(|it| &it.1) {
                    self.within(|walk| walk.expr(*motive));
                }
                for case in &cases.cases {
                    self.within(|walk| {
                        walk.pattern(case.lhs);
                        walk.expr(case.body);
                    });
                }
            }
            Item::Numeral(_)
            | Item::Text(_)
            | Item::Underscore(_)
            | Item::Hole(_)
            | Item::Syntax { .. }
            | Item::Times(_)
            | Item::I(_)
            | Item::F(_) => {}
        }
    }

    fn fields(&mut self, fields: &[RecField]) {
        for field in fields {
            self.field(field.name);
            self.expr(field.val);
        }
    }

    fn line(&mut self, line: &Line) {
        self.within(|walk| {
            walk.bind_level(line.name);
            walk.expr(line.body);
        });
    }

    fn tubes(&mut self, tubes: &antt_elab::cst::Tubes) {
        for tube in &tubes.tubes {
            self.cof(&tube.cof);
            self.within(|walk| {
                walk.bind_level(tube.name);
                walk.expr(tube.body);
            });
        }
    }

    fn cof(&mut self, cof: &Cof) {
        match cof {
            Cof::Eq(a, _, b) => {
                for dim in [a, b] {
                    if let Dim::Var(token) = dim {
                        self.used(*token);
                    }
                }
            }
            Cof::Joined(a, _, b) => {
                self.cof(a);
                self.cof(b);
            }
            Cof::Forall { name, body, .. } => self.within(|walk| {
                walk.bind_level(*name);
                walk.cof(body);
            }),
            Cof::Paren { inner, .. } => self.cof(inner),
            Cof::Var(token) => self.used(*token),
        }
    }

    fn level(&mut self, level: &Level) {
        match level {
            Level::Num(_) => {}
            Level::Var(token) => {
                if self.tokens.kind(*token) == TokKind::Name {
                    self.used(*token);
                }
            }
            Level::Plus(inner, ..) => self.level(inner),
            Level::Max(a, _, b) => {
                self.level(a);
                self.level(b);
            }
            Level::Paren { inner, .. } => self.level(inner),
        }
    }
}

fn tree_declares(tree: &Cst, decls: &[DeclId]) -> Vec<TokIx> {
    let mut found = Vec::new();
    for decl in decls {
        match tree.decl(*decl) {
            Decl::Marked { inner, .. } => found.extend(tree_declares(tree, &[*inner])),
            Decl::Sig { name, .. } | Decl::Ruleset { name, .. } | Decl::Bundle { name, .. } => {
                found.push(*name)
            }
            Decl::Mutual(body) => found.extend(tree_declares(tree, &body.items)),
            Decl::Module {
                body, name: None, ..
            } => found.extend(tree_declares(tree, &body.items)),
            _ => {}
        }
    }
    found
}
