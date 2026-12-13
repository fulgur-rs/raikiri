//! Attribute selector values are compared as the `selectors` crate compares
//! them, in time linear in the lengths of both strings.

use super::*;

const OPERATORS: [(AttrSelectorOperator, &str); 6] = [
    (AttrSelectorOperator::Equal, "="),
    (AttrSelectorOperator::Includes, "~="),
    (AttrSelectorOperator::DashMatch, "|="),
    (AttrSelectorOperator::Prefix, "^="),
    (AttrSelectorOperator::Substring, "*="),
    (AttrSelectorOperator::Suffix, "$="),
];

#[test]
fn every_operator_agrees_with_the_selectors_crate() {
    // Needles past the short-needle length, with borders, take the automaton.
    let long = "abAB".repeat(10);
    let long_attribute = format!("xx{}ABab{}", "AbaB".repeat(9), "aBab".repeat(10));
    let attributes = [
        "",
        "a",
        "AbC",
        "xAbCx",
        "a-b c",
        "ÉtÉ abc",
        "ab ab",
        "x-ABC-y",
        long_attribute.as_str(),
    ];
    let values = [
        "",
        "a",
        "abc",
        "ABC",
        "b",
        "été",
        "ÉtÉ",
        "x-",
        "ab ab",
        "c-y",
        long.as_str(),
    ];
    for (operator, name) in OPERATORS {
        for case in [
            CaseSensitivity::CaseSensitive,
            CaseSensitivity::AsciiCaseInsensitive,
        ] {
            for attribute in attributes {
                for value in values {
                    assert_eq!(
                        attribute_value_matches(operator, attribute, value, case),
                        operator.eval_str(attribute, value, case),
                        "{attribute:?} {name} {value:?} {case:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_case_insensitive_search_finds_long_needles_with_borders() {
    let needle = format!("{}b", "a".repeat(40));
    for (haystack, found) in [
        (format!("{}B", "A".repeat(100)), true),
        (format!("{}B{}", "A".repeat(39), "a".repeat(60)), false),
        (format!("x{}ab{}", "a".repeat(38), "A".repeat(40)), false),
        (format!("x{}aab", "a".repeat(39)), true),
        ("a".repeat(30), false),
    ] {
        assert_eq!(
            contains_ignore_ascii_case(haystack.as_bytes(), needle.as_bytes()),
            found,
            "{haystack}"
        );
    }
}

#[test]
fn a_case_insensitive_substring_search_is_linear() {
    // A value of many `a` then a `b` against an attribute of only `a`: a
    // search that compares the whole value at every position takes the
    // product of the lengths, here about 10^11 byte comparisons.
    let attribute = "A".repeat(1 << 20);
    let value = format!("{}b", "a".repeat(1 << 16));
    assert!(!attribute_value_matches(
        AttrSelectorOperator::Substring,
        &attribute,
        &value,
        CaseSensitivity::AsciiCaseInsensitive,
    ));
    let attribute = format!("{attribute}b");
    let value = format!("{}B", "a".repeat(1 << 16));
    assert!(attribute_value_matches(
        AttrSelectorOperator::Substring,
        &attribute,
        &value,
        CaseSensitivity::AsciiCaseInsensitive,
    ));
}
