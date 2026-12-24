---
paths:
  - "**/*.rs"
---
<!--
stelint 0.9.0 wrote this file. Do not change it. `stelint update` writes
it again from the text of the installed stelint. Write the rules of this
project in stelint-project.md.
-->

# Rust documentation

This file gives the rules for the comments of each Rust file:
`**/*.rs`. `stelint-prose.md` gives the rules for each language, and its
section "Documentation comments" applies too.

1. A module doc is a `//!` comment or a `/*! */` comment. An item doc is a
   `///` comment or a `/** */` comment.
2. In a doc comment, write a link to each item that rustdoc can find, for
   example ``[`RetryPolicy`]``.
3. Write `# Errors` for each `pub` function that returns `Result`. Write
   `# Panics` for each function that can panic.
4. A doc example is code that `cargo test` runs. Mark an example that
   cannot run as `ignore`, with a line that gives the cause.
5. `stelint-project.md` gives the sections of a crate root, the `lib.rs`
   or the `main.rs` of a crate, if the project has a format for them.
