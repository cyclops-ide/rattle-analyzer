# rattle-analyzer

This is a language server for Rattle and AnTT. `README.md` gives its features, and
`CONTRIBUTING.md` gives the parts, the commands and the format of commits. Read them first.

## Rules

1. Do not run Bazel, a build script or code of a project. Read the files.
2. Do not use the network, and do not write a file in a project (`SECURITY.md`).
3. Get each name and type of the code from rust-analyzer, through the view. Do not infer a type in
   this repository.
4. Get each type and each goal of AnTT from the checker of AnTT. `src/antt/` resolves names only.
5. Change positions between the source and the view only with `src/view.rs`.
6. Do not let a file stop the server. The response for a bad file can be empty.
7. Correct a problem of the view in `src/translate.rs`. Do not change a crate of rust-analyzer.
8. Add a test to `tests/server.rs` for each feature and each bug. Use the projects of
   `tests/projects`, which are small and contain no code of Rattle.
9. Do not write private data in the repository. Examples are the name of a person, an email address
   and the path of a home folder.
10. Write comments and documents in Simplified Technical English (`.claude/rules/stelint-prose.md`).
