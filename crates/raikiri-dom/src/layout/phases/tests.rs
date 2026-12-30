use super::*;
use std::cell::Cell;

thread_local! {
    static TRAFFIC: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
}

fn counters() -> (u64, u64) {
    TRAFFIC.get()
}

#[test]
fn recursive_work_counts_each_call_and_charges_the_outer_interval_once() {
    TRAFFIC.set((4, 120));
    let (value, report) = measure(counters, || {
        {
            let _outer = start(|p| &mut p.measure);
            TRAFFIC.set((6, 160));
            let _inner = start(|p| &mut p.measure);
            let _child = start(|p| &mut p.lines);
            TRAFFIC.set((8, 196));
        }
        TRAFFIC.set((9, 200));
        let _next = start(|p| &mut p.measure);
        TRAFFIC.set((10, 208));
        42
    });
    assert_eq!(value, 42);
    assert_eq!(report.measure.calls, 3);
    assert_eq!(report.measure.allocations, 5);
    assert_eq!(report.measure.requested_bytes, 84);
    assert_eq!(report.lines.allocations, 2);
    assert_eq!(report.lines.requested_bytes, 36);
    assert!(report.measure.elapsed >= report.lines.elapsed);
    assert_eq!(report.place.calls, 0);
}

#[test]
fn a_nested_measurement_restores_an_open_interval_even_after_unwinding() {
    assert!(start(|p| &mut p.shape).is_none());
    let (_, outer) = measure(counters, || {
        let _scope = start(|p| &mut p.shape);
        let (_, inner) = measure(counters, || {
            let _scope = start(|p| &mut p.shape);
        });
        assert_eq!(inner.shape.calls, 1);
        let failed = std::panic::catch_unwind(|| {
            measure(counters, || {
                let _scope = start(|p| &mut p.place);
                panic!("cancel the inner layout")
            });
        });
        assert!(failed.is_err());
        let _resumed = start(|p| &mut p.install);
    });
    assert_eq!(outer.shape.calls, 1);
    assert_eq!(outer.place.calls, 0);
    assert_eq!(outer.install.calls, 1);
    assert!(start(|p| &mut p.install).is_none());
}

#[test]
fn measurements_do_not_follow_work_onto_other_threads() {
    let (_, report) = measure(counters, || {
        std::thread::spawn(|| {
            assert!(start(|p| &mut p.collect).is_none());
        })
        .join()
        .unwrap();
    });
    assert_eq!(report.collect.calls, 0);
}

#[test]
fn clearing_a_hidden_box_charges_neither_size_nor_placement() {
    let (_, profile) = measure(counters, || {
        let _interval = start_box(
            crate::layout::protocol::RunMode::PerformHiddenLayout,
            |p| &mut p.measure,
            |p| &mut p.place,
        );
    });
    assert_eq!(profile.measure.calls, 0);
    assert_eq!(profile.place.calls, 0);
}

#[test]
fn a_local_edit_only_charges_the_changed_paragraph() {
    use crate::layout::ifc::test_support::block_fixture_with_ahem;

    let mut middle = 0;
    let mut fixture = block_fixture_with_ahem("", |doc, root| {
        for row in 0..3 {
            let p = doc.append_element(Some(root), "p", Some("display:block"));
            let text = doc.append_text(p, "some words");
            if row == 1 {
                middle = text;
            }
        }
    });
    let doc = &mut fixture.doc;
    doc.set_ifc_parallel_build(false);
    let layout = |doc: &mut crate::Document| {
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(doc);
        let cascade = raikiri_style::cascade(doc, &rules).unwrap();
        let (result, report) = measure(counters, || {
            crate::layout_single_page(doc, &cascade, raikiri_traits::PageBox::new())
        });
        result.unwrap();
        report
    };
    let first = layout(doc);
    assert_eq!(first.total.calls, 1);
    assert_eq!(first.shape.calls, 3);
    assert!(first.collect.calls > 0 && first.install.calls > 0);
    assert!(first.lines.calls > 0 && first.place.calls > 0);
    assert!(first.place_requests.calls >= first.place.calls);
    assert_eq!(layout(doc).shape.calls, 0);
    doc.set_character_data(middle, "changed").unwrap();
    assert_eq!(layout(doc).shape.calls, 1);
}

#[test]
fn auto_table_layout_charges_intrinsic_work_and_size_requests_separately() {
    use crate::layout::ifc::test_support::block_fixture_with_ahem;

    let mut fixture = block_fixture_with_ahem("display:table", |doc, root| {
        let row = doc.append_element(Some(root), "tr", Some("display:table-row"));
        for content in ["a b", "c d"] {
            let cell = doc.append_element(Some(row), "td", Some("display:table-cell"));
            doc.append_text(cell, content);
        }
    });
    fixture.doc.set_ifc_parallel_build(false);
    let (result, report) = measure(counters, || {
        crate::layout_single_page(
            &mut fixture.doc,
            &fixture.cascade,
            raikiri_traits::PageBox::new(),
        )
    });
    result.unwrap();
    assert!(report.intrinsic.calls > 0);
    assert!(report.cell_width_checks.calls > 0);
    assert!(report.cell_widths.calls > report.cell_width_checks.calls);
    assert!(report.measure_requests.calls >= report.cell_width_checks.calls);
    assert!(report.measure.calls > 0);
    assert!(report.place.calls > 0);
}
