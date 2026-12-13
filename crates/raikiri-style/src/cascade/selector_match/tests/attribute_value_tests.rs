//! Attribute selector values are compared as the `selectors` crate compares
//! them, in time linear in the lengths of both strings.

use super::*;

const OPERATORS: [AttrSelectorOperator; 6] = [
    AttrSelectorOperator::Equal,
    AttrSelectorOperator::Includes,
    AttrSelectorOperator::DashMatch,
    AttrSelectorOperator::Prefix,
    AttrSelectorOperator::Substring,
    AttrSelectorOperator::Suffix,
];

#[test]
fn every_operator_agrees_with_the_selectors_crate() {
    let attributes = [
        "",
        "a",
        "AbC",
        "xAbCx",
        "a-b c",
        "ÉtÉ abc",
        "ab ab",
        "x-ABC-y",
    ];
    let values = [
        "", "a", "abc", "ABC", "b", "été", "ÉtÉ", "x-", "ab ab", "c-y",
    ];
    for operator in OPERATORS {
        for case in [
            CaseSensitivity::CaseSensitive,
            CaseSensitivity::AsciiCaseInsensitive,
        ] {
            for attribute in attributes {
                for value in values {
                    assert_eq!(
                        attribute_value_matches(operator, attribute, value, case),
                        operator.eval_str(attribute, value, case),
                        "{attribute:?} {value:?} {case:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_case_insensitive_substring_search_is_linear() {
    // A value of many `a` then a `b` against an attribute of only `a`: a
    // search that compares the whole value at every position takes the
    // product of the lengths, here about 10^11 byte comparisons.
    let attribute = "A".repeat(1 << 20);
    let value = format!("{}b", "a".repeat(1 << 16));
    let start = std::time::Instant::now();
    assert!(!attribute_value_matches(
        AttrSelectorOperator::Substring,
        &attribute,
        &value,
        CaseSensitivity::AsciiCaseInsensitive,
    ));
    let found = format!("{}B", "a".repeat(1 << 16));
    let attribute = format!("{attribute}b");
    assert!(attribute_value_matches(
        AttrSelectorOperator::Substring,
        &attribute,
        &found,
        CaseSensitivity::AsciiCaseInsensitive,
    ));
    assert!(start.elapsed() < std::time::Duration::from_secs(10));
}
