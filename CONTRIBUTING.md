# How to change rattle-analyzer

## Build and test

`rustup` installs the Rust version of `rust-toolchain.toml`. Run these commands before each commit.
CI runs them too.

```bash
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo deny check
```

One test must have a copy of [Rattle](https://github.com/anthropics/rattle). If `RATTLE_FOLDER` does
not give its path, the test run ignores that test.

```bash
RATTLE_FOLDER=~/rattle cargo test --locked --release
```

After a change of the translation or of a dependency, measure the server with a copy of Rattle.
Compare the results before and after the change. `README.md` gives the commands.

## The parts

| Path | Contents |
|---|---|
| `src/workspace.rs`, `src/bazel.rs` | The crates of a workspace, from its Bazel files. |
| `src/lexer.rs`, `src/clauses.rs` | The tokens and the clauses of a `.rt` file. |
| `src/translate.rs`, `src/view.rs` | The view: the Rust text of a `.rt` file, and its position map. |
| `src/host.rs` | The files and the crates that rust-analyzer gets. |
| `src/antt/` | The names and the libraries of AnTT. |
| `src/server/` | The language server, with one module for each feature. |
| `src/stats.rs` | The commands that measure the server. |
| `release/` | The script that makes the archive of a release, and the format of its notices. |
| `tests/server.rs` | The tests of the full server, with the projects of `tests/projects`. |

## Dependencies

The manifest gives one version of the crates of rust-analyzer and one revision of AnTT, because
their interfaces change frequently. Change all the crates of rust-analyzer to the same version in
one commit. Change all the crates of AnTT to the same revision in one commit.

## Make a release

The workflow `release` builds the program for each target with `release/package.sh`. A tag starts
it and publishes a GitHub release. A manual start of the workflow does not publish the program.

1. Set the version in `Cargo.toml`, and run `cargo check` to change `Cargo.lock`.
2. In `CHANGELOG.md`, move the text of `[Unreleased]` to a section `## [X.Y.Z] - YYYY-MM-DD`.
3. Commit the change to `main` and wait for CI.
4. Push the tag `vX.Y.Z` of that commit.

The workflow stops if the tag does not agree with the version or if the changelog has no section
for it. The text of that section is the text of the release.

## Text and commits

- The comments and the documents are in Simplified Technical English. `stelint` checks them.
  `.claude/rules/stelint-prose.md` gives the rules. `stelint` must have a list of the words of
  ASD-STE100, and this repository does not contain it. Thus CI does not run `stelint`.
- Write a commit title as `type(scope): subject`, for example `fix(server): keep the open files`.
- Keep the history linear: rebase a branch, and do not make a merge commit.
- Add a line to `CHANGELOG.md` for each change that a user can see.

## Report a bug

Open an issue with this data:

- the version and the editor
- the smallest `.rt` or `.antt` file that shows the bug
- the log of `RATTLE_LOG=rattle_analyzer=info`.

 For a vulnerability, read `SECURITY.md`.
