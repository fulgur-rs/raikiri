use super::*;

#[test]
fn nested_and_unwinding_measurements_restore_the_outer_scope() {
    let parse = || {
        crate::parse_html_with_resources(
            b"<style>p{color:red}</style><p>hello".as_slice(),
            &crate::RenderResources::new(),
        )
        .unwrap()
    };
    let (_, outer) = measure(|| {
        let (_, inner) = measure(parse);
        assert!(inner.cascade.selector_tests > 0);
        assert!(
            std::panic::catch_unwind(|| measure(|| {
                parse();
                panic!("cancel")
            }))
            .is_err()
        );
        parse();
    });
    assert_eq!(outer, measure(parse).1);
    assert_eq!(measure(|| ()).1, RenderingDiagnostics::default());
}

#[test]
fn shadow_uses_only_the_previous_observation_and_resets_on_fallback() {
    let mut history = StreamHistory::default();
    let mut pass = SchedulePass {
        first_page: 1,
        pass: 0,
        predicted: 32,
        actual: 33,
        height_changed: false,
        input_bytes: None,
        shadow: None,
    };
    history.bytes = 100;
    history.observe(&mut pass);
    assert_eq!(pass.shadow, None);
    history.bytes = 150;
    pass.actual = 80;
    history.observe(&mut pass);
    assert_eq!(pass.shadow, Some(17));
    history.fresh();
    history.bytes = 200;
    pass.shadow = None;
    history.observe(&mut pass);
    assert_eq!(pass.shadow, None);
}
