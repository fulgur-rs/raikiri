use super::*;

#[test]
fn only_contiguous_runs_with_the_same_face_size_and_baseline_can_join() {
    let font = FontId::from_blob_index(1, 0);
    let face = (font, 12., 9.);
    assert_eq!(check_continuation(face, face, 4, 4), Some(()));
    for start in [3, 5] {
        assert_eq!(check_continuation(face, face, 4, start), None);
    }
    for other in [
        (FontId::from_blob_index(1, 1), 12., 9.),
        (font, 13., 9.),
        (font, 12., 10.),
    ] {
        assert_eq!(check_continuation(face, other, 4, 4), None);
    }
}

#[test]
fn cluster_ranges_must_advance_inside_the_run_on_utf8_boundaries() {
    let source = "abΩcd";
    let project = |from, to| cluster_range(source, &(2..5), 1, from, to);
    assert_eq!(project(2, 4), Some(1..3));
    assert_eq!(project(4, 5), Some(3..4));
    for (from, to) in [(1, 4), (2, 2), (4, 2), (2, 6), (3, 4), (2, 3)] {
        assert_eq!(project(from, to), None);
    }
}
