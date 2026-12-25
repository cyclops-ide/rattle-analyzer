//! These tests run the full server with the projects of `tests/projects`, the same as an editor.

mod client;

use client::{Editor, uri};
use serde_json::{Value, json};

const LIB: &str = "src/lib.rt";

fn hover(editor: &mut Editor, file: &str, needle: &str) -> String {
    editor.at("hover", file, needle)["contents"]["value"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn code_leads_to_its_definition() {
    let mut editor = Editor::open("figures");
    editor.show(LIB);
    let mut go = |needle: &str| {
        let answer = editor.at("definition", LIB, needle);
        editor.places(&answer)
    };
    assert_eq!(
        go("    long^est(one"),
        ["src/lib.rt:24 pub fn longest(a: u32, b: u32) -> u32"]
    );
    assert_eq!(go("square.si^de"), ["src/lib.rt:14 pub side: u32,"]);
    assert_eq!(
        go("mod si^des"),
        ["src/sides.rt:1 //! The sides of a figure."]
    );
    assert_eq!(go("sides::Si^des"), ["src/sides.rt:3 pub struct Sides {"]);
}

#[test]
fn a_contract_leads_to_its_specification_and_back() {
    let mut editor = Editor::open("figures");
    editor.show(LIB);
    let definition = editor.at("definition", LIB, "specs.IsOne^Of result");
    assert_eq!(
        editor.places(&definition),
        ["specs/Lib.antt:6 abbrev pub IsOneOf : (one a b : ℕ) → Type 0"]
    );
    let parameter = editor.at("definition", LIB, "specs.IsSide a^ }");
    assert_eq!(
        editor.places(&parameter),
        ["src/lib.rt:24 pub fn longest(a: u32, b: u32) -> u32"]
    );
    editor.show("specs/Lib.antt");
    let uses = editor.at_with(
        "references",
        "specs/Lib.antt",
        "pub IsSi^de",
        json!({"context": {"includeDeclaration": false}}),
    );
    let uses = editor.places(&uses);
    assert!(
        uses.contains(&"src/lib.rt:25 requires { specs.IsSide a }".to_owned()),
        "{uses:?}"
    );
}

#[test]
fn a_function_leads_to_its_proof() {
    let mut editor = Editor::open("figures");
    editor.show(LIB);
    let proofs = editor.at("implementation", LIB, "pub fn long^est");
    assert_eq!(
        editor.places(&proofs),
        ["proofs/Lib.antt:6 pub longest : needs.longest-needs"]
    );
    let implementations = editor.at("implementation", LIB, "pub trait Sha^pe");
    assert_eq!(
        editor.places(&implementations),
        ["src/lib.rt:17 impl Shape for Square {"]
    );
    // The lemma `same` uses the type. This is a reference and not a proof.
    let types = editor.at("implementation", LIB, "pub struct Squ^are");
    assert!(
        !editor
            .places(&types)
            .iter()
            .any(|it| it.starts_with("proofs/")),
        "{types}"
    );
    let uses = editor.at_with(
        "references",
        LIB,
        "pub struct Squ^are",
        json!({"context": {"includeDeclaration": false}}),
    );
    assert!(
        editor
            .places(&uses)
            .iter()
            .any(|it| it.starts_with("proofs/Lib.antt:10 ")),
        "{uses}"
    );
}

#[test]
fn a_file_tells_its_links_to_proofs() {
    let mut editor = Editor::open("figures");
    let mut links = |file: &str| {
        editor.show(file);
        let answer = editor.ask(
            "rattle-analyzer/proofLinks",
            json!({"textDocument": {"uri": editor.address(file)}}),
        );
        let links = answer.as_array().unwrap().iter();
        links
            .map(|it| {
                (
                    it["range"]["start"]["line"].as_u64().unwrap() + 1,
                    editor.places(&it["targets"]),
                )
            })
            .collect::<Vec<_>>()
    };
    let code = links(LIB);
    let [(line, proofs)] = &code[..] else {
        panic!("{code:?}")
    };
    assert_eq!(
        proofs,
        &["proofs/Lib.antt:6 pub longest : needs.longest-needs"]
    );
    let back = links("proofs/Lib.antt");
    let [(6, functions)] = &back[..] else {
        panic!("{back:?}")
    };
    assert!(
        functions.len() == 1
            && functions[0].starts_with(&format!("src/lib.rt:{line} pub fn longest")),
        "{functions:?}"
    );
    assert!(links("specs/Lib.antt").is_empty());
}

#[test]
fn a_hover_shows_the_contract() {
    let mut editor = Editor::open("figures");
    editor.show(LIB);
    let text = hover(&mut editor, LIB, "    long^est(one");
    let (signature, contract) = (
        text.find("pub fn longest(a: u32, b: u32) -> u32"),
        text.find("requires { specs.IsSide a }"),
    );
    assert!(signature.is_some() && signature < contract, "{text}");
    assert!(text.contains("The larger of two sides."), "{text}");
    assert!(hover(&mut editor, LIB, "let o^ne").contains("u32"));
}

#[test]
fn a_rename_reaches_the_other_language() {
    let mut editor = Editor::open("figures");
    editor.show("specs/Lib.antt");
    let edit = editor.at_with(
        "rename",
        "specs/Lib.antt",
        "pub IsSi^de",
        json!({"newName": "IsLength"}),
    );
    let text = edit.to_string();
    assert!(
        text.contains("src/lib.rt") && text.contains("specs/Lib.antt"),
        "{text}"
    );
}

#[test]
fn completion_knows_types_and_specifications() {
    let mut editor = Editor::open("figures");
    editor.show(LIB);
    let mut labels = |needle: &str| {
        let answer = editor.at("completion", LIB, needle);
        let items = answer
            .as_array()
            .or(answer["items"].as_array())
            .cloned()
            .unwrap_or_default();
        items
            .iter()
            .map(|it| it["label"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let fields = labels("square.^side");
    assert!(
        fields.iter().any(|it| it == "side") && fields.iter().any(|it| it.starts_with("area")),
        "{fields:?}"
    );
    let names = labels("specs.^IsSide a");
    assert!(names.iter().any(|it| it == "IsOneOf"), "{names:?}");
}

#[test]
fn every_file_has_an_outline_and_colours() {
    let mut editor = Editor::open("figures");
    for (file, name) in [
        (LIB, "Square"),
        ("specs/Lib.antt", "IsOneOf"),
        ("proofs/Lib.antt", "longest"),
    ] {
        editor.show(file);
        let document = json!({"textDocument": {"uri": uri(&editor.root.join(file))}});
        let outline = editor
            .ask("textDocument/documentSymbol", document.clone())
            .to_string();
        assert!(
            outline.contains(&format!("\"name\":\"{name}\"")),
            "{outline}"
        );
        let tokens = editor.ask("textDocument/semanticTokens/full", document);
        assert!(
            tokens["data"].as_array().is_some_and(|it| it.len() > 20),
            "{file}"
        );
    }
    let found = editor.ask("workspace/symbol", json!({"query": "IsOneOf"}));
    assert_eq!(found[0]["name"], "IsOneOf");
}

#[test]
fn edits_count_at_once() {
    let mut editor = Editor::open("figures");
    editor.show(LIB);
    assert!(editor.diagnostics(LIB, |_| true).is_empty());
    editor.edit(LIB, "let one = square.area();", "let one = square.area(;");
    assert!(!editor.diagnostics(LIB, |it| !it.is_empty()).is_empty());
    // The symbols of AnTT have more bytes than columns.
    editor.edit(LIB, "square.area(;", "/* 𝓁 → */ square.area();");
    editor.edit(
        LIB,
        "square.side)",
        "added())\n}\n\nfn added() -> u32 {\n    7",
    );
    assert!(editor.diagnostics(LIB, <[Value]>::is_empty).is_empty());
    let definition = editor.at("definition", LIB, "add^ed())");
    assert_eq!(
        editor.places(&definition),
        ["src/lib.rt:36 fn added() -> u32 {"]
    );
}

#[test]
fn mistakes_that_the_compiler_would_find() {
    let mut editor = Editor::open("figures");
    editor.show(LIB);
    let mut codes = |from: &str, to: &str| {
        editor.edit(LIB, from, to);
        let found = editor.diagnostics(LIB, |it| !it.is_empty());
        editor.edit(LIB, to, from);
        editor.diagnostics(LIB, <[Value]>::is_empty);
        found
            .iter()
            .map(|it| it["code"].as_str().unwrap_or_default().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(codes("mod sides;", "mod sides;\nmod corners;"), ["E0583"]);
    assert_eq!(
        codes(
            "let one = square.area();",
            "let one = match true { true => 1 };"
        ),
        ["E0004"]
    );
    assert_eq!(
        codes("let one = square.area();", "let one = 1; break;"),
        ["E0268"]
    );
}

#[test]
fn a_new_file_joins_the_project() {
    let mut editor = Editor::open("figures");
    editor.show(LIB);
    let path = editor.root.join("src/colour.rt");
    std::fs::write(&path, "pub fn red() -> u32 {\n    1\n}\n").unwrap();
    editor.edit(LIB, "mod sides;", "mod sides;\nmod colour;");
    editor.edit(LIB, "longest(one, square.side)", "colour::red()");
    editor.tell(
        "workspace/didChangeWatchedFiles",
        json!({"changes": [{"uri": uri(&path), "type": 1}]}),
    );
    for _ in 0..100 {
        let definition = editor.at("definition", LIB, "colour::re^d");
        if editor.places(&definition) == ["src/colour.rt:1 pub fn red() -> u32 {"] {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("the server doesn't see the new file");
}

#[test]
fn a_canceled_request_gets_an_answer() {
    let mut editor = Editor::open("figures");
    let id = editor.post("workspace/symbol", json!({"query": "a"}));
    editor.tell("$/cancelRequest", json!({"id": 2}));
    // The server can send the response before it reads the notification that cancels the request.
    let answer = editor.answer(&id);
    assert!(answer.is_ok() || answer == Err(-32800), "{answer:?}");
    assert!(editor.close());
}

#[test]
fn columns_can_be_bytes() {
    let mut editor = Editor::start(
        client::project("figures"),
        json!({}),
        json!({"positionEncodings": ["utf-8"]}),
    );
    assert_eq!(editor.capabilities["positionEncoding"], "utf-8");
    editor.show("specs/Lib.antt");
    let document = json!({"textDocument": {"uri": uri(&editor.root.join("specs/Lib.antt"))}});
    let line = editor
        .text("specs/Lib.antt")
        .lines()
        .nth(7 - 1)
        .unwrap()
        .to_owned();
    let at = line.find("(one ≡ b)").unwrap() + "(one ≡ ".len();
    let mut params = document;
    params["position"] = json!({"line": 6, "character": at});
    let definition = editor.ask("textDocument/definition", params);
    assert_eq!(
        definition[0]["range"]["start"],
        json!({"line": 6, "character": "IsOneOf one a ".len()})
    );
}

#[test]
fn the_checker_of_antt_checks_its_projects() {
    let mut editor = Editor::open("tiny");
    editor.show("A.antt");
    editor.edit("A.antt", "same x = x", "same x = A");
    let found = editor.diagnostics("A.antt", |it| !it.is_empty());
    assert_eq!(found[0]["source"], "antt");
    editor.edit("A.antt", "same x = A", "same x = x");
    assert!(editor.diagnostics("A.antt", <[Value]>::is_empty).is_empty());
    editor.show("B.antt");
    let definition = editor.at("definition", "B.antt", "(sa^me x)");
    assert_eq!(
        editor.places(&definition),
        ["A.antt:2 pub same : {A : Type 0} → A → A"]
    );
}

#[test]
fn a_missing_rattle_is_told() {
    let mut editor = Editor::open("figures");
    assert!(
        editor
            .message()
            .starts_with("Rattle's own files are not found")
    );
}

/// Each level of a text or a response uses a stack frame, also in the thread that removes a syntax
/// tree.
#[test]
fn a_deep_text_does_not_end_the_server() {
    let mut editor = Editor::open("figures");
    editor.show(LIB);
    let document = json!({"textDocument": {"uri": editor.address(LIB)}});
    let mut positions = document.clone();
    positions["positions"] = json!([{"line": 0, "character": 5000}]);
    let mut text = editor.text(LIB);
    for (open, levels) in [
        ("mod a { ", 200),
        ("(", 590),
        ("{ ", 590),
        ("(", 50_000),
        ("!", 50_000),
    ] {
        let deep = open.repeat(levels);
        editor.edit(LIB, &text, &deep);
        text = deep;
        let symbols = editor.ask("textDocument/documentSymbol", document.clone());
        assert!(symbols.is_array(), "{symbols}");
        let places = editor.ask("textDocument/selectionRange", positions.clone());
        assert!(places[0]["range"].is_object(), "{places}");
    }
    editor.edit(LIB, &text, "pub fn small() {}");
    let symbols = editor.ask("textDocument/documentSymbol", document);
    assert_eq!(symbols[0]["name"], "small");
    assert!(editor.close());
}

#[test]
fn an_editor_gets_the_folder_of_the_standard_library() {
    let mut editor = Editor::open("figures");
    assert_eq!(editor.capabilities["experimental"]["libraryFolder"], true);
    let without = editor.ask("rattle-analyzer/libraryFolder", Value::Null);
    assert_eq!(without, Value::Null);

    let root = client::project("figures");
    let rattle = root.join("rattle");
    let options = json!({"rattleFolder": rattle.to_str().unwrap()});
    let mut editor = Editor::start(root, options, json!({}));
    let without = editor.ask("rattle-analyzer/libraryFolder", Value::Null);
    assert_eq!(without, Value::Null, "a folder that does not hold Rattle");

    let root = client::project("figures");
    let core = root.join("rattle/library/core/src");
    std::fs::create_dir_all(&core).unwrap();
    std::fs::write(core.join("lib.rt"), "pub struct Unit;\n").unwrap();
    let mut editor = Editor::start(root, json!({}), json!({}));
    let found = editor.ask("rattle-analyzer/libraryFolder", Value::Null);
    assert_eq!(found, json!({"uri": editor.address("rattle/library")}));
}

/// This test must have a copy of Rattle: `RATTLE_FOLDER=... cargo test`.
#[test]
fn the_standard_library_is_known() {
    let Some(rattle) = std::env::var_os("RATTLE_FOLDER") else {
        return eprintln!("skipped: RATTLE_FOLDER isn't set");
    };
    let options = json!({"rattleFolder": rattle.to_str().unwrap()});
    let mut editor = Editor::start(client::project("figures"), options, json!({}));
    editor.show(LIB);
    editor.edit(LIB, "let one = square.area();", "let one = square.area();\n    let all = vec![one, longest(one, 2)];\n    let first = all.iter().next();");
    let text = hover(&mut editor, LIB, "let a^ll");
    assert!(text.contains("Vec<u32"), "{text}");
    let text = hover(&mut editor, LIB, "let fir^st");
    assert!(text.contains("Option<&u32>"), "{text}");
    let uses = editor.at_with(
        "references",
        LIB,
        "pub fn long^est",
        json!({"context": {"includeDeclaration": false}}),
    );
    let uses = editor.places(&uses);
    assert!(
        uses.contains(&"src/lib.rt:33 let all = vec![one, longest(one, 2)];".to_owned()),
        "{uses:?}"
    );
    let library = editor.at("definition", LIB, "all.it^er()");
    let path = library[0]["uri"].as_str().unwrap_or_default().to_owned();
    assert!(
        path.starts_with(&uri(std::path::Path::new(&rattle))),
        "{path}"
    );
}
