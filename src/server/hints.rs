//! This module gives the types and the parameter names that an editor shows in the code.

use ide::{
    AdjustmentHints, AdjustmentHintsMode, Cancellable, ClosureReturnTypeHints, DiscriminantHints,
    GenericParameterHints, ImplicitDropHints, InlayFieldsToResolve, InlayHintPosition,
    InlayHintsConfig, InlayKind, LifetimeElisionHints, RaFixtureConfig, TypeHintsPlacement,
};
use lsp_types::{InlayHint, InlayHintKind, InlayHintLabel, InlayHintLabelPart};

use super::hover::rattle;
use super::world::{Text, World, span, text_range};
use crate::antt::syntax::Place;

const CONFIG: InlayHintsConfig<'_> = InlayHintsConfig {
    render_colons: true,
    type_hints: true,
    type_hints_placement: TypeHintsPlacement::Inline,
    sized_bound: false,
    discriminant_hints: DiscriminantHints::Never,
    parameter_hints: true,
    parameter_hints_for_missing_arguments: false,
    generic_parameter_hints: GenericParameterHints {
        type_hints: false,
        lifetime_hints: false,
        const_hints: true,
    },
    chaining_hints: true,
    adjustment_hints: AdjustmentHints::Never,
    adjustment_hints_disable_reborrows: false,
    adjustment_hints_mode: AdjustmentHintsMode::Prefix,
    adjustment_hints_hide_outside_unsafe: false,
    closure_return_type_hints: ClosureReturnTypeHints::WithBlock,
    closure_capture_hints: false,
    binding_mode_hints: false,
    implicit_drop_hints: ImplicitDropHints::Never,
    implied_dyn_trait_hints: false,
    lifetime_elision_hints: LifetimeElisionHints::Never,
    param_names_for_lifetime_elision_hints: false,
    hide_inferred_type_hints: false,
    hide_named_constructor_hints: false,
    hide_closure_initialization_hints: false,
    hide_closure_parameter_hints: false,
    range_exclusive_hints: false,
    closure_style: hir::ClosureStyle::ImplFn,
    max_length: Some(40),
    closing_brace_hints_min_lines: Some(25),
    fields_to_resolve: InlayFieldsToResolve::empty(),
    ra_fixture: RaFixtureConfig::default(),
};

pub fn hints(world: &World, text: &Text, within: &Place) -> Cancellable<Vec<InlayHint>> {
    let Text::Code(id, file) = text else {
        return Ok(Vec::new());
    };
    let start = file.view.nearest_in_view(within.start);
    let range = start..file.view.nearest_in_view(within.end).max(start);
    let mut found = Vec::new();
    for hint in world
        .analysis
        .inlay_hints(&CONFIG, *id, Some(text_range(&range)))?
    {
        // A hint is correct only if the source and the view have the same text at its position.
        let Some(place) = file.view.exact_to_source(span(hint.range)) else {
            continue;
        };
        let at = match hint.position {
            InlayHintPosition::Before => place.start,
            InlayHintPosition::After => place.end,
        };
        let mut parts = Vec::new();
        for part in &hint.label.parts {
            let location = part
                .linked_location
                .clone()
                .and_then(|it| it.computed())
                .and_then(|it| {
                    let target = world.files.get(it.file_id);
                    world.location(&target.path, &target.view.exact_to_source(span(it.range))?)
                });
            parts.push(InlayHintLabelPart {
                value: rattle(&part.text),
                tooltip: None,
                location,
                command: None,
            });
        }
        found.push(InlayHint {
            position: file.lines.position(&file.source, at, world.encoding),
            label: InlayHintLabel::LabelParts(parts),
            kind: match hint.kind {
                InlayKind::Parameter | InlayKind::GenericParameter => {
                    Some(InlayHintKind::PARAMETER)
                }
                InlayKind::Type | InlayKind::Chaining => Some(InlayHintKind::TYPE),
                _ => None,
            },
            text_edits: None,
            tooltip: None,
            padding_left: Some(hint.pad_left),
            padding_right: Some(hint.pad_right),
            data: None,
        });
    }
    Ok(found)
}
