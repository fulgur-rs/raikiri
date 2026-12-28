use super::*;

#[test]
fn repeated_tail_must_match_resolved_sizes_and_origins() {
    assert!(schedule_is_stable(&[37.5, 100.0, 100.0], &[37.5, 100.0]));
    assert!(!schedule_is_stable(&[37.5, 100.0, 90.0], &[37.5, 100.0]));
    assert!(!schedule_is_stable(&[100.0], &[]));
    assert!(!schedule_is_stable(&[0.0, 0.0], &[0.0]));
    assert!(schedule_is_stable(&[605.31; 80], &[605.31]));
}

#[test]
fn repeated_tail_retries_only_beyond_the_cached_range() {
    let steps = vec![605.31; PageLayoutControl::MAX_CUMULATIVE_STEPS + 2];
    assert!(schedule_is_stable(&steps[..steps.len() - 1], &steps[..1]));
    assert!(!schedule_is_stable(&steps, &steps[..1]));
}

#[test]
fn subpixel_change_in_the_explicit_prefix_can_move_a_page_boundary() {
    let used = [100.0_f32, 100.0];
    let next = [100.0_f32, 100.005, 100.0];
    let y = 200.002;
    assert!(used.iter().sum::<f32>() < y && y < next[0] + next[1]);
    assert!(!schedule_is_stable(&next, &used));
    assert!(!schedule_is_stable(&next[..2], &used));
}

#[test]
fn implicit_tail_rejects_stalled_or_overflowing_boundaries() {
    let big = 16_777_216.0;
    assert!(!schedule_is_stable(&[big, 1.0, 1.0], &[big, 1.0]));
    assert!(!schedule_is_stable(&[f32::MAX; 2], &[f32::MAX]));
}

#[test]
fn alternating_steps_must_cover_the_entire_resolved_prefix() {
    let steps = [37.5, 50.0, 200.0, 50.0, 200.0, 50.0];
    assert_eq!(continuation_steps(&steps), &steps[..3]);
    assert!(schedule_is_stable(&steps, &steps[..3]));
    let mut renamed = steps;
    renamed[5] = 200.0;
    assert_eq!(continuation_steps(&renamed), renamed);
    assert!(!schedule_is_stable(&renamed, &steps[..3]));

    let stalled = [16_777_216.0, 1.0, 2.0, 1.0];
    assert_eq!(continuation_steps(&stalled), stalled);
    assert!(!schedule_is_stable(&stalled, &stalled[..3]));
}
