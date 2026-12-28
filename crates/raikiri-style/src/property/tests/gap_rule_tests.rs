//! Parsing and serialization of the gap decoration properties (CSS Gaps 1)
//! other than `column-rule`.

use super::*;

/// The value `source` of property `name` serialized back, or `None` when it
/// does not parse.
fn round_trip(name: &str, source: &str) -> Option<String> {
    serialize_value(&parse_entire(source, name)?)
}

#[test]
fn inset_slots_name_their_longhands() {
    for slot in GapRuleInsetSlot::ALL {
        let name = slot.name();
        let value = parse_entire("4px", name).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(
            value,
            PropertyValue::GapRuleInset(slot, LengthOrNormal::Length(Length::Px(4.0)))
        );
        assert_eq!(value.key(), slot.key(), "{name}");
    }
}

#[test]
fn keyword_longhands_round_trip() {
    for (name, values) in [
        ("column-rule-break", &["none", "normal", "intersection"][..]),
        ("row-rule-break", &["none", "normal", "intersection"][..]),
        (
            "column-rule-visibility-items",
            &["all", "around", "between", "normal"][..],
        ),
        (
            "row-rule-visibility-items",
            &["all", "around", "between", "normal"][..],
        ),
        ("rule-overlap", &["row-over-column", "column-over-row"][..]),
    ] {
        for value in values {
            assert_eq!(
                round_trip(name, value).as_deref(),
                Some(*value),
                "{name}: {value}"
            );
        }
        assert!(parse_entire("auto", name).is_none(), "{name}");
    }
}

#[test]
fn row_rule_longhands_and_shorthands_parse() {
    for (name, value) in [
        ("row-rule-width", "2px"),
        ("row-rule-style", "dashed"),
        ("row-rule-color", "red"),
        ("row-rule", "2px dashed red"),
        ("rule", "thin solid blue"),
        ("rule-color", "green"),
        ("rule-style", "dotted"),
        ("rule-width", "3px"),
        ("rule-break", "intersection"),
        ("rule-visibility-items", "around"),
    ] {
        let parsed = parse_entire(value, name).unwrap_or_else(|| panic!("{name}"));
        assert!(
            matches!(
                parsed,
                PropertyValue::GapRuleShorthand(_)
                    | PropertyValue::RowRuleWidth(_)
                    | PropertyValue::RowRuleStyle(_)
                    | PropertyValue::RowRuleColor(_)
            ),
            "{name}"
        );
    }
    let PropertyValue::GapRuleShorthand(rule) = parse_entire("thin solid blue", "rule").unwrap()
    else {
        unreachable!()
    };
    assert_eq!(rule.longhands.len(), 6);
    // Only the inset shorthands serialize; the others keep their text.
    assert_eq!(round_trip("rule-break", "none"), None);
    assert!(parse_entire("sideways", "rule-break").is_none());
    assert!(parse_entire("sideways", "rule-visibility-items").is_none());
}

#[test]
fn inset_values_take_lengths_percentages_calc_and_overlap_join() {
    let name = "column-rule-edge-inset-start";
    assert_eq!(round_trip(name, "-5px").as_deref(), Some("-5px"));
    assert_eq!(round_trip(name, "10%").as_deref(), Some("10%"));
    assert_eq!(
        round_trip(name, "overlap-join").as_deref(),
        Some("overlap-join")
    );
    assert_eq!(round_trip(name, "calc(2px + 3px)").as_deref(), Some("5px"));
    // A calc() mixing a percentage keeps its authored text.
    assert!(parse_entire("calc(10% + 1px)", name).is_some());
    assert_eq!(round_trip(name, "calc(10% + 1px)"), None);
    assert!(parse_entire("auto", name).is_none());
}

#[test]
fn inset_shorthands_round_trip_in_their_shortest_form() {
    for (name, source, expected) in [
        ("column-rule-edge-inset", "1px", "1px"),
        ("column-rule-edge-inset", "1px 2px", "1px 2px"),
        ("row-rule-edge-inset", "3px", "3px"),
        ("rule-edge-inset", "1px 2px", "1px 2px"),
        ("column-rule-interior-inset", "overlap-join", "overlap-join"),
        ("row-rule-interior-inset", "1px 2px", "1px 2px"),
        ("rule-interior-inset", "4px", "4px"),
        ("column-rule-inset-start", "1px", "1px"),
        ("row-rule-inset-start", "2px", "2px"),
        ("rule-inset-start", "3px", "3px"),
        ("column-rule-inset-end", "1px", "1px"),
        ("row-rule-inset-end", "2px", "2px"),
        ("rule-inset-end", "3px", "3px"),
        ("column-rule-inset", "10px 20px", "10px 20px / 10px 20px"),
        ("row-rule-inset", "10px / 20px", "10px 10px / 20px 20px"),
        ("rule-inset", "10px 20px / -5px", "10px 20px / -5px -5px"),
        ("rule-inset", "5px 5px / 5px 5px", "5px"),
    ] {
        assert_eq!(
            round_trip(name, source).as_deref(),
            Some(expected),
            "{name}: {source}"
        );
    }
    assert!(parse_entire("1px /", "rule-inset").is_none());
    assert!(parse_entire("1px", "rule-inset-middle").is_none());
}

#[test]
fn inset_shorthands_without_one_serialization_keep_their_text() {
    // A calc() with a percentage has no serialization of its own.
    assert_eq!(round_trip("rule-edge-inset", "calc(10% + 1px)"), None);
    // Both axes need the same values to share one shorthand value.
    let mixed = GapRuleShorthand::new(
        PropertyKey::RuleEdgeInset,
        vec![
            PropertyValue::GapRuleInset(
                GapRuleInsetSlot::ColumnEdgeStart,
                LengthOrNormal::Length(Length::Px(1.0)),
            ),
            PropertyValue::GapRuleInset(
                GapRuleInsetSlot::ColumnEdgeEnd,
                LengthOrNormal::Length(Length::Px(1.0)),
            ),
            PropertyValue::GapRuleInset(
                GapRuleInsetSlot::RowEdgeStart,
                LengthOrNormal::Length(Length::Px(2.0)),
            ),
            PropertyValue::GapRuleInset(
                GapRuleInsetSlot::RowEdgeEnd,
                LengthOrNormal::Length(Length::Px(2.0)),
            ),
        ],
    );
    assert_eq!(
        serialize_value(&PropertyValue::GapRuleShorthand(mixed)),
        None
    );
    // Three values fit none of the shorthand forms.
    let odd = GapRuleShorthand::new(
        PropertyKey::ColumnRuleInset,
        vec![
            PropertyValue::GapRuleInset(
                GapRuleInsetSlot::ColumnEdgeStart,
                LengthOrNormal::Length(Length::Px(1.0)),
            ),
            PropertyValue::GapRuleInset(
                GapRuleInsetSlot::ColumnEdgeEnd,
                LengthOrNormal::Length(Length::Px(2.0)),
            ),
            PropertyValue::GapRuleInset(
                GapRuleInsetSlot::ColumnInteriorStart,
                LengthOrNormal::Length(Length::Px(3.0)),
            ),
        ],
    );
    assert_eq!(serialize_value(&PropertyValue::GapRuleShorthand(odd)), None);
}

#[test]
fn single_unit_calc_insets_parse_as_lengths() {
    let name = "row-rule-interior-inset-end";
    assert_eq!(round_trip(name, "calc(2em)").as_deref(), Some("2em"));
    let calc = PropertyValue::GapRuleInset(
        GapRuleInsetSlot::RowInteriorEnd,
        LengthOrNormal::Calc(LengthPercentageOrCalc::Calc(CalcLengthPercentage {
            percent: 10.0,
            px: 1.0,
        })),
    );
    assert_eq!(serialize_value(&calc), None);
}

#[test]
fn unknown_gap_rule_names_do_not_parse() {
    let mut input = ParserInput::new("1px");
    let mut parser = Parser::new(&mut input);
    assert!(parse_gap_rule_property("rule-inset-middle", &mut parser).is_none());
}

#[test]
fn an_absolute_calc_inset_is_a_length() {
    let mut input = ParserInput::new("calc(2px + 3px)");
    let mut parser = Parser::new(&mut input);
    assert_eq!(
        parse_gap_rule_property("column-rule-edge-inset-start", &mut parser),
        Some(PropertyValue::GapRuleInset(
            GapRuleInsetSlot::ColumnEdgeStart,
            LengthOrNormal::Length(Length::Px(5.0))
        ))
    );
}
