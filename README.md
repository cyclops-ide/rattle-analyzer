# rattle-analyzer

rattle-analyzer is a language server for [Rattle](https://github.com/anthropics/rattle) (`.rt`) and
AnTT (`.antt`). AnTT is the language of the contracts and the proofs of Rattle. The server connects
the two languages. A name in a contract has a link to its specification. A function has a link to
its proof. If you rename a specification, the contracts in the code also change.

Anthropic and the project rust-analyzer do not make or support this server.

## Quickstart

Each [release](https://github.com/cyclops-ide/rattle-analyzer/releases) has a program for these
computers:

| Computer | Target |
|---|---|
| A Mac with an Apple processor | `aarch64-apple-darwin` |
| Linux on x86-64, with glibc 2.35 or newer | `x86_64-unknown-linux-gnu` |
| Linux on ARM64, with glibc 2.35 or newer | `aarch64-unknown-linux-gnu` |

These commands install the program in `~/.local/bin`. Replace the target with that of your
computer, and make sure that `~/.local/bin` is in `PATH`.

```bash
target=aarch64-apple-darwin
mkdir -p ~/.local/bin
curl -fL "https://github.com/cyclops-ide/rattle-analyzer/releases/latest/download/rattle-analyzer-$target.tar.gz" |
  tar -xz -C ~/.local/bin --strip-components 1 "rattle-analyzer-$target/rattle-analyzer"
rattle-analyzer --version
```

`SHA256SUMS` of the release gives the checksum of each file. For a different computer, build the
program from its source with Rust 1.98 or newer:

```bash
cargo install --locked --git https://github.com/cyclops-ide/rattle-analyzer
```

An editor starts `rattle-analyzer` without arguments and uses the Language Server Protocol on the
standard input and the standard output. This is an example for Neovim 0.11:

```lua
vim.filetype.add({ extension = { rt = "rattle", antt = "antt" } })
vim.lsp.config("rattle", {
  cmd = { "rattle-analyzer" },
  filetypes = { "rattle", "antt" },
  root_markers = { "MODULE.bazel", "antt-project.json", ".git" },
})
vim.lsp.enable("rattle")
```

## Features

| Feature | In `.rt` | In `.antt` |
|---|---|---|
| Hover | The signature, the type, the documentation, the contract and the proofs. | The type and the comment of a declaration, and the binder of a variable. |
| Definition and references | Types, macros, modules and each name in a contract. | Names in all modules, crates and projects, and the `.rt` code of a name. |
| Implementation | The implementations of a trait, and the proofs of a function. | The proofs of the contract of a function. |
| Completion | The completions of rust-analyzer, and the specifications in a contract. | The names in scope, the names of a module, and symbols: `\to` gives `→`. |
| Semantic tokens, symbols, folding ranges, selection | Yes. | Yes. |
| Call hierarchy, signature help, inlay hints | Yes. | No. |
| Rename | The code, and the AnTT text that uses the name. | The AnTT text, and the contracts that use the name. |
| Diagnostics | Syntax errors, modules without a file, and the AnTT text of contracts. | Syntax errors. In an AnTT project, also each error of the checker of AnTT. |

Two requests are not in the protocol:

- `rattle-analyzer/proofLinks` gets `{textDocument}` and gives a list of `{range, targets}`. In
  code, each range is a function that has proofs. In a file of proofs, each range is a proof, and
  its target is the function. An editor can show marks at these ranges.
- `rattle-analyzer/libraryFolder` has no parameters and gives `{uri}`, the folder of the standard
  library. If the server did not find the library, the response is `null`. In the response to
  `initialize`, `experimental.libraryFolder` tells an editor that the server knows this request.

## Configuration

The server finds the standard library in a copy of Rattle. It examines these locations in sequence:

1. The initialization option `rattleFolder`.
2. The path in `RATTLE_FOLDER`, from the environment.
3. The workspace, a folder `rattle` adjacent to it, or the `local_path_override` of `MODULE.bazel`.
4. The folder that Bazel fetched, through the `bazel-*` links of the workspace.

If there is no copy, the server operates, but it does not know the types of the standard library.

The initialization option `excludedFolders` gives the folders that the server must not read. With
`RATTLE_LOG=rattle_analyzer=info`, the server writes a log to the standard error.

## How it operates

- `src/translate.rs` changes a `.rt` file into Rust text, the view. `src/view.rs` keeps a map
  between the positions of the two texts. The crates of rust-analyzer resolve the names and infer
  the types in the view. The standard library is the library of Rattle.
- `src/bazel.rs` reads the rules of `BUILD.bazel` and `MODULE.bazel` as text. The server does not
  run Bazel.
- `src/antt/` parses each `.antt` file with the parser of AnTT and resolves its names. Thus the
  server also knows the names in the proofs of a crate, without a build.
- The checker of AnTT is a part of the program. The server starts it as `rattle-analyzer lsp` for
  the files of an `antt-project.json`.

`SECURITY.md` gives the limits of the server for the security of the user. `CONTRIBUTING.md` gives
the parts of the source.

## Limits

- The server shows no type errors of `.rt` code, because some checks of rust-analyzer are not
  correct for Rattle. The compiler of Rattle finds these errors.
- In the proofs of a crate, the server does not infer types. These proofs import modules that only
  the compiler of Rattle writes.
- The server does not find a crate that only a macro or a loop of a Bazel file declares.
- If a file has many macros or imports with errors, rust-analyzer can be slow until the next edit.
- The server does not read a `.rt` file with more than 600 levels of brackets and operators.

## Measure the server

These commands read a project and print how much of it the server knows.

| Command | Result |
|---|---|
| `rattle-analyzer parse FOLDER` | The `.rt` files with a syntax error in their view. |
| `rattle-analyzer stats FOLDER [PART...]` | The ratio of expressions with a type, and of names with a definition. |
| `rattle-analyzer faults FOLDER PART...` | The errors that rust-analyzer finds, by their error code. |
| `rattle-analyzer antt FOLDER [PART...]` | The names of AnTT without a definition. |
| `rattle-analyzer view FOLDER FILE` | The view of a file. |
| `rattle-analyzer look FOLDER FILE:LINE...` | The names of a line. |
| `rattle-analyzer crates FOLDER` | The crates and their dependencies. |

## License

You can use this project with the [MIT license](LICENSE-MIT) or the [Apache License
2.0](LICENSE-APACHE).

The program contains crates of [rust-analyzer](https://github.com/rust-lang/rust-analyzer) (MIT or
Apache-2.0) and of [AnTT](https://github.com/anthropics/rattle) (Apache-2.0, copyright 2026
Anthropic PBC). The folder `licenses` of a release has the notices of these projects. If you give
the program to other persons, include that folder.
