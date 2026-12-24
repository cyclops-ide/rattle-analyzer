//! This module finds the AnTT text of a Rattle file: its clauses, its ghost code and its imports.

use std::ops::Range;

use crate::antt::syntax::{self, Outline, Parsed};
use crate::lexer::{CONTEXTUAL_CLAUSES, Kind, Token, lex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// `ghost { from a.b use c }`
    Import,
    /// The term of a clause or of a proof, or the type or the value of ghost code.
    Term,
}

#[derive(Clone, Debug)]
pub struct Clause {
    /// The word that starts the clause, for example `requires`.
    pub keyword: Range<u32>,
    /// The name of a clause or of ghost code.
    pub name: Option<Range<u32>>,
    /// The words of Rattle before the braces: the keyword and `io`.
    pub words: Vec<Range<u32>>,
    /// The full clause, from the keyword to the last brace.
    pub whole: Range<u32>,
    /// The text between the braces.
    pub text: Range<u32>,
    pub role: Role,
}

const CLAUSES: [&str; 3] = ["requires", "ensures", "ghost"];

fn is_keyword(word: &str) -> bool {
    CLAUSES.contains(&word)
        || CONTEXTUAL_CLAUSES.contains(&word)
        || matches!(word, "prove" | "invariant" | "decreases" | "for")
}

pub fn clauses(source: &str) -> Vec<Clause> {
    let tokens = lex(source);
    let word = |at: usize| match tokens.get(at) {
        Some(Token {
            kind: Kind::Ident,
            start,
            end,
        }) => &source[*start as usize..*end as usize],
        _ => "",
    };
    let place = |at: usize| tokens[at].start..tokens[at].end;
    let mut found = Vec::new();
    for (at, token) in tokens
        .iter()
        .enumerate()
        .filter(|it| it.1.kind == Kind::Antt)
    {
        let is_closed = token.end > token.start + 1 && source[token.range()].ends_with('}');
        let text = token.start + 1..token.end - u32::from(is_closed);
        let limit = at.saturating_sub(8);
        let first = (limit..at)
            .rev()
            .take_while(|it| {
                !matches!(
                    tokens[*it].kind,
                    Kind::Antt | Kind::Punct(b';' | b'{' | b'}')
                )
            })
            .find(|it| is_keyword(word(*it)));
        // The value of a ghost member comes after its type: `ghost size: { ℕ } = { limit }`.
        let value_of = || {
            let equals = at
                .checked_sub(1)
                .filter(|it| tokens[*it].kind == Kind::Punct(b'='))?;
            (equals.checked_sub(1)?..equals).find(|it| tokens[*it].kind == Kind::Antt)?;
            (equals.saturating_sub(8)..equals)
                .rev()
                .find(|it| word(*it) == "ghost")
        };
        let Some(first) = first.or_else(value_of) else {
            continue;
        };
        let keyword = word(first);
        let inside = source[text.start as usize..text.end as usize].trim_start();
        let starts_import = ["from ", "from\n", "use ", "pub ", "open ", "mod "]
            .iter()
            .any(|it| inside.starts_with(it));
        let role = if keyword == "ghost" && first + 1 == at && starts_import {
            Role::Import
        } else {
            Role::Term
        };
        let words: Vec<usize> = (first..at).filter(|it| !word(*it).is_empty()).collect();
        let is_io = |it: &usize| word(*it) == "io" && !matches!(keyword, "ghost" | "prove");
        // `ghost name`, `requires name`, `requires io name`
        let name = words
            .iter()
            .skip(1)
            .find(|it| !is_io(it) && first + 6 > **it)
            .map(|it| place(*it));
        found.push(Clause {
            keyword: place(first),
            name: name.filter(|_| role == Role::Term && keyword != "prove"),
            words: std::iter::once(first)
                .chain(words.iter().copied().filter(is_io))
                .map(place)
                .collect(),
            whole: tokens[first].start..token.end,
            text,
            role,
        });
    }
    found
}

/// The text before a term. With it, the parser of AnTT reads the term as the body of a definition.
const HEAD: &str = "x = ";

/// Parses the text of a clause as AnTT. The second result is the length of [`HEAD`].
pub fn parse_term(source: &str, clause: &Clause) -> (Parsed, u32) {
    let text = &source[clause.text.start as usize..clause.text.end as usize];
    // A line without indentation is the end of the definition.
    let mut term = String::with_capacity(text.len() + HEAD.len());
    term.push_str(HEAD);
    term.push_str(text);
    let parsed = syntax::parse(&term);
    (parsed, HEAD.len() as u32)
}

/// Changes a range in the text of [`parse_term`] into a range in the source.
pub fn term_to_source(clause: &Clause, range: &Range<u32>) -> Range<u32> {
    let shift = clause.text.start as i64 - HEAD.len() as i64;
    (range.start as i64 + shift) as u32..(range.end as i64 + shift) as u32
}

/// Gives the imports of a `ghost` block, with ranges in the source.
pub fn import(source: &str, clause: &Clause) -> Outline {
    let text = &source[clause.text.start as usize..clause.text.end as usize];
    // AnTT accepts only an import without indentation. Thus the function removes the white space
    // before it.
    let lead = (text.len() - text.trim_start().len()) as u32;
    let mut outline = syntax::outline(text.trim_start());
    let shift = clause.text.start + lead;
    let moved = |range: &mut Range<u32>| *range = range.start + shift..range.end + shift;
    for line in &mut outline.uses {
        line.path.iter_mut().for_each(|it| moved(&mut it.1));
        line.alias.iter_mut().for_each(|it| moved(&mut it.1));
    }
    outline.problems.iter_mut().for_each(|it| moved(&mut it.at));
    outline
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(source: &str) -> Vec<(String, Option<String>, String, Role)> {
        let text = |range: &Range<u32>| source[range.start as usize..range.end as usize].to_owned();
        clauses(source)
            .iter()
            .map(|it| {
                (
                    text(&it.keyword),
                    it.name.as_ref().map(text),
                    text(&it.text).trim().to_owned(),
                    it.role,
                )
            })
            .collect()
    }

    #[test]
    fn finds_each_form_of_clause() {
        let source = "ghost { from std.List use map };
pub fn halves(n: u8) -> (u8, u8)
    requires small { n < 100 }
    ensures io { length io.new ≡ 1 }
    ensures* { specs.bytes_at place size }
    ghost limit: { ℕ }
    panics_only_if { ⊥ }
{ prove! { n ≡ n }; f(n) }
pub struct Small { value: u8, ghost is_small: { IsSmall value }, }
trait Measured { ghost size: { ℕ } = { limit }; }";
        let expected = [
            ("ghost", None, "from std.List use map", Role::Import),
            ("requires", Some("small"), "n < 100", Role::Term),
            ("ensures", None, "length io.new ≡ 1", Role::Term),
            ("ensures", None, "specs.bytes_at place size", Role::Term),
            ("ghost", Some("limit"), "ℕ", Role::Term),
            ("panics_only_if", None, "⊥", Role::Term),
            ("prove", None, "n ≡ n", Role::Term),
            ("ghost", Some("is_small"), "IsSmall value", Role::Term),
            ("ghost", Some("size"), "ℕ", Role::Term),
            ("ghost", Some("size"), "limit", Role::Term),
        ];
        let expected: Vec<_> = expected
            .iter()
            .map(|it| {
                (
                    it.0.to_owned(),
                    it.1.map(str::to_owned),
                    it.2.to_owned(),
                    it.3,
                )
            })
            .collect();
        assert_eq!(read(source), expected);
    }

    #[test]
    fn reads_a_clause_that_no_brace_closes() {
        for text in ["", " n →", " { n }", " a ×"] {
            let source = format!("fn f() requires {{{text}");
            let found = &clauses(&source)[0];
            assert_eq!(found.whole.end as usize, source.len());
            let inside = &source[found.text.start as usize..found.text.end as usize];
            assert!(text.starts_with(inside), "{inside}");
        }
    }

    #[test]
    fn places_of_a_term_are_the_sources() {
        let source = "fn f(n: u8) requires { n < limit } {}";
        let clause = &clauses(source)[0];
        let (parsed, _) = parse_term(source, clause);
        assert!(parsed.problems.is_empty());
        let at = parsed.text.find("limit").unwrap() as u32;
        let place = term_to_source(clause, &(at..at + 5));
        assert_eq!(&source[place.start as usize..place.end as usize], "limit");
    }
}
