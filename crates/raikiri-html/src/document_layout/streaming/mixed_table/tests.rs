use super::*;

#[test]
fn groups_respect_both_the_row_span_and_group_count_budgets() {
    let mut groups = Vec::new();
    assert!(record_group(&mut groups, 1, 1, 2, 2));
    assert!(record_group(&mut groups, 3, 3, 2, 2));
    assert!(!record_group(&mut groups, 4, 4, 2, 2));
    groups.clear();
    assert!(record_group(&mut groups, 0, 0, 2, 2));
    assert!(record_group(&mut groups, 3, 3, 2, 2));
    assert!(!record_group(&mut groups, 6, 6, 2, 2));
}

#[test]
fn a_template_needs_clean_rows_and_a_later_prefix_needs_room_to_replay() {
    assert_eq!(template_span(&[], 80, 4, 20), None);
    assert_eq!(template_span(&[(4, 5)], 80, 0, 20), None);
    assert_eq!(template_span(&[(4, 5), (19, 24)], 28, 4, 20), None);
    assert_eq!(template_span(&[(4, 5), (27, 30)], 40, 4, 20), Some(6..23));
    assert_eq!(prefix_end(1, 2, 80, 87, 4, 4), None);
}
