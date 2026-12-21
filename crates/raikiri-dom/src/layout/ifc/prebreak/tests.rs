use super::*;

#[test]
fn end_of_paragraph_is_not_a_prepared_line() {
    assert!(usable_line(LineResult::Done, true).is_none());
}
