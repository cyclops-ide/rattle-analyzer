//! This module gives the documentation that an editor shows for a name.

use std::path::Path;

use ide::{Cancellable, FileRange, HoverConfig, HoverDocFormat, RaFixtureConfig, SubstTyLen};

use super::clause::{self, WORDS};
use super::navigate::{self, Found};
use super::symbols::head_end;
use super::world::{Target, Text, World, span, text_range};
use crate::antt::library::{FileAt, Thing};
use crate::antt::names::Meaning;
use crate::antt::syntax::{self, Place};
use crate::clauses::clauses;
use crate::host::File;
use crate::lexer;

const CONFIG: HoverConfig<'_> = HoverConfig {
    links_in_hover: true,
    memory_layout: None,
    documentation: true,
    keywords: false,
    format: HoverDocFormat::Markdown,
    max_trait_assoc_items_count: None,
    max_fields_count: Some(5),
    max_enum_variants_count: Some(5),
    max_subst_ty_len: SubstTyLen::Unlimited,
    show_drop_glue: false,
    ra_fixture: RaFixtureConfig::default(),
};

/// The Markdown text, and the range of its name.
pub struct Shown {
    pub text: String,
    pub at: Option<Place>,
}

pub fn hover(world: &World, path: &Path, offset: u32) -> Cancellable<Option<Shown>> {
    let shown = match navigate::find(world, path, offset)? {
        Found::Code(position) => {
            let file = world.files.get(position.file_id);
            let Some((text, range)) = code(world, position.file_id, u32::from(position.offset))?
            else {
                return Ok(None);
            };
            Shown {
                text,
                at: file.view.exact_to_source(range),
            }
        }
        Found::Thing(thing, at) => match thing_text(world, &thing)? {
            Some(text) => Shown { text, at: Some(at) },
            None => return Ok(None),
        },
        Found::Local(target, at) => match local(world, path, &target, &at)? {
            Some(text) => Shown { text, at: Some(at) },
            None => return Ok(None),
        },
        Found::Field(targets, at) => {
            let mut texts: Vec<String> = Vec::new();
            for target in targets.iter().take(3) {
                texts.extend(target_text(world, target)?.filter(|it| !texts.contains(it)));
            }
            if texts.is_empty() {
                return Ok(None);
            }
            Shown {
                text: texts.join("\n\n---\n\n"),
                at: Some(at),
            }
        }
        Found::Nothing => return word(world, path, offset),
    };
    Ok(Some(shown))
}

/// Describes `result`, `io` and the other names that no text declares.
fn word(world: &World, path: &Path, offset: u32) -> Cancellable<Option<Shown>> {
    let Some(Text::Code(id, file)) = world.text(path) else {
        return Ok(None);
    };
    let Some(clause) = clause::clause_at(file, offset) else {
        return Ok(None);
    };
    let read = clause::read(world, id, file, &clauses(&file.source), &clause)?;
    let Some(name) = read
        .name_at(offset)
        .filter(|it| matches!(it.meaning, Meaning::Outer(_)))
    else {
        return Ok(None);
    };
    let written = clause::text_of(file, &name.at);
    Ok(WORDS.iter().find(|it| it.0 == written).map(|it| Shown {
        text: format!("```antt\n{written}\n```\n\n---\n\n{}", it.1),
        at: Some(name.at.clone()),
    }))
}

/// Gives the hover of rust-analyzer, with the contract of a function after its signature.
fn code(
    world: &World,
    id: vfs::FileId,
    offset: u32,
) -> Cancellable<Option<(String, std::ops::Range<u32>)>> {
    let range = FileRange {
        file_id: id,
        range: text_range(&(offset..offset)),
    };
    let Some(found) = world.analysis.hover(&CONFIG, range)? else {
        return Ok(None);
    };
    let mut text = rattle(found.info.markup.as_str());
    let position = ide::FilePosition {
        file_id: id,
        offset: offset.into(),
    };
    let config = ide::GotoDefinitionConfig {
        ra_fixture: RaFixtureConfig::default(),
    };
    let targets = world
        .analysis
        .goto_definition(position, &config)?
        .map(|it| world.targets(&it.info))
        .unwrap_or_default();
    if let [target] = targets.as_slice()
        && let Some(contract) = contract_of(world, target)
    {
        let proofs = proofs_line(world, target)?;
        let block = format!("```rattle\n{contract}\n```{proofs}");
        text = after_signature(&text, &block);
    }
    Ok(Some((text, span(found.range))))
}

/// Removes the text that only the view has.
pub fn rattle(text: &str) -> String {
    text.trim()
        .replace("```rust\n", "```rattle\n")
        .replace(crate::translate::DIALECT_SUFFIX, "")
        .replace("rust_shims::dialect::", "")
        .replace("rust_shims::", "")
}

/// Adds a block after the last code block at the start of a hover.
fn after_signature(text: &str, block: &str) -> String {
    let mut end = 0;
    let mut rest = text;
    while rest.starts_with("```")
        && let Some(close) = rest[3..].find("\n```").map(|it| it + 3 + 4)
    {
        end = text.len() - rest.len() + close;
        rest = rest[close..].trim_start();
    }
    format!("{}\n\n{block}{}", &text[..end], &text[end..])
}

/// Gives the clauses of the function with its name at a target.
fn contract_of(world: &World, target: &Target) -> Option<String> {
    let Some(Text::Code(_, file)) = world.text(&target.path) else {
        return None;
    };
    contract(file, target).map(|it| it.0)
}

/// Gives the clauses in the head of a function, and the start of the first clause.
pub fn contract(file: &File, target: &Target) -> Option<(String, Place)> {
    if file.site.is_rust || target.name.start >= target.name.end {
        return None;
    }
    let before = file.source[..target.name.start as usize].trim_end();
    if !before.ends_with("fn") {
        return None;
    }
    let body = body_start(&file.source, target.name.end, target.whole.end);
    let own: Vec<_> = clauses(&file.source)
        .into_iter()
        .filter(|it| target.name.end <= it.whole.start && it.whole.end <= body)
        .collect();
    let head = head_end(&file.source, target.name.end, body);
    let own: Vec<_> = own
        .into_iter()
        .filter(|it| it.whole.start >= head)
        .collect();
    let place = own.first()?.whole.start..own.last()?.whole.end;
    Some((
        own.iter()
            .map(|it| dedented(&file.source, &it.whole))
            .collect::<Vec<_>>()
            .join("\n"),
        place,
    ))
}

fn body_start(source: &str, start: u32, end: u32) -> u32 {
    let mut depth = 0i32;
    for token in lexer::lex(&source[start as usize..end as usize]) {
        match token.kind {
            lexer::Kind::Punct(b'(' | b'[') => depth += 1,
            lexer::Kind::Punct(b')' | b']') => depth -= 1,
            lexer::Kind::Punct(b'{' | b';') if depth == 0 => return start + token.start,
            _ => {}
        }
    }
    end
}

/// Gives a range of a text. The function removes the indentation of the first line from each line
/// after it.
fn dedented(source: &str, place: &Place) -> String {
    let line = source[..place.start as usize]
        .rfind('\n')
        .map_or(0, |it| it + 1);
    let indent = source[line..place.start as usize].len()
        - source[line..place.start as usize].trim_start().len();
    let text = &source[place.start as usize..place.end as usize];
    let strip = |line: &str| {
        let own = line.len() - line.trim_start_matches(' ').len();
        line[own.min(indent)..].to_owned()
    };
    text.lines()
        .enumerate()
        .map(|(at, line)| {
            if at == 0 {
                line.to_owned()
            } else {
                strip(line)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn proofs_line(world: &World, target: &Target) -> Cancellable<String> {
    let proofs = navigate::proofs(world, target)?;
    let link = |it: &Target| {
        let name = world.lines(&it.path, |text, _| {
            text[it.name.start as usize..it.name.end as usize].to_owned()
        })?;
        let place = world.location(&it.path, &it.name)?;
        Some(format!(
            "[`{name}`]({}#L{})",
            place.uri.as_str(),
            place.range.start.line + 1
        ))
    };
    let links: Vec<String> = proofs.iter().take(6).filter_map(link).collect();
    Ok(if links.is_empty() {
        String::new()
    } else {
        format!("\n\nProved by {}", links.join(", "))
    })
}

fn target_text(world: &World, target: &Target) -> Cancellable<Option<String>> {
    match world.text(&target.path) {
        Some(Text::Code(id, file)) => match file.view.to_view(target.name.start) {
            Some(at) if target.name.start < target.name.end => {
                Ok(code(world, id, at)?.map(|it| it.0))
            }
            _ => Ok(None),
        },
        Some(Text::Antt(at)) => {
            let item = world
                .antt
                .file(at)
                .outline
                .items
                .iter()
                .position(|it| it.at == target.name);
            Ok(Some(antt(world, at, item.map(|it| it as u32))))
        }
        None => Ok(None),
    }
}

fn thing_text(world: &World, thing: &Thing) -> Cancellable<Option<String>> {
    Ok(match thing {
        Thing::Item(file, item) => Some(antt(world, *file, Some(*item))),
        Thing::Module(file) => Some(antt(world, *file, None)),
        Thing::Folder(path) => Some(format!("```antt\n{}\n```", path.join("."))),
        Thing::Tactic(name) => crate::antt::tactics::tactic(name)
            .map(|it| format!("```antt\n{}\n```\n\n---\n\n{}", it.0, it.1)),
        Thing::Code {
            krate,
            module,
            name,
        } => {
            let folder = if module.as_ref() == "types" || module.as_ref() == "contracts" {
                ""
            } else {
                "crate."
            };
            let full = format!(
                "Rattle.{krate}.{folder}{module}{}",
                name.as_ref().map_or(String::new(), |it| format!(".{it}"))
            );
            let mut text = format!("```antt\n{full}\n```\n\n{}", generated(module));
            if let Some(target) =
                navigate::target_of(world, thing)?.filter(|it| it.name.start < it.name.end)
                && let Some(code) = target_text(world, &target)?
            {
                text.push_str("\n\n---\n\n");
                text.push_str(&code);
            }
            Some(text)
        }
    })
}

/// Describes the contents of a generated module.
fn generated(module: &str) -> &'static str {
    match module {
        "types" => "The type, as the compiler writes it for AnTT.",
        "needs" => {
            "What the function's proof has to show. The compiler writes it from the contract."
        }
        "given" => {
            "What the function's proof may take as given. The compiler writes it from the contract."
        }
        "contracts" => "The contract, as the compiler writes it for AnTT.",
        _ => "The compiler writes this for AnTT.",
    }
}

fn antt(world: &World, at: FileAt, item: Option<u32>) -> String {
    let file = world.antt.file(at);
    let text = world.antt.read(&file.path).unwrap_or_default();
    let module = world.antt.module_name(at);
    let Some(item) = item.and_then(|it| file.outline.items.get(it as usize)) else {
        // The documentation of a module is the comment at its start.
        let end = text
            .lines()
            .take_while(|it| it.trim_start().starts_with("--"))
            .map(|it| it.len() + 1)
            .sum::<usize>()
            .min(text.len());
        let docs = syntax::comment(&text[..end]);
        return format!(
            "```antt\n{module}\n```{}",
            if docs.trim().is_empty() {
                String::new()
            } else {
                format!("\n\n---\n\n{docs}")
            }
        );
    };
    let mut text_shown = format!(
        "```antt\n{module}\n```\n\n```antt\n{}\n```",
        signature(&text, item)
    );
    if let Some(docs) = &item.docs {
        text_shown.push_str("\n\n---\n\n");
        text_shown.push_str(&syntax::comment(
            &text[docs.start as usize..docs.end as usize],
        ));
    }
    text_shown
}

fn signature(text: &str, item: &syntax::Item) -> String {
    let shown = dedented(text, &item.signature);
    let lines: Vec<&str> = shown.lines().collect();
    if lines.len() > 24 {
        format!("{}\n…", lines[..24].join("\n"))
    } else {
        shown
    }
}

/// Describes a variable with the text of its binder. The binder has the type if the code gives one.
fn local(world: &World, path: &Path, target: &Target, at: &Place) -> Cancellable<Option<String>> {
    if let Some(Text::Code(id, file)) = world.text(&target.path) {
        let in_clause = clause::clause_at(file, target.name.start).is_some();
        if !in_clause {
            // `result` has the type that the function returns.
            let written = world
                .lines(path, |text, _| {
                    text[at.start as usize..at.end as usize].to_owned()
                })
                .unwrap_or_default();
            if written == "result" {
                return Ok(Some(format!(
                    "```rattle\nresult: {}\n```\n\n---\n\nWhat the function returns.",
                    clause::text_of(file, &target.name)
                        .trim_start_matches("->")
                        .trim_start()
                )));
            }
            return Ok(match file.view.to_view(target.name.start) {
                Some(at) => code(world, id, at)?.map(|it| it.0),
                None => Some(format!(
                    "```rattle\n{}\n```",
                    clause::text_of(file, &target.whole)
                )),
            });
        }
    }
    if let Some(bound) = world
        .lines(&target.path, |text, _| binder(text, &target.name))
        .flatten()
    {
        return Ok(Some(format!("```antt\n{bound}\n```")));
    }
    // The text does not give the type. The declaration with the binder is the best data.
    let Some(Text::Antt(at)) = world.text(&target.path) else {
        return Ok(None);
    };
    let text = &world.antt.walked(at).text;
    let items = &world.antt.file(at).outline.items;
    let around = items
        .iter()
        .filter(|it| it.whole.start <= target.name.start && target.name.end <= it.whole.end)
        .min_by_key(|it| it.whole.end - it.whole.start);
    let name = &text[target.name.start as usize..target.name.end as usize];
    Ok(around.map(|it| {
        format!(
            "```antt\n{name}\n```\n\nBound in\n\n```antt\n{}\n```",
            signature(text, it)
        )
    }))
}

/// Gives the text around a name in parentheses, for example `(x y : ℕ)`. The result is `None` if
/// the text has no type.
fn binder(text: &str, name: &Place) -> Option<String> {
    let before = &text[..name.start as usize];
    let open = before.rfind(['(', '{', '⦃'])?;
    if text[open..name.start as usize].contains(['\n', ')', '}', ':', '→', ',']) {
        return None;
    }
    let bracket = text[open..].chars().next()?;
    let close = match bracket {
        '(' => ')',
        '{' => '}',
        _ => '⦄',
    };
    let mut depth = 0;
    let end = text[open..].char_indices().find_map(|(at, it)| {
        depth += i32::from(it == bracket) - i32::from(it == close);
        (depth == 0).then_some(open + at)
    })?;
    let inside = &text[open + bracket.len_utf8()..end];
    let (_, kind) = inside.split_once(" : ")?;
    let written = &text[name.start as usize..name.end as usize];
    Some(format!(
        "{written} : {}",
        kind.split_whitespace().collect::<Vec<_>>().join(" ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_contract_stands_behind_the_signature() {
        let text = "```rattle\nflow\n```\n\n```rattle\nfn small()\n```\n\n---\n\nDocs with\n```\ncode\n```";
        let expected = "```rattle\nflow\n```\n\n```rattle\nfn small()\n```\n\nX\n\n---\n\nDocs with\n```\ncode\n```";
        assert_eq!(after_signature(text, "X"), expected);
    }

    #[test]
    fn a_binder_gives_a_variables_type() {
        let text = "f : (x y : List (Fin n)) → {A : Type} → A";
        let at = |word: &str| {
            text.find(word)
                .map(|it| it as u32..(it + word.len()) as u32)
                .unwrap()
        };
        assert_eq!(binder(text, &at("y")).as_deref(), Some("y : List (Fin n)"));
        assert_eq!(binder(text, &at("A")).as_deref(), Some("A : Type"));
        assert_eq!(binder(text, &at("List")), None);
    }
}
