//! Gap rule value lists (CSS Gaps 1 section 5.1) through the cascade.

use super::keyword_default_tests::child;
use crate::property::{BorderColor, BorderStyle, CssColor, GapRuleRepeat, GapRuleValueList};

fn target(css: &str) -> crate::ComputedValues {
    child("", &[], &format!("#target {{ {css} }}"))
}

fn values<T: Clone>(list: &GapRuleValueList<T>) -> Vec<(GapRuleRepeat, Vec<T>)> {
    list.iter()
        .map(|item| (item.repeat, item.values.clone()))
        .collect()
}

#[test]
fn width_lists_compute_to_snapped_pixels() {
    let values_ =
        target("column-rule-width: 1.5em, repeat(auto, thin, 2.7px); column-rule-style: solid");
    let lists = values_.gap_rules.lists.as_deref().expect("lists");
    assert_eq!(
        values(lists.widths[0].as_ref().unwrap()),
        vec![
            (GapRuleRepeat::Once, vec![24.0]),
            (GapRuleRepeat::Auto, vec![1.0, 2.0]),
        ]
    );
    assert!(lists.widths[1].is_none());
    // The single width is the first of the list.
    assert_eq!(values_.column_rule.width().px(), 24.0);
}

#[test]
fn a_style_list_leaves_the_single_width_to_each_gap() {
    let values_ = target("row-rule-width: 4px; row-rule-style: none, solid");
    assert_eq!(values_.gap_rules.row_rule.width().px(), 4.0);
    assert_eq!(values_.gap_rules.row_rule.style(), BorderStyle::None);
    let lists = values_.gap_rules.lists.as_deref().unwrap();
    assert_eq!(
        values(lists.styles[1].as_ref().unwrap()),
        vec![
            (GapRuleRepeat::Once, vec![BorderStyle::None]),
            (GapRuleRepeat::Once, vec![BorderStyle::Solid]),
        ]
    );
    let single = target("column-rule-width: 4px; column-rule-style: none");
    assert_eq!(single.column_rule.width().px(), 0.0);
}

#[test]
fn a_later_single_value_replaces_a_list() {
    let values_ = target("column-rule-color: red, blue; column-rule-color: green");
    assert!(values_.gap_rules.lists.is_none());
    assert!(matches!(
        values_.column_rule.color,
        BorderColor::Resolved(_)
    ));
    let values_ = target("rule-color: red, blue; row-rule-color: green");
    let lists = values_.gap_rules.lists.as_deref().unwrap();
    assert!(lists.colors[0].is_some());
    assert!(lists.colors[1].is_none());
    let values_ = target("column-rule-style: solid, dotted; column-rule: 2px dashed");
    assert!(values_.gap_rules.lists.is_none());
    let values_ = target(
        "row-rule-width: 1px, 2px; row-rule-style: solid, dotted; row-rule-width: 3px; row-rule-style: solid",
    );
    assert!(values_.gap_rules.lists.is_none());
}

#[test]
fn shorthands_set_lists_of_the_same_shape() {
    let values_ = target("rule: repeat(2, 5px solid red, dotted), thick");
    let lists = values_.gap_rules.lists.as_deref().unwrap();
    for axis in 0..2 {
        assert_eq!(
            values(lists.widths[axis].as_ref().unwrap()),
            vec![
                (GapRuleRepeat::Count(2), vec![5.0, 3.0]),
                (GapRuleRepeat::Once, vec![5.0]),
            ]
        );
        assert_eq!(
            values(lists.styles[axis].as_ref().unwrap()),
            vec![
                (
                    GapRuleRepeat::Count(2),
                    vec![BorderStyle::Solid, BorderStyle::Dotted]
                ),
                (GapRuleRepeat::Once, vec![BorderStyle::None]),
            ]
        );
        let colors = values(lists.colors[axis].as_ref().unwrap());
        assert_eq!(colors[1].1, vec![BorderColor::CurrentColor]);
    }
    let values_ = target("column-rule: 1px solid, 2px dotted blue");
    let lists = values_.gap_rules.lists.as_deref().unwrap();
    assert!(lists.widths[0].is_some() && lists.widths[1].is_none());
    assert_eq!(
        values(lists.colors[0].as_ref().unwrap())[1].1,
        vec![BorderColor::Resolved(CssColor {
            r: 0,
            g: 0,
            b: 255,
            a: 255
        })]
    );
}

#[test]
fn inherit_takes_the_parent_list() {
    let parent =
        "row-rule-width: 2px, 4px; row-rule-style: solid, dashed; row-rule-color: red, blue";
    let values_ = child(
        parent,
        &[],
        "#target { row-rule-width: inherit; row-rule-style: inherit; row-rule-color: inherit }",
    );
    let lists = values_.gap_rules.lists.as_deref().unwrap();
    assert_eq!(
        values(lists.widths[1].as_ref().unwrap()),
        vec![
            (GapRuleRepeat::Once, vec![2.0]),
            (GapRuleRepeat::Once, vec![4.0]),
        ]
    );
    assert_eq!(lists.styles[1].as_ref().unwrap().len(), 2);
    assert_eq!(lists.colors[1].as_ref().unwrap().len(), 2);
    // A single parent value is inherited as one.
    let values_ = child(
        "column-rule-width: 2px",
        &[],
        "#target { column-rule-width: inherit }",
    );
    assert!(values_.gap_rules.lists.is_none());
}

#[test]
fn inherit_takes_the_parent_column_lists_and_leaves_other_properties_alone() {
    let parent = "width: 30px; column-rule-width: 0px, 2px; column-rule-style: solid, dotted; \
                  column-rule-color: red, blue";
    let values_ = child(
        parent,
        &[],
        "#target { column-rule-width: inherit; column-rule-style: inherit; \
         column-rule-color: inherit; width: inherit }",
    );
    let lists = values_.gap_rules.lists.as_deref().unwrap();
    assert_eq!(
        values(lists.widths[0].as_ref().unwrap()),
        vec![
            (GapRuleRepeat::Once, vec![0.0]),
            (GapRuleRepeat::Once, vec![2.0]),
        ]
    );
    assert_eq!(lists.styles[0].as_ref().unwrap().len(), 2);
    assert_eq!(lists.colors[0].as_ref().unwrap().len(), 2);
}

#[test]
fn a_list_applied_directly_sets_the_list_and_its_first_value() {
    use crate::property::{GapRuleList, GapRuleListItem, Length, PropertyValue};
    use std::sync::Arc;
    fn list<T>(value: T) -> Arc<[GapRuleListItem<T>]> {
        Arc::from(vec![GapRuleListItem {
            repeat: GapRuleRepeat::Auto,
            values: vec![value],
        }])
    }
    let mut target = crate::specified::SpecifiedValues::initial();
    for row in [false, true] {
        for value in [
            GapRuleList::Width {
                row,
                list: list(Length::Px(7.0)),
                computed: false,
            },
            GapRuleList::Style {
                row,
                list: list(BorderStyle::Groove),
            },
            GapRuleList::Color {
                row,
                list: list(BorderColor::Resolved(CssColor {
                    r: 1,
                    g: 2,
                    b: 3,
                    a: 255,
                })),
                sources: None,
            },
        ] {
            crate::cascade::inherit::apply_value(PropertyValue::GapRuleList(value), &mut target);
        }
    }
    for rule in [target.column_rule, target.gap_rules.row_rule] {
        assert_eq!(rule.width, Length::Px(7.0));
        assert_eq!(rule.style, BorderStyle::Groove);
        assert!(matches!(rule.color, BorderColor::Resolved(_)));
    }
    // An empty list keeps the single value it mirrors.
    for value in [
        GapRuleList::Width {
            row: false,
            list: Arc::from(Vec::new()),
            computed: false,
        },
        GapRuleList::Style {
            row: false,
            list: Arc::from(Vec::new()),
        },
        GapRuleList::Color {
            row: false,
            list: Arc::from(Vec::new()),
            sources: None,
        },
    ] {
        crate::cascade::inherit::apply_value(PropertyValue::GapRuleList(value), &mut target);
    }
    assert_eq!(target.column_rule.width, Length::Px(7.0));
    assert_eq!(target.column_rule.style, BorderStyle::Groove);
    let lists = target.gap_rules.lists.as_deref().unwrap();
    assert!(lists.widths.iter().all(Option::is_some));
    assert!(lists.colors.iter().all(Option::is_some));
}

#[test]
fn color_functions_in_lists_resolve_currentcolor_against_the_element_color() {
    let mix = color_mix_of_red_and_white();
    assert_eq!((mix.r, mix.a), (255, 255));
    assert!(mix.g > 100);
    let values_ = target(
        "color: red; column-rule-color: color-mix(in srgb, currentcolor, white), blue, currentcolor",
    );
    let lists = values_.gap_rules.lists.as_deref().unwrap();
    assert_eq!(
        values(lists.colors[0].as_ref().unwrap()),
        vec![
            (GapRuleRepeat::Once, vec![BorderColor::Resolved(mix)]),
            (
                GapRuleRepeat::Once,
                vec![BorderColor::Resolved(CssColor {
                    r: 0,
                    g: 0,
                    b: 255,
                    a: 255
                })]
            ),
            (GapRuleRepeat::Once, vec![BorderColor::CurrentColor]),
        ]
    );
    assert_eq!(values_.column_rule.color, BorderColor::Resolved(mix));

    // One row rule color, the shorthands, and `repeat()` keep the function
    // too.
    for css in [
        "row-rule-color: color-mix(in srgb, currentcolor, white)",
        "row-rule: 1px solid color-mix(in srgb, currentcolor, white)",
        "rule: repeat(2, 1px solid color-mix(in srgb, currentcolor, white))",
        "rule-color: color-mix(in srgb, currentcolor, white), red",
    ] {
        let values_ = target(&format!("color: red; {css}"));
        assert_eq!(
            values_.gap_rules.row_rule.color,
            BorderColor::Resolved(mix),
            "{css}"
        );
        let colors = values_.gap_rules.lists.as_deref().unwrap().colors[1]
            .clone()
            .unwrap();
        assert_eq!(colors[0].values[0], BorderColor::Resolved(mix), "{css}");
    }
    // A width function is not a color.
    let values_ = target("row-rule: calc(1px + 1px) solid red");
    assert!(values_.gap_rules.lists.is_none());
}

fn color_mix_of_red_and_white() -> CssColor {
    match target("color: red; border-top-color: color-mix(in srgb, currentcolor, white)")
        .border
        .top
        .color
    {
        BorderColor::Resolved(color) => color,
        other => panic!("{other:?}"),
    }
}

/// The computed CSSOM value of `property` on the target styled by `css`.
fn computed(css: &str, property: &str) -> String {
    let values = target(css);
    crate::ComputedProperty::from_name(property)
        .and_then(|property| property.serialize(&values))
        .expect(property)
}

#[test]
fn gap_rule_longhands_read_back_their_computed_values() {
    let css = "color: rgb(1, 2, 3); column-rule: 2px solid; row-rule-width: 1px, repeat(2, 3px, 4px);\
               row-rule-style: repeat(auto, dotted); row-rule-color: red, currentcolor;\
               column-rule-break: intersection; row-rule-visibility-items: between;\
               rule-overlap: column-over-row";
    assert_eq!(computed(css, "column-rule-width"), "2px");
    assert_eq!(computed(css, "column-rule-style"), "solid");
    assert_eq!(computed(css, "column-rule-color"), "rgb(1, 2, 3)");
    assert_eq!(computed(css, "row-rule-width"), "1px, repeat(2, 3px, 4px)");
    assert_eq!(computed(css, "row-rule-style"), "repeat(auto, dotted)");
    assert_eq!(
        computed(css, "row-rule-color"),
        "rgb(255, 0, 0), rgb(1, 2, 3)"
    );
    assert_eq!(computed(css, "column-rule-break"), "intersection");
    assert_eq!(computed(css, "row-rule-visibility-items"), "between");
    assert_eq!(computed(css, "RULE-OVERLAP"), "column-over-row");
}

#[test]
fn gap_rule_shorthands_read_back_when_their_longhands_line_up() {
    let css = "color: black; column-rule: repeat(auto, 5px solid red); row-rule-width: 5px, 6px;\
               row-rule-style: solid";
    assert_eq!(
        computed(css, "column-rule"),
        "repeat(auto, 5px solid rgb(255, 0, 0))"
    );
    // The row longhands do not line up, so no shorthand value sets them.
    assert_eq!(computed(css, "row-rule"), "");
    // The axes differ.
    assert_eq!(computed(css, "rule"), "");
    // The initial style is left out, and the width is as specified whatever
    // the style.
    assert_eq!(computed("color: black", "rule"), "3px rgb(0, 0, 0)");
    assert_eq!(computed("color: black", "rule-width"), "3px");
    assert_eq!(
        computed("color: black; column-rule: 5px hidden", "column-rule"),
        "5px hidden rgb(0, 0, 0)"
    );
    assert_eq!(
        computed("column-rule-width: 1em", "column-rule-width"),
        "16px"
    );
    // Rule widths that do not show stay zero for painting.
    assert_eq!(
        target("column-rule: 5px hidden").column_rule.width().px(),
        0.0
    );
    assert_eq!(computed("rule-break: none", "rule-break"), "none");
    assert_eq!(
        computed("rule-visibility-items: around", "rule-visibility-items"),
        "around"
    );
    assert_eq!(
        computed(
            "column-rule-visibility-items: around",
            "rule-visibility-items"
        ),
        ""
    );
    assert_eq!(computed("rule: 3px dashed blue", "rule-style"), "dashed");
    assert_eq!(
        computed("rule: 3px dashed blue", "rule-color"),
        "rgb(0, 0, 255)"
    );
}

#[test]
fn gap_rule_insets_read_back_in_their_shortest_form() {
    let css = "rule-edge-inset: 10px 5px; rule-interior-inset: overlap-join 50%;\
               row-rule-interior-inset-end: calc(10% + 2px)";
    assert_eq!(computed(css, "column-rule-edge-inset-start"), "10px");
    assert_eq!(computed(css, "column-rule-edge-inset-end"), "5px");
    assert_eq!(
        computed(css, "column-rule-interior-inset-start"),
        "overlap-join"
    );
    assert_eq!(computed(css, "column-rule-interior-inset-end"), "50%");
    assert_eq!(
        computed(css, "row-rule-interior-inset-end"),
        "calc(10% + 2px)"
    );
    assert_eq!(computed(css, "column-rule-edge-inset"), "10px 5px");
    // One value sets both the edge and the interior inset.
    assert_eq!(computed(css, "column-rule-inset-start"), "");
    assert_eq!(computed(css, "column-rule-inset-end"), "");
    assert_eq!(
        computed("row-rule-inset-end: calc(10% + 2px)", "row-rule-inset-end"),
        "calc(10% + 2px)"
    );
    assert_eq!(
        computed(css, "column-rule-inset"),
        "10px 5px / overlap-join 50%"
    );
    assert_eq!(computed(css, "rule-edge-inset"), "10px 5px");
    assert_eq!(computed(css, "rule-interior-inset"), "");
    assert_eq!(computed(css, "rule-inset"), "");
    assert_eq!(computed("rule-inset: 4px", "rule-inset"), "4px");
    assert_eq!(
        computed("rule-inset: 4px", "row-rule-interior-inset"),
        "4px"
    );
    assert_eq!(computed("rule-inset: 4px", "rule-inset-start"), "4px");
    assert_eq!(computed("rule-inset: 4px", "rule-inset-end"), "4px");
}

#[test]
fn gap_rule_names_match_case_insensitively_by_prefix() {
    use crate::ComputedProperty;
    assert_eq!(
        ComputedProperty::from_name("Column-Rule-Width"),
        Some(ComputedProperty::GapRule("column-rule-width"))
    );
    assert_eq!(ComputedProperty::from_name("row-rules"), None);
    assert_eq!(ComputedProperty::from_name("ru"), None);
    // A name outside the list has no value.
    assert_eq!(
        ComputedProperty::GapRule("column-rule-bogus").serialize(&target("")),
        Some(String::new())
    );
}
