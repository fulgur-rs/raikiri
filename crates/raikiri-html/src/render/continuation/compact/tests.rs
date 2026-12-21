use super::*;

#[test]
fn cancellation_does_not_restart_the_full_layout() {
    let result =
        TrialError::Layout(LayoutError::Aborted).recover(|| panic!("must propagate cancellation"));
    assert!(matches!(result, Err(LayoutError::Aborted)));
}
