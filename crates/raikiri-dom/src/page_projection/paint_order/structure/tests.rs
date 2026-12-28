use super::*;
use crate::page_projection::paint_order::TextLines;

fn paragraph_lines(doc: &Document, cascade: &CascadeResult, page: u32) -> TextLines {
    let mut lines = TextLines::default();
    for run in doc.page_text_runs(cascade, page) {
        let ids = lines.paragraphs.entry(run.line.root).or_default();
        if !ids.contains(&run.line) {
            ids.push(run.line);
        }
    }
    lines
}

#[test]
fn foreign_group_seeds_do_not_create_an_unrelated_subtree() {
    let structure = ParagraphStructure {
        parents: [(10, None), (11, Some(10)), (12, Some(10))].into(),
        group_rank: [(10, 0), (11, 0), (12, 1)].into(),
        ..Default::default()
    };
    let nested = nested_groups(&structure, [999, 12, 11, 12].into_iter());
    assert_eq!(nested.len(), 2);
    assert_eq!(nested[&None], [10]);
    assert_eq!(nested[&Some(10)], [11, 12]);
}

#[test]
fn a_missing_paragraph_has_no_slots_or_box_membership() {
    let doc = Document::new();
    let cascade = raikiri_style::cascade(&doc, &raikiri_style::build_rule_tree(&doc)).unwrap();
    let missing = doc.node_count();
    let structure = doc.paragraph_structure(&cascade, missing);
    assert!(structure.contents.is_empty());
    assert!(structure.boxes.is_empty());
    assert!(
        doc.ifc_boxes_in_group(&cascade, missing, None, LinePart::All)
            .is_empty()
    );
}

#[test]
fn plain_text_paints_like_full_listing_without_caching_structure() {
    use crate::layout::ifc::test_support::block_fixture_with_ahem;
    use crate::page_projection::paint_order::PaintEvent;
    let fixture =
        block_fixture_with_ahem("width:30px;line-height:10px;opacity:.75", |doc, root| {
            doc.append_text(root, "X X ".repeat(80));
        });
    let (mut doc, cascade, root) = (fixture.doc, fixture.cascade, fixture.root);
    let mut page = raikiri_traits::PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let slices = crate::layout_pages(&mut doc, &cascade, page).unwrap();
    assert!(slices.len() > 1);
    doc.project_pages(&cascade, page, &slices, &[]).unwrap();
    let cache = &doc.page_projection.paragraph_structure.0;
    for slice in slices.iter().rev() {
        let index = slice.page_index;
        let lines = paragraph_lines(&doc, &cascade, index);
        let empty = TextLines::default();
        for supplied in [None, Some(&lines), Some(&empty)] {
            cache.borrow_mut().1.clear();
            let actual = doc.page_paint_order_impl(&cascade, index, supplied, true);
            assert!(!cache.borrow().1.contains_key(&(root, false)));
            let full = doc.page_paint_order_impl(&cascade, index, supplied, false);
            assert!(cache.borrow().1.contains_key(&(root, false)));
            assert_eq!(format!("{actual:?}"), format!("{full:?}"));
            let has_text = actual
                .iter()
                .any(|event| matches!(event, PaintEvent::Text(_) | PaintEvent::TextLine(_)));
            assert_eq!(
                has_text,
                supplied.is_none_or(|lines| !lines.paragraphs.is_empty())
            );
        }
    }
}

#[test]
fn single_text_cells_keep_paint_order_without_storing_paragraph_maps() {
    use crate::layout::ifc::test_support::{ahem_fonts, sheet_fixture};
    use crate::page_projection::paint_order::PaintEvent;
    use raikiri_traits::NodeId;

    let mut cells = Vec::new();
    let fixture = sheet_fixture(
        "table{display:table;border-collapse:collapse} tr{display:table-row} \
         th::before{content:'X';background:blue}",
        "width:180px;line-height:12px",
        |doc, root| {
            let table = doc.append_element(Some(root), "table", None::<&str>);
            let row = doc.append_element(Some(table), "tr", None::<&str>);
            for tag in ["td", "span", "th"] {
                let cell = doc.append_element(
                    Some(row),
                    tag,
                    Some("display:table-cell;border:1px solid;opacity:.75;overflow:hidden"),
                );
                doc.append_text(cell, "X");
                cells.push(cell);
            }
        },
    );
    let (mut doc, cascade) = (fixture.doc, fixture.cascade);
    doc.set_font_collection(ahem_fonts());
    let page = crate::layout::test_support::page_box_800x600();
    let slices = crate::layout_pages(&mut doc, &cascade, page).unwrap();
    doc.project_pages(&cascade, page, &slices, &[]).unwrap();
    let lines = paragraph_lines(&doc, &cascade, 0);
    for &cell in &cells[..2] {
        assert_eq!(lines.paragraphs[&NodeId(cell as u64)].len(), 1);
    }
    let mut partial = lines.clone();
    partial
        .paragraphs
        .retain(|root, _| root.0 == cells[1] as u64);
    let empty = TextLines::default();
    let cache = &doc.page_projection.paragraph_structure.0;
    for supplied in [None, Some(&lines), Some(&partial), Some(&empty)] {
        cache.borrow_mut().1.clear();
        let actual = doc.page_paint_order_impl(&cascade, 0, supplied, true);
        for &id in &cells[..2] {
            let listed = actual
                .iter()
                .filter(|e| matches!(e, PaintEvent::TextLine(line) if line.root.0 == id as u64))
                .count();
            let expected = supplied
                .and_then(|s| s.paragraphs.get(&NodeId(id as u64)))
                .map_or(0, Vec::len);
            assert_eq!(listed, expected);
            assert!(!cache.borrow().1.contains_key(&(id, false)));
        }
        assert!(cache.borrow().1.contains_key(&(cells[2], false)));
        let full = doc.page_paint_order_impl(&cascade, 0, supplied, false);
        assert_eq!(format!("{actual:?}"), format!("{full:?}"));
    }
}

#[test]
fn generated_box_before_a_single_text_child_keeps_its_paint_order() {
    use crate::layout::ifc::test_support::{ahem_fonts, sheet_fixture};
    use crate::page_projection::paint_order::PaintEvent;
    let fixture = sheet_fixture(
        "div::before{content:'X';background:red}",
        "width:100px",
        |doc, root| {
            doc.append_text(root, "X");
        },
    );
    let (mut doc, cascade) = (fixture.doc, fixture.cascade);
    doc.set_font_collection(ahem_fonts());
    let page = crate::layout::test_support::page_box_800x600();
    let slices = crate::layout_pages(&mut doc, &cascade, page).unwrap();
    doc.project_pages(&cascade, page, &slices, &[]).unwrap();
    let runs = doc.page_text_runs(&cascade, 0);
    let events = doc.page_paint_order_for_text_runs(&cascade, 0, &runs);
    let generated = events
        .iter()
        .position(|event| matches!(event, PaintEvent::GeneratedBox(_)))
        .unwrap();
    let text = events
        .iter()
        .position(|event| matches!(event, PaintEvent::TextLine(_)))
        .unwrap();
    assert!(generated < text);
}

#[test]
fn paragraph_shortcut_respects_local_generated_content_and_ancestor_letters() {
    use crate::layout::ifc::test_support::{ahem_fonts, sheet_fixture};
    let mut paragraphs = Vec::new();
    let fixture = sheet_fixture(
        "div::first-letter{background:red} h2::after{content:'!';background:blue}",
        "width:100px",
        |doc, root| {
            for tag in ["p", "h2", "p"] {
                let id = doc.append_element(Some(root), tag, Some("display:block;margin:0"));
                doc.append_text(id, "Text");
                paragraphs.push(id);
            }
        },
    );
    let (mut doc, cascade) = (fixture.doc, fixture.cascade);
    doc.set_font_collection(ahem_fonts());
    let page = crate::layout::test_support::page_box_800x600();
    let slices = crate::layout_pages(&mut doc, &cascade, page).unwrap();
    doc.project_pages(&cascade, page, &slices, &[]).unwrap();
    assert!(
        doc.nodes[paragraphs[0]]
            .ifc_letter_fragments()
            .next()
            .is_some()
    );
    let lines = paragraph_lines(&doc, &cascade, 0);
    let cache = &doc.page_projection.paragraph_structure.0;
    for supplied in [None, Some(&lines)] {
        cache.borrow_mut().1.clear();
        let actual = doc.page_paint_order_impl(&cascade, 0, supplied, true);
        for &id in &paragraphs[..2] {
            assert!(cache.borrow().1.contains_key(&(id, false)));
        }
        assert!(!cache.borrow().1.contains_key(&(paragraphs[2], false)));
        let full = doc.page_paint_order_impl(&cascade, 0, supplied, false);
        assert_eq!(format!("{actual:?}"), format!("{full:?}"));
    }
}
