//! CSSOM serialization of the computed gap decoration properties (CSS Gaps
//! 1), longhands and shorthands alike.

use cssparser::ToCss as _;

use crate::computed::ComputedValues;
use crate::property::{
    BorderColor, BorderStyle, GapRuleListItem, GapRuleRepeat, serialize_calc_length_percentage,
    serialize_percentage,
};
use crate::resolve::{ComputedLength, ComputedLengthPercentageOrNormal};

/// The gap decoration properties that read back as computed values.
pub(super) const NAMES: &[&str] = &[
    "column-rule",
    "column-rule-break",
    "column-rule-color",
    "column-rule-edge-inset",
    "column-rule-edge-inset-end",
    "column-rule-edge-inset-start",
    "column-rule-inset",
    "column-rule-inset-end",
    "column-rule-inset-start",
    "column-rule-interior-inset",
    "column-rule-interior-inset-end",
    "column-rule-interior-inset-start",
    "column-rule-style",
    "column-rule-visibility-items",
    "column-rule-width",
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

/// The canonical name of the gap decoration property `name`, matched ASCII
/// case-insensitively.
pub(super) fn canonical_name(name: &str) -> Option<&'static str> {
    // Every name begins with one of these; most names asked for do not.
    let prefixed = |prefix: &str| {
        name.get(..prefix.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
    };
    if !["rule", "column-rule", "row-rule"]
        .into_iter()
        .any(prefixed)
    {
        return None;
    }
    NAMES
        .iter()
        .copied()
        .find(|candidate| candidate.eq_ignore_ascii_case(name))
}

/// The computed value of the gap decoration property `name`, one of
/// [`NAMES`]. A shorthand of both axes reads as the empty string when the
/// axes differ, as no value of it sets both to their values.
pub(super) fn serialize(name: &str, computed: &ComputedValues) -> String {
    if name == "rule-overlap" {
        return computed.gap_rules.overlap.as_css_str().to_owned();
    }
    let (axes, part): (&[usize], &str) = if let Some(part) = name.strip_prefix("column-rule") {
        (&[0], part)
    } else if let Some(part) = name.strip_prefix("row-rule") {
        (&[1], part)
    } else {
        (&[0, 1], name.strip_prefix("rule").unwrap_or(name))
    };
    let texts: Vec<String> = axes
        .iter()
        .map(|&axis| axis_value(part, axis, computed))
        .collect();
    if texts.iter().all(|text| *text == texts[0]) {
        texts[0].clone()
    } else {
        String::new()
    }
}

/// The value of one axis (0 for columns, 1 for rows) of the property whose
/// name follows the axis prefix with `part`.
fn axis_value(part: &str, axis: usize, computed: &ComputedValues) -> String {
    let rules = &computed.gap_rules;
    // The insets of the axis in edge-start, edge-end, interior-start,
    // interior-end order, by position among them.
    let insets = |slots: &[usize]| -> String {
        let values: Vec<String> = slots
            .iter()
            .map(|slot| inset(rules.insets[axis * 4 + slot]))
            .collect();
        collapse_insets(&values)
    };
    match part {
        "" => rule(axis, computed).unwrap_or_default(),
        "-width" => list_or(width_list(axis, computed), |px| px_text(*px)),
        "-style" => list_or(style_list(axis, computed), |style| {
            style.as_css_str().to_owned()
        }),
        "-color" => list_or(color_list(axis, computed), |color| {
            color_text(*color, computed)
        }),
        "-break" => [rules.column_break, rules.row_break][axis]
            .as_css_str()
            .to_owned(),
        "-visibility-items" => [rules.column_visibility, rules.row_visibility][axis]
            .as_css_str()
            .to_owned(),
        "-edge-inset-start" => insets(&[0]),
        "-edge-inset-end" => insets(&[1]),
        "-interior-inset-start" => insets(&[2]),
        "-interior-inset-end" => insets(&[3]),
        "-edge-inset" => insets(&[0, 1]),
        "-interior-inset" => insets(&[2, 3]),
        // These take one value for an edge and an interior inset alike, so
        // they read back only when the two are equal.
        "-inset-start" => shared(insets(&[0]), insets(&[2])),
        "-inset-end" => shared(insets(&[1]), insets(&[3])),
        "-inset" => insets(&[0, 1, 2, 3]),
        _ => String::new(),
    }
}

/// The value of `edge` and `interior` when they are equal, otherwise the
/// empty string.
fn shared(edge: String, interior: String) -> String {
    if edge == interior {
        edge
    } else {
        String::new()
    }
}

/// The items of a gap rule longhand of one axis: its list, or its single
/// value as a one-item list.
type Items<T> = Vec<GapRuleListItem<T>>;

fn once<T>(value: T) -> Items<T> {
    vec![GapRuleListItem {
        repeat: GapRuleRepeat::Once,
        values: vec![value],
    }]
}

fn width_list(axis: usize, computed: &ComputedValues) -> Items<f32> {
    let list = computed
        .gap_rules
        .lists
        .as_ref()
        .and_then(|lists| lists.widths[axis].clone());
    list.map_or_else(
        || once(computed.gap_rules.widths[axis].px()),
        |list| list.to_vec(),
    )
}

fn style_list(axis: usize, computed: &ComputedValues) -> Items<BorderStyle> {
    let list = computed
        .gap_rules
        .lists
        .as_ref()
        .and_then(|lists| lists.styles[axis].clone());
    list.map_or_else(
        || once([&computed.column_rule, &computed.gap_rules.row_rule][axis].style()),
        |list| list.to_vec(),
    )
}

fn color_list(axis: usize, computed: &ComputedValues) -> Items<BorderColor> {
    let list = computed
        .gap_rules
        .lists
        .as_ref()
        .and_then(|lists| lists.colors[axis].clone());
    list.map_or_else(
        || once([&computed.column_rule, &computed.gap_rules.row_rule][axis].color),
        |list| list.to_vec(),
    )
}

/// Serializes `items` as a gap rule value list: its items comma-separated,
/// each a value or a `repeat()` of its values.
fn list_or<T>(items: Items<T>, text: impl Fn(&T) -> String) -> String {
    items
        .iter()
        .map(|item| {
            let values: Vec<String> = item.values.iter().map(&text).collect();
            match item.repeat {
                GapRuleRepeat::Once => values.join(", "),
                GapRuleRepeat::Count(count) => format!("repeat({count}, {})", values.join(", ")),
                GapRuleRepeat::Auto => format!("repeat(auto, {})", values.join(", ")),
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// `column-rule` or `row-rule` of one axis: each value its width, style
/// (unless `none`) and color, when the three longhands line up item for item and value for
/// value; `None` when they do not, as no value of the shorthand sets them.
fn rule(axis: usize, computed: &ComputedValues) -> Option<String> {
    let (widths, styles, colors) = (
        width_list(axis, computed),
        style_list(axis, computed),
        color_list(axis, computed),
    );
    let lined_up = widths.len() == styles.len()
        && widths.len() == colors.len()
        && widths.iter().zip(&styles).zip(&colors).all(|((w, s), c)| {
            w.repeat == s.repeat
                && w.repeat == c.repeat
                && w.values.len() == s.values.len()
                && w.values.len() == c.values.len()
        });
    if !lined_up {
        return None;
    }
    let items: Items<String> = widths
        .iter()
        .zip(&styles)
        .zip(&colors)
        .map(|((w, s), c)| GapRuleListItem {
            repeat: w.repeat,
            values: w
                .values
                .iter()
                .zip(&s.values)
                .zip(&c.values)
                .map(|((width, style), color)| {
                    // The initial style is left out, as the declared value
                    // serializes it, so that the value reads back the same
                    // once set.
                    let (width, color) = (px_text(*width), color_text(*color, computed));
                    match style {
                        BorderStyle::None => format!("{width} {color}"),
                        style => format!("{width} {} {color}", style.as_css_str()),
                    }
                })
                .collect(),
        })
        .collect();
    Some(list_or(items, String::clone))
}

fn px_text(px: f32) -> String {
    ComputedLength(px).to_css_string()
}

fn color_text(color: BorderColor, computed: &ComputedValues) -> String {
    match color {
        BorderColor::Resolved(color) => color.to_css_string(),
        _ => computed.color.to_css_string(),
    }
}

fn inset(inset: ComputedLengthPercentageOrNormal) -> String {
    match inset {
        ComputedLengthPercentageOrNormal::Px(px) => px_text(px),
        ComputedLengthPercentageOrNormal::Percent(percent) => serialize_percentage(percent),
        ComputedLengthPercentageOrNormal::Normal => "overlap-join".to_owned(),
        ComputedLengthPercentageOrNormal::Calc(calc) => serialize_calc_length_percentage(&calc),
    }
}

/// The inset values of one axis as their shorthand writes them: a pair
/// collapses to one value when its values are equal, and all four to one
/// when they all are, otherwise `edge edge / interior interior`.
fn collapse_insets(values: &[String]) -> String {
    match values {
        [start, end] if start == end => start.clone(),
        [start, end] => format!("{start} {end}"),
        // A longhand is one value, which this keeps too.
        _ if values.iter().all(|value| *value == values[0]) => values[0].clone(),
        _ => format!("{} {} / {} {}", values[0], values[1], values[2], values[3]),
    }
}
