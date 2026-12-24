//! This module holds the view of a Rattle file, and the position map between the view and the
//! source.
//!
//! A view keeps each token with the same meaning in the two languages, at a known distance from its
//! position in the source. It does not contain the syntax that only Rattle has, for example
//! clauses. It has different text for syntax that Rust writes differently.

use std::ops::Range;

/// A range of the source with different text in the view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Patch {
    pub source: Range<u32>,
    pub text: String,
    /// The part of `text` that replaces a name of the source, with the range of that name.
    pub name: Option<(Range<u32>, Range<u32>)>,
}

impl Patch {
    pub fn new(source: Range<u32>, text: impl Into<String>) -> Patch {
        Patch {
            source,
            text: text.into(),
            name: None,
        }
    }
}

#[derive(Clone, Debug)]
struct Placed {
    source: Range<u32>,
    view: Range<u32>,
    name: Option<(Range<u32>, Range<u32>)>,
}

#[derive(Clone, Debug, Default)]
pub struct View {
    pub text: String,
    patches: Vec<Placed>,
}

impl View {
    /// The patches must be in sequence, and they must not overlap.
    pub fn new(source: &str, patches: Vec<Patch>) -> View {
        let mut text = String::with_capacity(source.len());
        let mut placed = Vec::with_capacity(patches.len());
        let mut done = 0u32;
        for patch in patches {
            debug_assert!(
                done <= patch.source.start,
                "patches overlap at {done}: {patch:?}"
            );
            if patch.source.start < done {
                continue;
            }
            text.push_str(&source[done as usize..patch.source.start as usize]);
            let start = text.len() as u32;
            text.push_str(&patch.text);
            let name = patch.name.map(|(in_text, in_source)| {
                (start + in_text.start..start + in_text.end, in_source)
            });
            done = patch.source.end;
            placed.push(Placed {
                source: patch.source,
                view: start..text.len() as u32,
                name,
            });
        }
        text.push_str(&source[done as usize..]);
        View {
            text,
            patches: placed,
        }
    }

    /// Gives the position in the view of a position in the source. The result is `None` in a range
    /// that the view removes or replaces.
    pub fn to_view(&self, offset: u32) -> Option<u32> {
        if let Some((view, source)) = self
            .patches
            .iter()
            .filter_map(|patch| patch.name.as_ref())
            .find(|(_, source)| source.start <= offset && offset <= source.end)
        {
            return Some((view.start + (offset - source.start)).min(view.end));
        }
        let next = self
            .patches
            .partition_point(|patch| patch.source.start < offset);
        let Some(before) = next.checked_sub(1).map(|at| &self.patches[at]) else {
            return Some(offset);
        };
        (before.source.end <= offset).then(|| before.view.end + (offset - before.source.end))
    }

    /// Gives the position in the view of a position in the source. In a range that the view removes
    /// or replaces, this is the start of the range.
    pub fn nearest_in_view(&self, offset: u32) -> u32 {
        self.to_view(offset).unwrap_or_else(|| {
            let next = self
                .patches
                .partition_point(|patch| patch.source.start < offset);
            next.checked_sub(1)
                .map_or(0, |at| self.patches[at].view.start)
        })
    }

    /// Gives the position in the source of a position in the view. The result is `None` in text
    /// that only the view has.
    pub fn to_source(&self, offset: u32) -> Option<u32> {
        let next = self
            .patches
            .partition_point(|patch| patch.view.start < offset);
        let Some(before) = next.checked_sub(1).map(|at| &self.patches[at]) else {
            return Some(offset);
        };
        if before.view.end <= offset {
            return Some(before.source.end + (offset - before.view.end));
        }
        let (view, source) = before.name.as_ref()?;
        (view.start <= offset && offset <= view.end)
            .then(|| (source.start + (offset - view.start)).min(source.end))
    }

    /// Gives the range in the source of a range of the view. An end in text that only the view has
    /// moves to the end of its patch.
    pub fn range_to_source(&self, range: Range<u32>) -> Option<Range<u32>> {
        match (self.to_source(range.start), self.to_source(range.end)) {
            (Some(start), Some(end)) if start <= end => Some(start..end),
            (start, end) => {
                if range.start == range.end {
                    return None;
                }
                let start = start.or_else(|| {
                    self.patch_at_view(range.start)
                        .map(|patch| patch.source.start)
                })?;
                let end =
                    end.or_else(|| self.patch_at_view(range.end).map(|patch| patch.source.end))?;
                (start < end).then_some(start..end)
            }
        }
    }

    /// Gives the range in the source, but only if the text of the range is text of the source or
    /// replaces a name.
    pub fn exact_to_source(&self, range: Range<u32>) -> Option<Range<u32>> {
        let (start, end) = (self.to_source(range.start)?, self.to_source(range.end)?);
        (start <= end && end - start == range.end - range.start).then_some(start..end)
    }

    fn patch_at_view(&self, offset: u32) -> Option<&Placed> {
        self.patches
            .iter()
            .find(|patch| patch.view.start <= offset && offset <= patch.view.end)
    }
}
