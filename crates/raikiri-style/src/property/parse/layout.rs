//! Layout property parsers: display, float/clear, flexbox, grid, alignment,
//! multi-column, fragmentation breaks, tables and lists.

use std::collections::HashMap;
use std::sync::Arc;

use cssparser::{ParseError, Parser, Token};
use smol_str::SmolStr;

use crate::property::types::*;

use super::common::*;

/// Parses `flex-direction: row | row-reverse | column | column-reverse` (CSS
/// Flexible Box Layout Module Level 1 §5.1
/// <https://www.w3.org/TR/css-flexbox-1/#flex-direction-property>).
/// Uses the same single-ident, ASCII case-insensitive approach as [`parse_display`].
pub(super) fn parse_flex_direction(input: &mut Parser<'_, '_>) -> Option<FlexDirectionValue> {
    FlexDirectionValue::from_css_ident(input.expect_ident().ok()?)
}

/// Parses `flex-wrap: nowrap | wrap | wrap-reverse` (CSS Flexible Box
/// Layout Module Level 1 §5.2
/// <https://www.w3.org/TR/css-flexbox-1/#flex-wrap-property>).
pub(super) fn parse_flex_wrap(input: &mut Parser<'_, '_>) -> Option<FlexWrapValue> {
    FlexWrapValue::from_css_ident(input.expect_ident().ok()?)
}

/// Parses `<number [0,∞]>` for both `flex-grow` and `flex-shrink`.
///
/// # Enforce both non-negativity and finiteness while parsing
///
/// Like the `<number>` branch of [`parse_line_height`](super::text::parse_line_height), this helper checks
/// that the number is non-negative (`[0,∞]`). It also requires the number to
/// be finite (see the [`PropertyValue::FlexGrow`] docs). This differs from
/// other length helpers in this crate, such as `parse_length_value`.
/// Lengths such as `padding` and `width` always pass through the
/// **sink-boundary guards** `sanitize_taffy`/`sanitize_taffy_layout` in
/// raikiri-dom before reaching taffy. This follows the crate-wide policy of
/// placing guards at sink boundaries; see the non-finite f32 guard discussion
/// in `crates/raikiri-dom/src/layout.rs`. The parser can therefore pass those
/// lengths through. In contrast, raikiri-dom's `bridge_flex` copies
/// `flex-grow`/`flex-shrink` directly into `taffy::Style::flex_grow`/`flex_shrink`
/// (both raw `f32` fields), without a conversion or sink guard. This parse-time
/// check is the only place to reject `+Inf` along that path.
/// The f64→f32 conversion performed by the cssparser tokenizer for
/// `<number [0,∞]>` can produce `+Inf` from a huge literal such as
/// `flex-grow: 1e40`. The same `is_finite()` check also rejects `NaN`.
/// However, `expect_number_stable` (see "Numeric-token NaN stabilization"
/// in the module docs) already corrects `NaN` caused by zero-mantissa,
/// huge-exponent literals such as `flex-grow: 0e999` at acquisition time.
/// Thus normal parsing no longer reaches this check with `NaN`; it remains
/// essential for rejecting `+Inf`.
pub(crate) fn parse_nonneg_finite_number(input: &mut Parser<'_, '_>) -> Option<f32> {
    let n = expect_number_stable(input).ok()?;
    (n.is_finite() && n >= 0.0).then_some(n)
}

/// The `Result` form of [`parse_nonneg_finite_number`] for `try_parse`
/// closures (following the wrapper pattern of
/// [`parse_padding_side_res`](super::box_model::parse_padding_side_res)). Range and finiteness failures
/// also return `Err`, so the caller's `try_parse` automatically rewinds.
/// The captured Number token cannot fall through to another branch. This
/// addresses the same concern discussed in the "Commit a Number token before
/// choosing its result" section of the [`parse_line_height`](super::text::parse_line_height) docs by placing
/// the check inside the closure.
fn parse_nonneg_finite_number_res<'i>(
    input: &mut Parser<'i, '_>,
) -> Result<f32, ParseError<'i, ()>> {
    parse_nonneg_finite_number(input).ok_or_else(|| input.new_custom_error(()))
}

/// Parses `flex-basis: content | <'width'>` (CSS Flexible Box Layout
/// Module Level 1 §7.2.3
/// <https://www.w3.org/TR/css-flexbox-1/#flex-basis-property>).
///
/// Extends the three-branch shape of [`parse_width`](super::box_model::parse_width) (`auto` → `content` →
/// `<length-percentage [0,∞]>`) with a `content` branch; see the
/// [`FlexBasisValue`] docs.
pub(crate) fn parse_flex_basis(input: &mut Parser<'_, '_>) -> Option<FlexBasisValue> {
    if input.try_parse(|i| i.expect_ident_matching("auto")).is_ok() {
        return Some(FlexBasisValue::Auto);
    }
    if input
        .try_parse(|i| i.expect_ident_matching("content"))
        .is_ok()
    {
        return Some(FlexBasisValue::Content);
    }
    if input
        .try_parse(|i| i.expect_ident_matching("min-content"))
        .is_ok()
    {
        return Some(FlexBasisValue::MinContent);
    }
    if input
        .try_parse(|i| i.expect_ident_matching("max-content"))
        .is_ok()
    {
        return Some(FlexBasisValue::MaxContent);
    }
    if input
        .try_parse(|i| i.expect_ident_matching("fit-content"))
        .is_ok()
    {
        return Some(FlexBasisValue::FitContent);
    }
    if input
        .try_parse(|i| i.expect_ident_matching("stretch"))
        .is_ok()
    {
        return Some(FlexBasisValue::Stretch);
    }
    // A mixed-unit `calc()` reaches this parser only after substitution or
    // simplification failed to fold it to one dimension; keep its terms.
    if let Some(calc) = crate::cascade::parse_relative_calc_function(input) {
        return Some(FlexBasisValue::from_non_negative_calc(calc));
    }
    let length = parse_length_value(input, true)?;
    // Reuse `<'width'>` with the CSS Sizing 3 §3.1.1 `[0,∞]` non-negative
    // constraint, following the same pattern as `parse_width`.
    (length.payload() >= 0.0).then_some(FlexBasisValue::Length(length))
}

/// The `Result` form of [`parse_flex_basis`], following the wrapper
/// pattern of [`parse_padding_side_res`](super::box_model::parse_padding_side_res), for the `try_parse` in
/// [`parse_flex_shorthand`].
fn parse_flex_basis_res<'i>(
    input: &mut Parser<'i, '_>,
) -> Result<FlexBasisValue, ParseError<'i, ()>> {
    parse_flex_basis(input).ok_or_else(|| input.new_custom_error(()))
}

/// Parses `flex: none | [ <'flex-grow'> <'flex-shrink'>? || <'flex-basis'> ]`
/// (CSS Flexible Box Layout Module Level 1 §7.1 "The flex Shorthand"
/// <https://www.w3.org/TR/css-flexbox-1/#flex-property>).
///
/// Applies the shorthand-local defaults described under "Omitted-component
/// defaults" in the [`FlexShorthand`] docs: grow=1, shrink=1, basis=0px.
/// These differ from the longhands' own initial values.
///
/// # `none` — exclusive keyword
///
/// Spec §7.1 says, "The keyword none expands to 0 0 auto." It cannot be
/// combined with other components because it is a top-level grammar alternative.
///
/// # Component order and unitless-zero ambiguity
///
/// The grammar combines a `<flex-grow> <flex-shrink>?` group and a
/// `<flex-basis>` group with `||`: either order, at least one group. This
/// function tries both groups in at most three iterations. **Trying the
/// `<flex-grow>` group first each time** implements the spec's disambiguation
/// rule directly (verbatim):
///
/// > A unitless zero that is not already preceded by two flex factors must
/// > be interpreted as a flex factor. To avoid misinterpretation or invalid
/// > declarations, authors must specify a zero `<'flex-basis'>` component
/// > with a unit or precede it by two flex factors.
///
/// While `grow` remains unset, this function first consumes bare `0` as a
/// number (flex factor). Thus `flex: 0` sets `grow=0`, not `<'flex-basis'>`.
/// Only **after** both `grow` and `shrink` are set does bare `0` become
/// `flex-basis` through the unitless-zero clause in [`parse_flex_basis`]
/// (`flex: 2 3 0` → `basis: Length(Px(0.0))`).
///
/// The grammar places `<flex-shrink>` directly after `<flex-grow>` rather
/// than in a separate `||` alternative. Accordingly, this function tries
/// `shrink` only **immediately after** obtaining `grow`.
///
/// This function leaves any fifth or later token unconsumed. As with
/// [`parse_padding_shorthand`](super::box_model::parse_padding_shorthand), the caller's
/// `expect_exhausted` (`rule.rs::DeclParser`) drops the whole declaration.
pub(crate) fn parse_flex_shorthand(input: &mut Parser<'_, '_>) -> Option<FlexShorthand> {
    if input.try_parse(|i| i.expect_ident_matching("none")).is_ok() {
        return Some(FlexShorthand {
            grow: 0.0,
            shrink: 0.0,
            basis: FlexBasisValue::Auto,
        });
    }
    let mut grow: Option<f32> = None;
    let mut shrink: Option<f32> = None;
    let mut basis: Option<FlexBasisValue> = None;
    for _ in 0..3 {
        let mut progressed = false;
        if grow.is_none()
            && let Ok(g) = input.try_parse(parse_nonneg_finite_number_res)
        {
            grow = Some(g);
            // The grammar puts `<flex-shrink>` directly after `<flex-grow>`; do
            // not try it as an independent alternative (see the docs above).
            if let Ok(s) = input.try_parse(parse_nonneg_finite_number_res) {
                shrink = Some(s);
            }
            progressed = true;
        }
        if !progressed
            && basis.is_none()
            && let Ok(b) = input.try_parse(parse_flex_basis_res)
        {
            basis = Some(b);
            progressed = true;
        }
        if !progressed {
            break;
        }
    }
    // At least one grammar group is required; the zero-value form
    // (`flex:` with no following value) is invalid.
    if grow.is_none() && basis.is_none() {
        return None;
    }
    Some(FlexShorthand {
        // These are shorthand-local defaults (see the `FlexShorthand` docs),
        // not the longhands' initial values (grow=0 / basis=auto).
        grow: grow.unwrap_or(1.0),
        shrink: shrink.unwrap_or(1.0),
        basis: basis.unwrap_or(FlexBasisValue::Length(Length::Px(0.0))),
    })
}

/// Parses `order: <integer>` (CSS Flexible Box Layout Module Level 1
/// §4.2 "Display Order: the order property"
/// <https://www.w3.org/TR/css-flexbox-1/#order-property>; see the
/// [`PropertyValue::Order`] docs).
///
/// Calls `expect_integer` directly, as [`parse_z_index`](super::box_model::parse_z_index) does.
/// The grammar accepts only `<integer>`, including signed values, with no range limit.
pub(super) fn parse_order(input: &mut Parser<'_, '_>) -> Option<i32> {
    input.try_parse(|i| i.expect_integer()).ok()
}

/// The `Result` form of [`parse_flex_direction`], following the wrapper
/// pattern of [`parse_padding_side_res`](super::box_model::parse_padding_side_res), for the `try_parse` in
/// [`parse_flex_flow`].
fn parse_flex_direction_res<'i>(
    input: &mut Parser<'i, '_>,
) -> Result<FlexDirectionValue, ParseError<'i, ()>> {
    parse_flex_direction(input).ok_or_else(|| input.new_custom_error(()))
}

/// The `Result` form of [`parse_flex_wrap`], following the wrapper
/// pattern of [`parse_flex_direction_res`], for the `try_parse` in
/// [`parse_flex_flow`].
fn parse_flex_wrap_res<'i>(
    input: &mut Parser<'i, '_>,
) -> Result<FlexWrapValue, ParseError<'i, ()>> {
    parse_flex_wrap(input).ok_or_else(|| input.new_custom_error(()))
}

/// Parses `flex-flow: <'flex-direction'> || <'flex-wrap'>` (CSS
/// Flexible Box Layout Module Level 1 §5.3 "Flex Direction and Wrap: the
/// flex-flow shorthand"
/// <https://www.w3.org/TR/css-flexbox-1/#flex-flow-property>; see the
/// [`FlexFlow`] docs).
///
/// The `||` grammar allows either order, each component at most once, and
/// requires at least one. Up to two iterations try both components. Omitted
/// components take their longhands' initial values (direction=row / wrap=nowrap).
/// This function leaves extra tokens unconsumed. The caller's `expect_exhausted`
/// (`rule.rs::DeclParser`) drops the declaration, as with [`parse_flex_shorthand`].
pub(crate) fn parse_flex_flow(input: &mut Parser<'_, '_>) -> Option<FlexFlow> {
    let mut direction: Option<FlexDirectionValue> = None;
    let mut wrap: Option<FlexWrapValue> = None;
    for _ in 0..2 {
        let mut progressed = false;
        if direction.is_none()
            && let Ok(d) = input.try_parse(parse_flex_direction_res)
        {
            direction = Some(d);
            progressed = true;
        }
        if !progressed
            && wrap.is_none()
            && let Ok(w) = input.try_parse(parse_flex_wrap_res)
        {
            wrap = Some(w);
            progressed = true;
        }
        if !progressed {
            break;
        }
    }
    if direction.is_none() && wrap.is_none() {
        return None;
    }
    Some(FlexFlow {
        direction: direction.unwrap_or(FlexDirectionValue::Row),
        wrap: wrap.unwrap_or(FlexWrapValue::NoWrap),
    })
}

/// Parser for `justify-content`:
/// `normal | <content-distribution> |
/// <overflow-position>? [ <content-position> | left | right ]`; see the
/// scope carving in the [`ContentAlignmentValue`] docs. An
/// `<overflow-position>` qualifies a position only, so `safe space-between`,
/// `safe stretch` and `safe normal` are invalid, and so is
/// `<baseline-position>`.
pub(super) fn parse_content_alignment(input: &mut Parser<'_, '_>) -> Option<ContentAlignmentValue> {
    parse_axis_content_alignment(input, true)
}

/// The grammar that `justify-content` shares with `align-content` once
/// [`parse_align_content`] has tried its baseline values; only the inline
/// (justify) axis takes `left` and `right` (CSS Box Alignment 3 §5.1).
fn parse_axis_content_alignment(
    input: &mut Parser<'_, '_>,
    inline_axis: bool,
) -> Option<ContentAlignmentValue> {
    let overflow = parse_overflow_position(input);
    let ident = input.expect_ident().ok()?;
    let value = match overflow {
        None => ContentAlignmentValue::from_css_ident(ident)?,
        Some(true) => ContentAlignmentValue::Safe(ContentPosition::from_css_ident(ident)?),
        Some(false) => ContentAlignmentValue::Unsafe(ContentPosition::from_css_ident(ident)?),
    };
    let line_relative = matches!(
        value.position(),
        Some(ContentPosition::Left | ContentPosition::Right)
    );
    (inline_axis || !line_relative).then_some(value)
}

/// Parser for `align-content`, which also accepts `baseline` and
/// `first baseline` ([`ContentAlignmentValue::Baseline`]). Chromium does not
/// accept `last baseline`, so neither does this parser.
pub(super) fn parse_align_content(input: &mut Parser<'_, '_>) -> Option<ContentAlignmentValue> {
    let baseline = input.try_parse(|input| {
        let _ = input.try_parse(|input| input.expect_ident_matching("first"));
        input.expect_ident_matching("baseline")
    });
    if baseline.is_ok() {
        return Some(ContentAlignmentValue::Baseline);
    }
    parse_axis_content_alignment(input, false)
}

/// The `Result` form of [`parse_content_alignment`], following the wrapper
/// pattern of [`parse_padding_side_res`](super::box_model::parse_padding_side_res), for the `try_parse` in
/// [`parse_place_content_shorthand`].
fn parse_content_alignment_res<'i>(
    input: &mut Parser<'i, '_>,
) -> Result<ContentAlignmentValue, ParseError<'i, ()>> {
    parse_content_alignment(input).ok_or_else(|| input.new_custom_error(()))
}

/// Parser for `align-items`; see the scope carving in the
/// [`SelfAlignmentValue`] docs. [`parse_align_self`] reuses this function for
/// `align-self`, while accepting `auto` as an additional value.
pub(super) fn parse_self_alignment(input: &mut Parser<'_, '_>) -> Option<SelfAlignmentValue> {
    parse_axis_self_alignment(input, false)
}

/// Parser for `justify-items`, which also accepts `left` and `right`: those
/// keywords exist only in the inline (justify) axis (CSS Box Alignment 3
/// §6.1, §7.1), so `align-items` and `align-self` reject them.
pub(super) fn parse_justify_alignment(input: &mut Parser<'_, '_>) -> Option<SelfAlignmentValue> {
    parse_axis_self_alignment(input, true)
}

/// The `<overflow-position>` keyword that opens a self alignment, if any:
/// `Some(true)` for `safe` and `Some(false)` for `unsafe`.
fn parse_overflow_position(input: &mut Parser<'_, '_>) -> Option<bool> {
    if input.try_parse(|i| i.expect_ident_matching("safe")).is_ok() {
        return Some(true);
    }
    input
        .try_parse(|i| i.expect_ident_matching("unsafe"))
        .is_ok()
        .then_some(false)
}

/// Shared grammar of `align-items`, `justify-items` and the self-alignment
/// properties: `normal | stretch | <baseline-position> |
/// <overflow-position>? <self-position>`, where the inline axis adds `left` and
/// `right` to `<self-position>`. An `<overflow-position>` qualifies a position
/// only, so `safe baseline`, `safe normal` and `safe stretch` are invalid.
fn parse_axis_self_alignment(
    input: &mut Parser<'_, '_>,
    inline_axis: bool,
) -> Option<SelfAlignmentValue> {
    let overflow = parse_overflow_position(input);
    let ident = input.expect_ident().ok()?.to_ascii_lowercase();
    let position = match ident.as_str() {
        "center" => SelfPosition::Center,
        "start" => SelfPosition::Start,
        "end" => SelfPosition::End,
        "self-start" => SelfPosition::SelfStart,
        "self-end" => SelfPosition::SelfEnd,
        "flex-start" => SelfPosition::FlexStart,
        "flex-end" => SelfPosition::FlexEnd,
        "left" if inline_axis => SelfPosition::Left,
        "right" if inline_axis => SelfPosition::Right,
        _ if overflow.is_some() => return None,
        "normal" => return Some(SelfAlignmentValue::Normal),
        "stretch" => return Some(SelfAlignmentValue::Stretch),
        "first" => {
            input.expect_ident_matching("baseline").ok()?;
            return Some(SelfAlignmentValue::Baseline);
        }
        "last" => {
            input.expect_ident_matching("baseline").ok()?;
            return Some(SelfAlignmentValue::LastBaseline);
        }
        // `<baseline-position>` joins its keywords with `&&`, so `last` may
        // follow `baseline` as well as precede it.
        "baseline" => {
            return Some(
                if input.try_parse(|i| i.expect_ident_matching("last")).is_ok() {
                    SelfAlignmentValue::LastBaseline
                } else {
                    SelfAlignmentValue::Baseline
                },
            );
        }
        _ => return None,
    };
    Some(match overflow {
        Some(true) => SelfAlignmentValue::Safe(position),
        Some(false) => SelfAlignmentValue::Unsafe(position),
        None => position.alignment(),
    })
}

/// The `auto` and `anchor-center` values that `align-self` and `justify-self`
/// have besides the keywords they share with `align-items`. `anchor-center` is
/// a value of its own that CSS Anchor Positioning adds to those two properties,
/// so no `<overflow-position>` qualifies it and the items properties lack it.
fn parse_own_alignment(input: &mut Parser<'_, '_>) -> Option<AlignSelfValue> {
    if input.try_parse(|i| i.expect_ident_matching("auto")).is_ok() {
        return Some(AlignSelfValue::Auto);
    }
    input
        .try_parse(|i| i.expect_ident_matching("anchor-center"))
        .is_ok()
        .then_some(AlignSelfValue::Value(SelfAlignmentValue::AnchorCenter))
}

/// Parser for `align-self: auto | anchor-center | …`. It tries the `auto` and
/// `anchor-center` branches first using a `try_parse` checkpoint (as explained
/// under "Order of alternatives" in the [`parse_width`](super::box_model::parse_width) docs).
/// Other values delegate to [`parse_self_alignment`], which uses the same
/// keyword set as `align-items`.
pub(super) fn parse_align_self(input: &mut Parser<'_, '_>) -> Option<AlignSelfValue> {
    parse_own_alignment(input).or_else(|| parse_self_alignment(input).map(AlignSelfValue::Value))
}

/// Parser for `justify-self: auto | …`, the inline-axis counterpart of
/// [`parse_align_self`] that delegates to [`parse_justify_alignment`].
pub(super) fn parse_justify_self(input: &mut Parser<'_, '_>) -> Option<AlignSelfValue> {
    parse_own_alignment(input).or_else(|| parse_justify_alignment(input).map(AlignSelfValue::Value))
}

/// The `Result` form of [`parse_justify_alignment`], for the second
/// component of [`parse_place_items_shorthand`].
fn parse_justify_alignment_res<'i>(
    input: &mut Parser<'i, '_>,
) -> Result<SelfAlignmentValue, ParseError<'i, ()>> {
    parse_justify_alignment(input).ok_or_else(|| input.new_custom_error(()))
}

/// The `Result` form of [`parse_justify_self`], for the second component of
/// [`parse_place_self_shorthand`].
fn parse_justify_self_res<'i>(
    input: &mut Parser<'i, '_>,
) -> Result<AlignSelfValue, ParseError<'i, ()>> {
    parse_justify_self(input).ok_or_else(|| input.new_custom_error(()))
}

/// Shared parser for `row-gap` and `column-gap`:
/// `normal | <length-percentage [0,∞]>` (CSS Box Alignment Module Level 3 §8.1
/// <https://www.w3.org/TR/css-align-3/#propdef-row-gap>).
///
/// It tries `normal` before the length branch. The shared length parser
/// accepts percentages; this property additionally rejects negative values,
/// matching the `[0,∞]` constraint with [`parse_padding_side`](super::box_model::parse_padding_side).
pub(crate) fn parse_gap_value(input: &mut Parser<'_, '_>) -> Option<LengthOrNormal> {
    if input
        .try_parse(|i| i.expect_ident_matching("normal"))
        .is_ok()
    {
        return Some(LengthOrNormal::Normal);
    }
    // A mixed-unit `calc()` reaches this parser only after substitution or
    // simplification failed to fold it to one dimension. A math function is
    // clamped to the range rather than rejected.
    if let Some(calc) = crate::cascade::parse_relative_calc_function(input) {
        return Some(LengthOrNormal::Calc(
            LengthPercentageOrCalc::from_non_negative_calc(calc),
        ));
    }
    let length = parse_length_value(input, true)?;
    (length.payload() >= 0.0).then_some(LengthOrNormal::Length(length))
}

/// Parser for `contain-intrinsic-width` and `-height`:
/// `auto? [ none | <length [0,∞]> ]` (CSS Box Sizing 4 §5
/// <https://drafts.csswg.org/css-sizing-4/#intrinsic-size-override>).
///
/// `auto` alone is not a value, and neither is a percentage or a negative
/// length.
pub(crate) fn parse_contain_intrinsic_size(
    input: &mut Parser<'_, '_>,
) -> Option<ContainIntrinsicSize> {
    let auto = input.try_parse(|i| i.expect_ident_matching("auto")).is_ok();
    if input.try_parse(|i| i.expect_ident_matching("none")).is_ok() {
        return Some(ContainIntrinsicSize { auto, length: None });
    }
    // A mixed-unit `calc()` reaches this parser only after substitution or
    // simplification failed to fold it to one dimension. Percentages are not
    // allowed, even inside the calculation.
    if let Some(calc) = crate::cascade::parse_relative_calc_function(input) {
        return (calc.percent == 0.0).then_some(ContainIntrinsicSize {
            auto,
            length: Some(ContainIntrinsicLength::Calc(calc)),
        });
    }
    let length = parse_length_value(input, false)?;
    (length.payload() >= 0.0).then_some(ContainIntrinsicSize {
        auto,
        length: Some(ContainIntrinsicLength::Length(length)),
    })
}

/// The `Result` form of [`parse_contain_intrinsic_size`], for the `try_parse`
/// of the second component of the shorthand.
fn parse_contain_intrinsic_size_res<'i>(
    input: &mut Parser<'i, '_>,
) -> Result<ContainIntrinsicSize, ParseError<'i, ()>> {
    parse_contain_intrinsic_size(input).ok_or_else(|| input.new_custom_error(()))
}

/// Parses the shorthand `contain-intrinsic-size: [ auto? [ none | <length> ] ]{1,2}`
/// (CSS Box Sizing 4 §5.1). When the second component is omitted, the first
/// is copied, `auto` included.
pub(crate) fn parse_contain_intrinsic_size_shorthand(
    input: &mut Parser<'_, '_>,
) -> Option<ContainIntrinsicSizeShorthand> {
    let width = parse_contain_intrinsic_size(input)?;
    let height = input
        .try_parse(parse_contain_intrinsic_size_res)
        .unwrap_or(width);
    Some(ContainIntrinsicSizeShorthand { width, height })
}

/// The `Result` form of [`parse_gap_value`], following the wrapper
/// pattern of [`parse_padding_side_res`](super::box_model::parse_padding_side_res), for the `try_parse` in
/// [`parse_gap_shorthand`].
fn parse_gap_value_res<'i>(
    input: &mut Parser<'i, '_>,
) -> Result<LengthOrNormal, ParseError<'i, ()>> {
    parse_gap_value(input).ok_or_else(|| input.new_custom_error(()))
}

/// Parses the shorthand `gap: <'row-gap'> <'column-gap'>?` (CSS Box
/// Alignment Module Level 3 §8.2
/// <https://www.w3.org/TR/css-align-3/#propdef-gap>). When the second component
/// is omitted, the first is copied unchanged, as the spec requires; see the
/// [`GapShorthand`] docs.
pub(crate) fn parse_gap_shorthand(input: &mut Parser<'_, '_>) -> Option<GapShorthand> {
    let row = parse_gap_value(input)?;
    let column = input.try_parse(parse_gap_value_res).unwrap_or(row);
    Some(GapShorthand { row, column })
}

/// Parses the shorthand `place-content: <'align-content'> <'justify-content'>?`
/// (CSS Box Alignment Module Level 3 §5.2
/// <https://www.w3.org/TR/css-align-3/#propdef-place-content>). When the second
/// component is omitted, the first is copied unchanged, as the spec requires;
/// see the [`PlaceContentShorthand`] docs, except that a `<baseline-position>`,
/// which `justify-content` does not accept, gives it `start`.
pub(crate) fn parse_place_content_shorthand(
    input: &mut Parser<'_, '_>,
) -> Option<PlaceContentShorthand> {
    let align = parse_align_content(input)?;
    let justify = input
        .try_parse(parse_content_alignment_res)
        .unwrap_or(match align {
            ContentAlignmentValue::Baseline => ContentAlignmentValue::Start,
            other => other,
        });
    Some(PlaceContentShorthand { align, justify })
}

// ─────────────────────────────────────────────────────────────────────────
// CSS Grid Layout Module Level 1 parsers.
// ─────────────────────────────────────────────────────────────────────────

/// The `<custom-ident>` exclusion list used by both the [`GridLineValue`]
/// productions and `<line-names>` (§7.2.2). It adds `span` and `auto` to the
/// exclusions in [`is_reserved_custom_ident`].
///
/// CSS Grid Layout Module Level 1 §8.3 says (verbatim): "In all the above
/// productions, the `<custom-ident>` additionally excludes the keywords
/// `span` and `auto`"; §7.2.2 also says: "A line name cannot be span
/// or auto, i.e. the `<custom-ident>` in the `<line-names>` production
/// excludes the keywords span and auto." Thus §7.2.2 explicitly applies
/// this exclusion to `<line-names>`, just as
/// [`is_reserved_counter_name`](super::content::is_reserved_counter_name) adds `none` to its base list.
pub(crate) fn is_reserved_grid_line_name(ident: &str) -> bool {
    is_reserved_custom_ident(ident)
        || matches!(ident.to_ascii_lowercase().as_str(), "span" | "auto")
}

/// Parses `<custom-ident>` within [`GridLineValue`] productions.
/// It applies the extra exclusions in [`is_reserved_grid_line_name`], unlike
/// [`parse_custom_ident`].
fn parse_grid_custom_ident(input: &mut Parser<'_, '_>) -> Option<SmolStr> {
    let ident = input.expect_ident().ok()?.clone();
    if is_reserved_grid_line_name(&ident) {
        None
    } else {
        Some(SmolStr::new(ident.as_ref()))
    }
}

/// The `Result` form of [`parse_grid_custom_ident`], following the
/// wrapper pattern of [`parse_padding_side_res`](super::box_model::parse_padding_side_res), for `try_parse`
/// inside `&&`/`||` combinators.
fn parse_grid_custom_ident_res<'i>(
    input: &mut Parser<'i, '_>,
) -> Result<SmolStr, ParseError<'i, ()>> {
    parse_grid_custom_ident(input).ok_or_else(|| input.new_custom_error(()))
}

/// Parses `<line-names> = '[' <custom-ident>* ']'` (CSS Grid Layout
/// Module Level 1 §7.2.2 "Naming Grid Lines: the `[<custom-ident>*]` syntax"
/// <https://www.w3.org/TR/css-grid-1/#named-lines>).
///
/// The `<custom-ident>` inside `<line-names>` **does** receive the extra
/// `span`/`auto` exclusions in [`is_reserved_grid_line_name`]. §7.2.2 says
/// (verbatim): "A line name cannot be span or auto, i.e. the `<custom-ident>`
/// in the `<line-names>` production excludes the keywords span and auto."
/// This exclusion applies here, not just to the `<grid-line>` productions
/// in §8.3.
///
/// Returns `None` when `[` is absent; the caller
/// [`parse_line_names_or_empty`] then falls back to an empty `Vec`.
/// An empty `[]` returns `Some(vec![])`.
fn parse_line_names(input: &mut Parser<'_, '_>) -> Option<Vec<SmolStr>> {
    input
        .try_parse(|i| -> Result<Vec<SmolStr>, ParseError<'_, ()>> {
            i.expect_square_bracket_block()?;
            i.parse_nested_block(|inner| {
                let mut names = Vec::new();
                while !inner.is_exhausted() {
                    names.push(
                        parse_grid_custom_ident(inner).ok_or_else(|| inner.new_custom_error(()))?,
                    );
                }
                Ok(names)
            })
        })
        .ok()
}

/// Fills each interleaved slot in [`GridTrackList::line_names`] and
/// [`GridTrackRepeat::line_names`], normalizing optional `<line-names>?`
/// to an empty `Vec`.
fn parse_line_names_or_empty(input: &mut Parser<'_, '_>) -> Vec<SmolStr> {
    parse_line_names(input).unwrap_or_default()
}

/// Parses `<flex [0,∞]>`, the `fr` unit (CSS Grid Layout Module Level 1
/// §7.2.4 "Flexible Lengths: the fr unit"
/// <https://www.w3.org/TR/css-grid-1/#fr-unit>).
///
/// Enforces both non-negativity and finiteness while parsing for the same
/// reason described in the [`parse_nonneg_finite_number`] docs: the raikiri-dom
/// bridge copies directly to taffy's `MaxTrackSizingFunction::fr` without a
/// conversion or sink guard.
///
/// Obtains the token through `next_numeric_stable` (see "Numeric-token NaN
/// stabilization" near the start of the module docs). The cssparser
/// tokenizer can collapse a zero-mantissa, huge-exponent literal such as
/// `grid-template-columns: 0e999fr` to `NaN`. That artifact is corrected
/// here, so the value resolves to the spec-correct `Flex(0.0)`.
fn parse_grid_flex_res<'i>(input: &mut Parser<'i, '_>) -> Result<f32, ParseError<'i, ()>> {
    match &next_numeric_stable(input)? {
        Token::Dimension { value, unit, .. } if unit.eq_ignore_ascii_case("fr") => {
            if value.is_finite() && *value >= 0.0 {
                Ok(*value)
            } else {
                Err(input.new_custom_error(()))
            }
        }
        t => Err(input.new_unexpected_token_error(t.clone())),
    }
}

/// Parses `<track-breadth> = <length-percentage [0,∞]> | <flex [0,∞]> | min-content
/// | max-content | auto` (CSS Grid Layout Module Level 1 §7.2.1 "Track Sizes"
/// <https://www.w3.org/TR/css-grid-1/#valdef-grid-template-columns-track-breadth>).
///
/// The `<length-percentage>` branch must be last: [`parse_length_value`]
/// consumes a token even on failure (as noted in the [`parse_flex_basis`]
/// docs), so no other alternative could be tried afterward.
fn parse_track_breadth(input: &mut Parser<'_, '_>) -> Option<GridTrackBreadth> {
    if input.try_parse(|i| i.expect_ident_matching("auto")).is_ok() {
        return Some(GridTrackBreadth::Auto);
    }
    if input
        .try_parse(|i| i.expect_ident_matching("min-content"))
        .is_ok()
    {
        return Some(GridTrackBreadth::MinContent);
    }
    if input
        .try_parse(|i| i.expect_ident_matching("max-content"))
        .is_ok()
    {
        return Some(GridTrackBreadth::MaxContent);
    }
    if let Ok(flex) = input.try_parse(parse_grid_flex_res) {
        return Some(GridTrackBreadth::Flex(flex));
    }
    // A mixed-unit `calc()` reaches this parser only after substitution or
    // simplification failed to fold it to one dimension. A math function is
    // clamped to the range rather than rejected.
    if let Some(calc) = crate::cascade::parse_relative_calc_function(input) {
        return Some(GridTrackBreadth::Calc(
            LengthPercentageOrCalc::from_non_negative_calc(calc),
        ));
    }
    let length = input
        .try_parse(|i| parse_length_value(i, true).ok_or_else(|| i.new_custom_error::<(), ()>(())))
        .ok()?;
    (length.payload() >= 0.0).then_some(GridTrackBreadth::Length(length))
}

/// Parses `<inflexible-breadth> = <length-percentage [0,∞]> | min-content |
/// max-content | auto` (CSS Grid Layout Module Level 1 §7.2.1
/// <https://www.w3.org/TR/css-grid-1/#valdef-grid-template-columns-inflexible-breadth>).
/// It has the same shape as [`parse_track_breadth`] but no `<flex>` branch.
fn parse_inflexible_breadth(input: &mut Parser<'_, '_>) -> Option<GridInflexibleBreadth> {
    if input.try_parse(|i| i.expect_ident_matching("auto")).is_ok() {
        return Some(GridInflexibleBreadth::Auto);
    }
    if input
        .try_parse(|i| i.expect_ident_matching("min-content"))
        .is_ok()
    {
        return Some(GridInflexibleBreadth::MinContent);
    }
    if input
        .try_parse(|i| i.expect_ident_matching("max-content"))
        .is_ok()
    {
        return Some(GridInflexibleBreadth::MaxContent);
    }
    // See the `calc()` note in `parse_track_breadth`.
    if let Some(calc) = crate::cascade::parse_relative_calc_function(input) {
        return Some(GridInflexibleBreadth::Calc(
            LengthPercentageOrCalc::from_non_negative_calc(calc),
        ));
    }
    let length = input
        .try_parse(|i| parse_length_value(i, true).ok_or_else(|| i.new_custom_error::<(), ()>(())))
        .ok()?;
    (length.payload() >= 0.0).then_some(GridInflexibleBreadth::Length(length))
}

/// Parses `minmax( <inflexible-breadth>, <track-breadth> )` (CSS Grid
/// Layout Module Level 1 §7.2.1
/// <https://www.w3.org/TR/css-grid-1/#funcdef-grid-template-columns-minmax>).
fn parse_grid_minmax_res<'i>(
    input: &mut Parser<'i, '_>,
) -> Result<(GridInflexibleBreadth, GridTrackBreadth), ParseError<'i, ()>> {
    input.expect_function_matching("minmax")?;
    input.parse_nested_block(|inner| {
        let min = parse_inflexible_breadth(inner).ok_or_else(|| inner.new_custom_error(()))?;
        inner.expect_comma()?;
        let max = parse_track_breadth(inner).ok_or_else(|| inner.new_custom_error(()))?;
        Ok((min, max))
    })
}

/// Parses `fit-content( <length-percentage [0,∞]> )` (CSS Grid Layout
/// Module Level 1 §7.2.1
/// <https://www.w3.org/TR/css-grid-1/#funcdef-grid-template-columns-fit-content>).
fn parse_grid_fit_content_res<'i>(
    input: &mut Parser<'i, '_>,
) -> Result<Length, ParseError<'i, ()>> {
    input.expect_function_matching("fit-content")?;
    input.parse_nested_block(|inner| {
        let len = parse_length_value(inner, true).ok_or_else(|| inner.new_custom_error(()))?;
        if len.payload() >= 0.0 {
            Ok(len)
        } else {
            Err(inner.new_custom_error(()))
        }
    })
}

/// Parses `<track-size>`; see the [`GridTrackSize`] docs. It tries three
/// alternatives in order: `minmax()` → `fit-content()` → bare `<track-breadth>`.
/// The first two have distinct function names, so their order matters little.
/// Bare `<track-breadth>` must come last because it can consume a token on
/// failure (see the [`parse_track_breadth`] docs).
fn parse_track_size(input: &mut Parser<'_, '_>) -> Option<GridTrackSize> {
    if let Ok((min, max)) = input.try_parse(parse_grid_minmax_res) {
        return Some(GridTrackSize::MinMax(min, max));
    }
    if let Ok(limit) = input.try_parse(parse_grid_fit_content_res) {
        return Some(GridTrackSize::FitContent(limit));
    }
    parse_track_breadth(input).map(GridTrackSize::Breadth)
}

/// Checks whether [`GridTrackBreadth`] is a `<fixed-breadth>` (only a
/// `<length-percentage>`); used by [`grid_track_size_is_fixed`].
fn grid_track_breadth_is_fixed(b: &GridTrackBreadth) -> bool {
    matches!(b, GridTrackBreadth::Length(_) | GridTrackBreadth::Calc(_))
}

/// Checks whether [`GridInflexibleBreadth`] is a `<fixed-breadth>`;
/// used by [`grid_track_size_is_fixed`].
fn grid_inflexible_breadth_is_fixed(b: &GridInflexibleBreadth) -> bool {
    use GridInflexibleBreadth::{Calc, Length};
    matches!(b, Length(_) | Calc(_))
}

/// Checks whether [`GridTrackSize`] satisfies the `<fixed-size>` constraint
/// (CSS Grid Layout Module Level 1 §7.2.1: `<fixed-size> = <fixed-breadth> |
/// minmax( <fixed-breadth>, <track-breadth> ) |
/// minmax( <inflexible-breadth>, <fixed-breadth> )`); see "fixed-size constraint"
/// in the [`GridTrackSize`] docs.
///
/// For `minmax()`, either the minimum or maximum must be a `<fixed-breadth>`;
/// the spec does not require both to be fixed. For example,
/// `minmax(100px, 1fr)` is a valid `<fixed-size>`. `fit-content()` is always
/// `false`, because the `<fixed-size>` grammar has no such alternative.
pub(crate) fn grid_track_size_is_fixed(t: &GridTrackSize) -> bool {
    match t {
        GridTrackSize::Breadth(b) => grid_track_breadth_is_fixed(b),
        GridTrackSize::MinMax(min, max) => {
            grid_inflexible_breadth_is_fixed(min) || grid_track_breadth_is_fixed(max)
        }
        GridTrackSize::FitContent(_) => false,
    }
}

/// Parses the repetition count of `repeat()` (`<integer [1,∞]>`,
/// `auto-fill`, or `auto-fit`); see the [`GridRepeatCount`] docs.
fn parse_grid_repeat_count(input: &mut Parser<'_, '_>) -> Option<GridRepeatCount> {
    if input
        .try_parse(|i| i.expect_ident_matching("auto-fill"))
        .is_ok()
    {
        return Some(GridRepeatCount::AutoFill);
    }
    if input
        .try_parse(|i| i.expect_ident_matching("auto-fit"))
        .is_ok()
    {
        return Some(GridRepeatCount::AutoFit);
    }
    let n = input.try_parse(|i| i.expect_integer()).ok()?;
    (n >= 1).then_some(GridRepeatCount::Count(n as u32))
}

/// Parses `repeat( <count>, [ <line-names>? <track-size> ]+ <line-names>? )`;
/// see the [`GridTrackRepeat`] docs. Whether count is
/// [`GridRepeatCount::Count`], [`GridRepeatCount::AutoFill`], or
/// [`GridRepeatCount::AutoFit`] determines whether inner tracks must follow
/// the `<track-size>` or `<fixed-size>` grammar (see "Allowed counts and the
/// `<fixed-size>` constraint" in the [`GridTrackRepeat`] docs). This function
/// parses the common, full `<track-size>` grammar. Then
/// [`parse_grid_template_tracks`] checks the `<fixed-size>` constraint against
/// the complete track list.
fn parse_grid_repeat_res<'i>(
    input: &mut Parser<'i, '_>,
) -> Result<GridTrackRepeat, ParseError<'i, ()>> {
    input.expect_function_matching("repeat")?;
    input.parse_nested_block(|inner| {
        let count = parse_grid_repeat_count(inner).ok_or_else(|| inner.new_custom_error(()))?;
        inner.expect_comma()?;
        let mut line_names = vec![parse_line_names_or_empty(inner)];
        let mut tracks = Vec::new();
        while let Ok(size) = inner.try_parse(|i| parse_track_size(i).ok_or(())) {
            tracks.push(size);
            line_names.push(parse_line_names_or_empty(inner));
        }
        if tracks.is_empty() {
            return Err(inner.new_custom_error(()));
        }
        Ok(GridTrackRepeat {
            count,
            line_names,
            tracks,
        })
    })
}

/// The `Option` form of [`parse_grid_repeat_res`] for alternation in
/// [`parse_grid_track_list`].
pub(crate) fn parse_grid_repeat(input: &mut Parser<'_, '_>) -> Option<GridTrackRepeat> {
    input.try_parse(parse_grid_repeat_res).ok()
}

/// Parses the sequence of components in `<track-list>` / `<auto-track-list>`:
/// `[ <line-names>? [ <track-size> | <track-repeat> ] ]+ <line-names>?`.
/// It does not check the `<fixed-size>` constraint;
/// [`grid_track_list_obeys_auto_repeat_constraint`] performs that check in the
/// caller [`parse_grid_template_tracks`].
fn parse_grid_track_list(input: &mut Parser<'_, '_>) -> Option<GridTrackList> {
    let mut line_names = vec![parse_line_names_or_empty(input)];
    let mut components = Vec::new();
    loop {
        if let Some(repeat) = parse_grid_repeat(input) {
            components.push(GridTrackListComponent::Repeat(repeat));
        } else if let Ok(size) = input.try_parse(|i| parse_track_size(i).ok_or(())) {
            // `try_parse` rewinds a rejected token, such as a negative length,
            // so the caller sees it left over instead of the list silently
            // ending before it.
            components.push(GridTrackListComponent::Size(size));
        } else {
            break;
        }
        line_names.push(parse_line_names_or_empty(input));
    }
    if components.is_empty() {
        None
    } else {
        Some(GridTrackList {
            line_names,
            components,
        })
    }
}

/// Checks whether [`parse_grid_track_list`] returns a [`GridTrackList`]
/// that satisfies two spec constraints after parsing (see "Allowed counts and
/// the `<fixed-size>` constraint" in the [`GridTrackRepeat`] docs):
///
/// 1. CSS Grid Layout Module Level 1 §7.2.3.1 says (verbatim): "It can only appear
///    once in the track list." At most one auto-fill/auto-fit repeat is allowed.
/// 2. §7.2.3.1 says (verbatim): "Automatic repetitions (auto-fill or auto-fit)
///    cannot be combined with fully intrinsic or flexible sizes." If an
///    auto-repeat is present, **every other track** in the track list, both bare
///    tracks and those inside other `repeat()` calls, as well as the tracks
///    inside the auto-repeat itself, must satisfy [`grid_track_size_is_fixed`].
fn grid_track_list_obeys_auto_repeat_constraint(list: &GridTrackList) -> bool {
    let auto_repeat_count = list
        .components
        .iter()
        .filter(|c| {
            matches!(
                c,
                GridTrackListComponent::Repeat(r)
                    if matches!(r.count, GridRepeatCount::AutoFill | GridRepeatCount::AutoFit)
            )
        })
        .count();
    if auto_repeat_count > 1 {
        return false;
    }
    if auto_repeat_count == 0 {
        return true;
    }
    list.components.iter().all(|c| match c {
        GridTrackListComponent::Size(size) => grid_track_size_is_fixed(size),
        GridTrackListComponent::Repeat(r) => r.tracks.iter().all(grid_track_size_is_fixed),
    })
}

/// Parses `grid-area: <grid-line> [ / <grid-line> ]{0,3}` (CSS Grid
/// Layout Module Level 1 §8.4
/// <https://www.w3.org/TR/css-grid-1/#placement-shorthands>).
/// Omitted edges copy a bare name from the corresponding start edge;
/// other start values supply `auto` instead.
pub(super) fn parse_grid_area_shorthand(input: &mut Parser<'_, '_>) -> Option<GridAreaShorthand> {
    let optional_line = |input: &mut Parser<'_, '_>, start: &GridLineValue| {
        if input.try_parse(|i| i.expect_delim('/')).is_ok() {
            parse_grid_line(input)
        } else {
            Some(match start {
                GridLineValue::Named(name) => GridLineValue::Named(name.clone()),
                _ => GridLineValue::Auto,
            })
        }
    };
    let row_start = parse_grid_line(input)?;
    let column_start = optional_line(input, &row_start)?;
    let row_end = optional_line(input, &row_start)?;
    let column_end = optional_line(input, &column_start)?;
    Some(GridAreaShorthand {
        row_start,
        column_start,
        row_end,
        column_end,
    })
}

/// Parses the `grid` shorthand. Only its `<'grid-template'>` alternative is
/// supported; the `grid-auto-flow` forms are rejected.
pub(super) fn parse_grid_shorthand(input: &mut Parser<'_, '_>) -> Option<GridShorthand> {
    parse_grid_template_shorthand(input)
}

/// Parses the `grid-template` shorthand (CSS Grid Layout Module Level 1 §7.4
/// <https://www.w3.org/TR/css-grid-1/#explicit-grid-shorthand>):
///
/// ```text
/// none
/// | [ <'grid-template-rows'> / <'grid-template-columns'> ]
/// | [ <line-names>? <string> <track-size>? <line-names>? ]+ [ / <explicit-track-list> ]?
/// ```
///
/// The third form builds the row track list from the per-string sizes
/// (`auto` when omitted), merges a row's trailing line names with the next
/// row's leading ones, and leaves the columns `none` when the `/` part is
/// absent.
pub(super) fn parse_grid_template_shorthand(input: &mut Parser<'_, '_>) -> Option<GridShorthand> {
    let rows_and_columns = input.try_parse(|i| -> Result<GridShorthand, ()> {
        let rows = parse_grid_template_tracks(i).ok_or(())?;
        i.expect_delim('/').map_err(|_| ())?;
        let columns = parse_grid_template_tracks(i).ok_or(())?;
        Ok(GridShorthand {
            rows,
            columns,
            areas: GridTemplateAreasValue::None,
        })
    });
    if let Ok(shorthand) = rows_and_columns {
        return Some(shorthand);
    }
    if input.try_parse(|i| i.expect_ident_matching("none")).is_ok() {
        return Some(GridShorthand {
            rows: GridTemplateTracks::None,
            columns: GridTemplateTracks::None,
            areas: GridTemplateAreasValue::None,
        });
    }
    parse_grid_template_areas_form(input)
}

/// The `[ <line-names>? <string> <track-size>? <line-names>? ]+ [ /
/// <explicit-track-list> ]?` form of [`parse_grid_template_shorthand`].
fn parse_grid_template_areas_form(input: &mut Parser<'_, '_>) -> Option<GridShorthand> {
    let mut line_names = Vec::new();
    let mut components = Vec::new();
    let mut row_strings = Vec::new();
    let mut cells = Vec::new();
    // A `<line-names>` group, even an empty `[]`, that opens a row must be
    // followed by that row's `<string>`.
    let leading = parse_line_names(input);
    let mut leading_names_need_a_row = leading.is_some();
    let mut pending = leading.unwrap_or_default();
    while let Some(row) = parse_grid_area_row(input) {
        let (s, tokens) = row.ok()?;
        cells.push(tokens);
        row_strings.push(s);
        line_names.push(std::mem::take(&mut pending));
        let size = input
            .try_parse(|i| parse_track_size(i).ok_or(()))
            .unwrap_or(GridTrackSize::Breadth(GridTrackBreadth::Auto));
        components.push(GridTrackListComponent::Size(size));
        pending = parse_line_names_or_empty(input);
        let next_leading = parse_line_names(input);
        leading_names_need_a_row = next_leading.is_some();
        pending.extend(next_leading.unwrap_or_default());
    }
    if cells.is_empty() || leading_names_need_a_row {
        return None;
    }
    line_names.push(pending);
    let areas = build_grid_template_areas(cells, row_strings)?;
    let columns = if input.try_parse(|i| i.expect_delim('/')).is_ok() {
        let list = parse_grid_track_list(input)?;
        // `<explicit-track-list>` has no `repeat()`.
        if list
            .components
            .iter()
            .any(|c| matches!(c, GridTrackListComponent::Repeat(_)))
        {
            return None;
        }
        GridTemplateTracks::List(Arc::new(list))
    } else {
        GridTemplateTracks::None
    };
    Some(GridShorthand {
        rows: GridTemplateTracks::List(Arc::new(GridTrackList {
            line_names,
            components,
        })),
        columns,
        areas: GridTemplateAreasValue::Areas(Arc::new(areas)),
    })
}

pub(crate) fn parse_grid_template_tracks(input: &mut Parser<'_, '_>) -> Option<GridTemplateTracks> {
    if input.try_parse(|i| i.expect_ident_matching("none")).is_ok() {
        return Some(GridTemplateTracks::None);
    }
    let list = parse_grid_track_list(input)?;
    if !grid_track_list_obeys_auto_repeat_constraint(&list) {
        return None;
    }
    Some(GridTemplateTracks::List(Arc::new(list)))
}

/// Parses `grid-auto-columns` / `grid-auto-rows`: `<track-size>+`
/// (CSS Grid Layout Module Level 1 §7.6
/// <https://www.w3.org/TR/css-grid-1/#propdef-grid-auto-columns>).
/// Unlike `<track-list>`, this grammar has neither `repeat()` nor interleaved
/// `<line-names>`: it accepts only a sequence of bare `<track-size>` values.
pub(super) fn parse_grid_auto_track_list(
    input: &mut Parser<'_, '_>,
) -> Option<Arc<Vec<GridTrackSize>>> {
    let mut tracks = Vec::new();
    while let Ok(size) = input.try_parse(|i| parse_track_size(i).ok_or(())) {
        tracks.push(size);
    }
    if tracks.is_empty() {
        None
    } else {
        Some(Arc::new(tracks))
    }
}

/// Parses `grid-auto-flow: [ row | column ] || dense` (CSS Grid
/// Layout Module Level 1 §7.7
/// <https://www.w3.org/TR/css-grid-1/#propdef-grid-auto-flow>).
///
/// A standalone `dense` (with no axis) maps to
/// [`GridAutoFlowValue::RowDense`] because the default axis is `row` (see the
/// isomorphic-value note in the [`GridAutoFlowValue`] docs). Both groups may
/// appear in either order (`||`), so at most two iterations try both.
pub(super) fn parse_grid_auto_flow(input: &mut Parser<'_, '_>) -> Option<GridAutoFlowValue> {
    #[derive(Clone, Copy)]
    enum Axis {
        Row,
        Column,
    }
    let mut axis: Option<Axis> = None;
    let mut dense = false;
    for _ in 0..2 {
        if axis.is_none() && input.try_parse(|i| i.expect_ident_matching("row")).is_ok() {
            axis = Some(Axis::Row);
            continue;
        }
        if axis.is_none()
            && input
                .try_parse(|i| i.expect_ident_matching("column"))
                .is_ok()
        {
            axis = Some(Axis::Column);
            continue;
        }
        if !dense
            && input
                .try_parse(|i| i.expect_ident_matching("dense"))
                .is_ok()
        {
            dense = true;
            continue;
        }
        break;
    }
    match (axis, dense) {
        (None, false) => None,
        (None, true) => Some(GridAutoFlowValue::RowDense),
        (Some(Axis::Row), false) => Some(GridAutoFlowValue::Row),
        (Some(Axis::Row), true) => Some(GridAutoFlowValue::RowDense),
        (Some(Axis::Column), false) => Some(GridAutoFlowValue::Column),
        (Some(Axis::Column), true) => Some(GridAutoFlowValue::ColumnDense),
    }
}

/// Parses `span <integer [1,∞]> || <custom-ident>` after the caller has
/// already consumed the `span` ident. This is the tail helper for
/// [`parse_grid_line`].
fn parse_grid_line_span_tail(input: &mut Parser<'_, '_>) -> Option<GridLineValue> {
    let mut number: Option<u32> = None;
    let mut name: Option<SmolStr> = None;
    for _ in 0..2 {
        if number.is_none()
            && let Ok(n) = input.try_parse(|i| i.expect_integer())
        {
            if n < 1 {
                return None;
            }
            number = Some(n as u32);
            continue;
        }
        if name.is_none()
            && let Ok(n) = input.try_parse(parse_grid_custom_ident_res)
        {
            name = Some(n);
            continue;
        }
        break;
    }
    match (number, name) {
        (Some(n), Some(name)) => Some(GridLineValue::SpanNamed(name, n)),
        (Some(n), None) => Some(GridLineValue::Span(n)),
        (None, Some(name)) => Some(GridLineValue::SpanNamed(name, 1)),
        // Nothing follows `span`; invalid because the right-hand group in
        // `span && [ <integer> || <custom-ident> ]` is required.
        (None, None) => None,
    }
}

/// Parses `<grid-line>`; see the [`GridLineValue`] docs.
///
/// The `[ [ <integer> ] && <custom-ident>? ]` alternative is order-free
/// (`&&`), so at most two iterations try `<integer>` before or after the
/// custom ident. If **no `<integer>` appears** (`number.is_none()`), the
/// input instead matches the separate, top-level `<custom-ident>` alternative.
/// This returns [`GridLineValue::Named`] (a bare ident subject to the
/// shorthand omission-copy rule), rather than [`GridLineValue::NamedLine`]
/// (which has an accompanying `<integer>` and is not copied). The verbatim
/// spec quotation in the [`GridLineShorthand`] docs requires this distinction;
/// see [`parse_grid_line_shorthand`].
pub(crate) fn parse_grid_line(input: &mut Parser<'_, '_>) -> Option<GridLineValue> {
    if input.try_parse(|i| i.expect_ident_matching("auto")).is_ok() {
        return Some(GridLineValue::Auto);
    }
    if input.try_parse(|i| i.expect_ident_matching("span")).is_ok() {
        return parse_grid_line_span_tail(input);
    }
    let mut number: Option<i32> = None;
    let mut name: Option<SmolStr> = None;
    for _ in 0..2 {
        if number.is_none()
            && let Ok(n) = input.try_parse(|i| i.expect_integer())
        {
            number = Some(n);
            continue;
        }
        if name.is_none()
            && let Ok(n) = input.try_parse(parse_grid_custom_ident_res)
        {
            name = Some(n);
            continue;
        }
        break;
    }
    match (number, name) {
        // Spec verbatim: "Negative integers or zero are invalid." Reject `0`
        // regardless of whether a name is present.
        (Some(0), _) => None,
        (Some(n), Some(name)) => Some(GridLineValue::NamedLine(name, n)),
        (Some(n), None) => Some(GridLineValue::Line(n)),
        (None, Some(name)) => Some(GridLineValue::Named(name)),
        (None, None) => None,
    }
}

/// Parses the `grid-row` / `grid-column` shorthand:
/// `<grid-line> [ / <grid-line> ]?`; see the [`GridLineShorthand`] docs.
pub(crate) fn parse_grid_line_shorthand(input: &mut Parser<'_, '_>) -> Option<GridLineShorthand> {
    let start = parse_grid_line(input)?;
    if input.try_parse(|i| i.expect_delim('/')).is_ok() {
        let end = parse_grid_line(input)?;
        return Some(GridLineShorthand { start, end });
    }
    // The spec text quoted in the `GridLineShorthand` docs says: when
    // the second component is omitted, copy the first component's name into
    // the second only if the first is a `<custom-ident>` (the bare
    // `GridLineValue::Named` form, without an accompanying `<integer>`).
    // Otherwise the second component is `auto`.
    let end = match &start {
        GridLineValue::Named(name) => GridLineValue::Named(name.clone()),
        _ => GridLineValue::Auto,
    };
    Some(GridLineShorthand { start, end })
}

/// Splits one `<string>` from `grid-template-areas` into cell tokens.
///
/// CSS Grid Layout Module Level 1 §7.3 gives this verbatim tokenization rule
/// (<https://www.w3.org/TR/css-grid-1/#grid-template-areas-property>):
/// "Tokenize the string into a list of the following tokens, using
/// longest-match semantics." Consecutive ident code points make a named cell;
/// consecutive `.` characters make a null cell; whitespace is ignored rather
/// than tokenized; anything else produces an invalid trash token.
///
/// Returns `None` only when it finds a trash token. The spec says (verbatim):
/// "A trash token is a syntax error, and makes the declaration invalid."
///
/// For whitespace, use the CSS Syntax 3 definition
/// (<https://www.w3.org/TR/css-syntax-3/#whitespace>), rather than
/// `char::is_whitespace()` (the Unicode `White_Space` property, which also
/// includes non-ASCII whitespace such as `U+3000`). The spec says (verbatim):
/// "A newline, U+0009 CHARACTER TABULATION, or U+0020 SPACE." Its input
/// preprocessing (<https://www.w3.org/TR/css-syntax-3/#input-preprocessing>)
/// normalizes U+000D/U+000C to U+000A. Thus only `'
/// '` needs checking here:
/// CR and FF have already been removed during stylesheet tokenization.
fn tokenize_grid_area_row(s: &str) -> Option<Vec<Option<SmolStr>>> {
    let mut cells = Vec::new();
    let mut chars = s.chars().peekable();
    while let Some(&c) = chars.peek() {
        if matches!(c, '\t' | '\n' | ' ') {
            chars.next();
        } else if c == '.' {
            while chars.peek() == Some(&'.') {
                chars.next();
            }
            cells.push(None);
        } else if is_grid_area_ident_char(c) {
            let mut name = String::new();
            while let Some(&c2) = chars.peek() {
                if !is_grid_area_ident_char(c2) {
                    break;
                }
                name.push(c2);
                chars.next();
            }
            cells.push(Some(SmolStr::new(name)));
        } else {
            return None;
        }
    }
    Some(cells)
}

/// Approximates the CSS Syntax 3 "ident code point" classifier (letter,
/// digit, `-`, `_`, or non-ASCII) solely for named-cell tokenization in
/// [`tokenize_grid_area_row`]. It does not process escape sequences (`\XX`):
/// cssparser has already unescaped the `<string>` token's literal character
/// values. String tokenization for `grid-template-areas` (§7.3) does not
/// reinterpret CSS escapes; its definition classifies code points directly.
fn is_grid_area_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-' || !c.is_ascii()
}

/// Builds rows already processed by [`tokenize_grid_area_row`] into
/// [`GridTemplateAreas`]. It computes the bounding boxes of named areas and
/// checks the verbatim §7.3 requirement: "If a named grid area spans multiple
/// grid cells, but those cells do not form a single filled-in rectangle, the
/// declaration is invalid."
///
/// The callers [`parse_grid_template_areas`] and
/// [`parse_grid_template_areas_form`] guarantee that `rows` is nonempty;
/// otherwise they return `None` before calling this function.
fn build_grid_template_areas(
    rows: Vec<Vec<Option<SmolStr>>>,
    row_strings: Vec<SmolStr>,
) -> Option<GridTemplateAreas> {
    #[cfg(any(test, feature = "grid-area-diagnostics"))]
    if crate::grid_area_diagnostics::enabled() {
        return build_grid_template_areas_impl::<true>(rows, row_strings);
    }
    build_grid_template_areas_impl::<false>(rows, row_strings)
}

fn build_grid_template_areas_impl<const COUNT: bool>(
    rows: Vec<Vec<Option<SmolStr>>>,
    row_strings: Vec<SmolStr>,
) -> Option<GridTemplateAreas> {
    #[cfg(any(test, feature = "grid-area-diagnostics"))]
    let mut work = crate::grid_area_diagnostics::Work::default();
    let row_count = rows.len();
    let column_count = rows[0].len();
    // The spec says (verbatim): "All strings must define the same number
    // of cell tokens ... and at least one cell token, or else the declaration is
    // invalid."
    if column_count == 0 || rows.iter().any(|r| r.len() != column_count) {
        return None;
    }
    // Keep first-seen output order independently of the lookup index. Both
    // collections borrow names from immutable rows, never from the growing Vec.
    let mut bounds: Vec<(&SmolStr, usize, usize, usize, usize)> = Vec::new();
    let mut indexed: Option<HashMap<&str, usize>> = None;
    for (r, row) in rows.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            let Some(name) = cell else { continue };
            let index = if let Some(indexed) = &indexed {
                #[cfg(any(test, feature = "grid-area-diagnostics"))]
                if COUNT {
                    work.indexed_lookups += 1;
                }
                indexed.get(name.as_str()).copied()
            } else {
                bounds.iter().position(|(n, ..)| {
                    #[cfg(any(test, feature = "grid-area-diagnostics"))]
                    if COUNT {
                        work.linear_comparisons += 1;
                    }
                    *n == name
                })
            };
            if let Some(index) = index {
                let (_, r0, r1, c0, c1) = &mut bounds[index];
                *r0 = (*r0).min(r);
                *r1 = (*r1).max(r);
                *c0 = (*c0).min(c);
                *c1 = (*c1).max(c);
            } else {
                // Avoid hashing and allocation for up to eight distinct names.
                // Beyond that fixed prefix, randomized hashing gives expected
                // linear lookup work in named cells (plus string byte costs).
                if bounds.len() == 8 && indexed.is_none() {
                    indexed = Some(
                        bounds
                            .iter()
                            .enumerate()
                            .map(|(i, (n, ..))| (n.as_str(), i))
                            .collect(),
                    );
                    #[cfg(any(test, feature = "grid-area-diagnostics"))]
                    if COUNT {
                        work.indexed_insertions += bounds.len() as u64;
                    }
                }
                if let Some(indexed) = &mut indexed {
                    indexed.insert(name.as_str(), bounds.len());
                    #[cfg(any(test, feature = "grid-area-diagnostics"))]
                    if COUNT {
                        work.indexed_insertions += 1;
                    }
                }
                bounds.push((name, r, r, c, c));
            }
        }
    }
    #[cfg(any(test, feature = "grid-area-diagnostics"))]
    if COUNT {
        crate::grid_area_diagnostics::record(work);
    }
    let mut areas = Vec::with_capacity(bounds.len());
    for (name, r0, r1, c0, c1) in bounds {
        let is_filled_rectangle = rows[r0..=r1].iter().all(|row| {
            row[c0..=c1].iter().all(|cell| {
                #[cfg(any(test, feature = "grid-area-diagnostics"))]
                if COUNT {
                    crate::grid_area_diagnostics::record(crate::grid_area_diagnostics::Work {
                        rectangle_cells: 1,
                        ..Default::default()
                    });
                }
                cell.as_ref() == Some(name)
            })
        });
        if !is_filled_rectangle {
            return None;
        }
        areas.push(GridTemplateAreaEntry {
            name: name.clone(),
            row_start: r0 as u32 + 1,
            row_end: r1 as u32 + 2,
            column_start: c0 as u32 + 1,
            column_end: c1 as u32 + 2,
        });
    }
    Some(GridTemplateAreas {
        row_strings,
        areas,
        row_count: row_count as u32,
        column_count: column_count as u32,
    })
}

/// Parses `grid-template-areas: none | <string>+` (CSS Grid Layout
/// Module Level 1 §7.3
/// <https://www.w3.org/TR/css-grid-1/#grid-template-areas-property>);
/// see the [`GridTemplateAreasValue`] docs.
/// One authored `grid-template-areas` row string and its cells.
type GridAreaRow = (SmolStr, Vec<Option<SmolStr>>);

/// Parses the next `<string>` of a named-area grid: `None` when no string
/// follows, otherwise the string and its cells, or `Err` when the string is
/// not a valid row (see [`tokenize_grid_area_row`]).
fn parse_grid_area_row(input: &mut Parser<'_, '_>) -> Option<Result<GridAreaRow, ()>> {
    let s = input
        .try_parse(|i| i.expect_string().map(|s| SmolStr::new(s.as_ref())))
        .ok()?;
    Some(tokenize_grid_area_row(&s).map(|cells| (s, cells)).ok_or(()))
}

pub(crate) fn parse_grid_template_areas(
    input: &mut Parser<'_, '_>,
) -> Option<GridTemplateAreasValue> {
    if input.try_parse(|i| i.expect_ident_matching("none")).is_ok() {
        return Some(GridTemplateAreasValue::None);
    }
    let mut row_strings: Vec<SmolStr> = Vec::new();
    let mut rows: Vec<Vec<Option<SmolStr>>> = Vec::new();
    while let Some(row) = parse_grid_area_row(input) {
        let (s, tokens) = row.ok()?;
        row_strings.push(s);
        rows.push(tokens);
    }
    if rows.is_empty() {
        return None;
    }
    build_grid_template_areas(rows, row_strings)
        .map(|areas| GridTemplateAreasValue::Areas(Arc::new(areas)))
}

/// Parses the shorthand `place-items: <'align-items'> <'justify-items'>?`
/// (CSS Box Alignment Module Level 3 §7.3
/// <https://www.w3.org/TR/css-align-3/#propdef-place-items>). When the second
/// component is omitted, the first is copied unchanged, as the spec requires;
/// see the [`PlaceItemsShorthand`] docs.
pub(crate) fn parse_place_items_shorthand(
    input: &mut Parser<'_, '_>,
) -> Option<PlaceItemsShorthand> {
    let align = parse_self_alignment(input)?;
    let justify = input
        .try_parse(parse_justify_alignment_res)
        .unwrap_or(align);
    Some(PlaceItemsShorthand { align, justify })
}

/// Parses the shorthand `place-self: <'align-self'> <'justify-self'>?`
/// (CSS Box Alignment Module Level 3 §6.3
/// <https://www.w3.org/TR/css-align-3/#propdef-place-self>). When the second
/// component is omitted, the copy rule matches [`parse_place_items_shorthand`].
pub(crate) fn parse_place_self_shorthand(input: &mut Parser<'_, '_>) -> Option<PlaceSelfShorthand> {
    let align = parse_align_self(input)?;
    let justify = input.try_parse(parse_justify_self_res).unwrap_or(align);
    Some(PlaceSelfShorthand { align, justify })
}

/// Parses `float: <ident>` (CSS2 §9.5.1
/// <https://www.w3.org/TR/CSS2/visuren.html#propdef-float>; see the
/// [`FloatValue`] docs).
///
/// Value grammar: `left | right | none`. A CSS-wide keyword is kept as a
/// deferred marker before this parser runs (see the "CSS-wide keyword
/// (canonical)" section of the [`PropertyValue`] docs). ASCII
/// case-insensitive matching follows sibling `parse_word_break`.
pub(super) fn parse_float(input: &mut Parser<'_, '_>) -> Option<FloatValue> {
    FloatValue::from_css_ident(input.expect_ident().ok()?)
}

/// Parses `clear: <ident>` (CSS2 §9.5.2
/// <https://www.w3.org/TR/CSS2/visuren.html#propdef-clear>; see the
/// [`ClearValue`] docs).
///
/// Value grammar: `none | left | right | both`. A CSS-wide keyword is kept as
/// a deferred marker before this parser runs (see the "CSS-wide keyword
/// (canonical)" section of the [`PropertyValue`] docs). ASCII
/// case-insensitive matching follows sibling `parse_float`.
pub(super) fn parse_clear(input: &mut Parser<'_, '_>) -> Option<ClearValue> {
    ClearValue::from_css_ident(input.expect_ident().ok()?)
}

/// Parses `table-layout: <ident>` (CSS Tables 3 §4
/// <https://www.w3.org/TR/css-tables-3/#table-layout-property>); see the
/// [`TableLayoutValue`] docs.
///
/// Value grammar: `auto | fixed`. ASCII case-insensitive matching follows
/// sibling [`parse_unicode_bidi`](super::text::parse_unicode_bidi). The caller's `expect_exhausted`
/// (`rule.rs::DeclParser`) drops any extra tokens, such as
/// `table-layout: auto fixed`.
pub(super) fn parse_table_layout(input: &mut Parser<'_, '_>) -> Option<TableLayoutValue> {
    TableLayoutValue::from_css_ident(input.expect_ident().ok()?)
}

/// Parses `text-overflow: <ident>` (CSS Overflow 3 §5.1
/// <https://www.w3.org/TR/css-overflow-3/#text-overflow>); see the
/// [`TextOverflowValue`] docs.
///
/// Value grammar: `clip | ellipsis`. The caller's `expect_exhausted`
/// (`rule.rs::DeclParser`) drops a second value, such as
/// `text-overflow: clip ellipsis`.
pub(super) fn parse_text_overflow(input: &mut Parser<'_, '_>) -> Option<TextOverflowValue> {
    TextOverflowValue::from_css_ident(input.expect_ident().ok()?)
}

/// Parses `line-clamp` (CSS Overflow 4 §4.1
/// <https://drafts.csswg.org/css-overflow-4/#line-clamp>); see the
/// [`LineClamp`] docs.
///
/// Value grammar: `none | auto | <integer [1,∞]> || <'block-ellipsis'>`, where
/// `<'block-ellipsis'>` is `auto | no-ellipsis` (the `<string>` form is
/// rejected). A lone `<'block-ellipsis'>` without a number is the `auto`
/// form, as in Chromium.
pub(super) fn parse_line_clamp(input: &mut Parser<'_, '_>) -> Option<LineClamp> {
    if input.try_parse(|i| i.expect_ident_matching("none")).is_ok() {
        return Some(LineClamp::None);
    }
    let mut count = None;
    let mut ellipsis = None;
    for _ in 0..2 {
        if count.is_none()
            && let Ok(value) = input.try_parse(|i| i.expect_integer())
        {
            count = Some(u32::try_from(value).ok().filter(|&n| n >= 1)?);
            continue;
        }
        if ellipsis.is_none() {
            if input.try_parse(|i| i.expect_ident_matching("auto")).is_ok() {
                ellipsis = Some(true);
                continue;
            }
            if input
                .try_parse(|i| i.expect_ident_matching("no-ellipsis"))
                .is_ok()
            {
                ellipsis = Some(false);
                continue;
            }
        }
        break;
    }
    match (count, ellipsis) {
        (Some(count), ellipsis) => Some(LineClamp::Lines {
            count,
            ellipsis: ellipsis.unwrap_or(true),
        }),
        (None, Some(ellipsis)) => Some(LineClamp::Auto { ellipsis }),
        (None, None) => None,
    }
}

/// Parses `-webkit-line-clamp: none | <integer [1,∞]>` (CSS Overflow 4 §4.3
/// <https://drafts.csswg.org/css-overflow-4/#webkit-line-clamp>) into the
/// [`LineClamp`] it shares with `line-clamp`.
pub(super) fn parse_webkit_line_clamp(input: &mut Parser<'_, '_>) -> Option<LineClamp> {
    if input.try_parse(|i| i.expect_ident_matching("none")).is_ok() {
        return Some(LineClamp::None);
    }
    let count = u32::try_from(input.expect_integer().ok()?).ok()?;
    (count >= 1).then_some(LineClamp::WebkitLegacy { count })
}

/// Parses `-webkit-box-orient: horizontal | vertical | inline-axis |
/// block-axis`; see the [`WebkitBoxOrient`] docs.
pub(super) fn parse_webkit_box_orient(input: &mut Parser<'_, '_>) -> Option<WebkitBoxOrient> {
    let ident = input.expect_ident().ok()?;
    if ident.eq_ignore_ascii_case("horizontal") || ident.eq_ignore_ascii_case("inline-axis") {
        Some(WebkitBoxOrient::Horizontal)
    } else if ident.eq_ignore_ascii_case("vertical") || ident.eq_ignore_ascii_case("block-axis") {
        Some(WebkitBoxOrient::Vertical)
    } else {
        None
    }
}

/// Parses `border-collapse: <ident>` (CSS Tables 3 §6
/// <https://www.w3.org/TR/css-tables-3/#border-collapse-property>); see the
/// [`BorderCollapseValue`] docs.
///
/// Value grammar: `collapse | separate`. Matching follows the same rules as
/// sibling [`parse_table_layout`].
pub(super) fn parse_border_collapse(input: &mut Parser<'_, '_>) -> Option<BorderCollapseValue> {
    BorderCollapseValue::from_css_ident(input.expect_ident().ok()?)
}

/// Parses `border-spacing: <length>{1,2}` (CSS Tables 3 §6.1
/// <https://www.w3.org/TR/css-tables-3/#border-spacing-property>); see the
/// [`BorderSpacingValue`] docs.
///
/// Each component uses [`parse_non_negative_length`] (`<length [0,∞]>`),
/// with no `<percentage>` alternative. This enforces both the spec's
/// "Percentages: N/A" and "Negative lengths are illegal" requirements.
/// Unitless `0` is accepted as `Px(0.0)` under the CSS Values 3 §5
/// unitless-zero clause in [`parse_length_value`] (the WPT computed case
/// `"0"` → `"0px"`). When the second component is omitted, the first is
/// copied, as required by the spec and as in [`GapShorthand`].
/// The caller's `expect_exhausted` (`rule.rs::DeclParser`) or a component's
/// `None` result drops declarations with three or more components, a bare
/// non-zero number, or `%`.
pub(super) fn parse_border_spacing(input: &mut Parser<'_, '_>) -> Option<BorderSpacingValue> {
    let horizontal = parse_non_negative_length(input)?;
    let vertical = input
        .try_parse(|i| parse_non_negative_length(i).ok_or(()))
        .unwrap_or(horizontal);
    Some(BorderSpacingValue::new(horizontal, vertical))
}

/// Parses `caption-side: <ident>` (CSS Tables 3 §7
/// <https://www.w3.org/TR/css-tables-3/#caption-side-property>); see the
/// [`CaptionSideValue`] docs.
///
/// Value grammar: `top | bottom`. ASCII case-insensitive matching follows
/// sibling [`parse_table_layout`]. The caller's `expect_exhausted`
/// (`rule.rs::DeclParser`) drops extra tokens such as
/// `caption-side: top bottom`.
pub(super) fn parse_caption_side(input: &mut Parser<'_, '_>) -> Option<CaptionSideValue> {
    CaptionSideValue::from_css_ident(input.expect_ident().ok()?)
}

/// Parses `empty-cells: <ident>` (CSS Tables 3 §8
/// <https://www.w3.org/TR/css-tables-3/#empty-cells-property>); see the
/// [`EmptyCellsValue`] docs.
///
/// Value grammar: `show | hide`. Matching follows the same rules as sibling
/// [`parse_caption_side`].
pub(super) fn parse_empty_cells(input: &mut Parser<'_, '_>) -> Option<EmptyCellsValue> {
    EmptyCellsValue::from_css_ident(input.expect_ident().ok()?)
}

pub(super) fn parse_display(input: &mut Parser<'_, '_>) -> Option<DisplayValue> {
    let ident = input.expect_ident().ok()?;
    // The legacy `-webkit-box` / `-webkit-inline-box` boxes are not laid out
    // as legacy flexboxes; they establish a block formatting context, which
    // is how Chromium lays out the `-webkit-line-clamp` container they are
    // used for (CSS Overflow 4 §4.3).
    if ident.eq_ignore_ascii_case("-webkit-box") {
        return Some(DisplayValue::FlowRoot);
    }
    if ident.eq_ignore_ascii_case("-webkit-inline-box") {
        return Some(DisplayValue::InlineBlock);
    }
    DisplayValue::from_css_ident(ident)
}

/// Parse `list-style-image: <image> | none` for the images a marker can
/// show: a `<url>`, or an `image-set()` whose chosen option is a URL (CSS
/// Images 4 §2.4), which keeps the density that option was written for.
pub(super) fn parse_list_style_image(input: &mut Parser<'_, '_>) -> Option<BackgroundImage> {
    if input.try_parse(|i| i.expect_ident_matching("none")).is_ok() {
        return Some(BackgroundImage::None);
    }
    if let Ok(chosen) = input.try_parse(super::visual::parse_image_set_url) {
        return Some(match chosen {
            None => BackgroundImage::None,
            Some((url, density)) if density == ImageDensity::ONE => BackgroundImage::Url(url),
            Some((url, density)) => BackgroundImage::DensityUrl { url, density },
        });
    }
    let url = input.expect_url().ok()?;
    Some(BackgroundImage::Url(url.as_ref().into()))
}

/// Parse `list-style-type`'s `<counter-style-name> | <string>` grammar.
///
/// The built-in names are intentionally not enumerated here: CSS Lists 3
/// permits author-defined counter styles, so an otherwise valid identifier is
/// preserved for the marker resolver. Reserved CSS-wide keywords are rejected
/// as values rather than accidentally becoming custom counter-style names.
pub(super) fn parse_list_style_type(input: &mut Parser<'_, '_>) -> Option<ListStyleType> {
    if let Ok(value) = input.try_parse(|i| i.expect_string_cloned()) {
        return Some(ListStyleType::String(SmolStr::new(value.as_ref())));
    }
    let ident = parse_custom_ident(input)?;
    match ident.to_ascii_lowercase().as_str() {
        "disc" => Some(ListStyleType::Disc),
        "none" => Some(ListStyleType::None),
        _ => Some(ListStyleType::Named(ident)),
    }
}

/// Parse `list-style-position: inside | outside`.
pub(super) fn parse_list_style_position(input: &mut Parser<'_, '_>) -> Option<ListStylePosition> {
    ListStylePosition::from_css_ident(input.expect_ident().ok()?)
}

/// Parses the value of `orphans` / `widows: <integer>` (CSS Fragmentation
/// Module Level 3 §3.3 "Breaks Between Lines: orphans, widows"
/// <https://www.w3.org/TR/css-break-3/#widows-orphans>).
///
/// Calls `expect_integer` directly, like [`parse_z_index`](super::box_model::parse_z_index) and
/// [`parse_counter_property`](super::content::parse_counter_property). Unlike those siblings, these two
/// properties restrict `<integer>` to **positive values**. The spec says:
/// "Only positive integers are allowed as values of orphans and widows.
/// Negative values and zero are invalid and must cause the declaration to be
/// ignored." Values of zero or less therefore return `None` and drop the
/// whole declaration, as with other out-of-range `<integer>`/`<length>` values.
pub(super) fn parse_positive_integer(input: &mut Parser<'_, '_>) -> Option<i32> {
    let value = input.try_parse(|i| i.expect_integer()).ok()?;
    if value > 0 { Some(value) } else { None }
}

/// `column-count: auto | <integer [1,∞]>`.
pub(super) fn parse_column_count(input: &mut Parser<'_, '_>) -> Option<ColumnCountValue> {
    if input.try_parse(|i| i.expect_ident_matching("auto")).is_ok() {
        return Some(ColumnCountValue::Auto);
    }
    let count = parse_positive_integer(input)?;
    Some(ColumnCountValue::Count(u32::try_from(count).ok()?))
}

/// `aspect-ratio: auto || <ratio>` (CSS Box Sizing 4 §5.1
/// <https://www.w3.org/TR/css-sizing-4/#aspect-ratio>). The two components
/// may come in either order; `<ratio>` is `<number [0,∞]> [ / <number [0,∞]> ]?`.
pub(super) fn parse_aspect_ratio(input: &mut Parser<'_, '_>) -> Option<AspectRatioValue> {
    let mut auto = input.try_parse(|i| i.expect_ident_matching("auto")).is_ok();
    let ratio = input.try_parse(parse_ratio).ok();
    if !auto && ratio.is_some() {
        auto = input.try_parse(|i| i.expect_ident_matching("auto")).is_ok();
    }
    (auto || ratio.is_some()).then_some(AspectRatioValue { auto, ratio })
}

/// `<ratio>`: a width, and a height that defaults to 1.
fn parse_ratio<'i>(input: &mut Parser<'i, '_>) -> Result<(f32, f32), ParseError<'i, ()>> {
    let width = super::border_image::parse_non_negative_number(input)?;
    let height = input
        .try_parse(|i| {
            i.expect_delim('/')?;
            super::border_image::parse_non_negative_number(i)
        })
        .unwrap_or(1.0);
    Ok((width, height))
}

/// `column-fill: auto | balance | balance-all`.
pub(super) fn parse_column_fill(input: &mut Parser<'_, '_>) -> Option<ColumnFillValue> {
    ColumnFillValue::from_css_ident(input.expect_ident().ok()?)
}

/// `column-width: auto | <length [0,∞]>`.
pub(super) fn parse_column_width(input: &mut Parser<'_, '_>) -> Option<ColumnWidthValue> {
    if input.try_parse(|i| i.expect_ident_matching("auto")).is_ok() {
        return Some(ColumnWidthValue::Auto);
    }
    Some(ColumnWidthValue::Length(parse_non_negative_length(input)?))
}

/// `columns: [ <'column-width'> || <'column-count'> ] [ / <'column-height'> ]?`
/// (CSS Multi-column Layout 2 §3.4). A `/` with no height after it, or a
/// height with no width or count before it, is invalid.
pub(super) fn parse_columns_shorthand(input: &mut Parser<'_, '_>) -> Option<ColumnsShorthand> {
    // The grammar is an unordered pair (`||`).  Parsing in one fixed order
    // is not enough because `auto` is valid for both components: `auto 3`
    // and `auto 200px` need opposite interpretations of the first token.
    // Each complete candidate is tried transactionally and must consume the
    // whole value, so duplicate components and trailing garbage are rejected.
    let finish = |i: &mut Parser<'_, '_>| -> Result<ColumnWidthValue, ()> {
        if i.is_exhausted() {
            return Ok(ColumnWidthValue::Auto);
        }
        i.expect_delim('/').map_err(|_| ())?;
        let height = parse_column_width(i).ok_or(())?;
        i.is_exhausted().then_some(height).ok_or(())
    };
    if let Ok(value) = input.try_parse(|i| {
        let width = parse_column_width(i).ok_or_else(|| i.new_custom_error::<(), ()>(()))?;
        let count = if second_component(i) {
            parse_column_count(i).ok_or_else(|| i.new_custom_error::<(), ()>(()))?
        } else {
            ColumnCountValue::Auto
        };
        let height = finish(i).map_err(|_| i.new_custom_error::<(), ()>(()))?;
        Ok::<_, cssparser::ParseError<'_, ()>>(ColumnsShorthand {
            count,
            width,
            height,
        })
    }) {
        return Some(value);
    }

    input
        .try_parse(|i| {
            let count = parse_column_count(i).ok_or_else(|| i.new_custom_error::<(), ()>(()))?;
            let width = if second_component(i) {
                parse_column_width(i).ok_or_else(|| i.new_custom_error::<(), ()>(()))?
            } else {
                ColumnWidthValue::Auto
            };
            let height = finish(i).map_err(|_| i.new_custom_error::<(), ()>(()))?;
            Ok::<_, cssparser::ParseError<'_, ()>>(ColumnsShorthand {
                count,
                width,
                height,
            })
        })
        .ok()
}

/// Whether a second `column-width` or `column-count` component follows in a
/// `columns` value: the value goes on, and not with the `/` before the
/// height.
fn second_component(input: &mut Parser<'_, '_>) -> bool {
    if input.is_exhausted() {
        return false;
    }
    let state = input.state();
    let slash = input.expect_delim('/').is_ok();
    input.reset(&state);
    !slash
}

/// Parses `break-before: <ident>` / `break-after: <ident>` (CSS
/// Fragmentation Module Level 3 §3.1
/// <https://www.w3.org/TR/css-break-3/#break-between>).
///
/// Accepts generic, page, page-spread and column values, including Level 4
/// `always`. Unsupported region values and `all` drop with `None`.
/// Idents are compared ASCII case-insensitively, as in
/// [`parse_word_break`](super::text::parse_word_break).
pub(super) fn parse_break_between(input: &mut Parser<'_, '_>) -> Option<BreakBetween> {
    BreakBetween::from_css_ident(input.expect_ident().ok()?)
}

/// Parses `break-inside: <ident>` (CSS Fragmentation Module Level 3
/// §3.2 <https://www.w3.org/TR/css-break-3/#break-within>).
///
/// Accepts `auto`, `avoid`, `avoid-page`, and `avoid-column`.
/// The unsupported region value drops with `None`. Idents are compared
/// ASCII case-insensitively, as in [`parse_break_between`].
pub(super) fn parse_break_inside(input: &mut Parser<'_, '_>) -> Option<BreakInside> {
    BreakInside::from_css_ident(input.expect_ident().ok()?)
}

/// Parses `page-break-before: <ident>` / `page-break-after: <ident>`,
/// the CSS2.1 legacy shorthands for `break-before` / `break-after`. These
/// map to [`BreakBetween`] (CSS Fragmentation Module Level 3 §3.4
/// <https://www.w3.org/TR/css-break-3/#page-break-properties>; see the mapping
/// table under "legacy shorthand" in the [`BreakBetween`] docs).
///
/// CSS2.1 defines the `page-break-before` / `page-break-after` grammar as
/// `auto | always | avoid | left | right` (verbatim,
/// <https://www.w3.org/TR/CSS2/page.html#propdef-page-break-before>).
/// The spec's mapping table maps `always` to [`BreakBetween::Page`], rather
/// than leaving it unchanged; `auto`, `avoid`, `left` and `right` map to
/// themselves.
pub(super) fn parse_legacy_page_break_between(input: &mut Parser<'_, '_>) -> Option<BreakBetween> {
    match BreakBetween::from_css_ident(input.expect_ident().ok()?)? {
        BreakBetween::Always => Some(BreakBetween::Page),
        value @ (BreakBetween::Auto
        | BreakBetween::Avoid
        | BreakBetween::Left
        | BreakBetween::Right) => Some(value),
        _ => None,
    }
}

/// Parses `page-break-inside: <ident>`, the CSS2.1 legacy shorthand
/// for `break-inside` (CSS Fragmentation Module Level 3 §3.4; see
/// "legacy shorthand" in the [`BreakInside`] docs).
///
/// The CSS2.1 `page-break-inside` grammar is `avoid | auto` (verbatim,
/// <https://www.w3.org/TR/CSS2/page.html#propdef-page-break-inside>).
/// It does not contain `always`, `left`, or `right`. Both accepted keywords
/// map unchanged to [`BreakInside`]. The `avoid-page` value available to
/// `break-inside` is absent from the CSS2.1 `page-break-inside` grammar, so
/// this parser does not accept it.
pub(super) fn parse_legacy_page_break_inside(input: &mut Parser<'_, '_>) -> Option<BreakInside> {
    let ident = input.expect_ident().ok()?.clone();
    match ident.to_ascii_lowercase().as_str() {
        "auto" => Some(BreakInside::Auto),
        "avoid" => Some(BreakInside::Avoid),
        _ => None,
    }
}

/// Parse the unordered shorthand, resolving `none` after explicit components.
pub(super) fn parse_list_style(input: &mut Parser<'_, '_>) -> Option<ListStyleShorthand> {
    let mut kind = None;
    let mut position = None;
    let mut image = None;
    let mut none_count = 0;
    let mut any = false;
    while !input.is_exhausted() {
        let start = input.state();
        if input.try_parse(|i| i.expect_ident_matching("none")).is_ok() {
            none_count += 1;
        } else if let Ok(value) = input.try_parse(|i| parse_list_style_position(i).ok_or(())) {
            if position.replace(value).is_some() {
                return None;
            }
        } else if let Ok(value) = input.try_parse(|i| parse_list_style_image(i).ok_or(())) {
            if image.replace(value).is_some() {
                return None;
            }
        } else if let Ok(value) = input.try_parse(|i| parse_list_style_type(i).ok_or(())) {
            if kind.replace(value).is_some() {
                return None;
            }
        } else {
            input.reset(&start);
            break;
        }
        any = true;
    }
    if !any || none_count > usize::from(kind.is_none()) + usize::from(image.is_none()) {
        return None;
    }
    if none_count > 0 {
        kind.get_or_insert(ListStyleType::None);
        image.get_or_insert(BackgroundImage::None);
    }
    Some(ListStyleShorthand {
        kind: kind.unwrap_or_default(),
        position: position.unwrap_or_default(),
        image: image.unwrap_or(BackgroundImage::None),
    })
}

#[cfg(test)]
mod tests;
