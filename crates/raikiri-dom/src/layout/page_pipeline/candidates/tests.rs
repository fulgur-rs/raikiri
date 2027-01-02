use super::*;

#[test]
fn text_candidates_do_not_reserve_space_for_element_constraints() {
    assert!(size_of::<PageCandidate>() < size_of::<ElementContext>());
    let flow = CandidateFlowContext {
        lines_closing_edges: 3.0,
        ..Default::default()
    };
    let text = BoxContext::text(flow);
    assert!(text.is_text());
    assert_eq!(text.lines_closing_edges(), 3.0);
    assert_eq!(text.clip_box(), None);
    let element = BoxContext::element(
        flow,
        ElementContext {
            clip_box: Some(7),
            ..Default::default()
        },
    );
    let mut copy = element.clone();
    let BoxContext::Element { attributes, .. } = &mut copy else {
        panic!("expected an element candidate");
    };
    attributes.clip_box = Some(8);
    assert_eq!(copy.clip_box(), Some(8));
    assert_eq!(element.clip_box(), Some(7));
    assert_eq!(element.lines_closing_edges(), 3.0);
}
