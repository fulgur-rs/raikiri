use super::*;
use raikiri_layout_style::values::{CalcRef, Dimension, LengthIdentity};
use raikiri_layout_style::{
    AlignedCalc, LayoutStyleView, PreparedStyle, StyleMetadata, ViewContext,
};
use raikiri_style::{ComputedValues, property::CalcLengthPercentage};
use std::sync::Arc;

#[test]
fn legacy_and_view_calc_handles_share_the_resolver() {
    for expression in [
        CalcLengthPercentage {
            px: -20.0,
            percent: 50.0,
        },
        CalcLengthPercentage {
            px: f32::INFINITY,
            percent: 25.0,
        },
        CalcLengthPercentage {
            px: 5.0,
            percent: f32::NAN,
        },
    ] {
        for non_negative in [true, false] {
            let mut owners: Vec<Arc<AlignedCalc>> = Vec::new();
            let legacy = crate::layout::dispatch::push_calc(&mut owners, expression, non_negative);
            let raw = legacy.handle();
            assert_eq!(
                owners[0].expression(),
                &raikiri_layout_style::CalcExpression::Affine(expression)
            );
            assert_eq!(owners[0].non_negative(), non_negative);
            let mut values = ComputedValues::initial();
            if non_negative {
                values.width = L::Calc(expression);
            } else {
                values.margin.left = L::Calc(expression);
            }
            let prepared = PreparedStyle::prepare(&values, StyleMetadata::default());
            let view = LayoutStyleView::new(&prepared, ViewContext::default(), &[], &[]);
            let resolve_view = |basis: f32| {
                if non_negative {
                    view.size().width.resolve(Some(basis))
                } else {
                    view.margin().left.resolve(Some(basis))
                }
            };
            for basis in [0.0, 1.0, 37.0, 100.0, f32::INFINITY, f32::NAN] {
                let expected = owners[0].resolve(basis);
                assert_eq!(crate::layout::dispatch::resolve_calc(raw, basis), expected);
                assert_eq!(resolve_view(basis), Some(expected));
                assert_eq!(legacy.resolve(basis), expected);
            }
        }
    }
}

#[test]
fn session_drop_preserves_retained_handle_owner() {
    let (mut doc, cascade, child, _) =
        fixture_with_styles("display:flex", "width:calc(50% + 10px);height:7px");
    let (width, owner) = {
        let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
        apply_computed_to_style_in_session(&mut session, &cascade).unwrap();
        let width = session.style_view(child).size().width;
        let owner = owner_of(
            &session.document.box_style_data.calc_values,
            width.identity(),
        )
        .map(Arc::downgrade)
        .expect("the document retains the exact payload before the handle escapes");
        (width, owner)
    };
    let retained = owner.upgrade().expect("the document outlives its session");
    assert_eq!(width.resolve(Some(100.0)), Some(60.0));
    drop(retained);
    drop(doc);
    assert!(owner.upgrade().is_none());
}

#[test]
fn rebridge_failure_keeps_old_handle_alive() {
    use crate::layout::ifc::test_support::ahem_fonts;
    use shodo::limits::Limits;
    let (mut doc, cascade, child, _) = fixture_with_styles(
        "display:flex;font-family:Ahem;font-size:10px",
        "width:calc(50% + 10px);height:7px",
    );
    doc.set_font_collection_with_limits(ahem_fonts(), Limits::default());
    let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
    apply_computed_to_style_in_session(&mut session, &cascade).unwrap();
    let width = session.style_view(child).size().width;
    let owner = owner_of(
        &session.document.box_style_data.calc_values,
        width.identity(),
    )
    .map(Arc::downgrade)
    .expect("the published view has a document owner");
    session.document.set_font_collection_with_limits(
        ahem_fonts(),
        Limits {
            max_shaped_glyphs: Some(1),
            ..Limits::default()
        },
    );
    let result = apply_computed_to_style_in_session(&mut session, &cascade);
    assert!(result.is_err());
    let retained = owner
        .upgrade()
        .expect("a failed bridge retains the old owner prefix");
    assert_eq!(width.resolve(Some(100.0)), Some(60.0));
    drop(retained);
    session
        .document
        .set_font_collection_with_limits(ahem_fonts(), Limits::default());
    apply_computed_to_style_in_session(&mut session, &cascade).unwrap();
    assert!(owner.upgrade().is_none());
}

#[test]
fn popped_override_handle_outlives_the_session() {
    let (mut doc, cascade, child, _) = fixture();
    let (width, owner) = {
        let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
        apply_computed_to_style_in_session(&mut session, &cascade).unwrap();
        let token = session.push_style_overrides(
            child,
            vec![
                OwnedPropertyOverride::length(
                    LengthProperty::Width,
                    L::Calc(CalcLengthPercentage {
                        px: 2.0,
                        percent: 20.0,
                    }),
                    false,
                )
                .unwrap(),
            ],
        );
        let width = session.style_view(child).size().width;
        let owner = owner_of(
            &session.document.box_style_data.calc_values,
            width.identity(),
        )
        .map(Arc::downgrade)
        .expect("the document retains a scoped payload before publication");
        session.restore_style_overrides(token);
        assert_eq!(
            session.style_view(child).size().width,
            Dimension::length(31.0)
        );
        (width, owner)
    };
    let retained = owner
        .upgrade()
        .expect("popping the scope does not invalidate an escaped handle");
    assert_eq!(width.resolve(Some(100.0)), Some(22.0));
    drop(retained);
    drop(doc);
    assert!(owner.upgrade().is_none());
}

#[test]
fn rebridge_unwind_keeps_old_handle_alive() {
    let (mut doc, cascade, child, _) =
        fixture_with_styles("display:flex", "width:calc(50% + 10px);height:7px");
    let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
    apply_computed_to_style_in_session(&mut session, &cascade).unwrap();
    let width = session.style_view(child).size().width;
    let owner = owner_of(
        &session.document.box_style_data.calc_values,
        width.identity(),
    )
    .map(Arc::downgrade)
    .unwrap();
    session.nodes[child].children.push(usize::MAX - 1);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        apply_computed_to_style_in_session(&mut session, &cascade).unwrap();
    }));
    assert!(result.is_err());
    let retained = owner
        .upgrade()
        .expect("unwinding leaves the old prefix retained");
    assert_eq!(width.resolve(Some(100.0)), Some(60.0));
    drop(retained);
    session.nodes[child].children.pop();
    apply_computed_to_style_in_session(&mut session, &cascade).unwrap();
    assert!(owner.upgrade().is_none());
}

#[test]
fn pass_and_recorded_scope_calcs_get_document_owners() {
    for scoped in [false, true] {
        let (mut doc, cascade, child, _) = fixture();
        let (width, owner) = {
            let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
            apply_computed_to_style_in_session(&mut session, &cascade).unwrap();
            let value = L::Calc(CalcLengthPercentage {
                px: 2.0,
                percent: 20.0,
            });
            let token = if scoped {
                let token = session.push_style_overrides(child, Vec::new());
                session.record_scoped_length(child, LengthProperty::Width, value, false);
                token
            } else {
                session.record_pass_override(
                    child,
                    OwnedPropertyOverride::length(LengthProperty::Width, value, false).unwrap(),
                );
                None
            };
            let width = session.style_view(child).size().width;
            let owner = owner_of(
                &session.document.box_style_data.calc_values,
                width.identity(),
            )
            .map(Arc::downgrade)
            .expect("each override writer retains its payload before publication");
            session.restore_style_overrides(token);
            (width, owner)
        };
        let retained = owner.upgrade().unwrap();
        assert_eq!(width.resolve(Some(100.0)), Some(22.0));
        drop(retained);
        drop(doc);
        assert!(owner.upgrade().is_none());
    }
}

#[test]
fn indexed_calc_owners_preserve_exact_bits_ranges_and_first_legacy_owner() {
    use crate::layout::taffy_adapter::track_calcs::{TrackList, track_calcs};
    use raikiri_style::{
        ComputedGridTemplateTracks as G, ComputedGridTrackBreadth as B, ComputedGridTrackList,
        ComputedGridTrackListComponent as C, ComputedGridTrackRepeat, ComputedGridTrackSize as S,
        property::GridRepeatCount,
    };
    for (a, b) in [
        (0.0, -0.0),
        (f32::from_bits(0x7fc0_0001), f32::from_bits(0x7fc0_0002)),
    ] {
        let a = CalcLengthPercentage {
            px: a,
            percent: 25.0,
        };
        let b = CalcLengthPercentage {
            px: b,
            percent: 25.0,
        };
        let (mut doc, mut cascade, child, _) = fixture_with_styles("display:flex", "display:grid");
        let cv = &mut cascade.computed[child];
        cv.width = L::Calc(a);
        cv.height = L::Calc(b);
        cv.margin.left = L::Calc(a);
        cv.grid_template_columns = G::List(Arc::new(ComputedGridTrackList {
            components: vec![
                C::Size(S::Breadth(B::Calc(a))),
                C::Size(S::Breadth(B::Calc(b))),
                C::Repeat(ComputedGridTrackRepeat {
                    count: GridRepeatCount::Count(2),
                    tracks: vec![S::Breadth(B::Calc(a)), S::Breadth(B::Calc(b))],
                    line_names: vec![vec![]; 3],
                }),
            ],
            line_names: vec![vec![]; 4],
        }));
        cv.grid_template_rows = cv.grid_template_columns.clone();
        cv.grid_auto_columns = Arc::new(vec![S::Breadth(B::Calc(b))]);
        cv.grid_auto_rows = Arc::new(vec![S::Breadth(B::Calc(a))]);
        let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
        apply_computed_to_style_in_session(&mut session, &cascade).unwrap();
        let pool = &session.box_style_data.calc_values;
        let first_owner = |expression: CalcLengthPercentage, range| {
            pool.iter()
                .find(|owner| {
                    let value = owner.expression();
                    value == &raikiri_layout_style::CalcExpression::Affine(expression)
                        && owner.non_negative() == range
                })
                .unwrap()
        };
        let check = |handle: *const (), expression: CalcLengthPercentage, range| {
            let first = first_owner(expression, range);
            assert_eq!(handle, CalcRef::retained(first).handle());
            assert!(
                session
                    .box_style_data
                    .calc_values
                    .iter()
                    .any(|owner| CalcRef::retained(owner).handle() == handle)
            );
        };
        let check_length = |identity: LengthIdentity, expression: CalcLengthPercentage, range| {
            let first = first_owner(expression, range);
            assert_eq!(identity, calc_identity(first));
            assert!(pool.iter().any(|owner| calc_identity(owner) == identity));
        };
        let view = session.style_view(child);
        check_length(view.size().width.identity(), a, true);
        check_length(view.size().height.identity(), b, true);
        check_length(view.margin().left.identity(), a, false);
        for list in [TrackList::TemplateColumns, TrackList::TemplateRows] {
            let tracks = track_calcs(&view, list);
            // Two single tracks, then the two tracks of the repetition.
            let expected = [(false, a), (false, b), (true, a), (true, b)];
            assert_eq!(tracks.len(), expected.len());
            for (track, (in_repetition, expected)) in tracks.iter().zip(expected) {
                assert_eq!(track.in_repetition, in_repetition);
                check(track.min, expected, true);
                check(track.max, expected, true);
            }
        }
        for (list, expected) in [(TrackList::AutoColumns, b), (TrackList::AutoRows, a)] {
            let tracks = track_calcs(&view, list);
            assert_eq!(tracks.len(), 1);
            for track in tracks {
                check(track.min, expected, true);
                check(track.max, expected, true);
            }
        }
    }
}

#[test]
fn shared_computed_values_keep_box_local_bindings_and_overrides() {
    let mut doc = Document::new();
    let root = doc.append_element(Some(0), "html", Some("display:block"));
    let a = doc.append_element(Some(root), "p", None::<&str>);
    let t = doc.append_text(a, "first");
    let b = doc.append_element(Some(root), "p", None::<&str>);
    let u = doc.append_text(b, "second");
    doc.mark_in_document_flags();
    let mut rules = build_rule_tree(&doc);
    rules.add_stylesheet(
        "p { display:block; width: calc(50% + 5px) }",
        raikiri_style::Origin::Author,
    );
    let mut cascade = cascade(&doc, &rules).unwrap();
    assert!(std::ptr::eq(&cascade.computed[a], &cascade.computed[b]));
    let old = {
        let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
        apply_computed_to_style_in_session(&mut session, &cascade).unwrap();
        let first = session.style_view(a).size().width;
        let second = session.style_view(b).size().width;
        use crate::layout::dispatch::block_flow::style_input;
        assert_eq!(
            style_input::physical(&session, a).size.width.identity(),
            first.identity()
        );
        assert_eq!(
            style_input::physical(&session, b).size.width.identity(),
            second.identity()
        );
        assert_ne!(first.identity(), second.identity());
        assert_eq!(first.resolve(Some(100.0)), Some(55.0));
        session.record_pass_override(t, width(44.0).pop().unwrap());
        session.prepare_style_views();
        assert_eq!(session.style_view(t).size().width, Dimension::length(44.0));
        assert_eq!(session.style_view(u).size().width, Dimension::auto());
        second
    };
    cascade.computed[b].width = L::Calc(CalcLengthPercentage {
        px: 8.0,
        percent: 25.0,
    });
    let mut session = LayoutSession::with_cascade(&mut doc, &cascade);
    session.prepare_style_views();
    assert_eq!(
        session.style_view(a).size().width.resolve(Some(100.0)),
        Some(55.0)
    );
    assert_eq!(
        session.style_view(b).size().width.resolve(Some(100.0)),
        Some(33.0)
    );
    assert_eq!(old.resolve(Some(100.0)), Some(55.0));
}
