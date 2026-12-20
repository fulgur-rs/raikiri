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
                    let expected = operator.eval_str(attribute, value, case);
                    assert_eq!(
                        attribute_value_matches(operator, attribute, value, case),
                        expected,
                        "{attribute:?} {name} {value:?} {case:?}"
                    );
                    assert_eq!(
                        attribute_value_compare(operator, attribute, value, case).0,
                        expected,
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

#[test]
fn compared_bytes_bound_the_work_of_each_operator() {
    let attribute = format!("{} tail", "x".repeat(1_000));
    let len = attribute.len();
    let sensitive = CaseSensitivity::CaseSensitive;
    let insensitive = CaseSensitivity::AsciiCaseInsensitive;
    for (index, (operator, value, case, compared)) in [
        // `~=` stops at the first equal part.
        (AttrSelectorOperator::Includes, "tail", sensitive, len),
        (AttrSelectorOperator::Includes, "x", sensitive, len),
        (AttrSelectorOperator::Includes, "TAIL", insensitive, len),
        (AttrSelectorOperator::Includes, "", sensitive, 0),
        (AttrSelectorOperator::Substring, "tail", sensitive, len + 4),
        (
            AttrSelectorOperator::Substring,
            "TAIL",
            insensitive,
            len * 4,
        ),
        (AttrSelectorOperator::Substring, "", insensitive, 0),
        (AttrSelectorOperator::Equal, "xx", sensitive, 2),
        (AttrSelectorOperator::Prefix, "xxx", sensitive, 3),
        (AttrSelectorOperator::Suffix, "tail", sensitive, 4),
        (AttrSelectorOperator::DashMatch, "x", sensitive, 1),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(
            attribute_value_compare(operator, &attribute, value, case).1,
            compared,
            "case {index}: {value:?}"
        );
    }
    let first = format!("tail {}", "x".repeat(1_000));
    assert_eq!(
        attribute_value_compare(AttrSelectorOperator::Includes, &first, "tail", sensitive),
        (true, 4)
    );
    // A long case-insensitive value takes the linear search.
    let long = "T".repeat(SHORT_NEEDLE + 1);
    assert_eq!(
        attribute_value_compare(
            AttrSelectorOperator::Substring,
            &attribute,
            &long,
            insensitive
        )
        .1,
        len + long.len()
    );
    // A selector value longer than the attribute compares at most the
    // attribute.
    let huge = "x".repeat(10 * len);
    assert_eq!(
        attribute_value_compare(AttrSelectorOperator::Prefix, &attribute, &huge, sensitive).1,
        len
    );
}
