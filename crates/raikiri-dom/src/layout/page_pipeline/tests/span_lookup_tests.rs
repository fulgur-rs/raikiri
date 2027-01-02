use super::*;
use crate::layout::table::{
    anonymous::Row,
    row_moves::{ROW_MOVE_WORK, SPAN_SEARCHES, has_row_spanning_cell, spanning_cells_beside},
};

#[test]
fn page_breaks_scan_a_plain_table_only_once() {
    for count in [2_000, 5_000, 10_000] {
        let mut doc = Document::new();
        let table = doc.append_element(Some(0), "table", None::<&str>);
        let rows: Vec<_> = (0..count)
            .map(|_| {
                let marker = doc.append_element(Some(table), "tr", None::<&str>);
                let cells = (0..3)
                    .map(|_| doc.append_element(Some(marker), "td", None::<&str>))
                    .collect();
                Row { marker, cells }
            })
            .collect();
        doc.table_objects.rows.insert(table, rows);
        ROW_MOVE_WORK.set((0, 0));
        SPAN_SEARCHES.set(0);
        for row in doc.table_objects.rows[&table].iter().step_by(40).skip(1) {
            assert!(spanning_cells_beside(&doc, table, row.marker).is_empty());
        }
        assert_eq!(ROW_MOVE_WORK.get().1, 1);
        assert_eq!(SPAN_SEARCHES.get(), 0);
    }
}

fn fixture(value: Option<&str>) -> (Document, usize, usize, Vec<usize>) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    let table = doc.append_element(
        Some(body),
        "table",
        Some("display:table;border-collapse:collapse;width:100px"),
    );
    let mut cells = Vec::new();
    let mut rows = Vec::new();
    for (tag, display) in [
        ("thead", "table-header-group"),
        ("tbody", "table-row-group"),
        ("tfoot", "table-footer-group"),
    ] {
        let group = doc.append_element(Some(table), tag, Some(&format!("display:{display}")));
        for _ in 0..3 {
            let row = doc.append_element(Some(group), "tr", Some("display:table-row"));
            rows.push(row);
            for _ in 0..2 {
                cells.push(doc.append_element(
                    Some(row),
                    "td",
                    Some("display:table-cell;height:32px;border:1px solid;break-inside:avoid"),
                ));
            }
        }
    }
    let cell = cells[6];
    if let Some(v) = value {
        doc.set_element_attribute(cell, "rowspan", v).unwrap();
    }
    doc.mark_in_document_flags();
    (doc, table, cell, rows)
}

fn paginate(doc: &mut Document) -> usize {
    let rules = raikiri_style::build_rule_tree(doc);
    let cascade = raikiri_style::cascade(doc, &rules).unwrap();
    let mut page = raikiri_traits::PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(doc, &cascade, page).unwrap().len()
}

#[test]
fn editing_a_span_recomputes_coverage_and_collapsed_breaks() {
    let (mut doc, table, cell, rows) = fixture(None);
    assert!(paginate(&mut doc) > 1);
    assert!(!has_row_spanning_cell(&doc, table));
    for value in [Some("2"), Some("3"), Some("0"), None] {
        if let Some(v) = value {
            doc.set_element_attribute(cell, "rowspan", v).unwrap();
        } else {
            doc.remove_element_attribute(cell, "rowspan").unwrap();
        }
        let (mut fresh, ..) = fixture(value);
        assert_eq!(paginate(&mut doc), paginate(&mut fresh));
        assert_eq!(
            doc.table_objects.split_lines,
            fresh.table_objects.split_lines
        );
        assert_eq!(has_row_spanning_cell(&doc, table), value.is_some());
        for (i, &row) in rows.iter().enumerate() {
            let covered = value.is_some() && (i == 4 || (i == 5 && value != Some("2")));
            assert_eq!(
                spanning_cells_beside(&doc, table, row),
                if covered { vec![cell] } else { vec![] }
            );
            for id in std::iter::once(row).chain(doc.nodes[row].children.iter().copied()) {
                assert_eq!(doc.nodes[id].layout, fresh.nodes[id].layout);
                assert_eq!(page_flow_y(&doc, id), page_flow_y(&fresh, id));
            }
        }
    }
}

#[test]
fn a_nested_span_does_not_belong_to_the_outer_anonymous_cell() {
    let (mut outer, mut inner, mut second) = (0, 0, 0);
    let (doc, _) = paged_body(|doc, body| {
        outer = doc.append_element(Some(body), "table", Some("display:table"));
        let row = doc.append_element(Some(outer), "tr", Some("display:table-row"));
        inner = doc.append_element(Some(row), "table", Some("display:table"));
        let first = doc.append_element(Some(inner), "tr", Some("display:table-row"));
        let cell = doc.append_element(Some(first), "td", Some("display:table-cell"));
        doc.set_element_attribute(cell, "rowspan", "0").unwrap();
        second = doc.append_element(Some(inner), "tr", Some("display:table-row"));
        doc.append_element(Some(second), "td", Some("display:table-cell"));
    });
    let wrapper = doc.table_objects.rows[&outer][0].cells[0];
    assert!(doc.anonymous_table_cell(wrapper).is_some());
    assert!(!has_row_spanning_cell(&doc, outer));
    assert_eq!(spanning_cells_beside(&doc, inner, second).len(), 1);
}
