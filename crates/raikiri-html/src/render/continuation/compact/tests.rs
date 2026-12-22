use super::*;

#[test]
fn cancellation_does_not_restart_the_full_layout() {
    let result =
        TrialError::Layout(LayoutError::Aborted).recover(|| panic!("must propagate cancellation"));
    assert!(matches!(result, Err(LayoutError::Aborted)));
}

#[test]
fn lookahead_includes_the_rest_of_the_run_and_guards_its_head() {
    let groups = Groups {
        shell: [0, 1, 2],
        nodes: (3..11).collect(),
        starts: (0..8).collect(),
        run_head: vec![0, 1, 2, 3, 3, 3, 3, 7],
        group: Vec::new(),
    };
    // Skip the first sibling and request four. The final two siblings
    // of the connected run must also be present in the extracted arena.
    let (ids, guard) = groups.window(1, 5);
    assert_eq!(ids, [0, 1, 2, 4, 5, 6, 7, 8, 9]);
    assert_eq!(guard, Some(5));
}
