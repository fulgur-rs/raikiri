//! HTML presentational hints of legacy table, column and cell attributes.
//!
//! HTML Living Standard §15.3.8 "Tables"
//! (<https://html.spec.whatwg.org/multipage/rendering.html#tables-2>) maps
//! these attributes into the author-level zero-specificity presentational
//! hints part of the cascade:
//!
//! - "The `table` element's `cellspacing` attribute maps to the pixel length
//!   property 'border-spacing' on the element." A pixel length mapping
//!   (§15.2) parses the value with the rules for parsing non-negative
//!   integers and uses the result as a pixel length; a parse error gives no
//!   hint.
//! - `table[rules=none i], table[rules=groups i], table[rules=rows i],
//!   table[rules=cols i], table[rules=all i] { border-style: hidden;
//!   border-collapse: collapse; }`
//! - `col`, `td` and `th` map `width` to the CSS width property using the
//!   HTML dimension parser. Only the cells ignore zero dimensions.
//! - `cellpadding` maps to all four padding lengths of the table's HTML cells.
//! - The `table` element's `border` attribute maps to the pixel length
//!   'border-*-width' properties, with a default of 1px when the value does
//!   not parse; `table[border]` takes `border-style: outset` when the width
//!   is not zero, and the cells of such a table take a 1px inset border.
//!   A value too large for the integer parser also gives 1px.
//! - `frame` draws the named sides of the table solid and hides the others,
//!   in place of the outset border. The sides are 1px wide unless a later
//!   `border` attribute gives the width.
//! - `rules` puts 1px solid borders on the table's cells: on every side for
//!   `all`, between rows for `rows` and between columns for `cols`; `none`
//!   and `groups` give the cells none, even when `border` is set.
//!
//! The cell borders follow Chromium, which gives the cells the table's
//! border colour (`border-color: inherit`) whenever they take a border, and
//! keeps the `rules` borders and the
//! outset table border together and hides the table border for `rules` only
//! when neither `border` nor `frame` draws one.
//!
//! The UA stylesheet gives every table `border-spacing: 2px`, so honoring
//! `cellspacing="0"` is what lets legacy markup remove that gap.

use crate::error::CascadeError;
use crate::property::{
    BorderCollapseValue, BorderSpacingValue, BorderStyle, CssWideKeyword, Length, LengthOrAuto,
    LengthPercentageOrCalc, PropertyValue,
};
use crate::style_dom::{StyleDom, StyleElement, StyleNode, StyleNodeId};
use std::collections::HashMap;

use super::candidate::CandidateSink;

/// The hints a table gives its cells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CellHints {
    /// The `cellpadding` length in px.
    padding: Option<u32>,
    /// The sides of each cell that take a 1px border, and its style.
    borders: Option<([bool; 4], BorderStyle)>,
}

impl CellHints {
    fn of(table: &impl StyleElement) -> Self {
        const ALL: [bool; 4] = [true; 4];
        let rules = table.attr("rules").map(str::to_ascii_lowercase);
        let borders = match rules.as_deref() {
            Some("none" | "groups") => None,
            Some("all") => Some((ALL, BorderStyle::Solid)),
            Some("rows") => Some(([true, false, true, false], BorderStyle::Solid)),
            Some("cols") => Some(([false, true, false, true], BorderStyle::Solid)),
            _ => (border_width(table).unwrap_or(0) > 0).then_some((ALL, BorderStyle::Inset)),
        };
        Self {
            padding: table
                .attr("cellpadding")
                .and_then(parse_non_negative_integer),
            borders,
        }
    }
}

/// The width in px the `border` attribute of `table` gives its border: the
/// parsed value, or 1 when it does not parse or does not fit in `u32`.
fn border_width(table: &impl StyleElement) -> Option<u32> {
    table.attr("border").map(|value| {
        parse_wide_non_negative_integer(value)
            .and_then(|width| u32::try_from(width).ok())
            .unwrap_or(1)
    })
}

/// The sides, top, right, bottom and left, that a `frame` attribute value
/// draws, or `None` for a value that is not a keyword of the attribute.
fn frame_sides(value: &str) -> Option<[bool; 4]> {
    let sides = match value.to_ascii_lowercase().as_str() {
        "void" => [false; 4],
        "above" => [true, false, false, false],
        "below" => [false, false, true, false],
        "hsides" => [true, false, true, false],
        "vsides" => [false, true, false, true],
        "lhs" => [false, false, false, true],
        "rhs" => [false, true, false, false],
        "box" | "border" => [true; 4],
        _ => return None,
    };
    Some(sides)
}

/// Pushes the border width and style of each side, top, right, bottom and
/// left, that has one through `push`.
fn push_borders(
    push: &mut impl FnMut(PropertyValue) -> Result<(), CascadeError>,
    widths: [Option<f32>; 4],
    styles: [Option<BorderStyle>; 4],
) -> Result<(), CascadeError> {
    let [top, right, bottom, left] = widths.map(|width| width.map(Length::Px));
    let values = [
        top.map(PropertyValue::BorderTopWidth),
        right.map(PropertyValue::BorderRightWidth),
        bottom.map(PropertyValue::BorderBottomWidth),
        left.map(PropertyValue::BorderLeftWidth),
        styles[0].map(PropertyValue::BorderTopStyle),
        styles[1].map(PropertyValue::BorderRightStyle),
        styles[2].map(PropertyValue::BorderBottomStyle),
        styles[3].map(PropertyValue::BorderLeftStyle),
    ];
    for value in values.into_iter().flatten() {
        push(value)?;
    }
    Ok(())
}

/// Pushes HTML table and column hints, including the containing table's cell
/// padding and cell borders.
pub(crate) fn push_table_attribute_hints<D: StyleDom>(
    dom: &D,
    elem: &impl StyleElement,
    ancestors: &[StyleNodeId],
    cell_hints_cache: &mut HashMap<StyleNodeId, CellHints>,
    sink: &mut CandidateSink<'_>,
) -> Result<(), CascadeError> {
    // The mapping belongs to the HTML namespace; `namespace_uri()` is `None`
    // for it.
    if elem.namespace_uri().is_some() {
        return Ok(());
    }
    let mut push = |value: PropertyValue| sink.push_hint(value);
    let tag = elem.tag_name();
    let cell = tag.eq_ignore_ascii_case("td") || tag.eq_ignore_ascii_case("th");
    if (cell || tag.eq_ignore_ascii_case("col"))
        && let Some(width) = elem
            .attr("width")
            .and_then(super::html_quirks::parse_html_dimension_value)
        && (!cell || !matches!(width, Length::Px(0.0) | Length::Percent(0.0)))
    {
        push(PropertyValue::Width(LengthOrAuto::Length(width)))?;
    }
    if cell {
        for ancestor in ancestors.iter().rev() {
            if let Some(node) = dom.node(*ancestor)
                && let Some(table) = node.as_element()
                && table.namespace_uri().is_none()
                && table.tag_name().eq_ignore_ascii_case("table")
            {
                // Cache missing and invalid values as well as valid ones for this cascade.
                let hints = *cell_hints_cache
                    .entry(*ancestor)
                    .or_insert_with(|| CellHints::of(&table));
                if let Some(padding) = hints.padding {
                    let px = LengthPercentageOrCalc::Length(Length::Px(padding as f32));
                    push(PropertyValue::PaddingTop(px.into()))?;
                    push(PropertyValue::PaddingRight(px.into()))?;
                    push(PropertyValue::PaddingBottom(px.into()))?;
                    push(PropertyValue::PaddingLeft(px.into()))?;
                }
                if let Some((sides, style)) = hints.borders {
                    let widths = sides.map(|side| side.then_some(1.0));
                    let styles = sides.map(|side| side.then_some(style));
                    push_borders(&mut push, widths, styles)?;
                    // The cells take the table's border colour on every side.
                    let inherit = CssWideKeyword::Inherit;
                    push(PropertyValue::BorderTopColorCssWide(inherit))?;
                    push(PropertyValue::BorderRightColorCssWide(inherit))?;
                    push(PropertyValue::BorderBottomColorCssWide(inherit))?;
                    push(PropertyValue::BorderLeftColorCssWide(inherit))?;
                }
                // A nested table without a valid hint does not borrow the outer table's hint.
                break;
            }
        }
        return Ok(());
    }
    if !tag.eq_ignore_ascii_case("table") {
        return Ok(());
    }
    if let Some(spacing) = elem
        .attr("cellspacing")
        .and_then(parse_non_negative_integer)
    {
        let px = Length::Px(spacing as f32);
        push(PropertyValue::BorderSpacing(BorderSpacingValue::new(
            px, px,
        )))?;
    }
    let border = border_width(elem);
    let frame = elem.attr("frame").and_then(frame_sides);
    if let Some(sides) = frame {
        // `frame` sets a thin border and `border` its width; of the two,
        // the attribute that comes later wins.
        let width = match border {
            Some(width) if elem.attr_before("frame", "border") == Some(true) => width as f32,
            _ => 1.0,
        };
        let styles = sides.map(|drawn| {
            Some(if drawn {
                BorderStyle::Solid
            } else {
                BorderStyle::Hidden
            })
        });
        push_borders(&mut push, [Some(width); 4], styles)?;
    } else if let Some(width) = border {
        let style = (width > 0).then_some(BorderStyle::Outset);
        push_borders(&mut push, [Some(width as f32); 4], [style; 4])?;
    }
    if elem.attr("rules").is_some_and(|rules| {
        ["none", "groups", "rows", "cols", "all"]
            .iter()
            .any(|keyword| rules.eq_ignore_ascii_case(keyword))
    }) {
        push(PropertyValue::BorderCollapse(BorderCollapseValue::Collapse))?;
        // A table border that `border` or `frame` draws stays; otherwise
        // the hidden border wins the collapsed-border conflict at the
        // table's outer edges.
        if frame.is_none() && border.unwrap_or(0) == 0 {
            push(PropertyValue::BorderTopStyle(BorderStyle::Hidden))?;
            push(PropertyValue::BorderRightStyle(BorderStyle::Hidden))?;
            push(PropertyValue::BorderBottomStyle(BorderStyle::Hidden))?;
            push(PropertyValue::BorderLeftStyle(BorderStyle::Hidden))?;
        }
    }
    Ok(())
}

/// HTML LS §2.3.4.1 "rules for parsing non-negative integers": the rules
/// for parsing integers (leading ASCII whitespace, an optional sign, then
/// digits; anything after the digits is ignored), failing on a negative
/// result. Values too large for `u32` saturate.
fn parse_non_negative_integer(input: &str) -> Option<u32> {
    parse_wide_non_negative_integer(input).map(|value| u32::try_from(value).unwrap_or(u32::MAX))
}

/// [`parse_non_negative_integer`] in a wider type, so a caller can tell a
/// value too large for `u32` from `u32::MAX`. Values too large for `u64`
/// saturate.
fn parse_wide_non_negative_integer(input: &str) -> Option<u64> {
    let rest = input.trim_start_matches([' ', '\t', '\n', '\x0C', '\r']);
    let (negative, rest) = match rest.as_bytes().first() {
        Some(b'-') => (true, &rest[1..]),
        Some(b'+') => (false, &rest[1..]),
        _ => (false, rest),
    };
    let digits = rest.bytes().take_while(u8::is_ascii_digit);
    let mut value: Option<u64> = None;
    for digit in digits {
        let digit = u64::from(digit - b'0');
        value = Some(value.unwrap_or(0).saturating_mul(10).saturating_add(digit));
    }
    match value {
        Some(0) => Some(0),
        Some(_) if negative => None,
        value => value,
    }
}

#[cfg(test)]
mod tests;
