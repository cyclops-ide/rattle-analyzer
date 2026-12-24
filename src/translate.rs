//! This module writes a Rattle file as the Rust text that rust-analyzer reads.
//!
//! Spaces replace the syntax that only Rattle has. Thus most positions do not change. A patch of
//! the view replaces syntax that Rust writes differently.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use crate::lexer::{CONTEXTUAL_CLAUSES, Kind, Token, depth, lex};
use crate::view::{Patch, View};

/// The unsized forms that a library declares as structs, enums and aliases, by their names. For
/// example, `BoxStr` is `Box<str>`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Forms {
    pub forms: HashMap<String, Form>,
    /// The methods of a primitive type in standard Rattle, for example `u8::min` or
    /// `RefSlice::contains`. The Rust dialect can have different methods with these names.
    pub plain: HashSet<String>,
    /// The private modules of the library. Only their parent modules can use them.
    pub private: HashSet<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Form {
    /// `X<'a, A>` is `G<'a, str, A>`
    Str(String),
    /// `X<'a, T, A>` is `G<'a, [T], A>`
    Slice(String),
    /// `X<D>` is `G<D>`
    Dyn(String),
    /// `X<'a>` is `&'a Name`
    Ref(String),
}

/// The part of the program that holds the file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Role {
    /// The code of a project.
    #[default]
    Project,
    /// The library of Rattle, which declares the language items.
    Library,
    /// The root of `core`, `alloc` or `std`.
    CoreRoot,
    LibraryRoot,
    /// The file of the prelude of `core` or `std`.
    CorePrelude,
    StdPrelude,
}

impl Role {
    fn is_library(self) -> bool {
        self != Role::Project
    }
}

/// The location of a file: its role, its module, and if it is in the Rust dialect.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Site {
    pub role: Role,
    /// The name of the crate and the path of the module in the library, for example `std::path`.
    pub module: String,
    pub is_dialect: bool,
    /// `true` if the suffix of the name is `.rs`. Then `ghost` and `requires` are usual names.
    pub is_rust: bool,
}

/// The text that rust-analyzer must find in `core`. The library of Rattle does not have it, because
/// the compiler of Rattle holds it.
const CORE_ROOT: &str = r#"
#[prelude_import] use prelude::rust_2024::*;
#[doc(hidden)] pub mod rust_shims {
    #[lang = "unsize"] pub trait Unsize<T: ?Sized> {}
    #[lang = "coerce_unsized"] pub trait CoerceUnsized<T: ?Sized> {}
    #[lang = "dispatch_from_dyn"] pub trait DispatchFromDyn<T> {}
    #[lang = "tuple_trait"] pub trait Tuple {}
    #[lang = "pointee_trait"] pub trait Pointee { #[lang = "metadata_type"] type Metadata; }
    impl<T: ?Sized> crate::ops::Drop for T {}
    unsafe impl<T: ?Sized> crate::marker::Send for T {}
    unsafe impl<T: ?Sized> crate::marker::Sync for T {}
    impl<T: ?Sized> crate::marker::Unpin for T {}
    impl<T: ?Sized> crate::marker::Unconditional for T {}
    impl<T: ?Sized + crate::ops::DerefSlice> crate::ops::Deref for T { type Target = [T::Elem]; }
    impl<T: ?Sized + crate::ops::DerefSliceMut> crate::ops::DerefMut for T {}
    impl<T: ?Sized + crate::ops::DerefStr> crate::ops::Deref for T { type Target = str; }
    pub trait Pointed { type To: ?Sized; }
    impl<'a, T: ?Sized> Pointed for &'a T { type To = T; }
    impl<'a, T: ?Sized> Pointed for &'a mut T { type To = T; }
    impl<'a, T: ?Sized + crate::ops::DerefUnsized<'a, Ref: Pointed>> crate::ops::Deref for T { type Target = <T::Ref as Pointed>::To; }
    pub enum Nothing {}
    #[lang = "Try"] pub trait Try: FromResidual {
        type Output;
        type Residual;
        #[lang = "from_output"] fn from_output(output: Self::Output) -> Self;
        #[lang = "branch"] fn branch(self) -> crate::ops::ControlFlow<Self::Residual, Self::Output>;
    }
    #[lang = "FromResidual"] pub trait FromResidual<R = <Self as Try>::Residual> { #[lang = "from_residual"] fn from_residual(residual: R) -> Self; }
    impl<T: ?Sized> Try for crate::option::Option<T> { type Output = T; type Residual = crate::option::Option<Nothing>; }
    impl<T: ?Sized> FromResidual<crate::option::Option<Nothing>> for crate::option::Option<T> {}
    impl<T: ?Sized, E: ?Sized> Try for crate::result::Result<T, E> { type Output = T; type Residual = crate::result::Result<Nothing, E>; }
    impl<T: ?Sized, E: ?Sized, F: ?Sized + crate::convert::From<E>> FromResidual<crate::result::Result<Nothing, E>> for crate::result::Result<T, F> {}
    impl<B: ?Sized, C: ?Sized> Try for crate::ops::ControlFlow<B, C> { type Output = C; type Residual = crate::ops::ControlFlow<B, Nothing>; }
    impl<B: ?Sized, C: ?Sized> FromResidual<crate::ops::ControlFlow<B, Nothing>> for crate::ops::ControlFlow<B, C> {}
    impl<'a, A: ?Sized, F: ?Sized + crate::ops::Fn<A>> crate::ops::FnMut<A> for &'a F {}
    impl<'a, A: ?Sized, F: ?Sized + crate::ops::Fn<A>> crate::ops::FnOnce<A> for &'a F { type Output = F::Output; }
    impl<'a, A: ?Sized, F: ?Sized + crate::ops::FnMut<A>> crate::ops::FnOnce<A> for &'a mut F { type Output = F::Output; }
    pub trait Picks<T: ?Sized> { type Output: ?Sized; }
    pub trait PicksText {}
    impl<T: ?Sized> Picks<T> for usize { type Output = T; }
    impl<T: ?Sized> Picks<T> for crate::ops::Range<usize> { type Output = [T]; }
    impl<T: ?Sized> Picks<T> for crate::ops::RangeInclusive<usize> { type Output = [T]; }
    impl<T: ?Sized> Picks<T> for crate::ops::RangeFrom<usize> { type Output = [T]; }
    impl<T: ?Sized> Picks<T> for crate::ops::RangeTo<usize> { type Output = [T]; }
    impl<T: ?Sized> Picks<T> for crate::ops::RangeToInclusive<usize> { type Output = [T]; }
    impl<T: ?Sized> Picks<T> for crate::ops::RangeFull { type Output = [T]; }
    impl PicksText for crate::ops::Range<usize> {}
    impl PicksText for crate::ops::RangeInclusive<usize> {}
    impl PicksText for crate::ops::RangeFrom<usize> {}
    impl PicksText for crate::ops::RangeTo<usize> {}
    impl PicksText for crate::ops::RangeToInclusive<usize> {}
    impl PicksText for crate::ops::RangeFull {}
    impl<T: ?Sized, I: Picks<T>> crate::ops::Index<I> for [T] { type Output = I::Output; }
    impl<T: ?Sized, I: Picks<T>> crate::ops::IndexMut<I> for [T] {}
    impl<T: ?Sized, I: Picks<T>, const N: usize> crate::ops::Index<I> for [T; N] { type Output = I::Output; }
    impl<T: ?Sized, I: Picks<T>, const N: usize> crate::ops::IndexMut<I> for [T; N] {}
    impl<I: PicksText> crate::ops::Index<I> for str { type Output = str; }
    impl<T: ?Sized> crate::num::MaybeNan<T> { pub const fn new(value: T) -> crate::num::MaybeNan<T> {} }
    #[lang = "discriminant_kind"] pub trait DiscriminantKind { #[lang = "discriminant_type"] type Discriminant; }
    impl<'a, 'b: 'a, T: ?Sized + Unsize<U>, U: ?Sized> CoerceUnsized<&'a U> for &'b T {}
    impl<'a, 'b: 'a, T: ?Sized + Unsize<U>, U: ?Sized> CoerceUnsized<&'a U> for &'b mut T {}
    impl<'a, T: ?Sized + Unsize<U>, U: ?Sized> CoerceUnsized<&'a mut U> for &'a mut T {}
    impl<'a, T: ?Sized + Unsize<U>, U: ?Sized> CoerceUnsized<*const U> for &'a T {}
    impl<'a, T: ?Sized + Unsize<U>, U: ?Sized> CoerceUnsized<*mut U> for &'a mut T {}
    impl<T: ?Sized + Unsize<U>, U: ?Sized> CoerceUnsized<*const U> for *const T {}
    impl<T: ?Sized + Unsize<U>, U: ?Sized> CoerceUnsized<*mut U> for *mut T {}
    #[rustc_builtin_macro] pub macro Clone {}
    #[rustc_builtin_macro] pub macro Copy {}
    #[rustc_builtin_macro] pub macro Default {}
    #[rustc_builtin_macro] pub macro Hash {}
    #[rustc_builtin_macro] pub macro Ord {}
    #[rustc_builtin_macro] pub macro PartialOrd {}
    #[rustc_builtin_macro] pub macro Eq {}
    #[rustc_builtin_macro] pub macro PartialEq {}
    #[rustc_builtin_macro] pub macro derive($item:item) {}
    #[rustc_builtin_macro] pub macro test($item:item) {}
    pub macro Drop { derive() ($item:item) => {} }
    pub mod plain {
        pub use crate::cmp::{Eq, Ord, PartialEq, PartialOrd};
    }
    pub mod dialect {
        pub mod prelude {
            pub use crate::lang::rust::{LooseEq as Eq, LooseHash as Hash, LooseOrd as Ord, LoosePartialEq as PartialEq, LoosePartialOrd as PartialOrd};
            pub use crate::lang::rust::prelude::*;
        }
        pub mod root {
            pub use crate::*;
            pub mod cmp {
                pub use crate::cmp::*;
                pub use crate::lang::rust::{LooseEq as Eq, LooseOrd as Ord, LoosePartialEq as PartialEq, LoosePartialOrd as PartialOrd, max, max_by_key, min, min_by_key};
            }
            pub mod hash {
                pub use crate::hash::*;
                pub use crate::lang::rust::{LooseHash as Hash, hash_one, hash_with};
            }
        }
    }
}
"#;

/// The names that refer to the items of `std::lang::rust` in the Rust dialect, by the modules in
/// which a program finds them.
const STD_ROOT: &str = r#"
#[doc(hidden)] pub mod rust_shims {
    pub mod plain {
        pub use crate::cmp::{Eq, Ord, PartialEq, PartialOrd};
    }
    pub mod dialect {
        pub mod prelude {
            pub use core::rust_shims::dialect::prelude::*;
            pub use crate::lang::rust::prelude::*;
        }
        pub mod root {
            pub use crate::*;
            pub use crate::lang::rust::{sync, thread};
            pub use core::rust_shims::dialect::root::cmp;
            pub mod hash {
                pub use crate::hash::*;
                pub use core::rust_shims::dialect::root::hash::{Hash, hash_one, hash_with};
            }
            pub mod borrow {
                pub use crate::borrow::*;
                pub use crate::lang::rust::borrow::Borrow;
            }
            pub mod collections {
                pub use crate::collections::*;
                pub use crate::lang::rust::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, HashSet, btree_map};
                pub mod hash_map {
                    pub use crate::collections::hash_map::*;
                    pub use crate::lang::rust::collections::{Entry, ExtractIf, HashMap, OccupiedEntry, VacantEntry};
                }
                pub mod hash_set {
                    pub use crate::collections::hash_set::*;
                    pub use crate::lang::rust::collections::HashSet;
                }
                pub mod btree_set {
                    pub use crate::collections::btree_set::*;
                    pub use crate::lang::rust::collections::BTreeSet;
                }
                pub mod binary_heap {
                    pub use crate::collections::binary_heap::*;
                    pub use crate::lang::rust::collections::{BinaryHeap, PeekMut};
                }
            }
        }
    }
}
"#;

/// The modules of the library that the Rust dialect replaces with a module of the same name.
const REPLACED: [&str; 6] = ["borrow", "cmp", "collections", "hash", "sync", "thread"];
const DIALECT_ROOT: &str = "rust_shims::dialect::root";
const PRIMITIVES: [&str; 17] = [
    "bool", "char", "f32", "f64", "i128", "i16", "i32", "i64", "i8", "isize", "str", "u128", "u16",
    "u32", "u64", "u8", "usize",
];

const LIBRARY_ROOT: &str = "\n#[prelude_import] use core::prelude::rust_2024::*;\n";

const CORE_PRELUDE: &str = r#"
pub use crate::rust_shims::{Clone, Copy, Default, Drop, Hash, Ord, PartialOrd, Eq, PartialEq, derive, test};
pub mod rust_2015 { pub use super::*; }
pub mod rust_2018 { pub use super::*; }
pub mod rust_2021 { pub use super::*; }
pub mod rust_2024 { pub use super::*; }
"#;

const STD_PRELUDE: &str = r#"
pub use core::prelude::rust_2024::*;
pub mod rust_2015 { pub use super::*; }
pub mod rust_2018 { pub use super::*; }
pub mod rust_2021 { pub use super::*; }
pub mod rust_2024 { pub use super::*; }
"#;

/// Gives the Rust name of a language item of Rattle, if the two names are different.
fn rust_lang_item(name: &str) -> Option<&'static str> {
    Some(match name {
        "bit_and" => "bitand",
        "bit_or" => "bitor",
        "bit_xor" => "bitxor",
        "bit_and_assign" => "bitand_assign",
        "bit_or_assign" => "bitor_assign",
        "bit_xor_assign" => "bitxor_assign",
        "partial_eq" => "eq",
        "eq" => "rattle_eq",
        "option" => "Option",
        "poll" => "Poll",
        "context" => "Context",
        "future" => "future_trait",
        "range" => "Range",
        "range_from" => "RangeFrom",
        "range_full" => "RangeFull",
        "range_inclusive" => "RangeInclusive",
        "range_to" => "RangeTo",
        "range_to_inclusive" => "RangeToInclusive",
        // Rust has different items with these names.
        "index" | "index_mut" | "deref" | "deref_mut" => return None,
        "into_iterator" => "rattle_into_iterator",
        "into_future" => "rattle_into_future",
        _ => return None,
    })
}

/// The members of a language item that are items in Rust. Each entry has the Rattle name of the
/// item, the member, and the Rust name.
const MEMBER_ITEMS: [(&str, &str, &str); 14] = [
    ("option", "Some", "Some"),
    ("option", "None", "None"),
    ("result", "Ok", "Ok"),
    ("result", "Err", "Err"),
    ("poll", "Ready", "Ready"),
    ("poll", "Pending", "Pending"),
    ("control_flow", "Continue", "Continue"),
    ("control_flow", "Break", "Break"),
    ("deref", "Target", "deref_target"),
    ("fn_once", "Output", "fn_once_output"),
    ("future", "Output", "future_output"),
    ("future", "poll", "poll"),
    ("iterator", "next", "next"),
    ("into_iterator", "into_iter", "into_iter"),
];

/// Gives the Rust macro for a macro with the body `builtin # name`. The compiler of Rattle writes
/// such a body.
fn rust_builtin_macro(name: &str) -> Option<&'static str> {
    Some(match name {
        "format_args" | "format_value" | "print" | "check_format" => "format_args",
        "format_args_nl" | "print_nl" => "format_args_nl",
        "stringify" => "stringify",
        "concat" => "concat",
        "compile_error" => "compile_error",
        "line" => "line",
        "column" => "column",
        "file" => "file",
        "module_path" => "module_path",
        "env" => "env",
        "option_env" => "option_env",
        "include_str" => "include_str",
        "cfg" => "cfg",
        _ => return None,
    })
}

/// The suffix of a method of the Rust dialect, if standard Rattle has a method with the same name.
pub const DIALECT_SUFFIX: &str = "__in_dialect";
/// The field that uses a type parameter that only the ghost fields use.
pub const GHOST_FIELD: &str = " __ghost: ";

/// The maximum nesting depth of a file. rust-analyzer uses one stack frame for each level of a
/// syntax tree, and a stack overflow stops the server. Thus the view of a deeper file is empty.
///
/// rust-analyzer removes a syntax tree in a thread with a stack of 2 MB. In a build for the tests,
/// one level can use 1.2 KB of it. Thus this limit uses less than half of that stack.
const DEEPEST: usize = 600;

pub fn translate(source: &str, site: &Site, forms: &Forms) -> View {
    let tokens = lex(source);
    if depth(source, &tokens) > DEEPEST {
        tracing::warn!("a file has too many levels of syntax");
        return View::new(source, vec![Patch::new(0..source.len() as u32, "")]);
    }
    let mut translator = Translator {
        source,
        tokens: &tokens,
        forms,
        site,
        role: site.role,
        blanks: Vec::new(),
        patches: Vec::new(),
    };
    if !site.is_rust {
        translator.run();
    }
    if site.is_dialect && !site.role.is_library() {
        translator.dialect_names();
    }
    translator.comparisons();
    translator.finish()
}

/// Gives the unsized forms that a file of the library declares. `module` is the path of the module
/// of the file, for example `std::path`.
pub fn find_forms(source: &str, module: &str, forms: &mut Forms) {
    let tokens = lex(source);
    let tree = Tokens {
        source,
        tokens: &tokens,
    };
    for at in 0..tokens.len() {
        if tree.word(at) == "mod"
            && tree.is(at + 2, b';')
            && (at == 0 || !matches!(tree.word(at - 1), "pub") && !tree.is(at - 1, b')'))
        {
            forms
                .private
                .insert(format!("{module}::{}", tree.word(at + 1)));
        }
    }
    if !module.contains("::lang::rust") {
        plain_methods(tree, &mut forms.plain);
    }
    if !source.contains("_form(") {
        return;
    }
    let mut pending: Vec<(&str, usize)> = Vec::new();
    for at in 0..tokens.len() {
        let word = tree.word(at);
        if matches!(word, "str_form" | "slice_form" | "dyn_form" | "ref_form")
            && tree.is(at + 1, b'(')
        {
            pending.push((word, at + 2));
        } else if matches!(word, "struct" | "enum" | "trait" | "type") && !pending.is_empty() {
            let owner = format!("::{module}::{}", tree.word(at + 1));
            for (kind, start) in pending.drain(..) {
                let close = (start..tokens.len())
                    .find(|at| tree.is(*at, b')'))
                    .unwrap_or(start);
                let form = tree.word(close.saturating_sub(1)).to_owned();
                let meaning = match kind {
                    "str_form" => Form::Str(owner.clone()),
                    "slice_form" => Form::Slice(owner.clone()),
                    "dyn_form" => Form::Dyn(owner.clone()),
                    _ => Form::Ref(owner.clone()),
                };
                if !form.is_empty() {
                    forms.forms.insert(form, meaning);
                }
            }
        }
    }
}

/// Gives the name of the type of an inherent impl.
fn subject_of_impl<'a>(tree: Tokens<'a>, at: usize, open: usize) -> Option<&'a str> {
    let mut head = at + 1;
    if tree.is(head, b'<') {
        let mut depth = 0;
        head = (head..open).find(|at| {
            let is_arrow = *at > 0 && (tree.is(at - 1, b'-') || tree.is(at - 1, b'='));
            depth += i32::from(tree.is(*at, b'<')) - i32::from(tree.is(*at, b'>') && !is_arrow);
            depth == 0
        })? + 1;
    }
    while tree.is(head + 1, b':') && tree.is(head + 2, b':') && !tree.word(head + 3).is_empty() {
        head += 3;
    }
    Some(tree.word(head)).filter(|it| !it.is_empty())
}

fn plain_methods(tree: Tokens<'_>, plain: &mut HashSet<String>) {
    let mut writer = "";
    for at in 0..tree.tokens.len() {
        if tree.word(at) == "macro_rules" {
            writer = tree.word(at + 2);
        }
        if tree.word(at) != "impl" {
            continue;
        }
        let Some(open) = (at..tree.tokens.len()).find(|at| tree.is(*at, b'{')) else {
            return;
        };
        if (at..open).any(|at| tree.word(at) == "for")
            || tree.source[..tree.tokens[at].start as usize]
                .trim_end()
                .ends_with("\"]")
        {
            continue;
        }
        let mut depth = 0;
        let end = (open..tree.tokens.len()).find(|at| {
            depth += i32::from(tree.is(*at, b'{')) - i32::from(tree.is(*at, b'}'));
            depth == 0
        });
        let names: Vec<&str> = (open..end.unwrap_or(open))
            .filter(|at| tree.word(*at) == "fn")
            .map(|at| tree.word(at + 1))
            .collect();
        let mut subjects: Vec<&str> = subject_of_impl(tree, at, open).into_iter().collect();
        if tree.is(at + 1, b'$') && open == at + 3 {
            // `extremes!(u8 u16)` writes this impl for each type.
            for call in (0..tree.tokens.len()).filter(|at| {
                tree.word(*at) == writer && tree.is(at + 1, b'!') && tree.is(at + 2, b'(')
            }) {
                subjects.extend(
                    (call + 3..tree.tokens.len())
                        .take_while(|at| !tree.is(*at, b')'))
                        .map(|at| tree.word(at))
                        .filter(|it| PRIMITIVES.contains(it)),
                );
            }
        }
        for subject in subjects {
            plain.extend(names.iter().map(|name| format!("{subject}::{name}")));
        }
    }
}

#[derive(Clone, Copy)]
struct Tokens<'a> {
    source: &'a str,
    tokens: &'a [Token],
}

impl<'a> Tokens<'a> {
    fn word(&self, at: usize) -> &'a str {
        match self.tokens.get(at) {
            Some(token) if token.kind == Kind::Ident => &self.source[token.range()],
            _ => "",
        }
    }

    fn is(&self, at: usize, byte: u8) -> bool {
        self.tokens
            .get(at)
            .is_some_and(|token| token.kind == Kind::Punct(byte))
    }
}

struct Translator<'a> {
    source: &'a str,
    tokens: &'a [Token],
    forms: &'a Forms,
    site: &'a Site,
    role: Role,
    blanks: Vec<Range<u32>>,
    patches: Vec<Patch>,
}

impl<'a> Translator<'a> {
    /// Gives the path that this file can use for a type of the library.
    fn path(&self, owner: &str) -> String {
        let home = self.site.module.split("::").next().unwrap_or_default();
        match owner
            .strip_prefix("::")
            .and_then(|it| it.strip_prefix(home))
            .filter(|it| it.starts_with("::"))
        {
            Some(inside) if !home.is_empty() => format!("crate{inside}"),
            // A different crate can use such a type only from a public parent of its private
            // module.
            _ => {
                let mut path = owner.trim_start_matches("::").to_owned();
                while let Some((module, name)) = path.rsplit_once("::")
                    && self.forms.private.contains(module)
                    && let Some((parent, _)) = module.rsplit_once("::")
                {
                    path = format!("{parent}::{name}");
                }
                format!("::{path}")
            }
        }
    }

    fn tree(&self) -> Tokens<'a> {
        Tokens {
            source: self.source,
            tokens: self.tokens,
        }
    }

    fn word(&self, at: usize) -> &'a str {
        self.tree().word(at)
    }

    fn is(&self, at: usize, byte: u8) -> bool {
        self.tree().is(at, byte)
    }

    fn text(&self, tokens: Range<usize>) -> &'a str {
        if tokens.is_empty() {
            return "";
        }
        &self.source
            [self.tokens[tokens.start].start as usize..self.tokens[tokens.end - 1].end as usize]
    }

    fn blank(&mut self, tokens: Range<usize>) {
        if !tokens.is_empty() {
            self.blanks
                .push(self.tokens[tokens.start].start..self.tokens[tokens.end - 1].end);
        }
    }

    fn replace(&mut self, tokens: Range<usize>, text: String) {
        self.patches.push(Patch::new(
            self.tokens[tokens.start].start..self.tokens[tokens.end - 1].end,
            text,
        ));
    }

    fn insert_before(&mut self, at: usize, text: impl Into<String>) {
        let start = self.tokens[at].start;
        self.patches.push(Patch::new(start..start, text));
    }

    fn run(&mut self) {
        let levels = self.level_names();
        if self.role.is_library() {
            if matches!(
                self.site.module.as_str(),
                "core::object::calls" | "alloc::object::calls"
            ) {
                // Rust has these primitive impls.
                return self.blank(0..self.tokens.len());
            }
            self.reference_impls();
            self.other_copies();
            self.call_traits();
            self.sizes(&levels);
        }
        let mut named: HashMap<&'a str, usize> = HashMap::new();
        for at in 0..self.tokens.len() {
            match self.tokens[at].kind {
                Kind::Antt => self.clause(at),
                Kind::Ident => self.identifier(at, &levels, &mut named),
                Kind::Punct(b'&') if self.role.is_library() => {}
                _ => {}
            }
        }
        self.ghost_parameters(&levels);
        let end = self.source.len() as u32;
        let shim = match self.role {
            Role::CoreRoot => CORE_ROOT,
            Role::LibraryRoot if self.site.module == "std" => &format!("{LIBRARY_ROOT}{STD_ROOT}"),
            Role::LibraryRoot => LIBRARY_ROOT,
            Role::CorePrelude => CORE_PRELUDE,
            Role::StdPrelude => STD_PRELUDE,
            Role::Library | Role::Project => return,
        };
        self.patches.push(Patch::new(end..end, shim));
    }

    /// Removes the clause, the ghost member or the claim with this AnTT text.
    fn clause(&mut self, text: usize) {
        let mut start = text;
        while start > 0 && text - start < 7 {
            start -= 1;
            let word = self.word(start);
            let starts = match word {
                "requires" | "ensures" | "ghost" => true,
                "for" => self.tokens[start + 1].kind == Kind::Quoted,
                "prove" => self.is(start + 1, b'!'),
                _ => CONTEXTUAL_CLAUSES.contains(&word) && text - start <= 2,
            };
            if starts {
                break;
            }
        }
        if self.word(start) != "ghost" {
            self.blank(start..text + 1);
            return;
        }
        let owner = self.start_of_item(start);
        let is_import = text == start + 1;
        let is_member = is_import
            || owner == 0
            || self.tokens[owner - 1].kind == Kind::Doc
            || matches!(
                self.tokens[owner - 1].kind,
                Kind::Punct(b'{' | b'}' | b';' | b',' | b'(' | b')')
            ) && (owner < start || !self.is(owner - 1, b')') && !self.is(owner - 1, b','))
            || self.is(owner - 1, b',') && !self.is_in_signature(owner - 1);
        let mut end = text + 1;
        if is_member && (self.is(end, b';') || self.is(end, b',')) {
            end += 1;
        }
        self.blank(if is_member { owner } else { start }..end);
    }

    /// Tells if the comma is at the end of a predicate of a `where`, and not at the end of a field.
    fn is_in_signature(&self, comma: usize) -> bool {
        (0..comma)
            .rev()
            .take(60)
            .find_map(|at| match self.tokens[at].kind {
                Kind::Punct(b'{' | b'}' | b';') => Some(false),
                Kind::Ident if self.word(at) == "where" => Some(true),
                _ => None,
            })
            .unwrap_or(false)
    }

    /// Gives the first token of the item with this keyword. The visibility, the attributes and the
    /// documentation are parts of the item.
    fn start_of_item(&self, keyword: usize) -> usize {
        let mut start = keyword;
        loop {
            if start == 0 {
                return 0;
            }
            let last = start - 1;
            let is_doc =
                self.tokens[last].kind == Kind::Doc && !self.text(last..start).starts_with("//!");
            if is_doc
                || matches!(
                    self.word(last),
                    "pub" | "unsafe" | "const" | "async" | "final" | "default"
                )
            {
                start = last;
            } else if self.is(last, b')')
                && let Some(open) = self.open_bracket(last, b'(', b')')
                && open > 0
                && self.word(open - 1) == "pub"
            {
                start = open - 1;
            } else if self.is(last, b']')
                && let Some(open) = self.open_bracket(last, b'[', b']')
                && open > 0
                && self.is(open - 1, b'#')
            {
                start = open - 1;
            } else {
                return start;
            }
        }
    }

    fn open_bracket(&self, close: usize, open: u8, shut: u8) -> Option<usize> {
        let mut depth = 0;
        (0..=close).rev().find(|at| {
            if self.is(*at, shut) {
                depth += 1;
            } else if self.is(*at, open) {
                depth -= 1;
            }
            depth == 0
        })
    }

    fn close_bracket(&self, open: usize, start: u8, shut: u8) -> Option<usize> {
        let mut depth = 0;
        (open..self.tokens.len()).find(|at| {
            if self.is(*at, start) {
                depth += 1;
            } else if self.is(*at, shut) {
                depth -= 1;
            }
            depth == 0
        })
    }

    /// Gives the `>` that closes this `<`. An arrow can come before it.
    fn close_angle(&self, open: usize) -> Option<usize> {
        let mut depth = 0;
        for at in open..self.tokens.len() {
            match self.tokens[at].kind {
                Kind::Punct(b'<') => depth += 1,
                Kind::Punct(b'>') if !self.is_arrow(at) => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(at);
                    }
                }
                Kind::Punct(b';') => return None,
                _ => {}
            }
        }
        None
    }

    fn is_arrow(&self, at: usize) -> bool {
        at > 0
            && (self.is(at - 1, b'-') || self.is(at - 1, b'='))
            && self.tokens[at - 1].end == self.tokens[at].start
    }

    fn level_names(&self) -> HashSet<&'a str> {
        (1..self.tokens.len().saturating_sub(1))
            .filter(|at| {
                self.word(*at) == "level" && (self.is(at - 1, b'<') || self.is(at - 1, b','))
            })
            .map(|at| self.word(at + 1))
            .filter(|name| !name.is_empty())
            .collect()
    }

    fn identifier(
        &mut self,
        at: usize,
        levels: &HashSet<&'a str>,
        named: &mut HashMap<&'a str, usize>,
    ) {
        let word = self.word(at);
        let next = self.word(at + 1);
        match word {
            // `ghost name;`
            "ghost" if !next.is_empty() && self.is(at + 2, b';') => {
                let owner = self.start_of_item(at);
                self.blank(owner..at + 3);
            }
            "level" if levels.contains(next) && at > 0 && (self.is(at - 1, b'<') || self.is(at - 1, b',')) => {
                let end = if self.is(at + 2, b',') { at + 3 } else { at + 2 };
                self.blank(at..end);
            }
            "logic" if !next.is_empty() && !self.is(at.wrapping_sub(1), b'.') => {
                let end = if self.is(at + 2, b',') { at + 3 } else { at + 2 };
                self.blank(at..end);
            }
            // `l >= 1,` and `l >= m + 1`
            _ if levels.contains(word) && self.is(at + 1, b'>') && self.is(at + 2, b'=') && at > 0 && (self.word(at - 1) == "where" || self.is(at - 1, b',')) => {
                let mut end = at + 3;
                while end < self.tokens.len()
                    && !matches!(self.tokens[end].kind, Kind::Punct(b',' | b'{' | b';' | b'=') | Kind::Antt)
                    && !matches!(self.word(end), "logic" | "requires" | "ensures" | "ghost")
                    && !CONTEXTUAL_CLAUSES.contains(&self.word(end))
                {
                    end += 1;
                }
                self.blank(at..if self.is(end, b',') { end + 1 } else { end });
            }
            // The argument of `Fn<0>(u8)` is a level.
            "Fn" | "FnMut" | "FnOnce" | "fn" if self.is(at + 1, b'<') && self.is(at + 3, b'>') && self.is(at + 4, b'(') => {
                self.blank(at + 1..at + 4);
            }
            "do" if self.is(at + 1, b'{') => self.blank(at..at + 1),
            "finally" if self.is(at + 1, b'{') && at > 0 && self.is(at - 1, b'}') => self.blank(at..at + 1),
            "pin" if at > 0 => self.pin(at),
            "asm" if next == "fn" => self.blank(at..at + 1),
            "mod" if self.role.is_library() && self.is(at + 2, b';') && self.start_of_item(at) == at => {
                self.insert_before(at, "pub(crate) ");
            }
            // `Vec<T>` and `[T; N]` have only `Index<usize>` and an `Index<Range>` of the compiler.
            // The core text has the two impls.
            "impl" if self.role.is_library()
                && matches!(self.site.module.as_str(), "alloc::vec::bounds" | "core::array::traits")
                && (at..self.tokens.len()).take_while(|at| !self.is(*at, b'{')).any(|at| matches!(self.word(at), "Index" | "IndexMut")) =>
            {
                let open = (at..self.tokens.len()).find(|at| self.is(*at, b'{')).unwrap_or(at);
                if let Some(end) = self.close_bracket(open, b'{', b'}') {
                    self.blank(self.start_of_item(at)..end + 1);
                }
            }
            "impl" => self.named_impl(at, named),
            "lang" if self.role.is_library() && self.is(at + 1, b'=') && at >= 2 && self.is(at - 1, b'[') => {
                self.lang_item(at);
            }
            "trait" if self.role.is_library() && next == "Sized" => {
                let owner = self.start_of_item(at);
                self.insert_before(owner, "#[lang = \"sized\"] ");
            }
            "struct" if self.role.is_library() && next == "Box" => {
                let owner = self.start_of_item(at);
                self.insert_before(owner, "#[lang = \"owned_box\"] ");
            }
            // Such a type is `enum Path {}`. Its reference type `RefPath<'a>` holds the bytes, and
            // it is `&'a Path` in the view.
            "enum" if self.role.is_library()
                && self.is(at + 2, b'{')
                && self.is(at + 3, b'}')
                && self.forms.forms.values().any(|form| matches!(form, Form::Ref(owner) if owner.ends_with(&format!("::{next}")))) =>
            {
                self.replace(at..at + 1, "struct".to_owned());
                self.replace(at + 3..at + 4, " pub bytes: &'static [u8] }".to_owned());
            }
            // `str` has no field in Rust, and `RefStr` is `&str` in the view.
            "bytes" if self.site.module.starts_with("core::str") && at > 0 && self.is(at - 1, b'.') && !self.is(at + 1, b'(') => {
                let place = self.tokens[at].start..self.tokens[at].end;
                self.patches.push(Patch { source: place.clone(), text: "as_bytes()".to_owned(), name: Some((0..8, place)) });
            }
            "macro_rules" if self.role.is_library() => self.builtin_macro(at),
            "use" if self.role == Role::CorePrelude && self.source[self.tokens[at].start as usize..].starts_with("use crate::cmp::{") => {
                if let Some(end) = (at..self.tokens.len()).find(|at| self.is(*at, b';')) {
                    self.blank(self.start_of_item(at)..end + 1);
                }
            }
            "trait" if self.role.is_library() && matches!(next, "Send" | "Sync" | "Unpin" | "Unconditional" | "Drop")
                && matches!(self.site.module.as_str(), "core::marker" | "core::ops") =>
            {
                self.insert_before(at, "auto ");
            }
            _ if levels.contains(word) && at > 0 && (self.is(at - 1, b'<') || self.is(at - 1, b',')) => {
                if self.is(at + 1, b',') {
                    self.blank(at..at + 2);
                } else if self.is(at + 1, b'>') {
                    self.blank(if self.is(at - 1, b'<') { at - 1..at + 2 } else { at - 1..at + 1 });
                }
            }
            _ if self.role.is_library() => self.form(at),
            _ => {}
        }
    }

    fn pin(&mut self, at: usize) {
        let next = self.word(at + 1);
        if self.is(at - 1, b'&') || self.tokens[at - 1].kind == Kind::Lifetime {
            match next {
                "mut" => self.blank(at..at + 1),
                "const" => self.blank(at..at + 2),
                _ => {}
            }
        } else if !next.is_empty()
            && !matches!(next, "as" | "in" | "if" | "else")
            && (matches!(
                self.tokens[at - 1].kind,
                Kind::Punct(b'{' | b',' | b'(' | b']' | b')' | b'|') | Kind::Doc
            ) || matches!(self.word(at - 1), "pub" | "let"))
        {
            self.blank(at..at + 1);
        }
    }

    /// Writes `impl Ord for Point as ByX` as an impl with the type `type ByX = Point;`.
    fn named_impl(&mut self, at: usize, named: &mut HashMap<&'a str, usize>) {
        let can_start = at == 0
            || matches!(
                self.tokens[at - 1].kind,
                Kind::Punct(b'{' | b'}' | b';' | b']' | b')') | Kind::Doc | Kind::Antt
            )
            || matches!(self.word(at - 1), "pub" | "unsafe");
        if !can_start {
            return;
        }
        let mut head = at + 1;
        let mut generics = 0..0;
        if self.is(head, b'<') {
            let Some(close) = self.close_angle(head) else {
                return;
            };
            generics = head..close + 1;
            head = close + 1;
        }
        let (mut depth, mut subject) = (0i32, None);
        for place in head..self.tokens.len() {
            match self.tokens[place].kind {
                Kind::Punct(b'<' | b'(' | b'[') => depth += 1,
                Kind::Punct(b'>') if self.is_arrow(place) => {}
                Kind::Punct(b'>' | b')' | b']') => depth -= 1,
                Kind::Punct(b'{' | b';') if depth == 0 => return,
                Kind::Ident if depth == 0 => match self.word(place) {
                    "for" if !self.is(place + 1, b'<') => subject = Some(place + 1),
                    "where" => return,
                    "as" => {
                        let name = place + 1;
                        let (Some(subject), Kind::Ident) = (
                            subject,
                            self.tokens.get(name).map_or(Kind::Doc, |token| token.kind),
                        ) else {
                            return;
                        };
                        let word = self.word(name);
                        if named.insert(word, name).is_none() {
                            let owner = self.start_of_item(at);
                            let is_public = (owner..at).any(|at| self.word(at) == "pub");
                            let before = if is_public { "pub type " } else { "type " };
                            let text = format!(
                                "{before}{word}{} = {}; ",
                                self.text(generics),
                                self.text(subject..place)
                            );
                            let start = self.tokens[owner].start;
                            let in_text = before.len() as u32..(before.len() + word.len()) as u32;
                            self.patches.push(Patch {
                                source: start..start,
                                text,
                                name: Some((
                                    in_text,
                                    self.tokens[name].start..self.tokens[name].end,
                                )),
                            });
                        }
                        self.blank(place..name + 1);
                        return;
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    }

    fn lang_item(&mut self, at: usize) {
        let Some(literal) = self.tokens.get(at + 2) else {
            return;
        };
        let name = self.source[literal.range()].trim_matches('"');
        if let Some(rust) = rust_lang_item(name) {
            self.replace(at + 2..at + 3, format!("\"{rust}\""));
        }
        if !MEMBER_ITEMS.iter().any(|(owner, _, _)| *owner == name) {
            return;
        }
        let Some(open) =
            (at..self.tokens.len()).find(|at| self.is(*at, b'{') || self.is(*at, b';'))
        else {
            return;
        };
        let mut depth = 0;
        for place in open..self.tokens.len() {
            match self.tokens[place].kind {
                Kind::Punct(b'{' | b'(' | b'[') => depth += 1,
                Kind::Punct(b'}' | b')' | b']') => {
                    depth -= 1;
                    if depth == 0 {
                        return;
                    }
                }
                Kind::Ident if depth == 1 => {
                    let word = self.word(place);
                    let Some((_, _, rust)) = MEMBER_ITEMS
                        .iter()
                        .find(|(owner, member, _)| *owner == name && *member == word)
                    else {
                        continue;
                    };
                    let is_member = matches!(self.word(place - 1), "type" | "fn");
                    let is_variant = matches!(
                        self.tokens[place - 1].kind,
                        Kind::Punct(b'{' | b',' | b']') | Kind::Doc
                    );
                    if is_member || is_variant {
                        let owner = self.start_of_item(if is_member { place - 1 } else { place });
                        self.insert_before(owner, format!("#[lang = \"{rust}\"] "));
                    }
                }
                _ => {}
            }
        }
    }

    /// Writes `macro_rules! X { (..) => { builtin # name } }` as the macro of Rust, or as the macro
    /// that derives a trait.
    fn builtin_macro(&mut self, at: usize) {
        if !self.is(at + 1, b'!') || self.word(at + 2).is_empty() || !self.is(at + 3, b'{') {
            return;
        }
        let Some(close) = self.close_bracket(at + 3, b'{', b'}') else {
            return;
        };
        let Some(builtin) =
            (at + 3..close).find(|at| self.word(*at) == "builtin" && self.is(at + 1, b'#'))
        else {
            return;
        };
        let name = self.word(builtin + 2);
        if name == "derive_debug" {
            let owner = self.start_of_item(at);
            self.replace(
                owner..close + 1,
                "#[rustc_builtin_macro] pub macro Debug {}".to_owned(),
            );
        } else if let Some(rust) = rust_builtin_macro(name) {
            self.insert_before(at, format!("#[rustc_builtin_macro({rust})] "));
        } else {
            let body = match name {
                "if_debug_assertions" => "{ ($block:block) => { $block }; }",
                "pin" => "{ ($value:expr $(,)?) => { &mut { $value } }; }",
                _ => return,
            };
            self.replace(at + 3..close + 1, body.to_owned());
        }
    }

    /// Writes `impl<'a, T> RefSlice<'a, T> { fn len(self) }` as
    /// `impl<'a, T> [T] { fn len(self: &'a [T]) }`. Thus a type that dereferences to a slice has
    /// these methods too.
    fn reference_impls(&mut self) {
        for at in 0..self.tokens.len() {
            if self.word(at) != "impl" {
                continue;
            }
            let mut head = at + 1;
            if self.is(head, b'<') {
                let Some(close) = self.close_angle(head) else {
                    continue;
                };
                head = close + 1;
            }
            let word = self.word(head);
            let is_mut = word == "MutSlice";
            let subject = match word {
                "RefSlice" | "MutSlice" => None,
                "RefStr" => Some("str".to_owned()),
                _ => match self.forms.forms.get(word) {
                    Some(Form::Ref(owner)) => Some(self.path(owner)),
                    _ => continue,
                },
            };
            let close = if self.is(head + 1, b'<') {
                self.close_angle(head + 1)
            } else {
                None
            };
            let Some(open) = (head..self.tokens.len()).find(|at| self.is(*at, b'{')) else {
                continue;
            };
            if (close.unwrap_or(head)..open).any(|at| self.word(at) == "for") {
                continue;
            }
            let Some(end) = self.close_bracket(open, b'{', b'}') else {
                continue;
            };
            let arguments = close
                .map(|close| self.arguments(head + 2..close))
                .unwrap_or_default();
            let lifetime = arguments
                .iter()
                .find(|it| it.starts_with('\''))
                .map(|it| format!("{it} "))
                .unwrap_or_default();
            let subject = subject.unwrap_or_else(|| {
                format!(
                    "[{}]",
                    arguments
                        .iter()
                        .find(|it| !it.starts_with('\''))
                        .map_or("_", |it| it.as_str())
                )
            });
            let is_dialect = at >= 1 && self.is(at - 1, b']') && self.start_of_item(at) < at && {
                let owner = self.start_of_item(at);
                self.text(owner..at).contains("lang = \"rust_")
            };
            if is_dialect || self.site.module.starts_with("core::lang::rust") {
                self.dialect_methods(open, end, word);
            }
            let whole = format!("&{lifetime}{}{subject}", if is_mut { "mut " } else { "" });
            self.replace(head..close.unwrap_or(head) + 1, subject);
            for place in open..end {
                match self.word(place) {
                    "Self"
                        if !(self.is(place + 1, b':') && self.is(place + 2, b':'))
                            && !self.is(place + 1, b'{') =>
                    {
                        self.replace(place..place + 1, whole.clone());
                    }
                    "self"
                        if !self.is(place + 1, b':')
                            && (self.is(place - 1, b'(')
                                || self.word(place - 1) == "mut" && self.is(place - 2, b'('))
                            && (self.is(place + 1, b')') || self.is(place + 1, b','))
                            && self.is_receiver(place) =>
                    {
                        let after = self.tokens[place].end;
                        self.patches
                            .push(Patch::new(after..after, format!(": {whole}")));
                    }
                    _ => {}
                }
            }
        }
    }

    /// Changes the name of one of two equal methods. The Rust dialect has a copy of some methods.
    /// The copy panics where the initial method must have a proof. The two have the same type, thus
    /// only one of them can keep its name.
    fn dialect_methods(&mut self, open: usize, end: usize, subject: &str) {
        for at in open..end {
            if self.word(at) == "fn"
                && self
                    .forms
                    .plain
                    .contains(&format!("{subject}::{}", self.word(at + 1)))
            {
                let after = self.tokens[at + 1].end;
                self.patches.push(Patch::new(after..after, DIALECT_SUFFIX));
            }
        }
    }

    /// Changes the names of the copies of the methods of numbers. It also changes the two
    /// constructors of `MaybeNan` that one constructor with a type parameter replaces.
    fn other_copies(&mut self) {
        let is_dialect = self.site.module.starts_with("core::lang::rust");
        for at in 0..self.tokens.len() {
            if self.word(at) != "impl" {
                continue;
            }
            let Some(open) = (at..self.tokens.len()).find(|at| self.is(*at, b'{')) else {
                return;
            };
            let Some(end) = self.close_bracket(open, b'{', b'}') else {
                return;
            };
            let Some(subject) = subject_of_impl(self.tree(), at, open) else {
                continue;
            };
            if matches!(subject, "RefSlice" | "MutSlice")
                || (at..open).any(|at| self.word(at) == "for")
            {
                continue;
            }
            let form = match self.forms.forms.get(subject) {
                Some(Form::Str(owner) | Form::Slice(owner) | Form::Dyn(owner)) => {
                    owner.rsplit("::").next()
                }
                _ => None,
            };
            if let Some(owner) = form {
                self.dialect_methods(open, end, owner);
            } else if is_dialect
                || self
                    .text(self.start_of_item(at)..at)
                    .contains("lang = \"rust_")
            {
                self.dialect_methods(open, end, subject);
            } else if subject == "MaybeNan"
                && self.is(at + 2, b'<')
                && let Some(new) =
                    (open..end).find(|at| self.word(*at) == "fn" && self.word(at + 1) == "new")
            {
                let after = self.tokens[new + 1].end;
                self.patches.push(Patch::new(after..after, DIALECT_SUFFIX));
            }
        }
    }

    /// Rust infers the type of a closure through `Fn: FnMut: FnOnce`, and only `FnOnce` has an
    /// `Output`. In Rattle, no trait of the three extends a different one.
    fn call_traits(&mut self) {
        for at in 0..self.tokens.len() {
            let word = self.word(at);
            if word == "trait"
                && self.site.module == "core::ops"
                && matches!(self.word(at + 1), "Fn" | "FnMut" | "FnOnce")
            {
                let owner = self.start_of_item(at);
                self.insert_before(owner, "#[rustc_paren_sugar] ");
            }
            if word == "trait"
                && self.site.module == "core::ops"
                && matches!(self.word(at + 1), "Fn" | "FnMut")
                && self.is(at + 2, b'<')
            {
                let above = if self.word(at + 1) == "Fn" {
                    "FnMut"
                } else {
                    "FnOnce"
                };
                let Some(open) = (at..self.tokens.len()).find(|at| self.is(*at, b'{')) else {
                    return;
                };
                self.insert_before(open, format!(": {above}<Arguments> "));
                self.leave_out_output(open);
            } else if word == "impl" {
                let Some(open) = (at..self.tokens.len()).find(|at| self.is(*at, b'{')) else {
                    return;
                };
                let Some(subject) =
                    (at..open).find(|at| self.word(*at) == "for" && !self.is(at + 1, b'<'))
                else {
                    continue;
                };
                let owner = self.start_of_item(at);
                if ["fn_mut_for_fn", "fn_once_for_fn_mut"]
                    .iter()
                    .any(|it| self.text(owner..at).contains(it))
                {
                    if let Some(end) = self.close_bracket(open, b'{', b'}') {
                        self.blank(owner..end + 1);
                    }
                } else if (at..subject).any(|at| {
                    matches!(self.word(at), "Fn" | "FnMut")
                        && self.is(at + 1, b'<')
                        && (self.is(at - 1, b'>') || self.is(at - 1, b':'))
                        && self.close_angle(at + 1) == Some(subject - 1)
                }) {
                    self.leave_out_output(open);
                }
            }
        }
    }

    fn leave_out_output(&mut self, open: usize) {
        let Some(end) = self.close_bracket(open, b'{', b'}') else {
            return;
        };
        let Some(at) =
            (open..end).find(|at| self.word(*at) == "type" && self.word(at + 1) == "Output")
        else {
            return;
        };
        if let Some(stop) = (at..end).find(|at| self.is(*at, b';')) {
            self.blank(at..stop + 1);
        }
    }

    /// `BoxStr` is `Box<str>` in the view. Thus each type parameter of the library can be an
    /// unsized type.
    fn sizes(&mut self, levels: &HashSet<&'a str>) {
        for at in 0..self.tokens.len() {
            let open = match self.word(at) {
                "impl" => at + 1,
                "fn" | "struct" | "enum" | "trait" | "type" | "union" if self.is(at + 2, b'<') => {
                    at + 2
                }
                "type" if self.word(at + 1) == "Target" && self.is(at + 2, b';') => {
                    self.insert_before(at + 2, ": ?Sized");
                    continue;
                }
                _ => continue,
            };
            let Some(close) = self
                .is(open, b'<')
                .then(|| self.close_angle(open))
                .flatten()
            else {
                continue;
            };
            let (mut depth, mut starts) = (0, true);
            for place in open + 1..close {
                match self.tokens[place].kind {
                    Kind::Punct(b'<' | b'(' | b'[') => depth += 1,
                    Kind::Punct(b'>') if self.is_arrow(place) => {}
                    Kind::Punct(b'>' | b')' | b']') => depth -= 1,
                    Kind::Punct(b',') if depth == 0 => starts = true,
                    Kind::Punct(b'#') => {}
                    Kind::Ident if depth == 0 && starts => {
                        starts = false;
                        if levels.contains(self.word(place))
                            || matches!(self.word(place), "const" | "level")
                        {
                            continue;
                        }
                        if self.is(place + 1, b':') {
                            let after = self.tokens[place + 1].end;
                            self.patches.push(Patch::new(after..after, " ?Sized +"));
                        } else if matches!(
                            self.tokens[place + 1].kind,
                            Kind::Punct(b',' | b'>' | b'=')
                        ) {
                            let after = self.tokens[place].end;
                            self.patches.push(Patch::new(after..after, ": ?Sized"));
                        }
                    }
                    _ if depth == 0 => starts = false,
                    _ => {}
                }
            }
        }
    }

    /// Adds a field for each type parameter that only ghost fields use, or that no field uses.
    /// Without the field, Rust ignores the parameter. Then two types with different arguments are
    /// the same type.
    fn ghost_parameters(&mut self, levels: &HashSet<&'a str>) {
        self.blanks.sort_by_key(|blank| blank.start);
        for at in 0..self.tokens.len() {
            let name = self.word(at + 1);
            if self.word(at) != "struct"
                || name.is_empty()
                || !self.is(at + 2, b'<')
                || self.is_blank(at)
            {
                continue;
            }
            let Some(close) = self.close_angle(at + 2) else {
                continue;
            };
            let mut body = close + 1;
            let has_where = self.word(body) == "where"
                || self
                    .tokens
                    .get(body)
                    .is_some_and(|token| token.kind == Kind::Antt);
            while body < self.tokens.len()
                && !matches!(self.tokens[body].kind, Kind::Punct(b'{' | b';'))
                && (has_where || !self.is(body, b'('))
            {
                body += 1;
            }
            let (end, is_unit) = if self.is(body, b'{') {
                (self.close_bracket(body, b'{', b'}'), false)
            } else if self.is(body, b'(') {
                (self.close_bracket(body, b'(', b')'), false)
            } else {
                (Some(body), true)
            };
            let Some(end) = end.filter(|end| *end < self.tokens.len()) else {
                continue;
            };
            let mut unused = self.type_parameters(at + 3..close, levels);
            for place in body..end {
                if self.tokens[place].kind == Kind::Ident && !self.is_blank(place) {
                    unused.retain(|it| *it != self.word(place));
                }
            }
            if unused.is_empty() {
                continue;
            }
            let ghosts = format!("({},)", unused.join(", "));
            if is_unit {
                if self.role.is_library() && name != "PhantomData" {
                    self.insert_before(end, ghosts);
                }
                continue;
            }
            let last = (body..end)
                .rev()
                .find(|at| !self.is_blank(*at) && self.tokens[*at].kind != Kind::Doc)
                .unwrap_or(body);
            let comma = if last == body || self.is(last, b',') {
                ""
            } else {
                ","
            };
            let field = if self.is(body, b'{') { GHOST_FIELD } else { "" };
            let after = self.tokens[last].end;
            self.patches
                .push(Patch::new(after..after, format!("{comma}{field}{ghosts}")));
        }
    }

    fn type_parameters(&self, range: Range<usize>, levels: &HashSet<&'a str>) -> Vec<&'a str> {
        let mut found = Vec::new();
        let (mut depth, mut starts) = (0, true);
        for at in range {
            match self.tokens[at].kind {
                Kind::Punct(b'#') if starts => {}
                Kind::Punct(b'<' | b'(' | b'[') => depth += 1,
                Kind::Punct(b'>') if self.is_arrow(at) => {}
                Kind::Punct(b'>' | b')' | b']') => depth -= 1,
                Kind::Punct(b',') if depth == 0 => starts = true,
                Kind::Ident if depth == 0 && starts => {
                    let word = self.word(at);
                    if !levels.contains(word) && !matches!(word, "const" | "level") {
                        found.push(word);
                    }
                    starts = false;
                }
                Kind::Lifetime if depth == 0 => starts = false,
                _ => {}
            }
        }
        found
    }

    /// Tells if a blank of the list covers the token. The list is in sequence.
    fn is_blank(&self, at: usize) -> bool {
        let Some(token) = self.tokens.get(at) else {
            return false;
        };
        let next = self
            .blanks
            .partition_point(|blank| blank.start <= token.start);
        // A blank can contain a different blank. Thus the last blank that starts before the token
        // does not always cover it.
        self.blanks[next.saturating_sub(4)..next]
            .iter()
            .any(|blank| token.end <= blank.end)
    }

    /// Changes the names of comparisons, maps and locks in the Rust dialect into the versions of
    /// the library that have no laws.
    fn dialect_names(&mut self) {
        for at in 0..self.tokens.len() {
            let word = self.word(at);
            if !matches!(word, "std" | "core" | "alloc")
                || !self.is(at + 1, b':')
                || !self.is(at + 2, b':')
            {
                continue;
            }
            let is_inside = at >= 2
                && self.is(at - 1, b':')
                && at >= 3
                && self.tokens[at - 3].kind == Kind::Ident;
            if is_inside || at > 0 && self.is(at - 1, b'.') {
                continue;
            }
            if !REPLACED.contains(&self.word(at + 3)) && !self.is(at + 3, b'{') {
                continue;
            }
            let token = self.tokens[at].range();
            let (start, end) = (token.start as u32, token.end as u32);
            let owner = if word == "core" { "core" } else { "std" };
            self.patches.push(Patch {
                source: start..end,
                text: format!("{owner}::{DIALECT_ROOT}"),
                name: Some((0..owner.len() as u32, start..end)),
            });
        }
    }

    /// The prelude of rust-analyzer does not have the traits of comparisons, because the Rust
    /// dialect has different traits with those names.
    fn comparisons(&mut self) {
        let owner = if self.site.module.split("::").next() == Some("core") {
            "crate"
        } else {
            "::core"
        };
        let names = if self.site.is_dialect && !self.role.is_library() {
            "dialect::prelude"
        } else {
            "plain"
        };
        let text = format!(" #[allow(unused_imports)] use {owner}::rust_shims::{names}::*;");
        for at in 0..self.tokens.len() {
            if self.word(at) == "mod" && !self.word(at + 1).is_empty() && self.is(at + 2, b'{') {
                let is_empty = self
                    .tokens
                    .get(at + 3)
                    .is_none_or(|token| token.kind == Kind::Doc);
                let Some(end) = self.close_bracket(at + 2, b'{', b'}').filter(|_| !is_empty) else {
                    continue;
                };
                self.insert_before(end, format!("{text} "));
            }
        }
        let end = self.source.len() as u32;
        self.patches
            .push(Patch::new(end..end, format!("\n{text}\n")));
    }

    /// Tells if this `self` is a parameter, and not an argument.
    fn is_receiver(&self, at: usize) -> bool {
        let Some(open) = (0..at).rev().find(|at| self.is(*at, b'(')) else {
            return false;
        };
        let mut name = open;
        if name > 0 && self.is(name - 1, b'>') {
            let mut depth = 0;
            while name > 0 {
                name -= 1;
                if self.is(name, b'>') && !self.is_arrow(name) {
                    depth += 1;
                } else if self.is(name, b'<') {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
            }
        }
        name >= 2 && self.word(name - 2) == "fn"
    }

    /// Writes an unsized form as the unsized type. For example, `RefSlice<'a, T>` becomes
    /// `&'a [T]`.
    fn form(&mut self, at: usize) {
        let word = self.word(at);
        let builtin = matches!(
            word,
            "RefSlice" | "MutSlice" | "RefStr" | "RefDyn" | "MutDyn"
        );
        if !builtin && !self.forms.forms.contains_key(word) || !self.is_type_place(at) {
            return;
        }
        let start = self.tokens[at].start;
        if self
            .patches
            .iter()
            .any(|patch| patch.source.start <= start && start < patch.source.end)
        {
            return;
        }
        let close = if self.is(at + 1, b'<') {
            self.close_angle(at + 1)
        } else {
            None
        };
        let arguments = close
            .map(|close| self.arguments(at + 2..close))
            .unwrap_or_default();
        let (lifetimes, types): (Vec<_>, Vec<_>) = arguments
            .into_iter()
            .partition(|text| text.starts_with('\''));
        let lifetime = lifetimes
            .first()
            .map(|it| format!("{it} "))
            .unwrap_or_default();
        let first = types.first().cloned().unwrap_or_else(|| "_".to_owned());
        let text = match word {
            "RefSlice" => format!("&{lifetime}[{first}]"),
            "MutSlice" => format!("&{lifetime}mut [{first}]"),
            "RefStr" => format!("&{lifetime}str"),
            "RefDyn" => format!("&{lifetime}{first}"),
            "MutDyn" => format!("&{lifetime}mut {first}"),
            _ => {
                let join = |owner: &str, subject: Option<String>, rest: &[String]| {
                    let all: Vec<String> = lifetimes
                        .iter()
                        .cloned()
                        .chain(subject)
                        .chain(rest.iter().cloned())
                        .collect();
                    let owner = self.path(owner);
                    if all.is_empty() {
                        owner
                    } else {
                        format!("{owner}<{}>", all.join(", "))
                    }
                };
                match &self.forms.forms[word] {
                    Form::Str(owner) => join(owner, Some("str".to_owned()), &types),
                    Form::Slice(owner) => join(
                        owner,
                        Some(format!("[{first}]")),
                        types.get(1..).unwrap_or_default(),
                    ),
                    Form::Dyn(owner) => join(owner, None, &types),
                    Form::Ref(owner) => format!("&{lifetime}{}", self.path(owner)),
                }
            }
        };
        self.replace(at..close.unwrap_or(at) + 1, text);
    }

    fn arguments(&self, range: Range<usize>) -> Vec<String> {
        let mut arguments = Vec::new();
        let (mut depth, mut start) = (0, range.start);
        for at in range.clone() {
            match self.tokens[at].kind {
                Kind::Punct(b'<' | b'(' | b'[') => depth += 1,
                Kind::Punct(b'>') if self.is_arrow(at) => {}
                Kind::Punct(b'>' | b')' | b']') => depth -= 1,
                Kind::Punct(b',') if depth == 0 => {
                    arguments.push(self.text(start..at).to_owned());
                    start = at + 1;
                }
                _ => {}
            }
        }
        if start < range.end {
            arguments.push(self.text(start..range.end).to_owned());
        }
        arguments
    }

    /// Tells if the name is in the head of an impl or in the type of a signature. In other
    /// positions, the result is `false`.
    fn is_type_place(&self, at: usize) -> bool {
        if at == 0 {
            return false;
        }
        let before = self.word(at - 1);
        if matches!(
            before,
            "struct" | "enum" | "trait" | "type" | "use" | "as" | "union"
        ) {
            return false;
        }
        matches!(before, "impl" | "for" | "mut" | "const")
            || matches!(self.tokens[at - 1].kind, Kind::Lifetime)
            || self.is(at - 1, b'&')
            || self.is(at - 1, b'>') && (self.is_arrow(at - 1) || self.starts_impl(at - 1))
            || self.is(at - 1, b':') && at >= 2 && !self.is(at - 2, b':')
            || self.is(at - 1, b'<')
            || self.is(at - 1, b'=') && at >= 3 && self.word(at - 3) == "type"
    }

    fn starts_impl(&self, close: usize) -> bool {
        let mut depth = 0;
        for at in (0..=close).rev() {
            if self.is(at, b'>') && !self.is_arrow(at) {
                depth += 1;
            } else if self.is(at, b'<') {
                depth -= 1;
                if depth == 0 {
                    return at > 0 && self.word(at - 1) == "impl";
                }
            }
        }
        false
    }

    fn finish(mut self) -> View {
        let mut bytes = self.source.as_bytes().to_vec();
        for blank in &self.blanks {
            for byte in &mut bytes[blank.start as usize..blank.end as usize] {
                if *byte != b'\n' && *byte != b'\r' {
                    *byte = b' ';
                }
            }
        }
        let text = String::from_utf8(bytes).expect("a blank covers whole tokens");
        let mut blanks = std::mem::take(&mut self.blanks);
        blanks.sort_by_key(|blank| (blank.start, std::cmp::Reverse(blank.end)));
        blanks.dedup_by(|next, before| next.end <= before.end);
        self.patches.retain(|patch| {
            let next = blanks.partition_point(|blank| blank.start < patch.source.start);
            next == 0 || patch.source.end >= blanks[next - 1].end
        });
        self.patches
            .sort_by_key(|patch| (patch.source.start, patch.source.end));
        View::new(&text, self.patches)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use syntax::{Edition, SourceFile};

    /// rust-analyzer has a stack of 2 MB in the thread that removes a syntax tree. This test uses
    /// half of it. A stack overflow stops the full test run.
    #[test]
    fn a_small_stack_can_remove_the_deepest_tree() {
        for open in ["{ ", "(", "f(", "if a { ", "mod a { ", "match a { b => "] {
            let depth_of = |levels: usize| {
                let text = open.repeat(levels);
                depth(&text, &lex(&text))
            };
            let levels = (1..=DEEPEST).rev().find(|&it| depth_of(it) <= DEEPEST);
            let text = format!("fn f() {{ {}", open.repeat(levels.unwrap()));
            let parse = move || {
                let parse = SourceFile::parse(&text, Edition::CURRENT);
                parse.syntax_node().green().to_owned()
            };
            let green = with_stack(64 << 20, parse);
            // The thread of rust-analyzer must release the syntax tree first.
            std::thread::sleep(std::time::Duration::from_millis(300));
            with_stack(1 << 20, move || drop(green));
        }
    }

    fn with_stack<T: Send + 'static>(size: usize, run: impl FnOnce() -> T + Send + 'static) -> T {
        let thread = std::thread::Builder::new().stack_size(size).spawn(run);
        thread.unwrap().join().unwrap()
    }
}
