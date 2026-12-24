# Dictionary

This dictionary gives the terms of rattle-analyzer. It applies to each file.

## The languages and the tools

| Term | Meaning |
|---|---|
| rattle-analyzer | The language server that this repository contains. |
| Rattle | The language of `.rt` files. It is almost the same as Rust, and its functions can have contracts. |
| AnTT | The language of the contracts and the proofs of Rattle. |
| rust-analyzer | The language server for Rust. This server uses its crates. |
| Bazel | The build tool of Rattle projects. |
| Rust dialect | The syntax and the library names of a `.rt` file that is almost Rust. An attribute of the file, or the suffix `.rs`, selects it. |
| standard Rattle | The syntax and the library names of a `.rt` file that is not in the Rust dialect. |
| checker | The part of AnTT that finds the errors of a proof. |
| elaborator | The part of the checker that finds the data that a text does not contain, for example types. |
| to elaborate | To do the task of the elaborator. |
| Neovim | A text editor. |
| LSP | The Language Server Protocol, between an editor and a language server. |
| UTF-16 | A rule to write characters as numbers of 16 bits. LSP counts the columns of a line in these numbers. |
| x86-64 | A type of CPU. |

## Code

| Term | Meaning |
|---|---|
| declaration | The text that makes a name and gives its type or its value. |
| item | A declaration of a module, for example a function, a type or an impl. |
| language item | An item that the compiler finds by an attribute and not by its name. |
| impl | The block that gives the methods of a type, or the methods of a trait for a type. |
| inherent impl | An impl without a trait. |
| submodule | A module in a different module. |
| parent | The object that contains a different object, for example a module or a symbol. |
| children | The objects that a parent contains. |
| body | The part of a function or a definition that gives its value. |
| scope | The names that a text can use at a position. |
| visibility | The part of a declaration that tells which modules can use it. |
| type parameter | A parameter of a declaration that is a type. |
| tuple | A value with fields that have numbers and no names. |
| slice | A sequence of values in memory, for example `[T]`. |
| unsized type | A type with values of different lengths, for example `str`. |
| unsized form | A type of the Rattle library that is a pointer to an unsized type in Rust, for example `BoxStr`. |
| primitive type | A type of the language, not of a library. |
| primitive impl | An impl of the language, not of a library. |
| prelude | The names that each file can use without an import. |
| standard library | The crates `core`, `alloc` and `std`. |
| to dereference | To get the value of a pointer. |
| cast | An expression that changes a value into a different type. |
| assignment | An expression that replaces the value of a variable. |
| to derive | To make an impl from the declaration of a type. |
| comparison | The operation that compares two values. |
| lock | A type that lets only one thread use a value. |
| arm | One pattern of a `match`, with its expression. |
| to import | To add the names of a module to a scope. |
| import | The text that imports names. |
| to resolve | To find the declaration of a name. |
| to infer | To calculate a type that the text does not give. |
| to depend | To use a different crate. |
| role | The function of a file or a clause in its project. |

## Contracts and proofs

| Term | Meaning |
|---|---|
| contract | The clauses of a function. |
| clause | A part of a contract with a keyword and AnTT text in braces. In AnTT, it is one part of a definition, with its patterns and its value. |
| proof | A declaration of AnTT that shows that a statement is correct. |
| lemma | A small proof that other proofs use. |
| proof obligation | The type for which a function must have a proof. The compiler of Rattle writes it in a generated module. |
| generated module | A module of AnTT that the compiler of Rattle writes from the code of a crate. No file contains it. |
| goal | The type for which a proof must give a value at a position. |
| claim | A statement in the code with an AnTT text, for example `prove!`. |
| specs | The AnTT files in the folder `specs/` of a crate. |
| ghost code | Code that only the proofs use. The compiler removes it. |
| ghost member | A member of a type, a trait or an impl that is ghost code. |
| ghost field | A field that is ghost code. |
| ghost parameter | A parameter that is ghost code. |
| law | A property of a trait for which each impl must have a proof. |
| logic | The basic library of a proof language. |
| record | A type of AnTT with fields that have names. |
| binder | The position in a text that declares a variable. |
| to bind | To declare a variable at a binder. |
| operand | A value to which an operator applies. |
| induction | A proof of all the values of a type from its constructors. |
| to mount | To add a library to a project with a name. |
| layout token | A token of AnTT that the indentation makes, not a character. |

## The server

| Term | Meaning |
|---|---|
| view | The Rust text that rust-analyzer reads as the text of a Rattle file. |
| patch | A range of the source with different text in the view. |
| blank | A range of the source that the view replaces with spaces. |
| translator | The part of the server that writes the view. |
| translation | The task of the translator. |
| indentation | The white space at the start of a line. |
| dot | The character `.`. |
| underscore | The character `_`. |
| outline | The declarations and the imports of one AnTT text. |
| syntax tree | The result of a parser. |
| stack frame | The memory that one call of a function uses on the stack. |
| stack overflow | The error of a thread that uses more memory than its stack has. |
| nesting depth | The number of parents above an object. |
| to cover | To contain all of a range. |
| nesting | The property of objects in other objects of the same type. |
| to nest | To be in an object of the same type. |
| to overlap | To contain a part of a different range. |
| analysis | The calculation of the names and the types of a workspace. |
| calculation | The operation that calculates a result. |
| search | The operation that finds objects in a set. |
| address | The URL of a file in a message of LSP. |
| to describe | To give data about an object in words. |
| description | The text that describes an object. |
| to support | To have a feature. |
| to cancel | To tell the server that a request is not necessary. |
| real path | The path of a file without symbolic links. |
| edit | A change of a text in the editor. |
| to load | To read all the files of a workspace. |
| load | The operation that loads a workspace. |
| shutdown request | The last request of an editor before it stops the server. |
| caret | The position in the editor at which the user writes. |
| hover | The text that an editor shows for the name below the mouse. |
| completion | A text that the editor can write for the user. |
| hint | A type or a parameter name that an editor shows in the code. |
| inlay hint | The name of LSP for a hint. |
| call hierarchy | The callers of a function and the functions that it calls. |
| semantic token | A range of a text with the type of its name. An editor gives it a color. |
| token modifier | A property of a semantic token, for example `mutable`. |
| folding range | A range of lines that an editor can replace with its first line. |
| to rename | To change a name at each of its positions. |
| tag | The name of rust-analyzer for the type of a semantic token. |
| theme | The colors of an editor. |
| to encode | To write data in the format of a protocol. |
| initialization option | A value that the editor sends when it starts the server. |

## The repository

| Term | Meaning |
|---|---|
| Security | The heading of the document about vulnerabilities. |
| vulnerability | A bug that lets a bad file or a bad person get or change the data of a user. |
| to trust | To know that a project is safe. |
| revision | The number with which Git identifies a commit. |
| changelog | The document that gives the changes of each version. |
| history | The commits of a branch in sequence. |
| Unreleased | The changes that are not in a version. |
| Quickstart | The section of `README.md` with the first commands. |
| to wrap | To divide a text into lines. |
| title | The first line of a commit message. |
| Semantic Versioning | The rules for the numbers of versions. |
| Simplified Technical English | The English of ASD-STE100. |
| ASD | The group that makes ASD-STE100. |
| MIT | The short name of the MIT license. |
| MIT license | A license that lets each person use and change a program. |
| Apache License | A license that lets each person use and change a program, and that tells which changes a person made. |
| Apache-2 | The first part of `Apache-2.0`, the short name of the Apache License. |
| notice | A text that tells who has the copyright. |
| Anthropic | The short name of Anthropic PBC. |
| Anthropic PBC | The group that makes Rattle and AnTT. |
| git hook | A program that Git runs before a commit. |
| rule setting | A value in the configuration of stelint that changes a rule. |
| GitHub | The service that holds this repository. |
| workflow | A file of commands that GitHub runs for this repository. |
| to attest | To show, with a signature of GitHub, which workflow made a file. |
| to publish | To make a version available to all persons. |
| archive | One compressed file that holds the program and its notices. |
| Mac | A computer that runs macOS. |
| Apple | The group that makes the Mac. |
| processor | The part of a computer that runs the programs. |
| ARM64 | The type of processor with the name `aarch64` in a target. |
| glibc | The library with the primary functions of most Linux systems. |
