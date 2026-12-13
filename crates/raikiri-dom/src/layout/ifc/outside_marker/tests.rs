use super::*;

#[test]
fn nested_owners_retain_even_a_small_remaining_gap() {
    let mut doc = Document::new();
    doc.outside_marker_leading
        .record(1, 3, 9.0, Some((3, 0)), None);
    doc.outside_marker_leading
        .record(2, 3, 0.0001, Some((3, 0)), None);
    doc.outside_marker_leading.clear(1);
    assert!((fit_leading(&doc, 3, 0) - 0.0001).abs() < 0.000001);
    assert!((box_leading(&doc, 3) - 0.0001).abs() < 0.000001);
    doc.outside_marker_leading.clear(2);
    assert_eq!(fit_leading(&doc, 3, 0), 0.0);
    assert!(doc.outside_marker_leading.owners.is_empty());
    assert!(doc.outside_marker_leading.lines.is_empty());
    assert!(doc.outside_marker_leading.boxes.is_empty());
}

#[test]
fn box_translation_does_not_require_a_text_line_source() {
    let mut doc = Document::new();
    doc.outside_marker_leading.record(1, 2, 9.0, None, None);
    assert_eq!(box_leading(&doc, 2), 9.0);
    assert_eq!(fit_leading(&doc, 2, 0), 0.0);
    doc.outside_marker_leading.clear(1);
    assert_eq!(box_leading(&doc, 2), 0.0);
}

#[test]
fn replacing_an_owner_replaces_both_placement_indexes() {
    let mut doc = Document::new();
    doc.outside_marker_leading
        .record(1, 2, 9.0, Some((3, 0)), None);
    doc.outside_marker_leading
        .record(1, 4, 6.0, Some((5, 0)), None);
    assert_eq!(box_leading(&doc, 2), 0.0);
    assert_eq!(fit_leading(&doc, 3, 0), 0.0);
    assert_eq!(box_leading(&doc, 4), 6.0);
    assert_eq!(fit_leading(&doc, 5, 0), 6.0);
}

#[test]
fn zero_leading_removes_the_previous_owner_placement() {
    let mut doc = Document::new();
    doc.outside_marker_leading
        .record(1, 2, 9.0, Some((3, 0)), None);
    doc.outside_marker_leading
        .record(1, 2, 0.0, Some((3, 0)), None);
    assert_eq!(box_leading(&doc, 2), 0.0);
    assert_eq!(fit_leading(&doc, 3, 0), 0.0);
    assert!(doc.outside_marker_leading.owners.is_empty());
    assert!(doc.outside_marker_leading.lines.is_empty());
    assert!(doc.outside_marker_leading.boxes.is_empty());
}

#[test]
fn a_moved_marker_line_fits_below_the_tallest_marker_on_it() {
    let mut doc = Document::new();
    doc.outside_marker_leading
        .record(1, 3, 19.0, Some((3, 0)), Some(50.0));
    // A nested item's marker on the same line, shorter than the outer one.
    doc.outside_marker_leading
        .record(2, 3, 0.0, Some((3, 0)), Some(20.0));
    assert_eq!(moved_line_leading(&doc, 3, 0, 26.0), Some(5.0));
    assert_eq!(moved_line_leading(&doc, 3, 0, 40.0), Some(0.0));
    assert_eq!(moved_line_leading(&doc, 3, 1, 26.0), None);
    doc.outside_marker_leading.clear(1);
    assert_eq!(moved_line_leading(&doc, 3, 0, 10.0), Some(10.0));
    doc.outside_marker_leading.clear(2);
    assert_eq!(moved_line_leading(&doc, 3, 0, 10.0), None);
    assert!(doc.outside_marker_leading.markers.is_empty());
    assert!(doc.outside_marker_leading.marker_lines.is_empty());
}

#[test]
fn a_marker_without_a_measured_height_places_no_moved_line() {
    let mut doc = Document::new();
    doc.outside_marker_leading
        .record(1, 3, 9.0, Some((3, 0)), None);
    doc.outside_marker_leading
        .record(2, 4, 0.0, None, Some(50.0));
    assert_eq!(moved_line_leading(&doc, 3, 0, 0.0), None);
    assert!(doc.outside_marker_leading.markers.is_empty());
    // Recording an owner again replaces its line.
    doc.outside_marker_leading
        .record(1, 3, 0.0, Some((3, 0)), Some(50.0));
    doc.outside_marker_leading
        .record(1, 5, 0.0, Some((5, 0)), Some(30.0));
    assert_eq!(moved_line_leading(&doc, 3, 0, 0.0), None);
    assert_eq!(moved_line_leading(&doc, 5, 0, 0.0), Some(30.0));
}
