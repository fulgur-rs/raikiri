use super::*;

#[test]
fn page_descriptor_values_validate_against_their_grammar() {
    assert!(is_valid_page_descriptor("page-orientation", "rotate-left"));
    assert!(is_valid_page_descriptor("PAGE-ORIENTATION", " upright "));
    assert!(!is_valid_page_descriptor("page-orientation", "sideways"));
    assert!(is_valid_page_descriptor("size", "A4 landscape"));
    assert!(!is_valid_page_descriptor("size", "A4 landscape 1px"));
    assert!(is_valid_page_descriptor("marks", "crop cross"));
    assert!(is_valid_page_descriptor("bleed", "6pt"));
    assert!(!is_valid_page_descriptor("bleed", "6pt !important"));
    assert!(!is_valid_page_descriptor("margin", "1in"));
}

#[test]
fn page_rule_drops_viewport_lengths_outside_custom_properties() {
    assert!(page_rule_drops_value("size", "50vw"));
    assert!(page_rule_drops_value("margin", "1vh"));
    assert!(!page_rule_drops_value("--x", "1vh"));
    assert!(!page_rule_drops_value("bleed", "6pt"));
    assert!(!is_valid_page_descriptor("bleed", "1vh"));
}

#[test]
fn page_names_past_the_property_bound_make_the_selector_invalid() {
    let longest = "a".repeat(crate::property::MAX_PAGE_NAME_BYTES);
    assert!(is_valid_page_selector(&longest));
    assert!(is_valid_page_selector(&format!("{longest}:first")));
    assert!(!is_valid_page_selector(&format!("{longest}a")));
    assert!(!is_valid_page_selector(&format!(":left, {longest}a")));
}
