//! AnTT is the language of the contracts and the proofs of Rattle.

pub mod library;
pub mod names;
pub mod syntax;
pub mod tactics;

/// The necessary stack of a thread that reads AnTT. The parser uses one stack frame for each level
/// of the text.
pub const STACK: usize = 24 << 20;
/// The stack of each thread. It is larger than [`STACK`], because the parser does not always start
/// in the first stack frame.
pub const THREAD_STACK: usize = 64 << 20;
