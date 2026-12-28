//! Gap decoration parsers (CSS Gaps 1 <https://drafts.csswg.org/css-gaps-1/>):
//! the `row-rule` longhands, the `*-rule-break`, inset,
//! `*-rule-visibility-items` and `rule-overlap` properties, and the
//! shorthands over them.

use std::sync::Arc;

use cssparser::{ParseError, Parser};

use crate::property::types::*;

use super::box_model::{
    parse_border_color, parse_border_style_side, parse_border_top_shorthand,
    parse_border_width_side,
};
use super::common::*;

/// The gap decoration properties [`parse_gap_rule_property`] parses, in
/// ASCII order.
pub(crate) const GAP_RULE_PROPERTY_NAMES: &[&str] = &[
    "column-rule-break",
    "column-rule-edge-inset",
    "column-rule-edge-inset-end",
    "column-rule-edge-inset-start",
    "column-rule-inset",
    "column-rule-inset-end",
    "column-rule-inset-start",
    "column-rule-interior-inset",
    "column-rule-interior-inset-end",
    "column-rule-interior-inset-start",
    "column-rule-visibility-items",
    "row-rule",
    "row-rule-break",
    "row-rule-color",
    "row-rule-edge-inset",
    "row-rule-edge-inset-end",
    "row-rule-edge-inset-start",
    "row-rule-inset",
    "row-rule-inset-end",
    "row-rule-inset-start",
    "row-rule-interior-inset",
    "row-rule-interior-inset-end",
    "row-rule-interior-inset-start",
    "row-rule-style",
    "row-rule-visibility-items",
    "row-rule-width",
    "rule",
    "rule-break",
    "rule-color",
    "rule-edge-inset",
    "rule-inset",
    "rule-inset-end",
    "rule-inset-start",
    "rule-interior-inset",
    "rule-overlap",
    "rule-style",
    "rule-visibility-items",
    "rule-width",
];

/// The name of the gap decoration property or `column-rule-*` longhand
/// `key`.
pub(crate) fn gap_rule_property_name(key: PropertyKey) -> Option<&'static str> {
    [
        "column-rule-width",
        "column-rule-style",
        "column-rule-color",
    ]
    .into_iter()
    .chain(GAP_RULE_PROPERTY_NAMES.iter().copied())
    .find(|name| property_key_for_name(name) == Some(key))
}

/// Parses one `<inset-value>` (`<length-percentage> | overlap-join`); the
/// lengths may be negative. `overlap-join` is [`LengthOrNormal::Normal`].
pub(crate) fn parse_gap_rule_inset(input: &mut Parser<'_, '_>) -> Option<LengthOrNormal> {
    if input
        .try_parse(|i| i.expect_ident_matching("overlap-join"))
        .is_ok()
    {
        return Some(LengthOrNormal::Normal);
    }
    if let Some(calc) = crate::cascade::parse_relative_calc_function(input) {
        return Some(match LengthPercentageOrCalc::from_relative_calc(calc) {
            LengthPercentageOrCalc::Length(length) => LengthOrNormal::Length(length),
            other => LengthOrNormal::Calc(other),
        });
    }
    parse_length_value(input, true).map(LengthOrNormal::Length)
}

fn parse_gap_rule_inset_res<'i>(
    input: &mut Parser<'i, '_>,
) -> Result<LengthOrNormal, ParseError<'i, ()>> {
    parse_gap_rule_inset(input).ok_or_else(|| input.new_custom_error(()))
}

/// Parses `<inset-value> <inset-value>?`, the second copying the first.
fn parse_inset_pair(input: &mut Parser<'_, '_>) -> Option<(LengthOrNormal, LengthOrNormal)> {
    let start = parse_gap_rule_inset(input)?;
    let end = input.try_parse(parse_gap_rule_inset_res).unwrap_or(start);
    Some((start, end))
}

/// Parses `<edge-start> <edge-end>? [ / <interior-start> <interior-end>? ]?`:
/// the interior pair copies the edge pair when omitted.
fn parse_inset_quad(input: &mut Parser<'_, '_>) -> Option<[LengthOrNormal; 4]> {
    let edge = parse_inset_pair(input)?;
    let interior = if input.try_parse(|i| i.expect_delim('/')).is_ok() {
        parse_inset_pair(input)?
    } else {
        edge
    };
    Some([edge.0, edge.1, interior.0, interior.1])
}

/// The axes a shorthand sets: the column axis, the row axis, or both.
#[derive(Clone, Copy)]
enum Axes {
    Column,
    Row,
    Both,
}

impl Axes {
    fn column(self) -> bool {
        matches!(self, Self::Column | Self::Both)
    }

    fn row(self) -> bool {
        matches!(self, Self::Row | Self::Both)
    }
}

fn shorthand(key: PropertyKey, longhands: Vec<PropertyValue>) -> PropertyValue {
    PropertyValue::GapRuleShorthand(GapRuleShorthand {
        key,
        longhands: Arc::from(longhands),
    })
}

/// Which inset longhands an inset shorthand sets: edges, interiors, or both
/// (`Some(true)` for the start sides only, `Some(false)` for the end sides).
fn inset_longhands(
    axes: Axes,
    values: [LengthOrNormal; 4],
    edge: bool,
    interior: bool,
) -> Vec<PropertyValue> {
    use GapRuleInsetSlot::*;
    let mut out = Vec::new();
    let mut push = |slots: [GapRuleInsetSlot; 4]| {
        for (index, slot) in slots.into_iter().enumerate() {
            if (index < 2 && edge) || (index >= 2 && interior) {
                out.push(PropertyValue::GapRuleInset(slot, values[index]));
            }
        }
    };
    if axes.column() {
        push([
            ColumnEdgeStart,
            ColumnEdgeEnd,
            ColumnInteriorStart,
            ColumnInteriorEnd,
        ]);
    }
    if axes.row() {
        push([RowEdgeStart, RowEdgeEnd, RowInteriorStart, RowInteriorEnd]);
    }
    out
}

/// Parses the value of the gap decoration property `name` (already ASCII
/// lowercase), or returns `None` when `name` is not one or the value is
/// invalid. `column-rule` and its longhands are parsed elsewhere.
pub(crate) fn parse_gap_rule_property(
    name: &str,
    input: &mut Parser<'_, '_>,
) -> Option<PropertyValue> {
    use GapRuleInsetSlot::*;
    let inset = |slot: GapRuleInsetSlot, input: &mut Parser<'_, '_>| {
        parse_gap_rule_inset(input).map(|value| PropertyValue::GapRuleInset(slot, value))
    };
    Some(match name {
        "row-rule-width" => PropertyValue::RowRuleWidth(parse_border_width_side(input)?),
        "row-rule-style" => PropertyValue::RowRuleStyle(parse_border_style_side(input)?),
        "row-rule-color" => PropertyValue::RowRuleColor(parse_border_color(input)?),
        "column-rule-break" => {
            PropertyValue::ColumnRuleBreak(RuleBreak::from_css_ident(input.expect_ident().ok()?)?)
        }
        "row-rule-break" => {
            PropertyValue::RowRuleBreak(RuleBreak::from_css_ident(input.expect_ident().ok()?)?)
        }
        "column-rule-visibility-items" => PropertyValue::ColumnRuleVisibilityItems(
            RuleVisibilityItems::from_css_ident(input.expect_ident().ok()?)?,
        ),
        "row-rule-visibility-items" => PropertyValue::RowRuleVisibilityItems(
            RuleVisibilityItems::from_css_ident(input.expect_ident().ok()?)?,
        ),
        "rule-overlap" => {
            PropertyValue::RuleOverlap(RuleOverlap::from_css_ident(input.expect_ident().ok()?)?)
        }
        "column-rule-edge-inset-start" => inset(ColumnEdgeStart, input)?,
        "column-rule-edge-inset-end" => inset(ColumnEdgeEnd, input)?,
        "column-rule-interior-inset-start" => inset(ColumnInteriorStart, input)?,
        "column-rule-interior-inset-end" => inset(ColumnInteriorEnd, input)?,
        "row-rule-edge-inset-start" => inset(RowEdgeStart, input)?,
        "row-rule-edge-inset-end" => inset(RowEdgeEnd, input)?,
        "row-rule-interior-inset-start" => inset(RowInteriorStart, input)?,
        "row-rule-interior-inset-end" => inset(RowInteriorEnd, input)?,
        "row-rule" | "rule" => {
            let border = parse_border_top_shorthand(input)?;
            let row = [
                PropertyValue::RowRuleWidth(border.width),
                PropertyValue::RowRuleStyle(border.style),
                PropertyValue::RowRuleColor(border.color),
            ];
            if name == "row-rule" {
                shorthand(PropertyKey::RowRule, row.to_vec())
            } else {
                let mut longhands = vec![
                    PropertyValue::ColumnRuleWidth(border.width),
                    PropertyValue::ColumnRuleStyle(border.style),
                    PropertyValue::ColumnRuleColor(border.color),
                ];
                longhands.extend(row);
                shorthand(PropertyKey::Rule, longhands)
            }
        }
        "rule-color" => {
            let color = parse_border_color(input)?;
            shorthand(
                PropertyKey::RuleColor,
                vec![
                    PropertyValue::ColumnRuleColor(color),
                    PropertyValue::RowRuleColor(color),
                ],
            )
        }
        "rule-style" => {
            let style = parse_border_style_side(input)?;
            shorthand(
                PropertyKey::RuleStyle,
                vec![
                    PropertyValue::ColumnRuleStyle(style),
                    PropertyValue::RowRuleStyle(style),
                ],
            )
        }
        "rule-width" => {
            let width = parse_border_width_side(input)?;
            shorthand(
                PropertyKey::RuleWidth,
                vec![
                    PropertyValue::ColumnRuleWidth(width),
                    PropertyValue::RowRuleWidth(width),
                ],
            )
        }
        "rule-break" => {
            let value = RuleBreak::from_css_ident(input.expect_ident().ok()?)?;
            shorthand(
                PropertyKey::RuleBreak,
                vec![
                    PropertyValue::ColumnRuleBreak(value),
                    PropertyValue::RowRuleBreak(value),
                ],
            )
        }
        "rule-visibility-items" => {
            let value = RuleVisibilityItems::from_css_ident(input.expect_ident().ok()?)?;
            shorthand(
                PropertyKey::RuleVisibilityItems,
                vec![
                    PropertyValue::ColumnRuleVisibilityItems(value),
                    PropertyValue::RowRuleVisibilityItems(value),
                ],
            )
        }
        _ => return parse_inset_shorthand(name, input),
    })
}

/// The inset shorthands of [`parse_gap_rule_property`].
fn parse_inset_shorthand(name: &str, input: &mut Parser<'_, '_>) -> Option<PropertyValue> {
    // (key, axes, edges, interiors, grammar): grammar 0 is a start/end pair,
    // 1 is one value for the start sides, 2 one value for the end sides, and
    // 3 is the edge pair with an optional `/` interior pair.
    let (key, axes, edge, interior, grammar) = match name {
        "column-rule-edge-inset" => (
            PropertyKey::ColumnRuleEdgeInset,
            Axes::Column,
            true,
            false,
            0,
        ),
        "row-rule-edge-inset" => (PropertyKey::RowRuleEdgeInset, Axes::Row, true, false, 0),
        "rule-edge-inset" => (PropertyKey::RuleEdgeInset, Axes::Both, true, false, 0),
        "column-rule-interior-inset" => (
            PropertyKey::ColumnRuleInteriorInset,
            Axes::Column,
            false,
            true,
            0,
        ),
        "row-rule-interior-inset" => (PropertyKey::RowRuleInteriorInset, Axes::Row, false, true, 0),
        "rule-interior-inset" => (PropertyKey::RuleInteriorInset, Axes::Both, false, true, 0),
        "column-rule-inset-start" => (
            PropertyKey::ColumnRuleInsetStart,
            Axes::Column,
            true,
            true,
            1,
        ),
        "row-rule-inset-start" => (PropertyKey::RowRuleInsetStart, Axes::Row, true, true, 1),
        "rule-inset-start" => (PropertyKey::RuleInsetStart, Axes::Both, true, true, 1),
        "column-rule-inset-end" => (PropertyKey::ColumnRuleInsetEnd, Axes::Column, true, true, 2),
        "row-rule-inset-end" => (PropertyKey::RowRuleInsetEnd, Axes::Row, true, true, 2),
        "rule-inset-end" => (PropertyKey::RuleInsetEnd, Axes::Both, true, true, 2),
        "column-rule-inset" => (PropertyKey::ColumnRuleInset, Axes::Column, true, true, 3),
        "row-rule-inset" => (PropertyKey::RowRuleInset, Axes::Row, true, true, 3),
        "rule-inset" => (PropertyKey::RuleInset, Axes::Both, true, true, 3),
        _ => return None,
    };
    let longhands = match grammar {
        0 => {
            let (start, end) = parse_inset_pair(input)?;
            inset_longhands(axes, [start, end, start, end], edge, interior)
        }
        1 | 2 => {
            let value = parse_gap_rule_inset(input)?;
            // One value sets the start sides (1) or the end sides (2).
            inset_longhands(axes, [value; 4], edge, interior)
                .into_iter()
                .enumerate()
                .filter(|(index, _)| (index % 2 == 0) == (grammar == 1))
                .map(|(_, longhand)| longhand)
                .collect()
        }
        _ => inset_longhands(axes, parse_inset_quad(input)?, edge, interior),
    };
    Some(shorthand(key, longhands))
}

/// The longhand keys the gap decoration shorthand `key` sets; none when
/// `key` is not one of them.
pub(crate) const fn gap_rule_longhand_keys(key: PropertyKey) -> &'static [PropertyKey] {
    use PropertyKey::*;
    const COLUMN_INSETS: [PropertyKey; 4] = [
        ColumnRuleEdgeInsetStart,
        ColumnRuleEdgeInsetEnd,
        ColumnRuleInteriorInsetStart,
        ColumnRuleInteriorInsetEnd,
    ];
    const ROW_INSETS: [PropertyKey; 4] = [
        RowRuleEdgeInsetStart,
        RowRuleEdgeInsetEnd,
        RowRuleInteriorInsetStart,
        RowRuleInteriorInsetEnd,
    ];
    const ALL_INSETS: [PropertyKey; 8] = [
        ColumnRuleEdgeInsetStart,
        ColumnRuleEdgeInsetEnd,
        ColumnRuleInteriorInsetStart,
        ColumnRuleInteriorInsetEnd,
        RowRuleEdgeInsetStart,
        RowRuleEdgeInsetEnd,
        RowRuleInteriorInsetStart,
        RowRuleInteriorInsetEnd,
    ];
    match key {
        RowRule => &[RowRuleWidth, RowRuleStyle, RowRuleColor],
        Rule => &[
            ColumnRuleWidth,
            ColumnRuleStyle,
            ColumnRuleColor,
            RowRuleWidth,
            RowRuleStyle,
            RowRuleColor,
        ],
        RuleColor => &[ColumnRuleColor, RowRuleColor],
        RuleStyle => &[ColumnRuleStyle, RowRuleStyle],
        RuleWidth => &[ColumnRuleWidth, RowRuleWidth],
        RuleBreak => &[ColumnRuleBreak, RowRuleBreak],
        RuleVisibilityItems => &[ColumnRuleVisibilityItems, RowRuleVisibilityItems],
        ColumnRuleEdgeInset => &[ColumnRuleEdgeInsetStart, ColumnRuleEdgeInsetEnd],
        ColumnRuleInteriorInset => &[ColumnRuleInteriorInsetStart, ColumnRuleInteriorInsetEnd],
        RowRuleEdgeInset => &[RowRuleEdgeInsetStart, RowRuleEdgeInsetEnd],
        RowRuleInteriorInset => &[RowRuleInteriorInsetStart, RowRuleInteriorInsetEnd],
        RuleEdgeInset => &[
            ColumnRuleEdgeInsetStart,
            ColumnRuleEdgeInsetEnd,
            RowRuleEdgeInsetStart,
            RowRuleEdgeInsetEnd,
        ],
        RuleInteriorInset => &[
            ColumnRuleInteriorInsetStart,
            ColumnRuleInteriorInsetEnd,
            RowRuleInteriorInsetStart,
            RowRuleInteriorInsetEnd,
        ],
        ColumnRuleInsetStart => &[ColumnRuleEdgeInsetStart, ColumnRuleInteriorInsetStart],
        ColumnRuleInsetEnd => &[ColumnRuleEdgeInsetEnd, ColumnRuleInteriorInsetEnd],
        RowRuleInsetStart => &[RowRuleEdgeInsetStart, RowRuleInteriorInsetStart],
        RowRuleInsetEnd => &[RowRuleEdgeInsetEnd, RowRuleInteriorInsetEnd],
        RuleInsetStart => &[
            ColumnRuleEdgeInsetStart,
            ColumnRuleInteriorInsetStart,
            RowRuleEdgeInsetStart,
            RowRuleInteriorInsetStart,
        ],
        RuleInsetEnd => &[
            ColumnRuleEdgeInsetEnd,
            ColumnRuleInteriorInsetEnd,
            RowRuleEdgeInsetEnd,
            RowRuleInteriorInsetEnd,
        ],
        ColumnRuleInset => &COLUMN_INSETS,
        RowRuleInset => &ROW_INSETS,
        RuleInset => &ALL_INSETS,
        _ => &[],
    }
}

/// The longhands of the gap rule shorthand `key`, or `None` when `key` is
/// not one.
pub(crate) const fn gap_rule_shorthand_longhands(
    key: PropertyKey,
) -> Option<&'static [PropertyKey]> {
    let keys = gap_rule_longhand_keys(key);
    if keys.is_empty() { None } else { Some(keys) }
}
