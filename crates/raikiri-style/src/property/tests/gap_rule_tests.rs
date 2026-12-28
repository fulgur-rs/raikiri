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

fn item<T>(repeat: GapRuleRepeat, values: Vec<T>) -> GapRuleListItem<T> {
    GapRuleListItem { repeat, values }
}

#[test]
fn list_values_cycle_without_an_auto_repeater() {
    use GapRuleRepeat::*;
    let list = [item(Count(2), vec!['a', 'b']), item(Once, vec!['c'])];
    let picked: String = (0..7)
        .map(|index| *gap_rule_list_value(&list, index, 7).unwrap())
        .collect();
    assert_eq!(picked, "ababcab");
    assert_eq!(gap_rule_list_value::<char>(&[], 0, 1), None);
}

#[test]
fn an_auto_repeater_fills_between_the_leading_and_trailing_values() {
    use GapRuleRepeat::*;
    let list = [
        item(Once, vec!['a']),
        item(Auto, vec!['x', 'y']),
        item(Count(2), vec!['z']),
    ];
    let pick = |count: usize| -> String {
        (0..count)
            .map(|index| *gap_rule_list_value(&list, index, count).unwrap())
            .collect()
    };
    assert_eq!(pick(6), "axyxzz");
    assert_eq!(pick(3), "azz");
    // Too few gaps for all of them: the leading values come first.
    assert_eq!(pick(2), "az");
    assert_eq!(pick(1), "a");
    let empty_auto = [item(Auto, Vec::<char>::new())];
    assert_eq!(gap_rule_list_value(&empty_auto, 0, 3), None);
}

#[test]
fn longhands_parse_lists_and_repeats() {
    use GapRuleRepeat::*;
    assert_eq!(
        parse_entire(
            "1px, repeat(2, thin, 3px), repeat(auto, 4px)",
            "column-rule-width"
        ),
        Some(PropertyValue::GapRuleList(GapRuleList::Width {
            row: false,
            list: Arc::from(vec![
                item(Once, vec![Length::Px(1.0)]),
                item(Count(2), vec![Length::Px(1.0), Length::Px(3.0)]),
                item(Auto, vec![Length::Px(4.0)]),
            ]),
            computed: false,
        }))
    );
    assert_eq!(
        parse_entire("solid, dotted", "row-rule-style"),
        Some(PropertyValue::GapRuleList(GapRuleList::Style {
            row: true,
            list: Arc::from(vec![
                item(Once, vec![BorderStyle::Solid]),
                item(Once, vec![BorderStyle::Dotted]),
            ]),
        }))
    );
    // One plain value keeps the single-value form.
    assert_eq!(
        parse_entire("dashed", "column-rule-style"),
        Some(PropertyValue::ColumnRuleStyle(BorderStyle::Dashed))
    );
    assert!(matches!(
        parse_entire("repeat(1, red)", "column-rule-color"),
        Some(PropertyValue::GapRuleList(GapRuleList::Color {
            row: false,
            ..
        }))
    ));
    for invalid in [
        "repeat(auto, red), repeat(auto, blue)",
        "repeat(0, red)",
        "repeat(-1, red)",
        "repeat(2)",
        "repeat(2, red blue)",
        "red,",
        "red blue",
    ] {
        assert!(
            parse_entire(invalid, "row-rule-color").is_none(),
            "{invalid}"
        );
    }
}

#[test]
fn the_bidirectional_longhand_shorthands_set_both_lists() {
    for (name, source) in [
        ("rule-width", "1px, 2px"),
        ("rule-style", "solid, dotted"),
        ("rule-color", "red, blue"),
        ("rule-width", "2px"),
        ("rule-style", "solid"),
        ("rule-color", "red"),
    ] {
        let Some(PropertyValue::GapRuleShorthand(shorthand)) = parse_entire(source, name) else {
            panic!("{name}: {source}");
        };
        let keys: Vec<_> = shorthand.longhands.iter().map(PropertyValue::key).collect();
        assert_eq!(keys.len(), 2, "{name}");
        assert_ne!(keys[0], keys[1], "{name}");
    }
}

#[test]
fn rule_shorthands_parse_lists_of_gap_rules() {
    for (name, count) in [("column-rule", 3), ("row-rule", 3), ("rule", 6)] {
        let Some(PropertyValue::GapRuleShorthand(shorthand)) =
            parse_entire("5px solid red, repeat(auto, dotted)", name)
        else {
            panic!("{name}");
        };
        assert_eq!(shorthand.longhands.len(), count, "{name}");
        assert!(
            shorthand
                .longhands
                .iter()
                .all(|longhand| matches!(longhand, PropertyValue::GapRuleList(_))),
            "{name}"
        );
    }
    assert!(matches!(
        parse_entire("5px solid red", "column-rule"),
        Some(PropertyValue::ColumnRule(_))
    ));
    assert!(parse_entire("5px solid red, repeat(auto, x)", "rule").is_none());
}

#[test]
fn a_list_stops_before_important() {
    let mut input = ParserInput::new("red, blue !important");
    let mut parser = Parser::new(&mut input);
    assert!(matches!(
        parse_gap_rule_property("row-rule-color", &mut parser),
        Some(PropertyValue::GapRuleList(_))
    ));
    assert!(parser.expect_delim('!').is_ok());
}

#[test]
fn gap_rule_shorthands_serialize_in_canonical_order() {
    for (name, source, expected) in [
        (
            "column-rule",
            "solid 10px rgb(0, 0, 255)",
            "10px solid rgb(0, 0, 255)",
        ),
        ("row-rule", "blue 6px", "6px blue"),
        ("rule", "currentcolor hidden medium", "hidden"),
        ("rule", "currentcolor none medium", "medium"),
        (
            "rule",
            "repeat(auto, red 5px), repeat(2, thin dashed), double",
            "repeat(auto, 5px red), repeat(2, thin dashed), double",
        ),
    ] {
        assert_eq!(
            serialize_gap_rule_value(name, source).as_deref(),
            Some(expected),
            "{name}: {source}"
        );
    }
    assert_eq!(serialize_gap_rule_value("border", "1px solid"), None);
    assert_eq!(serialize_gap_rule_value("rule", "1px solid 2px"), None);
    assert_eq!(serialize_gap_rule_value("rule", "repeat(x, red)"), None);
}

#[test]
fn gap_rule_lists_are_set_and_cleared_by_key() {
    let mut rules = GapRules::INITIAL;
    rules.set_list(None, PropertyKey::RowRuleColor);
    assert!(rules.lists.is_none());
    let list = |row| GapRuleList::Style {
        row,
        list: Arc::from(vec![item(GapRuleRepeat::Auto, vec![BorderStyle::Solid])]),
    };
    rules.set_list(Some(list(true)), PropertyKey::RowRuleStyle);
    rules.set_list(Some(list(false)), PropertyKey::ColumnRuleStyle);
    assert!(
        rules
            .lists
            .as_ref()
            .unwrap()
            .styles
            .iter()
            .all(Option::is_some)
    );
    for key in [
        PropertyKey::ColumnRuleWidth,
        PropertyKey::RowRuleColor,
        PropertyKey::ColumnRuleStyle,
    ] {
        rules.set_list(None, key);
    }
    assert!(rules.lists.is_some());
    rules.set_list(None, PropertyKey::RowRuleStyle);
    assert!(rules.lists.is_none());
    assert_eq!(list(true).key(), PropertyKey::RowRuleStyle);
    for (value, key) in [
        (
            GapRuleList::Width {
                row: false,
                list: Arc::from(Vec::new()),
                computed: false,
            },
            PropertyKey::ColumnRuleWidth,
        ),
        (
            GapRuleList::Width {
                row: true,
                list: Arc::from(Vec::new()),
                computed: false,
            },
            PropertyKey::RowRuleWidth,
        ),
        (
            GapRuleList::Color {
                row: false,
                list: Arc::from(Vec::new()),
                sources: None,
            },
            PropertyKey::ColumnRuleColor,
        ),
        (
            GapRuleList::Color {
                row: true,
                list: Arc::from(Vec::new()),
                sources: None,
            },
            PropertyKey::RowRuleColor,
        ),
    ] {
        assert_eq!(value.key(), key);
    }
}

#[test]
fn a_gap_past_the_count_takes_no_trailing_value() {
    let list = [
        item(GapRuleRepeat::Auto, vec!['x']),
        item(GapRuleRepeat::Once, vec!['z']),
    ];
    assert_eq!(gap_rule_list_value(&list, 3, 3), None);
    assert_eq!(serialize_gap_rule_value("rule", "1px,,2px"), None);
}
