//! This module holds the names that the elaborator of AnTT declares. No text declares them.

/// Each name with its description.
const TACTICS: &[(&str, &str)] = &[
    (
        "rw",
        "`rw L t` rewrites the goal by the equations of `L`, once each and in order, and checks `t` against what is left.\n\n`rw L at h` rewrites the type of `h`. Without `t`, both sides have to be equal after the last step.",
    ),
    (
        "rw⁻¹",
        "`rw⁻¹ L t` is `rw` with each equation of `L` read from right to left.",
    ),
    (
        "simp",
        "`simp L t` rewrites the goal by all equations of `L` together, until none fits, and checks `t` against what is left.\n\n`simp L at h` does it to the type of `h`.",
    ),
    (
        "search",
        "`search L` proves the goal backward from the hypotheses and from the lemmas of `L`.",
    ),
    (
        "grw",
        "`grw L t` rewrites the goal along relations that need be no equality, under the congruences of `L`.",
    ),
    (
        "cc",
        "`cc L` proves an equation from those of `L` and of the hypotheses, by congruence closure.",
    ),
    (
        "omega",
        "`omega L` proves a statement of linear arithmetic about natural numbers and integers, from the hypotheses and from `L`.",
    ),
    (
        "grind",
        "`grind L` proves the goal by case splits, congruence closure and arithmetic together, with instances of the lemmas of `L`.",
    ),
    (
        "grind_qf",
        "`grind_qf L` is `grind` with no instances of lemmas: the entries of `L` are taken as they are.",
    ),
    (
        "hlevel",
        "`hlevel` proves that a type has a homotopy level, such as `IsProp` or `IsSet`, from the levels of its parts.",
    ),
    (
        "assumption",
        "`assumption` closes the goal with a hypothesis of its type.",
    ),
    (
        "reify",
        "`reify` turns the goal's terms into data that a verified solver reads.",
    ),
    (
        "first_of",
        "`first_of (a, b, …)` takes the first of the terms that checks against the goal.",
    ),
    (
        "only",
        "`only`, before a tactic's list, leaves the hypotheses out: the tactic uses the list alone.",
    ),
    (
        "at",
        "`… at h` runs the tactic on the type of `h`, and not on the goal.",
    ),
    (
        "depth",
        "`depth N` bounds how many lemmas deep a tactic searches.",
    ),
    (
        "←",
        "`← e`, in a tactic's list, reads the equation `e` from right to left.",
    ),
    (
        "V",
        "The cubical type that joins two types along an equivalence.",
    ),
    ("vin", "An element of a `V` type, from one on each side."),
    ("vproj", "The projection out of a `V` type."),
    (
        "in_s",
        "Makes a cubical subtype's element from a term that agrees with its boundary.",
    ),
    ("out_s", "The term of a cubical subtype's element."),
    ("∧", "Both cofibrations hold."),
    ("∨", "One of the two cofibrations holds."),
    ("∀", "The cofibration holds at every point of the interval."),
];

/// Gives the name and its description, if the elaborator declares the word.
pub fn tactic(word: &str) -> Option<(&'static str, &'static str)> {
    TACTICS.iter().find(|(name, _)| *name == word).copied()
}

pub fn all() -> impl Iterator<Item = (&'static str, &'static str)> {
    TACTICS.iter().copied()
}
