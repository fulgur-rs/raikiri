use crate::layout::test_support::{
    ahem_paragraph, page_box_800x600, with_ahem, with_resumed_session,
};

#[test]
fn fragmented_ifc_extent_is_not_a_cell_alignment_height() {
    let (mut doc, cascade, root) =
        ahem_paragraph("a\nb", "width:40px;padding:3px;border:2px solid");
    crate::layout::layout_single_page(with_ahem(&mut doc), &cascade, page_box_800x600())
        .expect("layout");
    doc.nodes[root].auto_block_size = None;
    with_resumed_session(&mut doc, |session| {
        assert_eq!(
            super::super::horizontal_cell_alignment_height(session, root, 50.0),
            Some(30.0)
        );
    });

    // A retained line height spans all fragments, not the cell's used extent.
    let lines = doc.nodes[root]
        .ifc
        .as_mut()
        .and_then(|ifc| ifc.lines.as_mut())
        .expect("retained lines");
    lines.fragmentainer_line_ranges = Some(vec![crate::node::MulticolTextFragment {
        line_start: 0,
        line_end: 1,
        fragmentainer: 0,
        x: 0.0,
        y: 0.0,
    }]);
    with_resumed_session(&mut doc, |session| {
        assert_eq!(
            super::super::horizontal_cell_alignment_height(session, root, 50.0),
            None
        );
    });

    // Block flow's explicit alignment size remains authoritative.
    doc.nodes[root].auto_block_size = Some(15.0);
    with_resumed_session(&mut doc, |session| {
        assert_eq!(
            super::super::horizontal_cell_alignment_height(session, root, 50.0),
            Some(15.0)
        );
    });
}

#[test]
fn cell_alignment_starts_from_the_current_paragraph_on_each_layout() {
    use super::anonymous_table_tests::div;
    use crate::layout::test_support::{cascaded, html_body};

    let table_style = |model: &str| {
        format!("display:table;width:220px;font:10px/12px Ahem;border-collapse:{model}")
    };
    let make = |model: &str| {
        let (mut doc, body) = html_body();
        let table = div(&mut doc, body, &table_style(model));
        let row = div(&mut doc, table, "display:table-row");
        let first = div(&mut doc, row, "display:table-cell;border:4px solid");
        doc.append_text(first, "a");
        let next = div(&mut doc, row, "display:table-cell;border:1px solid");
        let text = doc.append_text(next, "b");
        let span = doc.append_element(Some(next), "span", Some("display:inline"));
        doc.append_text(span, "c");
        doc.mark_in_document_flags();
        (doc, table, [text, span])
    };
    let layout = |doc: &mut crate::Document, children: [usize; 2]| {
        let style = cascaded(doc);
        crate::layout_single_page(with_ahem(doc), &style, page_box_800x600()).unwrap();
        children.map(|id| {
            assert!(doc.nodes[id].in_ifc_subtree());
            doc.nodes[id].layout
        })
    };
    let (mut doc, table, children) = make("collapse");
    for (index, model) in ["collapse", "collapse", "separate", "collapse"]
        .iter()
        .enumerate()
    {
        if index >= 2 {
            doc.set_element_inline_style(table, Some(table_style(model).into()));
        }
        let (mut fresh, _, others) = make(model);
        let expected = layout(&mut fresh, others);
        assert_eq!(
            expected[0].location.y,
            if *model == "collapse" { 1.5 } else { 3.0 }
        );
        assert_eq!(layout(&mut doc, children), expected, "layout {index}");
    }
}
