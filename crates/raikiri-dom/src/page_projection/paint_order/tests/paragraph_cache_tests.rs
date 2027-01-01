use super::*;
use crate::layout::ifc::test_support::{ahem_fonts, sheet_fixture};

#[test]
fn sparse_paragraph_slots_preserve_full_listing_with_different_supplied_lines() {
    let fixture = sheet_fixture(
        "div::first-line{opacity:.5} div::first-letter{opacity:.6;background:blue}\
         span::before{content:'B';opacity:.7} span::after{content:'A';background:red}",
        "width:30px;line-height:10px",
        |doc, root| {
            for _ in 0..20 {
                let span = doc.append_element(Some(root), "span", Some("opacity:.8"));
                let inner = doc.append_element(Some(span), "em", Some("opacity:.9"));
                doc.append_text(inner, "X X ");
            }
        },
    );
    let (mut doc, cascade) = (fixture.doc, fixture.cascade);
    doc.set_font_collection(ahem_fonts());
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let slices = layout_pages(&mut doc, &cascade, page).unwrap();
    assert!(slices.len() > 1);
    doc.project_pages(&cascade, page, &slices, &[]).unwrap();
    for slice in slices.iter().rev() {
        let runs = doc.page_text_runs(&cascade, slice.page_index);
        let mut lines = TextLines::default();
        for run in &runs {
            let group = doc.text_run_opacity_group(&cascade, run);
            if let Some(group) = group {
                let owned = lines.groups.entry(group).or_default();
                if !owned.contains(&run.line) {
                    owned.push(run.line);
                }
                if run.letter_box.is_some() {
                    lines.letters.insert(
                        (run.line.root.0 as usize, group.0 as usize),
                        doc.cached_letter_groups(&cascade, run.line.root.0 as usize)
                            .around(group.0 as usize),
                    );
                }
            } else {
                let owned = lines.paragraphs.entry(run.line.root).or_default();
                if !owned.contains(&run.line) {
                    owned.push(run.line);
                }
            }
        }
        let empty = TextLines::default();
        for supplied in [Some(&lines), Some(&empty), None, Some(&lines)] {
            let full = doc.page_paint_order_impl(&cascade, slice.page_index, supplied, false);
            let sparse = doc.page_paint_order_impl(&cascade, slice.page_index, supplied, true);
            assert_eq!(
                format!("{sparse:?}"),
                format!("{full:?}"),
                "page {}",
                slice.page_index
            );
        }
    }
}

#[test]
fn merging_groups_preserves_insertion_order_with_nonmonotonic_box_positions() {
    let mut boxes = Vec::new();
    let mut groups = Vec::new();
    let fixture = crate::layout::ifc::test_support::block_fixture_with_ahem(
        "width:100px",
        |doc, root| {
            for _ in 0..3 {
                boxes.push(doc.append_element(
                    Some(root),
                    "i",
                    Some("display:inline-block;opacity:.5;width:1px;height:1px;position:relative;z-index:0"),
                ));
                let group = doc.append_element(
                    Some(root),
                    "span",
                    Some("opacity:.5;position:relative;z-index:0"),
                );
                doc.append_text(group, "X");
                groups.push(group);
            }
        },
    );
    let (mut doc, cascade, root) = (fixture.doc, fixture.cascade, fixture.root);
    crate::layout_single_page(
        &mut doc,
        &cascade,
        crate::layout::test_support::page_box_800x600(),
    )
    .unwrap();
    let frames = doc.paragraph_frames(
        &cascade,
        root,
        vec![boxes[2], boxes[0], boxes[1]],
        groups.clone(),
        LinePart::All,
        false,
    );
    let actual: Vec<_> = frames
        .below
        .into_iter()
        .chain(frames.above)
        .map(|frame| match frame {
            Frame::Visit(id) | Frame::Paragraph(id) | Frame::InlineGroup(_, id, _) => id,
            _ => panic!("unexpected paragraph frame"),
        })
        .collect();
    assert_eq!(
        actual,
        [
            groups[0], groups[1], boxes[2], boxes[0], boxes[1], groups[2]
        ]
    );
}

#[test]
fn a_first_letter_alone_keeps_its_holding_dom_group_reachable() {
    let fixture = sheet_fixture(
        "div::first-line{opacity:.5} div::first-letter{opacity:.6;background:blue}",
        "width:30px;line-height:10px",
        |doc, root| {
            let span = doc.append_element(Some(root), "span", Some("opacity:.8"));
            doc.append_text(span, "X X X");
        },
    );
    let (mut doc, cascade, root) = (fixture.doc, fixture.cascade, fixture.root);
    doc.set_font_collection(ahem_fonts());
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let slices = layout_pages(&mut doc, &cascade, page).unwrap();
    doc.project_pages(&cascade, page, &slices, &[]).unwrap();
    // Retain the independently projected letter decoration while removing
    // the holder's regular box and text candidates.
    doc.page_projection.pages[0]
        .items
        .retain(|item| item.node_id.0 == root as u64);
    let empty = TextLines::default();
    let full = doc.page_paint_order_impl(&cascade, 0, Some(&empty), false);
    let sparse = doc.page_paint_order_impl(&cascade, 0, Some(&empty), true);
    assert!(full.iter().any(|event| matches!(event, PaintEvent::GeneratedBox(generated) if generated.kind == GeneratedKind::FirstLetter)));
    assert_eq!(format!("{sparse:?}"), format!("{full:?}"));
}

fn paragraph_items<'a>(
    doc: &'a Document,
    cascade: &'a CascadeResult,
    lines: TextLines,
) -> PageItems<'a> {
    let page = &doc.page_projection.pages[0];
    PageItems {
        by_node: HashMap::new(),
        content_box: page.content_box,
        overflow_clips: Default::default(),
        generated_boxes: doc.page_projection.generated_boxes.get(&0),
        inline_boxes: doc.page_projection.inline_boxes.get(&0),
        generated_images: None,
        cascade,
        document: doc,
        page,
        source_lines: Some(lines),
        paragraph_presence: Default::default(),
        full_paragraph_listing: false,
        paragraph_listings: Default::default(),
        paragraph_nodes: Default::default(),
        paragraph_slots: Default::default(),
    }
}

#[test]
fn off_page_paragraph_emits_supplied_lines_without_caching_empty_slots() {
    let mut group = None;
    let fixture = sheet_fixture("span{opacity:.5}", "line-height:10px", |doc, root| {
        doc.append_text(root, "X");
        let span = doc.append_element(Some(root), "span", None::<&str>);
        doc.append_text(span, "Y");
        group = Some(span);
    });
    let (mut doc, cascade, root) = (fixture.doc, fixture.cascade, fixture.root);
    doc.set_font_collection(ahem_fonts());
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let slices = layout_pages(&mut doc, &cascade, page).unwrap();
    doc.project_pages(&cascade, page, &slices, &[]).unwrap();
    let line = crate::TextLineId {
        root: NodeId::new(root as u64),
        index: 0,
    };
    let mut lines = TextLines::default();
    lines.paragraphs.insert(line.root, vec![line]);
    let mut items = paragraph_items(&doc, &cascade, lines);
    items.inline_boxes = None;
    items.generated_boxes = None;
    let mut events = Vec::new();
    let nested = paragraph::push_paragraph(&doc, &items, root, None, LinePart::All, &mut events);
    assert_eq!(nested, [group.unwrap()]);
    assert!(matches!(events.as_slice(), [PaintEvent::TextLine(id)] if *id == line));
    assert!(items.paragraph_listings.borrow().is_empty());
    assert!(items.paragraph_slots.borrow().is_empty());
}

#[test]
fn cached_empty_child_presence_is_reused_without_listing_a_foreign_group() {
    let mut groups = Vec::new();
    let fixture = sheet_fixture(
        "div::first-line{opacity:.5}",
        "width:10px;line-height:10px",
        |doc, root| {
            let outer = doc.append_element(Some(root), "span", Some("opacity:.8"));
            let inner = doc.append_element(Some(outer), "em", Some("opacity:.9"));
            doc.append_text(inner, "X X");
            groups.extend([outer, inner]);
        },
    );
    let (mut doc, cascade, root) = (fixture.doc, fixture.cascade, fixture.root);
    doc.set_font_collection(ahem_fonts());
    let mut page_box = PageBox::new();
    page_box.width = 100.0;
    page_box.height = 100.0;
    let slices = layout_pages(&mut doc, &cascade, page_box).unwrap();
    doc.project_pages(&cascade, page_box, &slices, &[]).unwrap();
    let mut lines = TextLines::default();
    lines.groups.insert(
        NodeId::new(groups[1] as u64),
        vec![crate::TextLineId {
            root: NodeId::new(root as u64),
            index: 1,
        }],
    );
    let items = paragraph_items(&doc, &cascade, lines);
    assert!(!doc.group_has_content(&items, root, groups[1], LinePart::First));
    assert!(!doc.group_has_content(&items, root, groups[0], LinePart::First));
    assert!(!doc.group_has_content(&items, root, groups[0], LinePart::First));
    let mut events = Vec::new();
    let unrelated = doc.document_element_index().unwrap();
    assert!(
        paragraph::push_paragraph(
            &doc,
            &items,
            root,
            Some(unrelated),
            LinePart::All,
            &mut events
        )
        .is_empty()
    );
    assert!(events.is_empty());
}

#[test]
fn empty_inline_groups_keep_their_order_across_pages() {
    let fixture = sheet_fixture(
        "p{display:block;margin:0}span{opacity:.25}em{opacity:.75}",
        "line-height:10px",
        |doc, root| {
            for _ in 0..4 {
                let p = doc.append_element(Some(root), "p", None::<&str>);
                let outer = doc.append_element(Some(p), "span", None::<&str>);
                let inner = doc.append_element(Some(outer), "em", None::<&str>);
                doc.append_text(inner, "X");
            }
        },
    );
    let (mut doc, cascade) = (fixture.doc, fixture.cascade);
    doc.set_font_collection(ahem_fonts());
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 20.0;
    let slices = layout_pages(&mut doc, &cascade, page).unwrap();
    assert_eq!(slices.len(), 2);
    doc.project_pages(&cascade, page, &slices, &[]).unwrap();
    for index in [1, 0] {
        let runs = doc.page_text_runs(&cascade, index);
        assert_eq!(runs.len(), 2);
        let mut lines = TextLines::default();
        for run in &runs {
            let group = doc.text_run_opacity_group(&cascade, run).unwrap();
            lines.groups.entry(group).or_default().push(run.line);
        }
        for supplied in [None, Some(&lines)] {
            let expected = doc.page_paint_order_impl(&cascade, index, supplied, false);
            let actual = doc.page_paint_order_impl(&cascade, index, supplied, true);
            assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
            // O and I open outer and inner groups, X draws text, / closes a group.
            let sequence: String = actual
                .iter()
                .filter_map(|event| match event {
                    PaintEvent::PushOpacity(0.25) => Some('O'),
                    PaintEvent::PushOpacity(0.75) => Some('I'),
                    PaintEvent::PopOpacity => Some('/'),
                    PaintEvent::Text(_) | PaintEvent::GroupTextLine(..) => Some('X'),
                    _ => None,
                })
                .collect();
            let expected = if index == 0 {
                "OIX//OIX//OI//OI//"
            } else {
                "OI//OI//OIX//OIX//"
            };
            assert_eq!(sequence, expected);
        }
    }
}
