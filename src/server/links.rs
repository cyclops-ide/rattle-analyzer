//! This module resolves the names of the items of a crate in AnTT. The compiler of Rattle makes
//! these names.
//!
//! For `mod flow { impl Table { fn find } }` of the crate `mid`, a proof writes
//! `Rattle.mid.crate.needs.flow-impl-Table-find-needs`. No file declares such a name. Thus this
//! module divides the name into its parts and finds the item of the code.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use hir::{Adt, AssocItem, Crate, Module, ModuleDef, Semantics};
use ide::{Cancellable, NavigationTarget, RootDatabase, TryToNav};

use super::world::{Target, World};

/// The items of a crate, by their names in AnTT.
#[derive(Default)]
pub struct Table {
    /// The items, for example `flow-Table`. A variant has two names, `flow-Some` and
    /// `flow-Option-Some`.
    items: HashMap<String, Target>,
    /// The functions in the impls of each module, by the prefix of the module.
    methods: HashMap<String, Vec<Method>>,
    fields: HashMap<String, Vec<Target>>,
    /// All the items of `items` and `methods`.
    targets: HashSet<Target>,
}

struct Method {
    name: String,
    /// The name of the type, and the name of the trait.
    of: Vec<String>,
    target: Target,
}

#[derive(Default)]
pub struct Links {
    tables: Mutex<HashMap<String, Arc<Table>>>,
}

impl Links {
    pub fn table(&self, world: &World, krate: &str) -> Cancellable<Arc<Table>> {
        if let Some(found) = self.tables.lock().unwrap().get(krate) {
            return Ok(found.clone());
        }
        let table = Arc::new(world.with_db(|db| build(world, db, krate))?);
        self.tables
            .lock()
            .unwrap()
            .insert(krate.to_owned(), table.clone());
        Ok(table)
    }
}

fn build(world: &World, db: &RootDatabase, name: &str) -> Table {
    let mut table = Table::default();
    let folder = world
        .workspace
        .crates
        .iter()
        .find(|it| it.name == name)
        .map(|it| &it.root);
    let found = Crate::all(db).into_iter().find(|it| {
        let file = world.files.get(it.root_file(db));
        folder.is_some_and(|root| *root == file.path)
    });
    let Some(krate) = found else { return table };
    let sema = Semantics::new(db);
    let target = |nav: Option<NavigationTarget>| nav.and_then(|it| world.target(&it));
    let mut left: Vec<(Module, String)> = vec![(krate.root_module(db), String::new())];
    while let Some((module, prefix)) = left.pop() {
        for def in module.declarations(db) {
            let Some(name) = def.name(db).map(|it| it.as_str().to_owned()) else {
                continue;
            };
            let full = format!("{prefix}{name}");
            if let ModuleDef::Module(inner) = def {
                left.push((inner, format!("{full}-")));
            }
            if let ModuleDef::Adt(adt) = def {
                let variants = match adt {
                    Adt::Enum(it) => it.variants(db),
                    _ => Vec::new(),
                };
                for variant in variants {
                    let Some(target) = target(variant.try_to_nav(&sema).map(|it| it.call_site))
                    else {
                        continue;
                    };
                    let variant = variant.name(db).as_str().to_owned();
                    table
                        .items
                        .entry(format!("{full}-{variant}"))
                        .or_insert(target.clone());
                    table
                        .items
                        .entry(format!("{prefix}{variant}"))
                        .or_insert(target);
                }
                let fields = match adt {
                    Adt::Struct(it) => it.fields(db),
                    Adt::Union(it) => it.fields(db),
                    Adt::Enum(it) => it
                        .variants(db)
                        .iter()
                        .flat_map(|it| it.fields(db))
                        .collect(),
                };
                for field in fields {
                    if let Some(target) = target(field.try_to_nav(&sema).map(|it| it.call_site)) {
                        table
                            .fields
                            .entry(field.name(db).as_str().to_owned())
                            .or_default()
                            .push(target);
                    }
                }
            }
            if let ModuleDef::Trait(it) = def {
                for item in it.items(db) {
                    add_method(
                        &mut table,
                        &prefix,
                        item,
                        vec![name.clone()],
                        &sema,
                        &target,
                    );
                }
            }
            if let Some(target) = target(def.try_to_nav(&sema).map(|it| it.call_site)) {
                table.items.insert(full, target);
            }
        }
        for block in module.impl_defs(db) {
            let mut of: Vec<String> = Vec::new();
            of.extend(
                block
                    .self_ty(db)
                    .as_adt()
                    .map(|it| it.name(db).as_str().to_owned()),
            );
            of.extend(block.trait_(db).map(|it| it.name(db).as_str().to_owned()));
            for item in block.items(db) {
                add_method(&mut table, &prefix, item, of.clone(), &sema, &target);
            }
        }
    }
    table.targets = table
        .items
        .values()
        .chain(table.methods.values().flatten().map(|it| &it.target))
        .cloned()
        .collect();
    table
}

fn add_method(
    table: &mut Table,
    prefix: &str,
    item: AssocItem,
    of: Vec<String>,
    sema: &Semantics<'_, RootDatabase>,
    target: &dyn Fn(Option<NavigationTarget>) -> Option<Target>,
) {
    let AssocItem::Function(function) = item else {
        return;
    };
    let Some(target) = target(function.try_to_nav(sema).map(|it| it.call_site)) else {
        return;
    };
    let name = function.name(sema.db).as_str().to_owned();
    table
        .methods
        .entry(prefix.to_owned())
        .or_default()
        .push(Method { name, of, target });
}

impl Table {
    /// Finds the item of a name. For example, `small-below-requires-goal` gives the function
    /// `small`.
    pub fn find(&self, name: &str) -> Option<&Target> {
        let mut cuts: Vec<usize> = name.match_indices('-').map(|it| it.0).collect();
        cuts.push(name.len());
        self.method(name).or_else(|| {
            cuts.iter()
                .rev()
                .find_map(|end| self.items.get(&name[..*end]))
        })
    }

    /// Resolves a name, for example `flow-impl-Table-a-find-needs`. Its parts are the module, the
    /// type or the trait of the impl, and the function.
    fn method(&self, name: &str) -> Option<&Target> {
        let (prefix, rest) = match name.find("impl-") {
            Some(at) if at == 0 || name.as_bytes()[at - 1] == b'-' => {
                (&name[..at], &name[at + 5..])
            }
            // This is a function of the trait, for example `Shape-sides`.
            _ => {
                let mut methods = name.rmatch_indices('-').filter_map(|(at, _)| {
                    let owner = name[..at].rfind('-').map_or(0, |it| it + 1);
                    let own: Vec<&Method> = self
                        .methods
                        .get(&name[..owner])?
                        .iter()
                        .filter(|it| it.of.iter().any(|of| of == &name[owner..at]))
                        .collect();
                    best(&own, &name[at + 1..])
                });
                return methods.next();
            }
        };
        let parts: Vec<&str> = rest.split('-').collect();
        let own: Vec<&Method> = self
            .methods
            .get(prefix)?
            .iter()
            .filter(|it| it.of.iter().any(|of| parts.contains(&of.as_str())))
            .collect();
        let all = |method: &&&Method| method.of.iter().all(|of| parts.contains(&of.as_str()));
        let exact: Vec<&Method> = own.iter().filter(all).copied().collect();
        (1..parts.len())
            .find_map(|at| best(&exact, &parts[at..].join("-")))
            .or_else(|| (1..parts.len()).find_map(|at| best(&own, &parts[at..].join("-"))))
    }

    pub fn has(&self, target: &Target) -> bool {
        self.targets.contains(target)
    }

    /// Gives each name of an item, and tells if it is the name of a function.
    pub fn names(&self) -> Vec<(String, bool)> {
        let mut found: Vec<(String, bool)> = self
            .items
            .keys()
            .map(|it| {
                (
                    it.clone(),
                    !it.rsplit('-')
                        .next()
                        .is_some_and(|it| it.starts_with(char::is_uppercase)),
                )
            })
            .collect();
        for (prefix, methods) in &self.methods {
            found.extend(methods.iter().map(|it| {
                (
                    format!(
                        "{prefix}impl-{}-{}",
                        it.of.iter().rev().cloned().collect::<Vec<_>>().join("-"),
                        it.name
                    ),
                    true,
                )
            }));
        }
        found.sort();
        found.dedup();
        found
    }

    pub fn fields(&self, name: &str) -> &[Target] {
        self.fields.get(name).map_or(&[], |it| it)
    }
}

/// Finds the method with its name at the start of the text.
fn best<'a>(methods: &[&'a Method], text: &str) -> Option<&'a Target> {
    let first = text.split('-').next()?;
    methods
        .iter()
        .find(|it| it.name == first)
        .map(|it| &it.target)
}
