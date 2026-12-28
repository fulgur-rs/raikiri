//! Page projection contracts.

use super::super::super::*;
use crate::layout::test_support::{absolute_rect, ahem_paragraph_with, with_ahem};
use raikiri_style::{Origin, build_rule_tree, cascade};
use raikiri_traits::{NodeId, PageBox};
use smol_str::SmolStr;

#[test]
fn many_sibling_inline_boxes_project_within_two_seconds() {
    use std::time::{Duration, Instant};

    let (mut document, cascade, root) = ahem_paragraph_with("width:800px", |doc, root| {
        for _ in 0..30_000 {
            doc.append_element(Some(root), "span", Some("display:inline;padding:1px"));
        }
    });
    layout_single_page(with_ahem(&mut document), &cascade, PageBox::A4).expect("layout");
    assert_eq!(
        document.nodes[root]
            .ifc_inline_boxes()
            .expect("pieces")
            .len(),
        30_000
    );

    let slice = PageSlice {
        page_index: 0,
        content_origin_y: 0.0,
        page_name: None,
    };
    let started = Instant::now();
    let pages = page_fragments_from_slices(
        &document,
        &cascade,
        PageBox::A4,
        std::slice::from_ref(&slice),
    );
    let elapsed = started.elapsed();
    assert_eq!(pages.len(), 1);
    assert!(
        elapsed < Duration::from_secs(2),
        "projecting 30,000 sibling inline boxes took {elapsed:?}"
    );
}

#[test]
fn many_sibling_text_nodes_project_within_two_seconds() {
    use std::time::{Duration, Instant};

    let (mut document, cascade, root) = ahem_paragraph_with("width:100000px", |doc, root| {
        for _ in 0..20_000 {
            doc.append_text(root, "a");
            doc.append_comment(Some(root), "");
        }
    });
    layout_single_page(with_ahem(&mut document), &cascade, PageBox::A4).expect("layout");
    assert!(document.nodes[root].is_ifc_root());

    let slice = PageSlice {
        page_index: 0,
        content_origin_y: 0.0,
        page_name: None,
    };
    let started = Instant::now();
    let pages = page_fragments_from_slices(
        &document,
        &cascade,
        PageBox::A4,
        std::slice::from_ref(&slice),
    );
    let elapsed = started.elapsed();
    assert_eq!(pages.len(), 1);
    assert!(
        elapsed < Duration::from_secs(2),
        "projecting 20,000 sibling text nodes took {elapsed:?}"
    );
}

#[test]
fn separate_ifc_roots_project_their_own_wrapped_pieces_and_text_lines() {
    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", Some("display:block"));
    let body = document.append_element(Some(html), "body", Some("display:block;margin:0"));
    let mut owners = Vec::new();
    for padding in [3, 7] {
        let css = format!(
            "display:block;font-family:Ahem;font-size:10px;line-height:10px;\
             width:40px;padding-left:{padding}px"
        );
        let root = document.append_element(Some(body), "div", Some(&css));
        let span =
            document.append_element(Some(root), "span", Some("display:inline;padding:0 1px"));
        let text = document.append_text(span, "aaaa bbbb");
        owners.push((root, span, text));
    }
    document.mark_in_document_flags();
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade");
    layout_single_page(with_ahem(&mut document), &cascade, PageBox::A4).expect("layout");

    let pages = page_fragments_from_slices(
        &document,
        &cascade,
        PageBox::A4,
        &[PageSlice {
            page_index: 0,
            content_origin_y: 0.0,
            page_name: None,
        }],
    );
    assert_eq!(pages.len(), 1);
    for (root, span, text) in owners {
        let node = &document.nodes[root];
        assert!(node.is_ifc_root());
        let expected_box = node
            .ifc_inline_boxes()
            .expect("pieces")
            .into_iter()
            .filter(|piece| piece.node == span)
            .map(|piece| piece.border_box)
            .reduce(|a, b| {
                let x = a.x.min(b.x);
                let y = a.y.min(b.y);
                BoxRect {
                    x,
                    y,
                    width: (a.x + a.width).max(b.x + b.width) - x,
                    height: (a.y + a.height).max(b.y + b.height) - y,
                }
            })
            .expect("wrapped span pieces");
        let owned = document.ifc_text_lines(text).expect("text lines");
        assert_eq!(owned.root, root);
        assert!(owned.lines.len() >= 2);
        let (root_x, root_y, _, _) = absolute_rect(&document, root);
        let content_x = root_x + node.layout.border.left + node.layout.padding.left;
        let content_y = root_y + node.layout.border.top + node.layout.padding.top;
        let span_item = pages[0]
            .items
            .iter()
            .find(|item| item.node_id == NodeId::new(span as u64))
            .expect("span fragment");
        assert_eq!(
            (
                span_item.rect.x,
                span_item.rect.y,
                span_item.rect.width,
                span_item.rect.height
            ),
            (
                content_x + expected_box.x,
                content_y + expected_box.y,
                expected_box.width,
                expected_box.height,
            )
        );
        let text_item = pages[0]
            .items
            .iter()
            .find(|item| item.node_id == NodeId::new(text as u64))
            .expect("text fragment");
        assert_eq!(text_item.rect.x, content_x);
        assert_eq!(text_item.rect.y, content_y + owned.lines[0].top);
        assert_eq!(text_item.rect.width, owned.width);
        assert_eq!(
            text_item.rect.height,
            owned.lines.last().expect("last line").bottom - owned.lines[0].top
        );
    }
}

#[test]
fn public_page_fragment_snapshot_is_node_ordered() {
    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", Some("display:block"));
    let body = document.append_element(Some(html), "body", Some("display:block"));
    let first = document.append_element(Some(body), "div", Some("display:block;height:10px"));
    document.append_text(first, "first");
    let second = document.append_element(Some(body), "div", Some("display:block;height:10px"));
    document.append_text(second, "second");

    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    let pages = layout_page_fragments(&mut document, &cascade, PageBox::A4)
        .expect("page fragment layout should succeed");

    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].page_index, 0);
    assert!(pages[0].items.iter().all(|item| item.page_index == 0));
    assert!(
        pages[0]
            .items
            .windows(2)
            .all(|items| items[0].node_id <= items[1].node_id)
    );
    assert!(
        pages[0]
            .items
            .iter()
            .any(|item| item.kind == PageFragmentKind::Text)
    );

    let table = page_fragment_geometry_table(&pages);
    let node_ids: Vec<_> = table.keys().copied().collect();
    assert!(node_ids.windows(2).all(|ids| ids[0] <= ids[1]));
    assert_eq!(
        table
            .get(&NodeId::new(first as u64))
            .expect("first geometry")
            .node_id,
        NodeId::new(first as u64)
    );
}

#[test]
fn public_page_fragment_item_keeps_repeat_distinct_from_split() {
    let item = PageFragmentItem::new(
        raikiri_traits::NodeId::new(7),
        PageFragmentRect::new(0.0, 0.0, 10.0, 5.0),
        PageFragmentKind::Box,
        0,
        2,
        true,
    );
    assert!(!item.is_split());
}

#[test]
fn fixed_position_subtrees_repeat_on_every_page() {
    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", Some("display:block"));
    let body = document.append_element(Some(html), "body", Some("display:block"));
    let flow = document.append_element(
        Some(body),
        "div",
        Some("display:block;height:70px;width:20px"),
    );
    document.append_text(flow, "flow");
    let fixed = document.append_element(
        Some(body),
        "div",
        Some("display:block;position:fixed;top:0;left:0;width:20px;height:5px"),
    );
    let fixed_text = document.append_text(fixed, "fixed");
    let fixed_link = document.append_element(
        Some(body),
        "a",
        Some("position:fixed;top:10px;left:0;width:20px;height:5px"),
    );
    document.set_element_attributes(
        fixed_link,
        vec![(SmolStr::new("href"), SmolStr::new("#fixed"))],
    );
    let fixed_link_text = document.append_text(fixed_link, "fixed link");
    let forced = document.append_element(
        Some(body),
        "div",
        Some("display:block;break-before:page;height:10px"),
    );
    document.append_text(forced, "forced");

    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 50.0;
    let pages = layout_page_fragments(&mut document, &cascade, page)
        .expect("page fragment layout should succeed");
    assert!(pages.len() >= 2);

    let fixed_items: Vec<_> = pages
        .iter()
        .flat_map(|page| page.items.iter())
        .filter(|item| item.node_id == NodeId::new(fixed as u64))
        .collect();
    assert_eq!(fixed_items.len(), pages.len());
    assert!(fixed_items.iter().all(|item| item.is_repeat));
    assert!(fixed_items.iter().all(|item| !item.is_split()));
    assert!(
        fixed_items
            .iter()
            .all(|item| item.fragment_count as usize == pages.len())
    );
    assert_eq!(
        fixed_items
            .iter()
            .map(|item| item.page_index)
            .collect::<Vec<_>>(),
        (0..pages.len() as u32).collect::<Vec<_>>()
    );
    let fixed_text_items: Vec<_> = pages
        .iter()
        .flat_map(|page| page.items.iter())
        .filter(|item| item.node_id == NodeId::new(fixed_text as u64))
        .collect();
    assert_eq!(fixed_text_items.len(), pages.len());
    assert!(fixed_text_items.iter().all(|item| item.is_repeat));
    assert!(
        fixed_text_items
            .iter()
            .all(|item| item.line_range.is_some())
    );

    let table = page_fragment_geometry_table(&pages);
    let geometry = table
        .get(&NodeId::new(fixed as u64))
        .expect("fixed geometry");
    assert!(geometry.is_repeat);
    assert_eq!(geometry.fragments.len(), pages.len());

    let events = page_fragment_events_from_pages(&document, &pages);
    let fixed_link_events: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            PageFragmentEvent::Link(event)
                if event.anchor_node_id == NodeId::new(fixed_link as u64) =>
            {
                Some(event)
            }
            _ => None,
        })
        .collect();
    assert_eq!(fixed_link_events.len(), pages.len());
    assert!(
        fixed_link_events
            .iter()
            .all(|event| event.placement_node_id == NodeId::new(fixed_link_text as u64))
    );
    assert!(fixed_link_events.iter().all(|event| event.is_repeat));
    assert_eq!(
        fixed_link_events
            .iter()
            .map(|event| event.page_index)
            .collect::<Vec<_>>(),
        (0..pages.len() as u32).collect::<Vec<_>>()
    );
}

#[test]
fn page_fragment_link_events_preserve_anchor_and_placement_geometry() {
    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", None::<&str>);
    let body = document.append_element(Some(html), "body", None::<&str>);
    let anchor = document.append_element(
        Some(body),
        "a",
        Some("display:block;width:80px;height:10px"),
    );
    document.set_element_attributes(
        anchor,
        vec![(SmolStr::new("href"), SmolStr::new("  #chapter  "))],
    );
    let text = document.append_text(anchor, "chapter");

    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    let pages = layout_page_fragments(&mut document, &cascade, PageBox::A4)
        .expect("page fragment layout should succeed");
    let events = page_fragment_events_from_pages(&document, &pages);

    assert_eq!(events.len(), 1, "one leaf placement should yield one event");
    let PageFragmentEvent::Link(event) = &events[0];
    assert_eq!(event.anchor_node_id, NodeId::new(anchor as u64));
    assert_eq!(event.placement_node_id, NodeId::new(text as u64));
    assert_eq!(event.page_index, 0);
    assert_eq!(event.link.href, "#chapter");
    assert!(event.rect.width > 0.0 && event.rect.height > 0.0);
    assert_eq!(event.fragment_count, 1);
    assert!(!event.is_repeat);
    assert!(event.line_range.is_some());

    let placement = pages[0]
        .items
        .iter()
        .find(|item| item.node_id == NodeId::new(text as u64))
        .expect("text placement");
    assert_eq!(event.rect, placement.rect);
    assert_eq!(event.fragment_index, placement.fragment_index);
}

#[test]
fn page_fragment_link_events_keep_empty_href_and_skip_non_links_and_hidden_nodes() {
    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", None::<&str>);
    let body = document.append_element(Some(html), "body", None::<&str>);
    let empty = document.append_element(
        Some(body),
        "a",
        Some("display:block;width:30px;height:10px"),
    );
    document.set_element_attributes(empty, vec![(SmolStr::new("href"), SmolStr::new(""))]);
    document.append_text(empty, "empty");
    let no_href = document.append_element(
        Some(body),
        "a",
        Some("display:block;width:30px;height:10px"),
    );
    document.append_text(no_href, "not a link");
    let hidden = document.append_element(Some(body), "a", Some("display:none"));
    document.set_element_attributes(
        hidden,
        vec![(SmolStr::new("href"), SmolStr::new("#hidden"))],
    );
    document.append_text(hidden, "hidden");
    let link_element = document.append_element(
        Some(body),
        "link",
        Some("display:block;width:30px;height:10px"),
    );
    document.set_element_attributes(
        link_element,
        vec![(SmolStr::new("href"), SmolStr::new("#stylesheet"))],
    );

    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    let pages = layout_page_fragments(&mut document, &cascade, PageBox::A4)
        .expect("page fragment layout should succeed");
    let events = page_fragment_events_from_pages(&document, &pages);

    assert_eq!(events.len(), 1);
    let PageFragmentEvent::Link(event) = &events[0];
    assert_eq!(event.anchor_node_id, NodeId::new(empty as u64));
    assert_eq!(event.link.href, "");
}

#[test]
fn page_fragment_link_event_order_is_page_and_node_deterministic() {
    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", None::<&str>);
    let body = document.append_element(Some(html), "body", None::<&str>);
    for (href, text) in [("#second", "second"), ("#first", "first")] {
        let anchor = document.append_element(
            Some(body),
            "a",
            Some("display:block;width:40px;height:10px"),
        );
        document.set_element_attributes(anchor, vec![(SmolStr::new("href"), SmolStr::new(href))]);
        document.append_text(anchor, text);
    }
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    let pages = layout_page_fragments(&mut document, &cascade, PageBox::A4)
        .expect("page fragment layout should succeed");
    let events = page_fragment_events_from_pages(&document, &pages);
    let events_again = page_fragment_events_from_pages(&document, &pages);

    assert_eq!(events, events_again);
    let anchors: Vec<_> = events
        .iter()
        .map(|event| match event {
            PageFragmentEvent::Link(event) => event.anchor_node_id,
        })
        .collect();
    assert!(anchors.windows(2).all(|ids| ids[0] <= ids[1]));
}

#[test]
fn page_fragment_link_events_skip_documents_without_a_body() {
    let document = Document::new();
    let pages = [PageFragment::default()];
    assert!(page_fragment_events_from_pages(&document, &pages).is_empty());
}

#[test]
fn page_fragment_link_events_prefer_leaf_placements_and_keep_box_fallbacks() {
    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", None::<&str>);
    let body = document.append_element(Some(html), "body", None::<&str>);
    let anchor = document.append_element(Some(body), "a", None::<&str>);
    document.set_element_attributes(
        anchor,
        vec![(SmolStr::new("href"), SmolStr::new("#target"))],
    );
    let span = document.append_element(Some(anchor), "span", None::<&str>);
    let direct_text = document.append_text(anchor, "direct");
    document.append_text(span, "nested");

    let rect = PageFragmentRect::new(0.0, 0.0, 10.0, 5.0);
    let page = PageFragment {
        items: vec![
            PageFragmentItem::new(
                NodeId::new(anchor as u64),
                rect,
                PageFragmentKind::Box,
                0,
                1,
                false,
            ),
            PageFragmentItem::new(
                NodeId::new(span as u64),
                rect,
                PageFragmentKind::Box,
                0,
                1,
                false,
            ),
            PageFragmentItem::new(
                NodeId::new(direct_text as u64),
                rect,
                PageFragmentKind::Text,
                0,
                1,
                false,
            ),
        ],
        ..Default::default()
    };

    let events = page_fragment_events_from_pages(&document, &[page]);
    let placements: Vec<_> = events
        .iter()
        .map(|event| match event {
            PageFragmentEvent::Link(event) => event.placement_node_id,
        })
        .collect();
    assert!(!placements.contains(&NodeId::new(anchor as u64)));
    assert!(placements.contains(&NodeId::new(span as u64)));
    assert!(placements.contains(&NodeId::new(direct_text as u64)));
}

#[test]
fn page_fragment_margin_padding_coordinates_are_applied_once() {
    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", Some("display:block"));
    let body = document.append_element(Some(html), "body", Some("display:block"));
    let box_id = document.append_element(
        Some(body),
        "div",
        Some("display:block;width:10px;height:10px"),
    );
    document.append_text(box_id, "box");

    let mut rules = build_rule_tree(&document);
    rules.add_stylesheet("@page { margin:20px; padding:5px; }", Origin::Author);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    let mut page_box = PageBox::new();
    page_box.width = 100.0;
    page_box.height = 100.0;
    let pages = layout_page_fragments(&mut document, &cascade, page_box)
        .expect("page fragment layout should succeed");

    assert_eq!(pages.len(), 1);
    let page = &pages[0];
    assert_eq!(page.page_box, page_box);
    assert_eq!(
        page.margins,
        PageFragmentInsets::new(20.0, 20.0, 20.0, 20.0)
    );
    assert_eq!(
        page.content_insets,
        PageFragmentInsets::new(5.0, 5.0, 5.0, 5.0)
    );
    assert_eq!(
        page.content_box,
        PageFragmentRect::new(25.0, 25.0, 50.0, 50.0)
    );

    let item = page
        .items
        .iter()
        .find(|item| item.node_id == NodeId::new(box_id as u64))
        .expect("box placement");
    assert_eq!(item.rect.x, 0.0);
    assert_eq!(item.rect.y, 0.0);
    assert_eq!(
        (
            page.content_box.x + item.rect.x,
            page.content_box.y + item.rect.y
        ),
        (25.0, 25.0),
        "consumer adds the content-box origin exactly once"
    );
}

#[test]
fn page_fragment_projection_keeps_distinct_resolved_geometry_per_page() {
    let document = Document::new();
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    let mut fallback_page = PageBox::new();
    fallback_page.width = 100.0;
    fallback_page.height = 100.0;
    let slices = [
        PageSlice {
            page_index: 0,
            content_origin_y: 0.0,
            page_name: Some("first".to_string()),
        },
        PageSlice {
            page_index: 1,
            content_origin_y: 80.0,
            page_name: Some("wide".to_string()),
        },
    ];
    let first = PageFragmentPageGeometry::new(
        0,
        fallback_page,
        PageFragmentInsets::new(10.0, 10.0, 10.0, 10.0),
        PageFragmentInsets::new(2.0, 2.0, 2.0, 2.0),
        PageFragmentRect::new(12.0, 12.0, 76.0, 76.0),
        PageFragmentOrientation::Portrait,
    );
    let second = PageFragmentPageGeometry::new(
        1,
        {
            let mut page = PageBox::new();
            page.width = 200.0;
            page.height = 100.0;
            page
        },
        PageFragmentInsets::new(20.0, 15.0, 20.0, 15.0),
        PageFragmentInsets::new(4.0, 3.0, 4.0, 3.0),
        PageFragmentRect::new(18.0, 24.0, 164.0, 52.0),
        PageFragmentOrientation::Landscape,
    );

    let pages = page_fragments_from_slices_with_page_geometry(
        &document,
        &cascade,
        fallback_page,
        &slices,
        &[first, second],
    );

    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0].page_box, fallback_page);
    assert_eq!(pages[0].content_box, first.content_box);
    assert_eq!(pages[0].page_name.as_deref(), Some("first"));
    assert_eq!(pages[1].page_box.width, 200.0);
    assert_eq!(pages[1].margins, second.margins);
    assert_eq!(pages[1].content_insets, second.content_insets);
    assert_eq!(pages[1].content_box, second.content_box);
    assert_eq!(pages[1].orientation, PageFragmentOrientation::Landscape);
    assert_eq!(pages[1].page_name.as_deref(), Some("wide"));
}
#[test]
fn named_page_propagation_skips_out_of_flow_children() {
    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", Some("display:block"));
    let body = document.append_element(Some(html), "body", Some("display:block"));
    let named = document.append_element(Some(body), "div", Some("display:block;page:named"));
    let out = document.append_element(
        Some(named),
        "div",
        Some("display:block;position:absolute;top:0"),
    );
    document.append_text(out, "out of flow");
    let flow = document.append_element(Some(named), "div", Some("display:block"));
    document.append_text(flow, "in flow");
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade named-page fixture");

    let pages = layout_page_fragments(&mut document, &cascade, PageBox::A4)
        .expect("layout named-page fixture");
    assert!(!pages.is_empty());
}

fn text_fragments(
    doc: &Document,
    cascade: &raikiri_style::CascadeResult,
    page: PageBox,
    slices: &[PageSlice],
    text: usize,
) -> Vec<(u32, Option<PageFragmentLineRange>)> {
    page_fragments_from_slices(doc, cascade, page, slices)
        .iter()
        .flat_map(|p| p.items.iter())
        .filter(|item| item.node_id == NodeId::new(text as u64))
        .map(|item| (item.page_index, item.line_range))
        .collect()
}

#[test]
fn an_ifc_paragraph_across_a_page_reports_its_line_ranges() {
    use crate::layout::test_support::{ahem_paragraph, ifc_ahem_fonts};
    let mut ranges = Vec::new();
    {
        // Ahem at 10px, width 40: five lines of 10px; a 30px page holds three.
        let (mut doc, cascade, root) = ahem_paragraph("aaaa bbbb cccc dddd eeee", "width:40px");
        doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
        let mut page = PageBox::new();
        page.width = 100.0;
        page.height = 30.0;
        let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
        let text = doc.nodes[root].children[0];
        ranges.push(text_fragments(&doc, &cascade, page, &slices, text));
    }
    assert_eq!(
        ranges[0],
        [
            (0, Some(PageFragmentLineRange::new(0, 3))),
            (1, Some(PageFragmentLineRange::new(3, 5))),
        ],
        "pinned"
    );
}

#[test]
fn a_text_inside_a_span_starts_at_the_root_content_origin() {
    use crate::layout::test_support::{ahem_paragraph, ifc_ahem_fonts};
    let (mut doc, _cascade, root) =
        ahem_paragraph("", "width:40px;padding:5px;box-sizing:content-box");
    doc.append_text(root, "aa ");
    let span = doc.append_element(Some(root), "span", Some("display:inline;padding-left:3px"));
    let text = doc.append_text(span, "bbbb");
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
    assert!(
        doc.nodes[root].is_ifc_root(),
        "the paragraph is laid out by the engine"
    );
    let item = page_fragments_from_slices(&doc, &cascade, page, &slices)
        .iter()
        .flat_map(|p| p.items.iter().cloned())
        .find(|item| item.node_id == NodeId::new(text as u64))
        .expect("the text has a fragment");
    // The root is the first child of html > body (no margins): its content
    // box starts at (5, 5). "bbbb" wraps to the second line (top 10), and the
    // span's own box on that line must not be added a second time.
    assert_eq!((item.rect.x, item.rect.y), (5.0, 15.0));
    assert_eq!(item.line_range, Some(PageFragmentLineRange::new(0, 1)));
}

#[test]
fn a_text_that_starts_below_the_first_line_splits_at_its_own_lines() {
    use crate::layout::test_support::{ahem_paragraph, ifc_ahem_fonts};
    // Lines (Ahem 10px, width 40): "aa", "bbbb", "cccc", "dddd". The span's
    // text owns lines 1-3 (tops 10, 20, 30); a 30px page holds the first
    // three lines, so the span's text has two lines on page 0 and one on
    // page 1, counted from its own first line. `widows: 1` keeps that
    // natural break.
    let (mut doc, _cascade, root) = ahem_paragraph("", "width:40px;widows:1");
    doc.append_text(root, "aa ");
    let span = doc.append_element(Some(root), "span", Some("display:inline"));
    let text = doc.append_text(span, "bbbb cccc dddd");
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 30.0;
    let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
    assert!(
        doc.nodes[root].is_ifc_root(),
        "the paragraph is laid out by the engine"
    );
    assert_eq!(
        text_fragments(&doc, &cascade, page, &slices, text),
        [
            (0, Some(PageFragmentLineRange::new(0, 2))),
            (1, Some(PageFragmentLineRange::new(2, 3))),
        ]
    );
}

#[test]
fn an_ifc_paragraph_that_would_leave_one_line_behind_moves() {
    use crate::layout::test_support::{ahem_paragraph, ifc_ahem_fonts};
    let mut moved = Vec::new();
    {
        let (mut doc, _cascade, root) = ahem_paragraph("aaaa bbbb cccc", "width:40px");
        let body = doc.parent_of(root).expect("body");
        let spacer = doc.append_element(Some(body), "div", Some("display:block;height:25px"));
        doc.nodes[body].children.retain(|&c| c != spacer);
        doc.nodes[body].children.insert(0, spacer);
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
        doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
        let mut page = PageBox::new();
        page.width = 100.0;
        page.height = 40.0;
        let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
        assert!(doc.nodes[root].is_ifc_root());
        let text = doc.nodes[root].children[0];
        let lines_per_page: Vec<(u32, usize)> = text_fragments(&doc, &cascade, page, &slices, text)
            .iter()
            .filter_map(|(page_index, range)| {
                range.map(|r| (*page_index, (r.end - r.start) as usize))
            })
            .collect();
        moved.push(lines_per_page);
    }
    assert_eq!(
        moved[0],
        [(1, 3)],
        "orphans:2 moves the whole paragraph to page 2"
    );
}

/// Lay out `html > body > (spacer, root)` with a fixed-height root of Ahem
/// text on 100px-wide pages, OFF and then ON, and return for each run the
/// page count and the pages the root's first text has a fragment on.
fn pages_of_a_fixed_height_paragraph(
    text: &str,
    root_css: &str,
    spacer_height: f32,
    page_height: f32,
) -> Vec<(usize, Vec<u32>)> {
    use crate::layout::test_support::{ahem_paragraph, ifc_ahem_fonts};
    let mut results = Vec::new();
    {
        let (mut doc, _cascade, root) = ahem_paragraph(text, root_css);
        let body = doc.parent_of(root).expect("body");
        let spacer = doc.append_element(
            Some(body),
            "div",
            Some(format!("display:block;height:{spacer_height}px").as_str()),
        );
        doc.nodes[body].children.retain(|&c| c != spacer);
        doc.nodes[body].children.insert(0, spacer);
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
        doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
        let mut page = PageBox::new();
        page.width = 100.0;
        page.height = page_height;
        let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
        assert!(doc.nodes[root].is_ifc_root());
        let text = doc.nodes[root].children[0];
        let on_page: Vec<u32> = text_fragments(&doc, &cascade, page, &slices, text)
            .iter()
            .map(|(page_index, _)| *page_index)
            .collect();
        results.push((slices.len(), on_page));
    }
    results
}

#[test]
fn a_paragraph_whose_first_line_overflows_the_page_moves() {
    // The first line of the 20px paragraph at y 20 ends at 30 > 25: it moves
    // to page 1 as a unit.
    let results = pages_of_a_fixed_height_paragraph(
        "aaaa bbbb",
        "width:40px;height:20px;orphans:1;widows:1",
        20.0,
        25.0,
    );
    assert_eq!(results[0], (2, vec![1]), "pinned");
}

#[test]
fn a_paragraph_whose_second_line_overflows_the_page_breaks_before_it() {
    // The paragraph keeps its 20px, which ends at 30 > 25 for the one at y 10,
    // but only its second line crosses the page end: it starts page 1.
    let results = pages_of_a_fixed_height_paragraph(
        "aaaa bbbb",
        "width:40px;height:20px;orphans:1;widows:1",
        10.0,
        25.0,
    );
    assert_eq!(results[0], (2, vec![0, 1]), "pinned");
}

#[test]
fn a_padded_paragraph_whose_first_line_overflows_moves() {
    // The root's border box (22px tall, it fits a 26px page) starts at 15 and
    // its content box at 17: the first line ends at 27 > 26 and the paragraph
    // moves. Measured from the border box it would end at 25 and stay.
    let results = pages_of_a_fixed_height_paragraph(
        "aaaa bbbb",
        "width:40px;height:20px;padding-top:2px;box-sizing:content-box;orphans:1;widows:1",
        15.0,
        26.0,
    );
    assert_eq!(results[0], (2, vec![1]), "pinned");
}

/// A paragraph of `lines` lines, one letter each, in a 20px-wide block that
/// follows a spacer of `spacer_height` and has the style `style`, in a flow of
/// 100px pages (Ahem 20px, line height 30px). Returns the number of its lines
/// on each page from the first up to the last it reaches.
fn lines_on_each_page_after_a_spacer(spacer_height: f32, style: &str, lines: usize) -> Vec<usize> {
    lines_per_page_after_a_spacer(spacer_height, style, lines, false, 100.0)
}

/// Like [`lines_on_each_page_after_a_spacer`], with no spacer and pages
/// `page_height` tall.
fn lines_on_each_page_of_height(page_height: f32, style: &str, lines: usize) -> Vec<usize> {
    lines_per_page_after_a_spacer(0.0, style, lines, false, page_height)
}

/// Like [`lines_on_each_page_after_a_spacer`], with the paragraph as bare text
/// of the 20px-wide body, so that the spacer is a block before the lines.
fn bare_lines_on_each_page_after_a_spacer(
    spacer_height: f32,
    style: &str,
    lines: usize,
) -> Vec<usize> {
    lines_per_page_after_a_spacer(spacer_height, style, lines, true, 100.0)
}

fn lines_per_page_after_a_spacer(
    spacer_height: f32,
    style: &str,
    lines: usize,
    bare: bool,
    page_height: f32,
) -> Vec<usize> {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body_style = if bare {
        format!("display:block;margin:0;font:20px/30px Ahem;width:20px;{style}")
    } else {
        "display:block;margin:0;font:20px/30px Ahem".to_string()
    };
    let body = doc.append_element(Some(html), "body", Some(&body_style));
    doc.append_element(
        Some(body),
        "div",
        Some(&format!("display:block;height:{spacer_height}px")),
    );
    let paragraph = if bare {
        body
    } else {
        doc.append_element(
            Some(body),
            "div",
            Some(&format!("display:block;width:20px;{style}")),
        )
    };
    let text = doc.append_text(paragraph, vec!["X"; lines].join(" "));
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = page_height;
    let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
    let fragments = text_fragments(&doc, &cascade, page, &slices, text);
    let last_page = fragments.iter().map(|(page, _)| *page).max().unwrap_or(0);
    (0..=last_page)
        .map(|page_index| {
            fragments
                .iter()
                .filter(|(page, _)| *page == page_index)
                .filter_map(|(_, range)| range.map(|r| (r.end - r.start) as usize))
                .sum()
        })
        .collect()
}

#[test]
fn a_paragraph_too_short_for_both_constraints_keeps_its_orphans() {
    // (spacer height, block style, lines, lines on each page). The counts are
    // the lines Chromium prints on each page of `page.pdf`, read with
    // `pdftotext -bbox`. Lines are 30px on 100px pages, so a 10px spacer
    // leaves room for three lines, 40px for two and 70px for one.
    let cases: &[(f32, &str, usize, &[usize])] = &[
        // The orphans win over the widows the paragraph has no lines for.
        (40.0, "", 3, &[2, 1]),
        (40.0, "widows:1", 3, &[2, 1]),
        (40.0, "orphans:1;widows:1", 3, &[2, 1]),
        (40.0, "orphans:2;widows:3", 4, &[2, 2]),
        (10.0, "orphans:2;widows:3", 4, &[2, 2]),
        (10.0, "orphans:2;widows:4", 5, &[2, 3]),
        (10.0, "orphans:3;widows:3", 5, &[3, 2]),
        // A break that moves up for the widows still stops at the orphans.
        (40.0, "orphans:1", 3, &[1, 2]),
        (70.0, "orphans:1;widows:2", 2, &[1, 1]),
        // Fewer lines fit than the orphans: the paragraph moves whole.
        (70.0, "", 3, &[0, 3]),
        (40.0, "orphans:3;widows:1", 3, &[0, 3]),
        (40.0, "orphans:3;widows:3", 5, &[0, 3, 2]),
        // A paragraph that fits needs no break.
        (10.0, "", 3, &[3]),
    ];
    for (spacer_height, style, lines, expected) in cases {
        assert_eq!(
            lines_on_each_page_after_a_spacer(*spacer_height, style, *lines),
            *expected,
            "{spacer_height} {style} {lines} lines"
        );
        assert_eq!(
            bare_lines_on_each_page_after_a_spacer(*spacer_height, style, *lines),
            *expected,
            "bare {spacer_height} {style} {lines} lines"
        );
    }
}

#[test]
fn a_paragraph_taller_than_a_page_moved_whole_keeps_its_widows_on_its_last_page() {
    // (spacer height, block style, lines, lines on each page). The counts are
    // the lines Chromium prints on each page of `page.pdf`, read with
    // `pdftotext -bbox`.
    let cases: &[(f32, &str, usize, &[usize])] = &[
        // The block moves to page 1, so the break before its last page keeps
        // the widows.
        (60.0, "", 6, &[0, 3, 3]),
        (70.0, "", 6, &[0, 3, 3]),
        (80.0, "", 6, &[0, 3, 3]),
        (60.0, "orphans:3", 6, &[0, 3, 3]),
        (55.0, "border-top:10px solid blue", 6, &[0, 3, 3]),
        // A block that stays is split as before.
        (40.0, "", 7, &[2, 3, 2]),
        (10.0, "", 7, &[3, 2, 2]),
        (40.0, "", 6, &[2, 2, 2]),
    ];
    for (spacer_height, style, lines, expected) in cases {
        assert_eq!(
            lines_on_each_page_after_a_spacer(*spacer_height, style, *lines),
            *expected,
            "{spacer_height} {style} {lines} lines"
        );
    }
    // Moved to the top of page 1, a longer paragraph is split exactly as it
    // is when it starts there.
    let from_the_top = lines_on_each_page_after_a_spacer(100.0, "", 7);
    for spacer_height in [60.0, 70.0, 80.0] {
        assert_eq!(
            lines_on_each_page_after_a_spacer(spacer_height, "", 7),
            from_the_top,
            "{spacer_height} 7 lines"
        );
    }
}

#[test]
fn a_paragraph_after_a_spacer_breaks_between_its_lines_as_chromium_does() {
    // (spacer height, block style, lines, lines on each page). The counts are
    // the lines Chromium prints on each page of `page.pdf`, read with
    // `pdftotext -bbox`, for spacers that leave the paragraph's first line
    // off the 30px grid of the pages: a line that crosses a page end starts
    // the next page, and the lines after it follow. The first page lists no
    // lines when the paragraph moves whole.
    let cases: &[(f32, &str, usize, &[usize])] = &[
        // The default orphans and widows (2 each).
        (45.0, "", 5, &[0, 3, 2]),
        (45.0, "", 7, &[0, 3, 2, 2]),
        (45.0, "", 6, &[0, 3, 3]),
        (15.0, "", 3, &[2, 1]),
        (15.0, "", 4, &[2, 2]),
        (15.0, "", 6, &[2, 2, 2]),
        (15.0, "", 5, &[2, 3]),
        (15.0, "", 7, &[2, 3, 2]),
        (0.0, "", 5, &[3, 2]),
        (0.0, "", 7, &[3, 2, 2]),
        (0.0, "", 6, &[3, 3]),
        // One orphan and one widow allowed.
        (75.0, "orphans:1;widows:1", 4, &[0, 3, 1]),
        (75.0, "orphans:1;widows:1", 5, &[0, 3, 2]),
        (75.0, "orphans:1;widows:1", 6, &[0, 3, 3]),
        (75.0, "orphans:1;widows:1", 7, &[0, 3, 3, 1]),
        (45.0, "orphans:1;widows:1", 2, &[1, 1]),
        (45.0, "orphans:1;widows:1", 3, &[1, 2]),
        (45.0, "orphans:1;widows:1", 4, &[1, 3]),
        (45.0, "orphans:1;widows:1", 5, &[1, 3, 1]),
        (45.0, "orphans:1;widows:1", 6, &[1, 3, 2]),
        (45.0, "orphans:1;widows:1", 7, &[1, 3, 3]),
        (15.0, "orphans:1;widows:1", 3, &[2, 1]),
        (15.0, "orphans:1;widows:1", 4, &[2, 2]),
        (15.0, "orphans:1;widows:1", 5, &[2, 3]),
        (15.0, "orphans:1;widows:1", 6, &[2, 3, 1]),
        (15.0, "orphans:1;widows:1", 7, &[2, 3, 2]),
        (0.0, "orphans:1;widows:1", 4, &[3, 1]),
        (0.0, "orphans:1;widows:1", 5, &[3, 2]),
        (0.0, "orphans:1;widows:1", 6, &[3, 3]),
        (0.0, "orphans:1;widows:1", 7, &[3, 3, 1]),
        // Three orphans and three widows.
        (15.0, "orphans:3;widows:3", 4, &[0, 3, 1]),
        (15.0, "orphans:3;widows:3", 5, &[0, 3, 2]),
        (15.0, "orphans:3;widows:3", 6, &[0, 3, 3]),
        (15.0, "orphans:3;widows:3", 7, &[0, 3, 3, 1]),
        (0.0, "orphans:3;widows:3", 4, &[3, 1]),
        (0.0, "orphans:3;widows:3", 5, &[3, 2]),
        (0.0, "orphans:3;widows:3", 6, &[3, 3]),
        (0.0, "orphans:3;widows:3", 7, &[3, 3, 1]),
        // Three widows: a break moves up only as far as the orphans allow.
        (45.0, "widows:3", 7, &[0, 3, 2, 2]),
        (45.0, "widows:3", 8, &[0, 3, 2, 3]),
        (45.0, "widows:3", 6, &[0, 3, 3]),
        (15.0, "widows:3", 3, &[2, 1]),
        (15.0, "widows:3", 4, &[2, 2]),
        (15.0, "widows:3", 6, &[2, 2, 2]),
        (15.0, "widows:3", 7, &[2, 2, 3]),
        (15.0, "widows:3", 5, &[2, 3]),
        (15.0, "widows:3", 9, &[2, 3, 2, 2]),
        (0.0, "widows:3", 7, &[3, 2, 2]),
        (0.0, "widows:3", 8, &[3, 2, 3]),
        (0.0, "widows:3", 6, &[3, 3]),
        // More widows than a page holds: the first break gives up lines for
        // them, and no later break does.
        (0.0, "widows:4", 6, &[2, 3, 1]),
        (0.0, "widows:4", 7, &[3, 3, 1]),
        (0.0, "widows:4", 9, &[3, 3, 3]),
        (0.0, "widows:5", 7, &[2, 3, 2]),
        (0.0, "orphans:1;widows:4", 5, &[1, 3, 1]),
        (0.0, "widows:6", 8, &[2, 3, 3]),
        // Four orphans: no page holds them, so the lines that fit go together.
        (5.0, "orphans:4", 4, &[0, 3, 1]),
        (5.0, "orphans:4", 5, &[0, 3, 2]),
        (5.0, "orphans:4", 6, &[0, 3, 3]),
        (5.0, "orphans:4", 7, &[0, 3, 3, 1]),
        (0.0, "orphans:4", 4, &[3, 1]),
        (0.0, "orphans:4", 5, &[3, 2]),
        (0.0, "orphans:4", 6, &[3, 3]),
        (0.0, "orphans:4", 7, &[3, 3, 1]),
    ];
    for (spacer_height, style, lines, expected) in cases {
        assert_eq!(
            lines_on_each_page_after_a_spacer(*spacer_height, style, *lines),
            *expected,
            "{spacer_height} {style} {lines} lines"
        );
        assert_eq!(
            bare_lines_on_each_page_after_a_spacer(*spacer_height, style, *lines),
            *expected,
            "bare {spacer_height} {style} {lines} lines"
        );
    }
}

#[test]
fn the_edges_below_a_paragraph_go_with_its_last_line_as_in_chromium() {
    // (spacer height, block style, lines, lines on each page). The counts are
    // the lines Chromium prints on each page of `page.pdf`, read with
    // `pdftotext -bbox`, for a paragraph that has padding or a border below
    // its lines. Lines are 30px on 100px pages. When the lines fit a page but
    // the edges do not, the page gives up its last line to the next one with
    // them. The breaks that the lines need are repaired for `orphans` and
    // `widows` first, and the edges are then fitted to the lines as they come
    // out. These pages hold three lines, too few for a page to keep two
    // orphans and give up two widows, so the one line is all that moves.
    let cases: &[(f32, &str, usize, &[usize])] = &[
        // The default orphans and widows (2 each): the last line goes with the padding.
        (0.0, "padding-bottom:15px", 2, &[2]),
        (0.0, "padding-bottom:15px", 3, &[2, 1]),
        (0.0, "padding-bottom:15px", 4, &[2, 2]),
        (0.0, "padding-bottom:15px", 5, &[3, 2]),
        (0.0, "padding-bottom:15px", 6, &[3, 2, 1]),
        (15.0, "padding-bottom:15px", 2, &[2]),
        (15.0, "padding-bottom:15px", 3, &[2, 1]),
        (15.0, "padding-bottom:15px", 4, &[2, 2]),
        (15.0, "padding-bottom:15px", 5, &[2, 2, 1]),
        (15.0, "padding-bottom:15px", 6, &[2, 2, 2]),
        (30.0, "padding-bottom:15px", 2, &[1, 1]),
        (30.0, "padding-bottom:15px", 3, &[2, 1]),
        (30.0, "padding-bottom:15px", 4, &[2, 2]),
        (30.0, "padding-bottom:15px", 5, &[2, 2, 1]),
        (30.0, "padding-bottom:15px", 6, &[2, 2, 2]),
        // One orphan and one widow.
        (0.0, "padding-bottom:15px;orphans:1;widows:1", 2, &[2]),
        (0.0, "padding-bottom:15px;orphans:1;widows:1", 3, &[2, 1]),
        (0.0, "padding-bottom:15px;orphans:1;widows:1", 4, &[3, 1]),
        (0.0, "padding-bottom:15px;orphans:1;widows:1", 6, &[3, 2, 1]),
        (0.0, "padding-bottom:15px;orphans:1;widows:1", 7, &[3, 3, 1]),
        (
            0.0,
            "padding-bottom:15px;orphans:1;widows:1",
            9,
            &[3, 3, 2, 1],
        ),
        (30.0, "padding-bottom:15px;orphans:1;widows:1", 2, &[1, 1]),
        (30.0, "padding-bottom:15px;orphans:1;widows:1", 3, &[2, 1]),
        (30.0, "padding-bottom:15px;orphans:1;widows:1", 4, &[2, 2]),
        (
            30.0,
            "padding-bottom:15px;orphans:1;widows:1",
            6,
            &[2, 3, 1],
        ),
        (
            30.0,
            "padding-bottom:15px;orphans:1;widows:1",
            7,
            &[2, 3, 2],
        ),
        (
            30.0,
            "padding-bottom:15px;orphans:1;widows:1",
            9,
            &[2, 3, 3, 1],
        ),
        // Three widows: the breaks the lines need are repaired, the last line then goes with the padding.
        (0.0, "padding-bottom:15px;widows:3", 3, &[2, 1]),
        (0.0, "padding-bottom:15px;widows:3", 4, &[2, 2]),
        (0.0, "padding-bottom:15px;widows:3", 5, &[2, 2, 1]),
        (0.0, "padding-bottom:15px;widows:3", 6, &[3, 2, 1]),
        (0.0, "padding-bottom:15px;widows:3", 7, &[3, 2, 2]),
        (0.0, "padding-bottom:15px;widows:3", 8, &[3, 2, 2, 1]),
        (0.0, "padding-bottom:15px;widows:3", 9, &[3, 3, 2, 1]),
        (30.0, "padding-bottom:15px;widows:3", 3, &[2, 1]),
        (30.0, "padding-bottom:15px;widows:3", 4, &[2, 2]),
        (30.0, "padding-bottom:15px;widows:3", 5, &[2, 2, 1]),
        (30.0, "padding-bottom:15px;widows:3", 6, &[2, 2, 2]),
        (30.0, "padding-bottom:15px;widows:3", 7, &[2, 2, 2, 1]),
        (30.0, "padding-bottom:15px;widows:3", 8, &[2, 3, 2, 1]),
        (30.0, "padding-bottom:15px;widows:3", 9, &[2, 3, 2, 2]),
        // Four widows are more lines than a page holds.
        (0.0, "padding-bottom:15px;widows:4", 5, &[2, 2, 1]),
        (0.0, "padding-bottom:15px;widows:4", 6, &[2, 3, 1]),
        (0.0, "padding-bottom:15px;widows:4", 7, &[3, 3, 1]),
        (0.0, "padding-bottom:15px;widows:4", 9, &[3, 3, 2, 1]),
        (30.0, "padding-bottom:15px;widows:4", 5, &[2, 2, 1]),
        (30.0, "padding-bottom:15px;widows:4", 6, &[2, 3, 1]),
        (30.0, "padding-bottom:15px;widows:4", 7, &[2, 3, 2]),
        (30.0, "padding-bottom:15px;widows:4", 9, &[2, 3, 3, 1]),
        // One orphan and three widows.
        (0.0, "padding-bottom:15px;orphans:1;widows:3", 3, &[2, 1]),
        (0.0, "padding-bottom:15px;orphans:1;widows:3", 4, &[1, 2, 1]),
        (0.0, "padding-bottom:15px;orphans:1;widows:3", 5, &[2, 2, 1]),
        (0.0, "padding-bottom:15px;orphans:1;widows:3", 6, &[3, 2, 1]),
        (
            0.0,
            "padding-bottom:15px;orphans:1;widows:3",
            7,
            &[3, 1, 2, 1],
        ),
        (
            0.0,
            "padding-bottom:15px;orphans:1;widows:3",
            9,
            &[3, 3, 2, 1],
        ),
        (30.0, "padding-bottom:15px;orphans:1;widows:3", 3, &[1, 2]),
        (
            30.0,
            "padding-bottom:15px;orphans:1;widows:3",
            4,
            &[1, 2, 1],
        ),
        (
            30.0,
            "padding-bottom:15px;orphans:1;widows:3",
            5,
            &[2, 2, 1],
        ),
        (
            30.0,
            "padding-bottom:15px;orphans:1;widows:3",
            6,
            &[2, 1, 2, 1],
        ),
        (
            30.0,
            "padding-bottom:15px;orphans:1;widows:3",
            7,
            &[2, 2, 2, 1],
        ),
        (
            30.0,
            "padding-bottom:15px;orphans:1;widows:3",
            9,
            &[2, 3, 1, 2, 1],
        ),
        // Three orphans: the last line goes alone when the lines fit, as the break is not one the lines need.
        (0.0, "padding-bottom:15px;orphans:3", 3, &[2, 1]),
        (0.0, "padding-bottom:15px;orphans:3", 4, &[3, 1]),
        (0.0, "padding-bottom:15px;orphans:3", 6, &[3, 2, 1]),
        (0.0, "padding-bottom:15px;orphans:3", 9, &[3, 3, 2, 1]),
        // A border below the lines and a padding above and below them.
        (
            0.0,
            "padding:7px 0 12px;border-bottom:4px solid red",
            2,
            &[2],
        ),
        (
            0.0,
            "padding:7px 0 12px;border-bottom:4px solid red",
            3,
            &[2, 1],
        ),
        (
            0.0,
            "padding:7px 0 12px;border-bottom:4px solid red",
            4,
            &[2, 2],
        ),
        (
            0.0,
            "padding:7px 0 12px;border-bottom:4px solid red",
            5,
            &[3, 2],
        ),
        (
            0.0,
            "padding:7px 0 12px;border-bottom:4px solid red",
            6,
            &[3, 2, 1],
        ),
        (
            30.0,
            "padding:7px 0 12px;border-bottom:4px solid red",
            2,
            &[1, 1],
        ),
        (
            30.0,
            "padding:7px 0 12px;border-bottom:4px solid red",
            3,
            &[2, 1],
        ),
        (
            30.0,
            "padding:7px 0 12px;border-bottom:4px solid red",
            4,
            &[2, 2],
        ),
        (
            30.0,
            "padding:7px 0 12px;border-bottom:4px solid red",
            5,
            &[2, 2, 1],
        ),
        (
            30.0,
            "padding:7px 0 12px;border-bottom:4px solid red",
            6,
            &[2, 2, 2],
        ),
        // A border alone.
        (10.0, "border-bottom:3px solid red", 2, &[2]),
        (10.0, "border-bottom:3px solid red", 3, &[2, 1]),
        (10.0, "border-bottom:3px solid red", 5, &[3, 2]),
        (40.0, "border-bottom:3px solid red", 2, &[1, 1]),
        (40.0, "border-bottom:3px solid red", 3, &[2, 1]),
        (40.0, "border-bottom:3px solid red", 5, &[2, 3]),
    ];
    for (spacer_height, style, lines, expected) in cases {
        assert_eq!(
            lines_on_each_page_after_a_spacer(*spacer_height, style, *lines),
            *expected,
            "{spacer_height} {style} {lines} lines"
        );
    }
}

#[test]
fn the_page_that_cannot_hold_the_edges_gives_up_the_widows_it_can_spare() {
    // (page height, lines, orphans, widows, lines on each page). The counts
    // are the lines Chromium prints on each page of `page.pdf`, read with
    // `pdftotext -bbox`, for a 20px-wide paragraph with 15px of padding below
    // it. The page holds the lines and 10px more, so the padding does not
    // fit. It gives up `widows` lines to the next page when it keeps its
    // `orphans` after that, and its last line when it cannot.
    let cases: &[(f32, usize, usize, usize, &[usize])] = &[
        (70.0, 2, 2, 2, &[1, 1]),
        (70.0, 2, 1, 1, &[1, 1]),
        (100.0, 3, 2, 2, &[2, 1]),
        (100.0, 3, 1, 1, &[2, 1]),
        (100.0, 3, 1, 3, &[2, 1]),
        (100.0, 3, 2, 1, &[2, 1]),
        (130.0, 4, 2, 2, &[2, 2]),
        (130.0, 4, 1, 3, &[1, 3]),
        (130.0, 4, 2, 3, &[3, 1]),
        (130.0, 4, 3, 1, &[3, 1]),
        (160.0, 5, 2, 2, &[3, 2]),
        (160.0, 5, 2, 3, &[2, 3]),
        (160.0, 5, 3, 2, &[3, 2]),
        (160.0, 5, 1, 5, &[4, 1]),
        (280.0, 9, 2, 2, &[7, 2]),
        (280.0, 9, 1, 1, &[8, 1]),
        (280.0, 9, 2, 3, &[6, 3]),
        (280.0, 9, 3, 3, &[6, 3]),
        (280.0, 9, 1, 5, &[4, 5]),
        (280.0, 9, 4, 4, &[5, 4]),
    ];
    for (page_height, lines, orphans, widows, expected) in cases {
        assert_eq!(
            lines_on_each_page_of_height(
                *page_height,
                &format!("padding-bottom:15px;orphans:{orphans};widows:{widows}"),
                *lines
            ),
            *expected,
            "{page_height}px pages, {lines} lines, orphans {orphans}, widows {widows}"
        );
    }
}

/// `html > body > (15px spacer, root)`: the root holds `<span>aa </span>`
/// on line 0 and a direct text "bbbb cccc" on lines 1 and 2 (Ahem 10px,
/// width 40), so the direct text starts 10px below the content box. Returns,
/// OFF and then ON, the text's line ranges per page.
fn ranges_of_a_text_below_a_span(
    page_height: f32,
) -> Vec<Vec<(u32, Option<PageFragmentLineRange>)>> {
    use crate::layout::test_support::{ahem_paragraph, ifc_ahem_fonts};
    let mut results = Vec::new();
    {
        let (mut doc, _cascade, root) = ahem_paragraph("", "width:40px;orphans:1;widows:2");
        let span = doc.append_element(Some(root), "span", Some("display:inline"));
        doc.append_text(span, "aa ");
        let text = doc.append_text(root, "bbbb cccc");
        let body = doc.parent_of(root).expect("body");
        let spacer = doc.append_element(Some(body), "div", Some("display:block;height:15px"));
        doc.nodes[body].children.retain(|&c| c != spacer);
        doc.nodes[body].children.insert(0, spacer);
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
        doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
        let mut page = PageBox::new();
        page.width = 100.0;
        page.height = page_height;
        let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
        assert!(doc.nodes[root].is_ifc_root());
        results.push(text_fragments(&doc, &cascade, page, &slices, text));
    }
    results
}

#[test]
fn a_text_that_starts_on_a_later_line_is_checked_against_the_whole_paragraph() {
    // The text's lines end at 35 and 45 on a 40px page. Breaking after the
    // second paragraph line would leave a one-line widow, so the break moves
    // up to after the first line and the whole text goes to page 1.
    let results = ranges_of_a_text_below_a_span(40.0);
    assert_eq!(
        results[0],
        [(1, Some(PageFragmentLineRange::new(0, 2)))],
        "the ifc text moves with its paragraph"
    );
}

#[test]
fn a_text_that_starts_on_a_later_line_stays_when_its_lines_fit() {
    // The text's lines end at 35 and 45 on a 46px page: both fit.
    let results = ranges_of_a_text_below_a_span(46.0);
    assert_eq!(
        results[0],
        [(0, Some(PageFragmentLineRange::new(0, 2)))],
        "the ifc text stays on page 0"
    );
}

/// `body > section(page:a) > (div(page:b) "x", root "aaaa", next "bbbb")`,
/// OFF and then ON: the roots are not page candidates of their own, so the
/// page change back to `a` is found at the first root's text. Returns the
/// slices' page names and the pages the two roots' texts have fragments on.
#[allow(clippy::type_complexity)]
fn pages_of_a_paragraph_after_a_named_box() -> Vec<(Vec<Option<String>>, Vec<u32>, Vec<u32>)> {
    use crate::layout::ifc::test_support::{Fixture, block_fixture};
    use crate::layout::test_support::ifc_ahem_fonts;
    let mut results = Vec::new();
    {
        let Fixture { mut doc, root, .. } =
            block_fixture("line-height:10px;width:40px", |doc, root| {
                doc.append_text(root, "aaaa");
            });
        let body = doc.parent_of(root).expect("body");
        let section = doc.append_element(Some(body), "section", Some("display:block;page:a"));
        let named = doc.append_element(
            Some(section),
            "div",
            Some("display:block;page:b;font-family:Ahem;font-size:10px;line-height:10px"),
        );
        doc.append_text(named, "x");
        doc.detach_from_parent(root);
        doc.append_child(section, root).expect("move the root");
        let next = doc.append_element(
            Some(section),
            "div",
            Some("display:block;font-family:Ahem;font-size:10px;line-height:10px;width:40px"),
        );
        doc.append_text(next, "bbbb");
        doc.mark_in_document_flags();
        let rules = raikiri_style::build_rule_tree(&doc);
        let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
        doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
        let mut page = PageBox::new();
        page.width = 100.0;
        page.height = 100.0;
        let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
        assert!(doc.nodes[root].is_ifc_root());
        assert!(doc.nodes[next].is_ifc_root());
        let on_page = |id: usize| -> Vec<u32> {
            text_fragments(&doc, &cascade, page, &slices, doc.nodes[id].children[0])
                .iter()
                .map(|(page_index, _)| *page_index)
                .collect()
        };
        results.push((
            slices.iter().map(|s| s.page_name.clone()).collect(),
            on_page(root),
            on_page(next),
        ));
    }
    results
}

#[test]
fn a_paragraph_whose_text_changes_the_page_name_moves() {
    let results = pages_of_a_paragraph_after_a_named_box();
    assert_eq!(
        results[0],
        (
            vec![Some("b".to_owned()), Some("a".to_owned())],
            vec![1],
            vec![1]
        ),
        "pinned"
    );
}

#[test]
fn paginating_an_ifc_paragraph_twice_gives_the_same_fragments() {
    use crate::layout::test_support::{ahem_paragraph, ifc_ahem_fonts};
    // The paragraph is moved to page 1 (orphans) on every pass; a second pass
    // must start again from the laid-out positions, not add a second move.
    let (mut doc, _cascade, root) = ahem_paragraph("aaaa bbbb cccc", "width:40px");
    let body = doc.parent_of(root).expect("body");
    let spacer = doc.append_element(Some(body), "div", Some("display:block;height:25px"));
    doc.nodes[body].children.retain(|&c| c != spacer);
    doc.nodes[body].children.insert(0, spacer);
    doc.mark_in_document_flags();
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade");
    doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 40.0;
    let text = doc.nodes[root].children[0];
    let mut passes = Vec::new();
    for _ in 0..2 {
        let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
        let items: Vec<_> = page_fragments_from_slices(&doc, &cascade, page, &slices)
            .iter()
            .flat_map(|p| p.items.iter())
            .filter(|item| item.node_id == NodeId::new(text as u64))
            .map(|item| (item.page_index, item.line_range, item.rect))
            .collect();
        passes.push(items);
    }
    assert_eq!(passes[0].len(), 1, "{:?}", passes[0]);
    assert_eq!(passes[0][0].0, 1, "the paragraph is on page 1");
    assert_eq!(passes[1], passes[0]);
}

#[test]
fn a_box_moved_inside_a_body_paragraph_is_not_moved_again_by_the_text_after_it() {
    use crate::layout::test_support::ifc_ahem_fonts;
    // body: "aa " + a 20px block of two lines + " dd". The block's second
    // line ends at 30 > 25, so it starts page 1; the text after the block
    // comes later in the same paragraph.
    let mut results = Vec::new();
    {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", Some("display:block"));
        let body = doc.append_element(
            Some(html),
            "body",
            Some("display:block;font-family:Ahem;font-size:10px;line-height:10px;width:40px"),
        );
        doc.append_text(body, "aa ");
        let block = doc.append_element(
            Some(body),
            "div",
            Some("display:block;height:20px;orphans:1;widows:1"),
        );
        let inner = doc.append_text(block, "bbbb cccc");
        doc.append_text(body, " dd");
        doc.mark_in_document_flags();
        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).expect("cascade");
        doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
        let mut page = PageBox::new();
        page.width = 100.0;
        page.height = 25.0;
        let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
        assert!(doc.nodes[body].is_ifc_root());
        let rects: Vec<_> = page_fragments_from_slices(&doc, &cascade, page, &slices)
            .iter()
            .flat_map(|p| p.items.iter())
            .filter(|item| item.node_id == NodeId::new(inner as u64))
            .map(|item| (item.page_index, item.rect.y))
            .collect();
        results.push(rects);
    }
    assert_eq!(results[0], [(0, 10.0), (1, 0.0)], "pinned");
}

#[test]
fn pagination_keeps_an_atomic_inside_a_span_on_its_line() {
    // `aa <span>bb<b></b></span>` in a body paragraph: the inline-block's
    // page fragment is where the line put it, not offset again by the span.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(
        Some(html),
        "body",
        Some("display:block;font-family:Ahem;font-size:10px;line-height:10px;width:100px"),
    );
    doc.append_text(body, "aa ");
    let span = doc.append_element(Some(body), "span", None::<&str>);
    doc.append_text(span, "bb");
    let atomic = doc.append_element(
        Some(span),
        "b",
        Some("display:inline-block;width:20px;height:10px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade");
    doc.set_font_collection_with_limits(
        crate::layout::test_support::ifc_ahem_fonts(),
        shodo::limits::Limits::default(),
    );
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
    assert!(doc.nodes[body].is_ifc_root());
    let rects: Vec<_> = page_fragments_from_slices(&doc, &cascade, page, &slices)
        .iter()
        .flat_map(|p| p.items.iter())
        .filter(|item| item.node_id == NodeId::new(atomic as u64))
        .map(|item| (item.page_index, item.rect.x, item.rect.y))
        .collect();
    // Hand-computed: "aa bb" is 50px, the atomic follows on the first line.
    assert_eq!(rects, [(0, 50.0, 0.0)]);
}

#[test]
fn a_block_inside_a_span_of_a_body_paragraph_moves_to_the_next_page_like_a_direct_child() {
    // As a_box_moved_inside_a_body_paragraph_is_not_moved_again_by_the_text_after_it,
    // with the block inside a span: pagination finds it through the span.
    let mut results = Vec::new();
    for nested in [false, true] {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", Some("display:block"));
        let body = doc.append_element(
            Some(html),
            "body",
            Some("display:block;font-family:Ahem;font-size:10px;line-height:10px;width:40px"),
        );
        doc.append_text(body, "aa ");
        let parent = if nested {
            doc.append_element(Some(body), "span", None::<&str>)
        } else {
            body
        };
        doc.append_text(parent, "bb");
        let block = doc.append_element(
            Some(parent),
            "div",
            Some("display:block;height:20px;orphans:1;widows:1"),
        );
        let inner = doc.append_text(block, "bbbb cccc");
        doc.append_text(body, " dd");
        doc.mark_in_document_flags();
        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).expect("cascade");
        doc.set_font_collection_with_limits(
            crate::layout::test_support::ifc_ahem_fonts(),
            shodo::limits::Limits::default(),
        );
        let mut page = PageBox::new();
        page.width = 100.0;
        page.height = 25.0;
        let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
        assert!(doc.nodes[body].is_ifc_root());
        let rects: Vec<_> = page_fragments_from_slices(&doc, &cascade, page, &slices)
            .iter()
            .flat_map(|p| p.items.iter())
            .filter(|item| item.node_id == NodeId::new(inner as u64))
            .map(|item| (item.page_index, item.rect.y))
            .collect();
        results.push(rects);
    }
    assert_eq!(results[0], [(1, 0.0)]);
    assert_eq!(results[1], results[0]);
}

#[test]
fn a_block_inside_a_span_that_fits_its_page_stays_there() {
    // "aa", a `<br>` and the span's "bb" make the first two 10px lines; the
    // 20px block follows at y = 20 and ends at 40, inside the 45px page. The
    // span's own location (10px down) is not added to the block's when
    // pagination checks whether it fits. No line follows the block: one
    // that crossed the page end would take the block along as a widow.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(
        Some(html),
        "body",
        Some("display:block;font-family:Ahem;font-size:10px;line-height:10px;width:40px"),
    );
    doc.append_text(body, "aa");
    doc.append_element(Some(body), "br", Some("display:inline"));
    let span = doc.append_element(Some(body), "span", None::<&str>);
    doc.append_text(span, "bb");
    let block = doc.append_element(
        Some(span),
        "div",
        Some("display:block;height:20px;orphans:1;widows:1"),
    );
    let inner = doc.append_text(block, "cccc");
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade");
    doc.set_font_collection_with_limits(
        crate::layout::test_support::ifc_ahem_fonts(),
        shodo::limits::Limits::default(),
    );
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 45.0;
    let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
    assert!(doc.nodes[body].is_ifc_root());
    let rects: Vec<_> = page_fragments_from_slices(&doc, &cascade, page, &slices)
        .iter()
        .flat_map(|p| p.items.iter())
        .filter(|item| item.node_id == NodeId::new(inner as u64))
        .map(|item| (item.page_index, item.rect.y))
        .collect();
    assert_eq!(rects, [(0, 20.0)]);
}

/// `body > ["aa", div(css) > "bb", " cc"]` in a 100x50 page; returns the page
/// index and y of the div's text, the page index and y of " cc", and the page
/// count.
fn forced_break_in_a_body_paragraph(css: &str) -> ((u32, f32), (u32, f32), usize) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(
        Some(html),
        "body",
        Some("display:block;font-family:Ahem;font-size:10px;line-height:10px"),
    );
    doc.append_text(body, "aa");
    let block = doc.append_element(Some(body), "div", Some(&format!("display:block;{css}")));
    let inner = doc.append_text(block, "bb");
    let tail = doc.append_text(body, " cc");
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade");
    doc.set_font_collection_with_limits(
        crate::layout::test_support::ifc_ahem_fonts(),
        shodo::limits::Limits::default(),
    );
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 50.0;
    let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
    assert!(doc.nodes[body].is_ifc_root(), "{css}");
    let fragments = page_fragments_from_slices(&doc, &cascade, page, &slices);
    let first = |node: usize| {
        fragments
            .iter()
            .flat_map(|p| p.items.iter())
            .find(|item| item.node_id == NodeId::new(node as u64))
            .map(|item| (item.page_index, item.rect.y))
            .expect("fragment")
    };
    (first(inner), first(tail), slices.len())
}

#[test]
fn a_forced_break_before_a_block_of_a_body_paragraph_starts_a_page() {
    let mut expected_1167 = [
        ((1, 0.0), (1, 10.0), 2),
        ((0, 10.0), (1, 0.0), 2),
        ((1, 0.0), (2, 0.0), 3),
    ]
    .into_iter();
    for css in ["break-before:page", "break-after:page", "page:chapter"] {
        assert_eq!(
            forced_break_in_a_body_paragraph(css),
            expected_1167.next().expect("a value per case"),
            "{css}"
        );
    }
    // Hand-computed: "aa" on the first page; the block's "bb" starts the
    // second page and " cc" follows it there.
    assert_eq!(
        forced_break_in_a_body_paragraph("break-before:page"),
        ((1, 0.0), (1, 10.0), 2)
    );
    // After the block: "aa" and "bb" on the first page, " cc" on the second.
    assert_eq!(
        forced_break_in_a_body_paragraph("break-after:page"),
        ((0, 10.0), (1, 0.0), 2)
    );
}

#[test]
fn a_forced_break_after_text_inside_a_span_starts_a_page() {
    // The body paragraph's only text is inside a link: the break before the
    // block is still not the first thing on the page.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(
        Some(html),
        "body",
        Some("display:block;font-family:Ahem;font-size:10px;line-height:10px"),
    );
    let link = doc.append_element(Some(body), "a", None::<&str>);
    doc.append_text(link, "aa");
    let block = doc.append_element(Some(body), "div", Some("display:block;break-before:page"));
    let inner = doc.append_text(block, "bb");
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade");
    doc.set_font_collection_with_limits(
        crate::layout::test_support::ifc_ahem_fonts(),
        shodo::limits::Limits::default(),
    );
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 50.0;
    let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
    assert!(doc.nodes[body].is_ifc_root());
    assert_eq!(slices.len(), 2);
    let rects: Vec<_> = page_fragments_from_slices(&doc, &cascade, page, &slices)
        .iter()
        .flat_map(|p| p.items.iter())
        .filter(|item| item.node_id == NodeId::new(inner as u64))
        .map(|item| (item.page_index, item.rect.y))
        .collect();
    assert_eq!(rects, [(1, 0.0)]);
}

#[test]
fn two_forced_breaks_in_one_body_paragraph_start_two_pages() {
    let run = || {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", Some("display:block"));
        let body = doc.append_element(
            Some(html),
            "body",
            Some("display:block;font-family:Ahem;font-size:10px;line-height:10px"),
        );
        doc.append_text(body, "aa");
        let mut texts = Vec::new();
        for (inner, tail) in [("bb", " cc"), ("dd", " ee")] {
            let block =
                doc.append_element(Some(body), "div", Some("display:block;break-before:page"));
            texts.push(doc.append_text(block, inner));
            texts.push(doc.append_text(body, tail));
        }
        doc.mark_in_document_flags();
        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).expect("cascade");
        doc.set_font_collection_with_limits(
            crate::layout::test_support::ifc_ahem_fonts(),
            shodo::limits::Limits::default(),
        );
        let mut page = PageBox::new();
        page.width = 100.0;
        page.height = 50.0;
        let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
        assert!(doc.nodes[body].is_ifc_root());
        let fragments = page_fragments_from_slices(&doc, &cascade, page, &slices);
        texts
            .iter()
            .map(|&text| {
                fragments
                    .iter()
                    .flat_map(|p| p.items.iter())
                    .find(|item| item.node_id == NodeId::new(text as u64))
                    .map(|item| (item.page_index, item.rect.y))
                    .expect("fragment")
            })
            .collect::<Vec<_>>()
    };
    // Hand-computed: "bb" and " cc" on the second page, "dd" and " ee" on
    // the third.
    assert_eq!(run(), [(1, 0.0), (1, 10.0), (2, 0.0), (2, 10.0)]);
    assert_eq!(run(), [(1, 0.0), (1, 10.0), (2, 0.0), (2, 10.0)]);
}

#[test]
fn the_lines_after_a_fixed_height_block_that_breaks_follow_its_end() {
    // "aa", a 20px block holding "bb" that would straddle the 25px page,
    // then " dd": the block breaks between its lines and " dd" follows the
    // end of its box, 5px into the second page (on both paths).
    let run = || {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", Some("display:block"));
        let body = doc.append_element(
            Some(html),
            "body",
            Some("display:block;font-family:Ahem;font-size:10px;line-height:10px;width:40px"),
        );
        doc.append_text(body, "aa");
        let block = doc.append_element(
            Some(body),
            "div",
            Some("display:block;height:20px;orphans:1;widows:1"),
        );
        let inner = doc.append_text(block, "bbbb cccc");
        let tail = doc.append_text(body, " dd");
        doc.mark_in_document_flags();
        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).expect("cascade");
        doc.set_font_collection_with_limits(
            crate::layout::test_support::ifc_ahem_fonts(),
            shodo::limits::Limits::default(),
        );
        let mut page = PageBox::new();
        page.width = 100.0;
        page.height = 25.0;
        let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
        assert!(doc.nodes[body].is_ifc_root());
        let fragments = page_fragments_from_slices(&doc, &cascade, page, &slices);
        [inner, tail].map(|text| {
            fragments
                .iter()
                .flat_map(|p| p.items.iter())
                .find(|item| item.node_id == NodeId::new(text as u64))
                .map(|item| (item.page_index, item.rect.y))
                .expect("fragment")
        })
    };
    // Hand-computed: the first line of the block ends the first page at 20;
    // the second starts the next one, which the block's 20px box reaches 5px
    // into, where " dd" goes on.
    assert_eq!(run(), [(0, 10.0), (1, 5.0)]);
    assert_eq!(run(), [(0, 10.0), (1, 5.0)]);
}

#[test]
fn nested_named_pages_inside_paragraphs_start_their_pages() {
    // The page-name-002 shape: named boxes inside paragraphs, and text after
    // them that returns to the outer page name.
    let run = || {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", Some("display:block"));
        let body = doc.append_element(
            Some(html),
            "body",
            Some("display:block;font-family:Ahem;font-size:10px;line-height:10px"),
        );
        let div = |doc: &mut Document, parent: usize, css: &str| {
            doc.append_element(Some(parent), "div", Some(&format!("display:block;{css}")))
        };
        let mut texts = Vec::new();
        let d1 = div(&mut doc, body, "page:a");
        texts.push(doc.append_text(d1, "p1"));
        let d2 = div(&mut doc, body, "page:a");
        let d2b = div(&mut doc, d2, "page:b");
        texts.push(doc.append_text(d2b, "p2"));
        texts.push(doc.append_text(d2, "p3"));
        let d3 = div(&mut doc, body, "page:a");
        texts.push(doc.append_text(d3, "p3b"));
        texts.push(doc.append_text(body, "p4"));
        let d4 = div(&mut doc, body, "page:a");
        texts.push(doc.append_text(d4, "p5"));
        let d5 = div(&mut doc, body, "page:a");
        let d5a = div(&mut doc, d5, "");
        let d5b = div(&mut doc, d5a, "page:b");
        texts.push(doc.append_text(d5b, "p6"));
        texts.push(doc.append_text(d5a, "p7"));
        texts.push(doc.append_text(d5, "p7b"));
        texts.push(doc.append_text(body, "p8"));
        doc.mark_in_document_flags();
        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).expect("cascade");
        doc.set_font_collection_with_limits(
            crate::layout::test_support::ifc_ahem_fonts(),
            shodo::limits::Limits::default(),
        );
        let mut page = PageBox::new();
        page.width = 100.0;
        page.height = 50.0;
        let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
        let fragments = page_fragments_from_slices(&doc, &cascade, page, &slices);
        let first_fragments: Vec<_> = texts
            .iter()
            .map(|&text| {
                fragments
                    .iter()
                    .flat_map(|p| p.items.iter())
                    .find(|item| item.node_id == NodeId::new(text as u64))
                    .map(|item| (item.page_index, item.rect.y))
                    .expect("fragment")
            })
            .collect::<Vec<_>>();
        (slices.len(), first_fragments)
    };
    // Hand-computed: a page per change of page name, the text that returns
    // to `a` after a `b` box on a page of its own below it.
    assert_eq!(
        run(),
        (
            8,
            vec![
                (0, 0.0),
                (1, 0.0),
                (2, 0.0),
                (2, 10.0),
                (3, 0.0),
                (4, 0.0),
                (5, 0.0),
                (6, 0.0),
                (6, 10.0),
                (7, 0.0)
            ]
        )
    );
    assert_eq!(
        run(),
        (
            8,
            vec![
                (0, 0.0),
                (1, 0.0),
                (2, 0.0),
                (2, 10.0),
                (3, 0.0),
                (4, 0.0),
                (5, 0.0),
                (6, 0.0),
                (6, 10.0),
                (7, 0.0)
            ]
        )
    );
}

/// The page fragments of `ids` in a body paragraph built by `build`, laid
/// out by the engine on 100x50 pages: `(page, x, y)` of each first fragment.
fn engine_fragments_of(
    build: impl FnOnce(&mut Document, usize) -> Vec<usize>,
) -> Vec<(u32, f32, f32)> {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(
        Some(html),
        "body",
        Some("display:block;font-family:Ahem;font-size:10px;line-height:10px"),
    );
    let ids = build(&mut doc, body);
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade");
    doc.set_font_collection_with_limits(
        crate::layout::test_support::ifc_ahem_fonts(),
        shodo::limits::Limits::default(),
    );
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 50.0;
    let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
    assert!(doc.nodes[body].is_ifc_root());
    let fragments = page_fragments_from_slices(&doc, &cascade, page, &slices);
    ids.iter()
        .map(|&id| {
            fragments
                .iter()
                .flat_map(|p| p.items.iter())
                .find(|item| item.node_id == NodeId::new(id as u64))
                .map(|item| (item.page_index, item.rect.x, item.rect.y))
                .expect("fragment")
        })
        .collect()
}

/// The page names, and the `(page, y)` of the text of each of `boxes`, of a
/// body with a block per `(style, floats)` pair, on 100x50 pages.
fn pages_of_blocks(boxes: &[(&str, bool)]) -> (Vec<Option<String>>, Vec<(u32, f32)>) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(
        Some(html),
        "body",
        Some("display:block;font-family:Ahem;font-size:10px;line-height:10px"),
    );
    let texts: Vec<usize> = boxes
        .iter()
        .map(|&(style, floats)| {
            let float = if floats { "float:left;width:20px;" } else { "" };
            let block = doc.append_element(
                Some(body),
                "div",
                Some(&format!("display:block;{float}{style}")),
            );
            doc.append_text(block, "x")
        })
        .collect();
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade");
    doc.set_font_collection_with_limits(
        crate::layout::test_support::ifc_ahem_fonts(),
        shodo::limits::Limits::default(),
    );
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 50.0;
    let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
    let fragments = page_fragments_from_slices(&doc, &cascade, page, &slices);
    let positions = texts
        .iter()
        .map(|&text| {
            fragments
                .iter()
                .flat_map(|p| p.items.iter())
                .find(|item| item.node_id == NodeId::new(text as u64))
                .map(|item| (item.page_index, item.rect.y))
                .expect("fragment")
        })
        .collect();
    let names = slices.iter().map(|slice| slice.page_name.clone()).collect();
    (names, positions)
}

#[test]
fn a_page_name_after_only_a_float_names_the_first_page() {
    // The page-name-float-001 shape: a float, then a box that names a page.
    // The float is not part of the page flow, so the box is the first in the
    // flow: it names the first page and starts level with the float instead of
    // opening a page below it. The float's own name is of no account, and
    // neither is its lack of one.
    for float_style in ["page:a", ""] {
        assert_eq!(
            pages_of_blocks(&[(float_style, true), ("page:b", false)]),
            (vec![Some("b".to_owned())], vec![(0, 0.0), (0, 0.0)]),
            "float with `{float_style}`"
        );
    }
}

#[test]
fn a_float_after_a_named_box_stays_on_the_page_of_that_box() {
    // A float is no part of the page flow, so the box after it is compared
    // with the box before it. A change of page name between the two opens
    // the next page for the box after the float, not for the float; without
    // one the box stays on the page level with the float, and nothing clears
    // it.
    let cases = [
        // (float, box after it, page names, page of the box after it, its y)
        ("", "", vec![Some("a"), None], 1, 0.0),
        ("page:b", "", vec![Some("a"), None], 1, 0.0),
        ("", "page:b", vec![Some("a"), Some("b")], 1, 0.0),
        ("", "page:a", vec![Some("a")], 0, 10.0),
        ("page:a", "page:a", vec![Some("a")], 0, 10.0),
    ];
    for (float_style, after_style, names, page, y) in cases {
        let (page_names, positions) =
            pages_of_blocks(&[("page:a", false), (float_style, true), (after_style, false)]);
        let names: Vec<Option<String>> = names
            .into_iter()
            .map(|name| name.map(str::to_owned))
            .collect();
        assert_eq!(
            (page_names, positions),
            (names, vec![(0, 0.0), (0, 10.0), (page, y)]),
            "float with `{float_style}`, then a box with `{after_style}`"
        );
    }
}

#[test]
fn a_nested_inline_element_is_located_on_its_line() {
    // "aaaa " (50px) then <b>"bb " (30px) <a>"cc"</a></b>: the <a> starts at
    // x = 80 on the first line, not at its offset inside <b>.
    let fragments = engine_fragments_of(|doc, body| {
        doc.append_text(body, "aaaa ");
        let b = doc.append_element(Some(body), "b", None::<&str>);
        doc.append_text(b, "bb ");
        let a = doc.append_element(Some(b), "a", None::<&str>);
        doc.append_text(a, "cc");
        vec![b, a]
    });
    assert_eq!(fragments, [(0, 50.0, 0.0), (0, 80.0, 0.0)]);
}

#[test]
fn an_inline_element_after_a_block_moved_to_the_next_page_follows_its_line() {
    // "aa", a block with `break-before: page`, then <span>"cc"</span>: the
    // span is on the second page, on the line after the block.
    let fragments = engine_fragments_of(|doc, body| {
        doc.append_text(body, "aa");
        let block = doc.append_element(Some(body), "div", Some("display:block;break-before:page"));
        doc.append_text(block, "bb");
        let span = doc.append_element(Some(body), "span", None::<&str>);
        doc.append_text(span, "cc");
        vec![span]
    });
    assert_eq!(fragments, [(1, 0.0, 10.0)]);
}

#[test]
fn nested_column_flex_page_names_break_inside_the_item() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(
        Some(html),
        "body",
        Some("display:block;font-family:Ahem;font-size:10px;line-height:10px"),
    );
    let block =
        |doc: &mut Document, parent, css: &str| doc.append_element(Some(parent), "div", Some(css));
    let before = block(&mut doc, body, "display:block");
    let a = doc.append_text(before, "a");
    let flex = block(&mut doc, body, "display:flex;flex-direction:column");
    let item = block(&mut doc, flex, "display:block");
    let wrapper = block(&mut doc, item, "display:block");
    let first = block(&mut doc, wrapper, "display:block;page:a");
    let b = doc.append_text(first, "b");
    let second = block(&mut doc, wrapper, "display:block;page:b");
    let c = doc.append_text(second, "c");
    let after = block(&mut doc, body, "display:block");
    let d = doc.append_text(after, "d");
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 50.0;
    let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
    let fragments = page_fragments_from_slices(&doc, &cascade, page, &slices);
    let positions = [a, b, c, d].map(|id| {
        fragments
            .iter()
            .flat_map(|p| &p.items)
            .find(|item| item.node_id == NodeId::new(id as u64))
            .map(|item| (item.page_index, item.rect.y))
            .expect("fragment")
    });
    assert_eq!(
        slices
            .iter()
            .map(|page| page.page_name.as_deref())
            .collect::<Vec<_>>(),
        [Some("a"), Some("b")]
    );
    // The column item fragments between b and c, with no outer edge breaks.
    assert_eq!(
        (slices.len(), positions),
        (2, [(0, 0.0), (0, 10.0), (1, 0.0), (1, 10.0)])
    );
}

#[test]
fn nested_column_flex_named_boundary_matches_an_explicit_break_with_body_margin() {
    let run = |named: bool| {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", Some("display:block"));
        let body = doc.append_element(
            Some(html),
            "body",
            Some("display:block;margin:8px;font:10px/10px Ahem"),
        );
        let block = |doc: &mut Document, parent, css: &str| {
            doc.append_element(Some(parent), "div", Some(css))
        };
        let before = block(&mut doc, body, "display:block");
        let a = doc.append_text(before, "a");
        let flex = block(&mut doc, body, "display:flex;flex-direction:column");
        let item = block(&mut doc, flex, "display:block");
        let wrapper = if named {
            block(&mut doc, item, "display:block")
        } else {
            item
        };
        let first = block(
            &mut doc,
            wrapper,
            if named {
                "display:block;page:a"
            } else {
                "display:block;break-after:page"
            },
        );
        let b = doc.append_text(first, "b");
        let second = block(
            &mut doc,
            wrapper,
            if named {
                "display:block;page:b"
            } else {
                "display:block"
            },
        );
        let c = doc.append_text(second, "c");
        let after = block(&mut doc, body, "display:block");
        let d = doc.append_text(after, "d");
        doc.mark_in_document_flags();
        let computed = cascade(&doc, &build_rule_tree(&doc)).unwrap();
        let mut page = PageBox::new();
        page.width = 100.0;
        page.height = 50.0;
        let slices = layout_pages(with_ahem(&mut doc), &computed, page).unwrap();
        let fragments = page_fragments_from_slices(&doc, &computed, page, &slices);
        (
            slices.len(),
            [a, b, c, d].map(|id| {
                fragments
                    .iter()
                    .flat_map(|p| &p.items)
                    .find(|item| item.node_id == NodeId::new(id as u64))
                    .map(|item| (item.page_index, item.rect.x, item.rect.y))
                    .unwrap()
            }),
        )
    };
    assert_eq!(run(true), run(false));
}

#[test]
fn non_flow_text_does_not_reset_a_column_items_named_page() {
    for non_flow in [
        "float:right;width:1px;height:1px",
        "position:absolute;left:80px;top:0",
        "position:fixed;left:80px;top:0",
    ] {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", Some("display:block"));
        let body = doc.append_element(
            Some(html),
            "body",
            Some("display:block;font:10px/10px Ahem"),
        );
        let block = |doc: &mut Document, parent, css: &str| {
            doc.append_element(Some(parent), "div", Some(css))
        };
        let before = block(&mut doc, body, "display:block");
        let a = doc.append_text(before, "a");
        let flex = block(&mut doc, body, "display:flex;flex-direction:column");
        let item = block(&mut doc, flex, "display:block");
        let wrapper = block(&mut doc, item, "display:block");
        let first = block(&mut doc, wrapper, "display:block;page:a");
        let b = doc.append_text(first, "b");
        let second = block(&mut doc, wrapper, "display:block;page:b");
        let c = doc.append_text(second, "c");
        let ignored = block(
            &mut doc,
            wrapper,
            &format!("display:block;page:ignored;{non_flow}"),
        );
        doc.append_text(ignored, "X");
        let third = block(&mut doc, wrapper, "display:block;page:b");
        let d = doc.append_text(third, "d");
        let after = block(&mut doc, body, "display:block");
        let e = doc.append_text(after, "e");
        doc.mark_in_document_flags();
        let computed = cascade(&doc, &build_rule_tree(&doc)).unwrap();
        let mut page = PageBox::new();
        page.width = 100.0;
        page.height = 50.0;
        let slices = layout_pages(with_ahem(&mut doc), &computed, page).unwrap();
        let fragments = page_fragments_from_slices(&doc, &computed, page, &slices);
        let pages = [a, b, c, d, e].map(|id| {
            fragments
                .iter()
                .flat_map(|p| &p.items)
                .find(|item| item.node_id == NodeId::new(id as u64))
                .map(|item| item.page_index)
                .unwrap()
        });
        assert_eq!((slices.len(), pages), (2, [0, 0, 1, 1, 1]), "{non_flow}");
    }
}

#[test]
fn trailing_positioned_text_preserves_the_column_items_named_page() {
    for position in ["absolute", "fixed"] {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", Some("display:block"));
        let body = doc.append_element(
            Some(html),
            "body",
            Some("display:block;font:10px/10px Ahem"),
        );
        let flex = doc.append_element(
            Some(body),
            "div",
            Some("display:flex;flex-direction:column"),
        );
        let item = doc.append_element(Some(flex), "div", Some("display:block"));
        for name in ["a", "b"] {
            let block = doc.append_element(
                Some(item),
                "div",
                Some(&format!("display:block;page:{name}")),
            );
            doc.append_text(block, "X");
        }
        let positioned = doc.append_element(
            Some(item),
            "div",
            Some(&format!(
                "display:block;position:{position};left:80px;top:0;page:ignored"
            )),
        );
        doc.append_text(positioned, "X");
        doc.mark_in_document_flags();
        let computed = cascade(&doc, &build_rule_tree(&doc)).unwrap();
        let mut page = PageBox::new();
        page.width = 100.0;
        page.height = 50.0;
        let slices = layout_pages(with_ahem(&mut doc), &computed, page).unwrap();
        assert_eq!(
            slices
                .iter()
                .map(|page| page.page_name.as_deref())
                .collect::<Vec<_>>(),
            [Some("a"), Some("b")],
            "{position}"
        );
    }
}

#[test]
fn returning_from_a_nested_column_flex_keeps_its_last_named_page() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(
        Some(html),
        "body",
        Some("display:block;font:10px/10px Ahem"),
    );
    let outer = doc.append_element(
        Some(body),
        "div",
        Some("display:flex;flex-direction:column"),
    );
    let item = doc.append_element(Some(outer), "div", Some("display:block"));
    let first = doc.append_element(Some(item), "div", Some("display:block;page:a"));
    let a = doc.append_text(first, "A");
    let inner = doc.append_element(
        Some(item),
        "div",
        Some("display:flex;flex-direction:column"),
    );
    let inner_item = doc.append_element(Some(inner), "div", Some("display:block"));
    let mut texts = vec![a];
    for name in ["b", "c"] {
        let block = doc.append_element(
            Some(inner_item),
            "div",
            Some(&format!("display:block;page:{name}")),
        );
        texts.push(doc.append_text(block, "X"));
    }
    let after = doc.append_element(Some(item), "div", Some("display:block;page:c"));
    texts.push(doc.append_text(after, "D"));
    doc.mark_in_document_flags();
    let computed = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 50.0;
    let slices = layout_pages(with_ahem(&mut doc), &computed, page).unwrap();
    let fragments = page_fragments_from_slices(&doc, &computed, page, &slices);
    let pages = texts
        .into_iter()
        .map(|id| {
            fragments
                .iter()
                .flat_map(|p| &p.items)
                .find(|item| item.node_id == NodeId::new(id as u64))
                .unwrap()
                .page_index
        })
        .collect::<Vec<_>>();
    assert_eq!(pages, [0, 1, 2, 2]);
    assert_eq!(
        slices
            .iter()
            .map(|page| page.page_name.as_deref())
            .collect::<Vec<_>>(),
        [Some("a"), Some("b"), Some("c")]
    );
}

#[test]
fn a_seen_anonymous_column_page_remains_distinct_from_a_named_page() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(
        Some(html),
        "body",
        Some("display:block;font:10px/10px Ahem"),
    );
    let flex = doc.append_element(
        Some(body),
        "div",
        Some("display:flex;flex-direction:column"),
    );
    let item = doc.append_element(Some(flex), "div", Some("display:block"));
    let texts = ["a", "auto", "b"].map(|name| {
        let block = doc.append_element(
            Some(item),
            "div",
            Some(&format!("display:block;page:{name}")),
        );
        doc.append_text(block, "X")
    });
    doc.mark_in_document_flags();
    let computed = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 50.0;
    let slices = layout_pages(with_ahem(&mut doc), &computed, page).unwrap();
    let fragments = page_fragments_from_slices(&doc, &computed, page, &slices);
    let pages = texts.map(|id| {
        fragments
            .iter()
            .flat_map(|p| &p.items)
            .find(|item| item.node_id == NodeId::new(id as u64))
            .unwrap()
            .page_index
    });
    assert_eq!(pages, [0, 1, 2]);
    assert_eq!(
        slices
            .iter()
            .map(|page| page.page_name.as_deref())
            .collect::<Vec<_>>(),
        [Some("a"), None, Some("b")]
    );
}

#[test]
fn a_non_text_column_item_uses_the_anonymous_page_before_a_named_descendant() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(
        Some(html),
        "body",
        Some("display:block;font:10px/10px Ahem"),
    );
    let flex = doc.append_element(
        Some(body),
        "div",
        Some("display:flex;flex-direction:column"),
    );
    let first = doc.append_element(
        Some(flex),
        "div",
        Some("display:block;height:10px;background:red"),
    );
    let item = doc.append_element(Some(flex), "div", Some("display:block"));
    let named = doc.append_element(Some(item), "div", Some("display:block;page:a"));
    let text = doc.append_text(named, "X");
    doc.mark_in_document_flags();
    let computed = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 50.0;
    let slices = layout_pages(with_ahem(&mut doc), &computed, page).unwrap();
    let fragments = page_fragments_from_slices(&doc, &computed, page, &slices);
    assert_eq!(
        slices
            .iter()
            .map(|p| p.page_name.as_deref())
            .collect::<Vec<_>>(),
        [None, Some("a")]
    );
    assert_eq!(
        [first, text].map(|id| fragments
            .iter()
            .flat_map(|p| &p.items)
            .find(|item| item.node_id == NodeId::new(id as u64))
            .unwrap()
            .page_index),
        [0, 1]
    );
}

#[test]
fn contents_wrapping_a_flex_item_preserves_its_page_name_suppression() {
    let run = |contents: bool| {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", Some("display:block"));
        let body = doc.append_element(
            Some(html),
            "body",
            Some("display:block;font:10px/10px Ahem"),
        );
        let before = doc.append_element(Some(body), "div", Some("display:block"));
        let a = doc.append_text(before, "A");
        let flex = doc.append_element(
            Some(body),
            "div",
            Some("display:flex;flex-direction:column"),
        );
        let parent = if contents {
            doc.append_element(Some(flex), "div", Some("display:contents"))
        } else {
            flex
        };
        let item = doc.append_element(Some(parent), "div", Some("display:block;page:a"));
        let b = doc.append_text(item, "B");
        let after = doc.append_element(Some(body), "div", Some("display:block"));
        let c = doc.append_text(after, "C");
        doc.mark_in_document_flags();
        let computed = cascade(&doc, &build_rule_tree(&doc)).unwrap();
        let mut page = PageBox::new();
        page.width = 100.0;
        page.height = 50.0;
        let slices = layout_pages(with_ahem(&mut doc), &computed, page).unwrap();
        let fragments = page_fragments_from_slices(&doc, &computed, page, &slices);
        (
            slices
                .iter()
                .map(|p| p.page_name.clone())
                .collect::<Vec<_>>(),
            [a, b, c].map(|id| {
                fragments
                    .iter()
                    .flat_map(|p| &p.items)
                    .find(|item| item.node_id == NodeId::new(id as u64))
                    .map(|item| (item.page_index, item.rect.y))
                    .unwrap()
            }),
        )
    };
    assert_eq!(run(true), run(false));
}

/// Chromium prints the line of a row flex container on the page a box
/// nested in one of its items names, and starts a new page after it.
#[test]
fn a_row_flex_takes_the_page_a_box_nested_in_its_item_names() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(
        Some(html),
        "body",
        Some("display:block;font:10px/10px Ahem"),
    );
    let flex = doc.append_element(Some(body), "div", Some("display:flex;flex-direction:row"));
    let item = doc.append_element(Some(flex), "div", Some("display:block"));
    let named = doc.append_element(Some(item), "div", Some("display:block;page:a"));
    let a = doc.append_text(named, "A");
    let after = doc.append_element(Some(body), "div", Some("display:block"));
    let b = doc.append_text(after, "B");
    doc.mark_in_document_flags();
    let computed = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 50.0;
    let slices = layout_pages(with_ahem(&mut doc), &computed, page).unwrap();
    let fragments = page_fragments_from_slices(&doc, &computed, page, &slices);
    assert_eq!(
        [a, b].map(|id| fragments
            .iter()
            .flat_map(|p| &p.items)
            .find(|item| item.node_id == NodeId::new(id as u64))
            .unwrap()
            .page_index),
        [0, 1]
    );
    assert_eq!(
        slices
            .iter()
            .map(|page| page.page_name.clone())
            .collect::<Vec<_>>(),
        [Some("a".to_owned()), None]
    );
}

#[test]
fn row_inline_flex_inside_grid_defers_nested_named_page_boundary() {
    let run = |display: &str| {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", Some("display:block"));
        let body = doc.append_element(
            Some(html),
            "body",
            Some("display:block;font:10px/10px Ahem"),
        );
        let grid = doc.append_element(
            Some(body),
            "div",
            Some("display:grid;grid-template-columns:100px"),
        );
        let flex = doc.append_element(
            Some(grid),
            "div",
            Some(&format!("{display};flex-direction:row")),
        );
        let item = doc.append_element(Some(flex), "div", Some("display:block"));
        let named = doc.append_element(Some(item), "div", Some("display:block;page:a"));
        let a = doc.append_text(named, "A");
        let after = doc.append_element(Some(body), "div", Some("display:block"));
        let b = doc.append_text(after, "B");
        doc.mark_in_document_flags();
        let computed = cascade(&doc, &build_rule_tree(&doc)).unwrap();
        let mut page = PageBox::new();
        page.width = 100.0;
        page.height = 50.0;
        let slices = layout_pages(with_ahem(&mut doc), &computed, page).unwrap();
        let fragments = page_fragments_from_slices(&doc, &computed, page, &slices);
        (
            slices
                .iter()
                .map(|page| page.page_name.clone())
                .collect::<Vec<_>>(),
            [a, b].map(|id| {
                fragments
                    .iter()
                    .flat_map(|page| &page.items)
                    .find(|item| item.node_id == NodeId::new(id as u64))
                    .map(|item| (item.page_index, item.rect.y))
                    .unwrap()
            }),
        )
    };

    assert_eq!(run("display:inline-flex"), run("display:flex"));
}

fn column_review_document() -> (Document, usize, usize) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(
        Some(html),
        "body",
        Some("display:block;font:10px/10px Ahem"),
    );
    let flex = doc.append_element(
        Some(body),
        "div",
        Some("display:flex;flex-direction:column"),
    );
    (doc, body, flex)
}

fn column_review_pages(mut doc: Document, ids: &[usize]) -> (Vec<Option<String>>, Vec<u32>) {
    doc.mark_in_document_flags();
    let computed = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 50.0;
    let slices = layout_pages(with_ahem(&mut doc), &computed, page).unwrap();
    let fragments = page_fragments_from_slices(&doc, &computed, page, &slices);
    let positions = ids
        .iter()
        .map(|&id| {
            fragments
                .iter()
                .flat_map(|p| &p.items)
                .find(|item| item.node_id == NodeId::new(id as u64))
                .unwrap()
                .page_index
        })
        .collect();
    (
        slices.iter().map(|p| p.page_name.clone()).collect(),
        positions,
    )
}

#[test]
fn column_reverse_contents_items_follow_visual_page_order() {
    for wrappers in [0, 1, 2] {
        let (mut doc, _, flex) = column_review_document();
        doc.set_element_inline_style(
            flex,
            Some("display:flex;flex-direction:column-reverse".into()),
        );
        let mut parent = flex;
        for _ in 0..wrappers {
            parent = doc.append_element(Some(parent), "div", Some("display:contents"));
        }
        let item = doc.append_element(Some(parent), "div", Some("display:block"));
        let a = doc.append_element(Some(item), "div", Some("display:block;page:a"));
        let a = doc.append_text(a, "A");
        let item = doc.append_element(Some(parent), "div", Some("display:block"));
        let b = doc.append_element(Some(item), "div", Some("display:block;page:b"));
        let b = doc.append_text(b, "B");
        assert_eq!(
            column_review_pages(doc, &[a, b]),
            (vec![Some("b".into()), Some("a".into())], vec![1, 0])
        );
    }
}

#[test]
fn trailing_column_item_under_contents_can_fragment_at_page_edge() {
    for wrappers in [0, 1, 2] {
        let (mut doc, _, flex) = column_review_document();
        doc.append_element(
            Some(flex),
            "div",
            Some("display:block;height:10px;flex-shrink:0"),
        );
        let mut parent = flex;
        for _ in 0..wrappers {
            parent = doc.append_element(Some(parent), "div", Some("display:contents"));
        }
        let last = doc.append_element(
            Some(parent),
            "div",
            Some("display:block;height:60px;flex-shrink:0"),
        );
        assert_eq!(
            column_review_pages(doc, &[last]),
            (vec![None, None], vec![0])
        );
    }
}

/// A row nested in a column flex container also takes the page its nested
/// named box names, as Chromium prints it.
#[test]
fn a_row_inside_a_column_takes_the_page_its_nested_named_box_names() {
    for nested_item in [true, false] {
        let (mut doc, body, column) = column_review_document();
        let parent = if nested_item {
            doc.append_element(Some(column), "div", Some("display:block"))
        } else {
            column
        };
        let row = doc.append_element(Some(parent), "div", Some("display:flex;flex-direction:row"));
        let item = doc.append_element(Some(row), "div", Some("display:block"));
        let named = doc.append_element(Some(item), "div", Some("display:block;page:a"));
        let a = doc.append_text(named, "A");
        let after = doc.append_element(Some(body), "div", Some("display:block"));
        let b = doc.append_text(after, "B");
        assert_eq!(
            column_review_pages(doc, &[a, b]),
            (vec![Some("a".into()), None], vec![0, 1]),
            "nested item: {nested_item}"
        );
    }
}

#[test]
fn a_nested_row_does_not_coalesce_a_real_preceding_column_item() {
    let (mut doc, body, column) = column_review_document();
    doc.append_element(
        Some(column),
        "div",
        Some("display:block;height:10px;flex-shrink:0"),
    );
    let item = doc.append_element(Some(column), "div", Some("display:block"));
    let row = doc.append_element(Some(item), "div", Some("display:flex;flex-direction:row"));
    let item = doc.append_element(Some(row), "div", Some("display:block"));
    let named = doc.append_element(Some(item), "div", Some("display:block;page:a"));
    let a = doc.append_text(named, "A");
    let after = doc.append_element(Some(body), "div", Some("display:block"));
    let b = doc.append_text(after, "B");
    assert_eq!(
        column_review_pages(doc, &[a, b]),
        (vec![None, Some("a".into()), None], vec![1, 2])
    );
}

#[test]
fn hidden_child_preserves_the_named_empty_run_boundary() {
    let (mut doc, _, flex) = column_review_document();
    let item = doc.append_element(Some(flex), "div", Some("display:block"));
    let first = doc.append_element(Some(item), "div", Some("display:block;page:a"));
    doc.append_element(Some(first), "div", Some("display:none;height:10px"));
    let next = doc.append_element(Some(item), "div", Some("display:block;page:b"));
    let text = doc.append_text(next, "X");
    assert_eq!(
        column_review_pages(doc, &[text]),
        (vec![Some("a".into()), Some("b".into())], vec![1])
    );
}

#[test]
fn inline_named_canvas_takes_the_page_of_its_container() {
    let (mut doc, body, flex) = column_review_document();
    doc.set_element_inline_style(flex, Some("display:none".into()));
    let before = doc.append_element(Some(body), "div", Some("display:block;height:10px"));
    let canvas = doc.append_element(
        Some(body),
        "canvas",
        Some("display:inline;page:a;width:10px;height:10px"),
    );
    // `page` does not apply to an inline-level box, so the canvas stays on
    // the anonymous page of the block before it.
    assert_eq!(
        column_review_pages(doc, &[before, canvas]),
        (vec![None], vec![0, 0])
    );
}

#[test]
fn empty_table_row_does_not_move_following_body_text() {
    let (mut doc, body, flex) = column_review_document();
    doc.set_element_inline_style(flex, Some("display:none".into()));
    let table = doc.append_element(Some(body), "div", Some("display:table;border-spacing:0"));
    doc.append_element(Some(table), "div", Some("display:table-row"));
    let after = doc.append_element(Some(body), "div", Some("display:block"));
    let text = doc.append_text(after, "X");
    assert_eq!(column_review_pages(doc, &[text]), (vec![None], vec![0]));
}

#[test]
fn column_review_contents_wrapper_does_not_count_as_a_preceding_item() {
    for wrappers in [0, 1, 2] {
        let (mut doc, _, flex) = column_review_document();
        let mut parent = flex;
        for _ in 0..wrappers {
            parent = doc.append_element(Some(parent), "div", Some("display:contents"));
        }
        let item = doc.append_element(Some(parent), "div", Some("display:block"));
        let named = doc.append_element(Some(item), "div", Some("display:block;page:a"));
        let text = doc.append_text(named, "X");
        assert_eq!(
            column_review_pages(doc, &[text]),
            (vec![Some("a".into())], vec![0])
        );
    }
}

#[test]
fn column_review_first_item_retains_leading_non_text_content() {
    let (mut doc, _, flex) = column_review_document();
    let item = doc.append_element(Some(flex), "div", Some("display:block"));
    let leading = doc.append_element(
        Some(item),
        "div",
        Some("display:block;height:10px;background:red"),
    );
    let named = doc.append_element(Some(item), "div", Some("display:block;page:a"));
    let text = doc.append_text(named, "X");
    assert_eq!(
        column_review_pages(doc, &[leading, text]),
        (vec![None, Some("a".into())], vec![0, 1])
    );
}

#[test]
fn column_review_explicit_outer_name_matches_the_active_physical_page() {
    let (mut doc, body, flex) = column_review_document();
    let item = doc.append_element(Some(flex), "div", Some("display:block"));
    let mut texts = Vec::new();
    for name in ["a", "c"] {
        let named = doc.append_element(
            Some(item),
            "div",
            Some(&format!("display:block;page:{name}")),
        );
        texts.push(doc.append_text(named, "X"));
    }
    let after = doc.append_element(Some(body), "div", Some("display:block;page:c"));
    texts.push(doc.append_text(after, "Z"));
    assert_eq!(
        column_review_pages(doc, &texts),
        (vec![Some("a".into()), Some("c".into())], vec![0, 1, 1])
    );
}

#[test]
fn column_review_empty_named_run_coalesces_inside_a_flex_item() {
    let (mut doc, _, flex) = column_review_document();
    let item = doc.append_element(Some(flex), "div", Some("display:block"));
    for name in ["a", "b", "c"] {
        doc.append_element(
            Some(item),
            "div",
            Some(&format!("display:block;page:{name}")),
        );
    }
    let named = doc.append_element(Some(item), "div", Some("display:block;page:c"));
    let text = doc.append_text(named, "X");
    assert_eq!(
        column_review_pages(doc, &[text]),
        (vec![Some("c".into())], vec![0])
    );
}

#[test]
fn column_review_non_rendered_children_do_not_open_an_anonymous_page() {
    for css in [
        "display:none;height:10px",
        "display:block;position:absolute;height:10px",
        "display:block;float:left;height:10px",
    ] {
        let (mut doc, _, flex) = column_review_document();
        let item = doc.append_element(Some(flex), "div", Some("display:block"));
        doc.append_element(Some(item), "div", Some(css));
        doc.append_comment(Some(item), "ignored");
        doc.append_text(item, " ");
        let named = doc.append_element(Some(item), "div", Some("display:block;page:a"));
        let text = doc.append_text(named, "X");
        assert_eq!(
            column_review_pages(doc, &[text]),
            (vec![Some("a".into())], vec![0])
        );
    }
}

#[test]
fn column_review_empty_children_do_not_hide_a_rendered_leading_box() {
    let (mut doc, _, flex) = column_review_document();
    let item = doc.append_element(Some(flex), "div", Some("display:block"));
    let leading = doc.append_element(
        Some(item),
        "div",
        Some("display:block;height:10px;background:red"),
    );
    doc.append_comment(Some(leading), "ignored");
    doc.append_text(leading, " ");
    doc.append_element(Some(leading), "div", Some("display:block"));
    let named = doc.append_element(Some(item), "div", Some("display:block;page:a"));
    let text = doc.append_text(named, "X");
    assert_eq!(
        column_review_pages(doc, &[leading, text]),
        (vec![None, Some("a".into())], vec![0, 1])
    );
}

#[test]
fn contents_items_use_global_order_for_named_page_traversal() {
    for separate_wrappers in [false, true] {
        for reverse in [false, true] {
            let (mut doc, _, flex) = column_review_document();
            if reverse {
                doc.set_element_inline_style(
                    flex,
                    Some("display:flex;flex-direction:column-reverse".into()),
                );
            }
            let wrapper = doc.append_element(Some(flex), "div", Some("display:contents"));
            let mut texts = Vec::new();
            for (name, order) in [("a", 2), ("b", 1)] {
                let parent = if separate_wrappers {
                    doc.append_element(Some(flex), "div", Some("display:contents"))
                } else {
                    wrapper
                };
                let item = doc.append_element(
                    Some(parent),
                    "div",
                    Some(&format!("display:block;order:{order}")),
                );
                let named = doc.append_element(
                    Some(item),
                    "div",
                    Some(&format!("display:block;page:{name}")),
                );
                texts.push(doc.append_text(named, "X"));
            }
            let expected = if reverse {
                (vec![Some("a".into()), Some("b".into())], vec![0, 1])
            } else {
                (vec![Some("b".into()), Some("a".into())], vec![1, 0])
            };
            assert_eq!(
                column_review_pages(doc, &texts),
                expected,
                "separate={separate_wrappers}/reverse={reverse}"
            );
        }
    }
}

#[test]
fn nested_row_out_of_flow_names_do_not_defer_normal_content() {
    for css in [
        "position:absolute",
        "position:fixed",
        "float:left",
        "float:left;visibility:hidden",
        "display:none",
    ] {
        let (mut doc, body, flex) = column_review_document();
        let item = doc.append_element(Some(flex), "div", Some("display:block"));
        let row = doc.append_element(Some(item), "div", Some("display:flex;flex-direction:row"));
        let inner = doc.append_element(Some(row), "div", Some("display:block"));
        doc.append_element(Some(inner), "div", Some(&format!("page:a;{css}")));
        let after = doc.append_element(Some(body), "div", Some("display:block"));
        let text = doc.append_text(after, "X");
        assert_eq!(
            column_review_pages(doc, &[text]),
            (vec![None], vec![0]),
            "{css}"
        );
    }
}

#[test]
fn effective_order_interleaves_items_from_separate_contents_wrappers() {
    let (mut doc, _, flex) = column_review_document();
    let outer = doc.append_element(Some(flex), "div", Some("display:contents"));
    let other = doc.append_element(Some(flex), "div", Some("display:contents"));
    let mut texts = Vec::new();
    for (name, order, parent) in [("a", 3, outer), ("b", 2, other), ("c", 1, outer)] {
        let item = doc.append_element(
            Some(parent),
            "div",
            Some(&format!("display:block;order:{order}")),
        );
        let named = doc.append_element(
            Some(item),
            "div",
            Some(&format!("display:block;page:{name}")),
        );
        texts.push(doc.append_text(named, "X"));
    }
    assert_eq!(
        column_review_pages(doc, &texts),
        (
            vec![Some("c".into()), Some("b".into()), Some("a".into())],
            vec![2, 1, 0]
        )
    );
}

#[test]
fn global_contents_order_preserves_stored_wrapper_source_offsets() {
    let (mut doc, _, flex) = column_review_document();
    let outer = doc.append_element(Some(flex), "div", Some("display:contents"));
    let inner = doc.append_element(Some(outer), "div", Some("display:contents"));
    let item = doc.append_element(Some(inner), "div", Some("display:block"));
    doc.nodes[outer].layout.location.y = 10.0;
    doc.nodes[inner].layout.location.y = 5.0;
    let offset = super::super::pagination_child_parent_y;
    assert_eq!(offset(&doc, flex, item, 100.0), 115.0);
    assert_eq!(offset(&doc, inner, item, 100.0), 100.0);
    assert_eq!(doc.nodes[outer].layout.location.y, 10.0);
    assert_eq!(doc.nodes[inner].layout.location.y, 5.0);
}

#[test]
fn anonymous_nested_column_content_establishes_enclosing_page_context() {
    let (mut doc, _, flex) = column_review_document();
    let item = doc.append_element(Some(flex), "div", Some("display:block"));
    let inner = doc.append_element(
        Some(item),
        "div",
        Some("display:flex;flex-direction:column"),
    );
    let anonymous = doc.append_element(Some(inner), "div", Some("display:block"));
    let before = doc.append_text(anonymous, "X");
    let named = doc.append_element(Some(item), "div", Some("display:block;page:a"));
    let after = doc.append_text(named, "X");
    assert_eq!(
        column_review_pages(doc, &[before, after]),
        (vec![None, Some("a".into())], vec![0, 1])
    );
}

#[test]
fn ignored_float_on_effective_column_flex_item_keeps_named_descendants() {
    for float in ["none", "left", "right", "inline-start", "inline-end"] {
        for wrappers in [0, 1, 2] {
            let (mut doc, _, flex) = column_review_document();
            let mut parent = flex;
            for _ in 0..wrappers {
                parent =
                    doc.append_element(Some(parent), "div", Some("display:contents;float:left"));
            }
            let item = doc.append_element(
                Some(parent),
                "div",
                Some(&format!("display:block;float:{float}")),
            );
            let mut texts = Vec::new();
            for name in ["a", "b"] {
                let named = doc.append_element(
                    Some(item),
                    "div",
                    Some(&format!("display:block;page:{name}")),
                );
                texts.push(doc.append_text(named, "X"));
            }
            assert_eq!(
                column_review_pages(doc, &texts),
                (vec![Some("a".into()), Some("b".into())], vec![0, 1]),
                "{float}/{wrappers}"
            );
        }
    }
}

#[test]
fn a_real_float_below_the_flex_item_does_not_establish_named_pages() {
    for float in ["left", "right"] {
        let (mut doc, _, flex) = column_review_document();
        let item = doc.append_element(Some(flex), "div", Some("display:block"));
        let floated = doc.append_element(
            Some(item),
            "div",
            Some(&format!("display:block;float:{float}")),
        );
        let mut texts = Vec::new();
        for name in ["a", "b"] {
            let named = doc.append_element(
                Some(floated),
                "div",
                Some(&format!("display:block;page:{name}")),
            );
            texts.push(doc.append_text(named, "X"));
        }
        // The change of page type between the two boxes in the float's flow
        // splits the float onto a second page, which keeps the type of the
        // flow around it (Chromium).
        assert_eq!(
            column_review_pages(doc, &texts),
            (vec![None, None], vec![0, 1]),
            "{float}"
        );
    }
}

#[test]
fn enclosing_anonymous_content_precedes_a_new_inner_named_context() {
    for outer_direction in ["column", "row"] {
        let (mut doc, _, flex) = column_review_document();
        let item = doc.append_element(Some(flex), "div", Some("display:block"));
        let before_box = doc.append_element(
            Some(item),
            "div",
            Some(&format!("display:flex;flex-direction:{outer_direction}")),
        );
        let before = doc.append_text(before_box, "X");
        let inner = doc.append_element(
            Some(item),
            "div",
            Some("display:flex;flex-direction:column"),
        );
        let inner_item = doc.append_element(Some(inner), "div", Some("display:block"));
        let named = doc.append_element(Some(inner_item), "div", Some("display:block;page:a"));
        let after = doc.append_text(named, "X");
        assert_eq!(
            column_review_pages(doc, &[before, after]),
            (vec![None, Some("a".into())], vec![0, 1]),
            "{outer_direction}"
        );
    }
}

#[test]
fn a_fresh_empty_page_can_take_the_first_inner_named_type() {
    for boundary in ["before", "after", "natural"] {
        let (mut doc, _, flex) = column_review_document();
        let item = doc.append_element(Some(flex), "div", Some("display:block"));
        let before_css = match boundary {
            "after" => "display:block;break-after:page",
            "natural" => "display:block;height:50px",
            _ => "display:block",
        };
        let before_box = doc.append_element(Some(item), "div", Some(before_css));
        let before = doc.append_text(before_box, "X");
        let empty_css = if boundary == "before" {
            "display:block;break-before:page"
        } else {
            "display:block"
        };
        let empty = doc.append_element(Some(item), "div", Some(empty_css));
        let inner = doc.append_element(
            Some(empty),
            "div",
            Some("display:flex;flex-direction:column"),
        );
        let inner_item = doc.append_element(Some(inner), "div", Some("display:block"));
        let named = doc.append_element(Some(inner_item), "div", Some("display:block;page:a"));
        let after = doc.append_text(named, "X");
        assert_eq!(
            column_review_pages(doc, &[before, after]),
            (vec![None, Some("a".into())], vec![0, 1]),
            "{boundary}"
        );
    }
}

#[test]
fn page_local_footnote_keeps_its_text_attached_inside_flex() {
    let (mut doc, _, flex) = column_review_document();
    doc.append_element(Some(flex), "div", Some("display:block;height:20px"));
    let note = doc.append_element(
        Some(flex),
        "aside",
        Some("display:block;float:footnote;height:10px;width:50px"),
    );
    let text = doc.append_text(note, "note");
    let following = doc.append_element(Some(flex), "div", Some("display:block;height:10px"));
    doc.mark_in_document_flags();
    let computed = cascade(&doc, &build_rule_tree(&doc)).unwrap();
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 50.0;
    let slices = layout_pages(with_ahem(&mut doc), &computed, page).unwrap();
    assert_eq!(slices.len(), 1);
    assert_eq!(doc.nodes[note].layout.location.y, 40.0);
    assert_eq!(doc.nodes[following].layout.location.y, 20.0);
    let fragments = page_fragments_from_slices(&doc, &computed, page, &slices);
    let rendered_text = fragments[0]
        .items
        .iter()
        .find(|fragment| fragment.node_id == NodeId::new(text as u64))
        .unwrap();
    assert_eq!(rendered_text.rect.y, 40.0);
}

/// `html > body > (spacer, [section >] root, after)`: a spacer, then an
/// Ahem paragraph ("aaaa bbbb cccc", width 40, line height 10) either
/// directly in the body (`section` is `None`) or in a section with that
/// style, then a 5px block.
fn paragraph_after_a_spacer(
    section: Option<&str>,
    spacer_height: f32,
    root_css: &str,
    page_height: f32,
) -> MovedParagraph {
    use crate::layout::test_support::ifc_ahem_fonts;
    let mut doc = crate::Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let spacer_css = format!("display:block;height:{spacer_height}px");
    doc.append_element(Some(body), "div", Some(spacer_css.as_str()));
    let parent = match section {
        Some(css) => {
            let css = format!("display:block;{css}");
            doc.append_element(Some(body), "section", Some(css.as_str()))
        }
        None => body,
    };
    let style = format!(
        "display:block;font-family:Ahem;font-size:10px;line-height:10px;width:40px;{root_css}"
    );
    let root = doc.append_element(Some(parent), "div", Some(style.as_str()));
    let text = doc.append_text(root, "aaaa bbbb cccc");
    let after = doc.append_element(Some(body), "div", Some("display:block;height:5px"));
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade");
    doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = page_height;
    let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
    assert!(doc.nodes[root].is_ifc_root());
    let (_, section_y, _, section_height) = absolute_rect(&doc, parent);
    MovedParagraph {
        pages: slices.len(),
        fragments: text_fragments(&doc, &cascade, page, &slices, text),
        section: (section_y, section_height),
        after_top: absolute_rect(&doc, after).1,
    }
}

/// What `paragraph_after_a_spacer` laid out.
struct MovedParagraph {
    pages: usize,
    /// The text's fragments.
    fragments: Vec<(u32, Option<PageFragmentLineRange>)>,
    /// The top and height of the section's border box.
    section: (f32, f32),
    /// The top of the block after the paragraph.
    after_top: f32,
}

/// The paragraph's three lines, all on page 1.
fn whole_on_page_1() -> Vec<(u32, Option<PageFragmentLineRange>)> {
    vec![(1, Some(PageFragmentLineRange::new(0, 3)))]
}

#[test]
fn a_nested_paragraph_that_cannot_hold_its_orphans_moves_to_the_next_page() {
    // Lines at 15, 25 and 35 on a 40px page: only two lines fit and three
    // are required before the break, so the whole paragraph starts page 1
    // (y 40), as it does when it is a direct child of the body.
    for section in [None, Some("")] {
        let laid_out = paragraph_after_a_spacer(section, 15.0, "orphans:3;widows:2", 40.0);
        assert_eq!(laid_out.pages, 2, "{section:?}");
        assert_eq!(laid_out.fragments, whole_on_page_1(), "{section:?}");
        assert_eq!(
            laid_out.after_top, 70.0,
            "{section:?}: the flow after follows"
        );
    }
}

#[test]
fn a_section_that_a_moved_paragraph_begins_moves_with_it() {
    // Nothing of the section precedes the paragraph, so the section starts
    // page 1 with it rather than leaving an empty start on page 0.
    let laid_out = paragraph_after_a_spacer(Some(""), 15.0, "orphans:3;widows:2", 40.0);
    assert_eq!(laid_out.section, (40.0, 30.0));
}

#[test]
fn a_padded_section_moves_with_its_moved_paragraph() {
    // The padding above the paragraph is no place to break at: the page
    // breaks before the section rather than between its padding and the
    // paragraph, so the section starts page 1 at 40 and the paragraph follows
    // its 2px of padding.
    let laid_out =
        paragraph_after_a_spacer(Some("padding-top:2px"), 15.0, "orphans:3;widows:2", 40.0);
    assert_eq!(laid_out.fragments, whole_on_page_1());
    assert_eq!(laid_out.section, (40.0, 32.0));
    assert_eq!(laid_out.after_top, 72.0);
}

#[test]
fn a_relatively_offset_section_moves_by_its_flow_position() {
    // The section's flow position moves to the page start at 40; its offset
    // still paints it 3px lower, and the flow after it is not overlapped.
    let laid_out = paragraph_after_a_spacer(
        Some("position:relative;top:3px"),
        15.0,
        "orphans:3;widows:2",
        40.0,
    );
    assert_eq!(laid_out.fragments, whole_on_page_1());
    assert_eq!(laid_out.section.0, 43.0);
    assert_eq!(laid_out.after_top, 70.0);
}

#[test]
fn a_raised_section_whose_flow_position_starts_the_page_stays() {
    // The section's flow position is the top of page 1 (y 40); its offset
    // paints it 5px higher, across the page edge. Moving its flow position
    // to that page start would not move it at all, so it stays.
    let laid_out = paragraph_after_a_spacer(
        Some("position:relative;top:-5px"),
        40.0,
        "orphans:3;widows:2",
        40.0,
    );
    assert_eq!(laid_out.section, (35.0, 30.0));
    assert_eq!(laid_out.after_top, 70.0);
}

#[test]
fn a_paragraph_in_a_display_contents_wrapper_moves() {
    let laid_out =
        paragraph_after_a_spacer(Some("display:contents"), 15.0, "orphans:3;widows:2", 40.0);
    assert_eq!(laid_out.fragments, whole_on_page_1());
    assert_eq!(laid_out.after_top, 70.0);
}

#[test]
fn a_fixed_height_section_moves_with_its_moved_paragraph() {
    // Nothing of the section precedes the paragraph, so the section starts
    // page 1 with it and keeps its height; the flow after it follows the
    // section, not the paragraph (Chromium: section at 40, block at 70).
    let laid_out = paragraph_after_a_spacer(Some("height:30px"), 15.0, "orphans:3;widows:2", 40.0);
    assert_eq!(laid_out.fragments, whole_on_page_1());
    assert_eq!(laid_out.section, (40.0, 30.0));
    assert_eq!(laid_out.after_top, 70.0);
}

#[test]
fn a_section_that_clips_at_a_set_height_moves_with_its_moved_paragraph() {
    // The clip hides nothing of the three lines, which move together for
    // their orphans; the section starts page 1 with them, as the one that
    // does not clip does (Chromium: the lines at 40, 50 and 60, the block
    // after the section at 70).
    let laid_out = paragraph_after_a_spacer(
        Some("height:30px;overflow:hidden"),
        15.0,
        "orphans:3;widows:2",
        40.0,
    );
    assert_eq!(laid_out.fragments, whole_on_page_1());
    assert_eq!(laid_out.section, (40.0, 30.0));
    assert_eq!(laid_out.after_top, 70.0);
}

#[test]
fn a_partly_or_fully_clipped_sixth_line_counts_toward_three_widows() {
    // Six 30px lines leave two on the second page before widow control.
    // Clipping the sixth line, or even the end of the fifth line,
    // leaves the same three lines after the break.
    for height in [177, 150, 138] {
        let per_page = lines_on_each_page_of_height(
            120.0,
            &format!("height:{height}px;overflow:hidden;orphans:1;widows:3"),
            6,
        );
        assert_eq!(per_page, [3, 3], "height {height}");
    }
}

#[test]
fn a_partly_clipped_last_line_can_take_a_widow_over_the_page_break() {
    // Only two of three 10px lines fit on the 40px page. At a 20px
    // offset the third line starts exactly at the break. At 15px the
    // break crosses that line. In either case, the clip extends onto
    // page two and the second line moves with the third.
    for top in [15.0, 20.0] {
        let laid_out = paragraph_after_a_spacer(
            Some("height:29px;overflow:hidden"),
            top,
            "orphans:1;widows:2",
            40.0,
        );
        assert_eq!(
            laid_out.fragments,
            [
                (0, Some(PageFragmentLineRange::new(0, 1))),
                (1, Some(PageFragmentLineRange::new(1, 3))),
            ],
            "spacer {top}"
        );
        assert_eq!(laid_out.section, (top, 29.0));
        assert_eq!(laid_out.after_top, top + 29.0);
    }
}

#[test]
fn a_second_break_beyond_the_clip_does_not_pull_widows_off_the_page() {
    // Four 30px lines fit after a 9px spacer. Moving line five down
    // 15px to page two leaves the ninth line crossing the next edge.
    // The ninth line stays in that fragment, where the clip hides
    // part or all of it. Its widows need no third page.
    for (height, overflow) in [(246, "hidden"), (264, "clip")] {
        let lines = lines_per_page_after_a_spacer(
            9.0,
            &format!("height:{height}px;overflow:{overflow};orphans:3;widows:3"),
            10,
            false,
            144.0,
        );
        assert_eq!(lines, [4, 5], "clip height {height}");
    }
}

#[test]
fn a_clip_ending_at_the_page_edge_leaves_the_visible_lines_in_place() {
    let laid_out = paragraph_after_a_spacer(
        Some("height:20px;overflow:hidden"),
        20.0,
        "orphans:1;widows:2",
        40.0,
    );
    assert_eq!(
        laid_out.fragments[0],
        (0, Some(PageFragmentLineRange::new(0, 2)))
    );
    assert_eq!(laid_out.section, (20.0, 20.0));
    assert_eq!(laid_out.after_top, 40.0);
}

#[test]
fn a_nested_paragraph_split_within_its_line_constraints_stays() {
    for section in [None, Some("")] {
        let laid_out = paragraph_after_a_spacer(section, 15.0, "orphans:1;widows:1", 40.0);
        assert_eq!(
            laid_out.fragments,
            [
                (0, Some(PageFragmentLineRange::new(0, 2))),
                (1, Some(PageFragmentLineRange::new(2, 3))),
            ],
            "{section:?}"
        );
    }
}

#[test]
fn a_fixed_height_paragraph_breaks_between_its_lines_as_a_direct_child_and_nested() {
    // The 30px paragraph at y 10 ends at 40 on a 35px page: its third line
    // crosses the page end and starts page 1, whether the paragraph is a
    // direct child of the body or nested in a section, as the same box is as
    // a flex item.
    for section in [None, Some("")] {
        let laid_out =
            paragraph_after_a_spacer(section, 10.0, "height:30px;orphans:1;widows:1", 35.0);
        assert_eq!(
            laid_out.fragments,
            vec![
                (0, Some(PageFragmentLineRange::new(0, 2))),
                (1, Some(PageFragmentLineRange::new(2, 3))),
            ],
            "{section:?}"
        );
    }
}

#[test]
fn a_nested_paragraph_moved_for_its_orphans_leaves_an_earlier_float_behind() {
    // `body > (spacer, section > (float, paragraph))`: the 5px float and the
    // paragraph beside it both start the section at y 15. The paragraph's
    // lines at 15, 25 and 35 on a 40px page leave too few orphans, so it moves
    // to page 1; the float, already placed on page 0, stays there.
    use crate::layout::test_support::ifc_ahem_fonts;
    let mut doc = crate::Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    doc.append_element(Some(body), "div", Some("display:block;height:15px"));
    let section = doc.append_element(Some(body), "section", Some("display:block"));
    let float = doc.append_element(
        Some(section),
        "div",
        Some("display:block;float:left;width:5px;height:5px"),
    );
    let root = doc.append_element(
        Some(section),
        "div",
        Some(
            "display:block;font-family:Ahem;font-size:10px;line-height:10px;width:50px;\
             orphans:3;widows:2",
        ),
    );
    let text = doc.append_text(root, "aaaa bbbb cccc");
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade");
    doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 40.0;
    let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
    assert_eq!(
        text_fragments(&doc, &cascade, page, &slices, text),
        whole_on_page_1()
    );
    assert_eq!(absolute_rect(&doc, float).1, 15.0);
}

#[test]
fn a_min_height_section_moves_with_its_moved_paragraph() {
    // The section starts page 1 with the paragraph and keeps its 100px, so
    // the block after it follows the section's end (Chromium: 40 + 100).
    let laid_out =
        paragraph_after_a_spacer(Some("min-height:100px"), 15.0, "orphans:3;widows:2", 40.0);
    assert_eq!(laid_out.fragments, whole_on_page_1());
    assert_eq!(laid_out.section, (40.0, 100.0));
    assert_eq!(laid_out.after_top, 140.0);
}

#[test]
fn a_nested_paragraph_does_not_move_a_section_whose_size_containment_ignores_its_content() {
    // A section whose `contain: size` sets its height keeps its place at y 15
    // and the block after it its place below the section: its content
    // overflows it and is not fragmented as flow.
    let laid_out = paragraph_after_a_spacer(Some("contain:size"), 15.0, "orphans:3;widows:2", 40.0);
    assert_eq!(laid_out.section, (15.0, 0.0));
    assert_eq!(laid_out.after_top, 15.0);
}

#[test]
fn a_zero_min_height_does_not_keep_a_nested_paragraph_from_moving() {
    // A `min-height: 0` reset on the section and the paragraph leaves both
    // heights to their content, so the widow move still applies.
    let laid_out = paragraph_after_a_spacer(
        Some("min-height:0"),
        15.0,
        "orphans:3;widows:2;min-height:0",
        40.0,
    );
    assert_eq!(laid_out.fragments, whole_on_page_1());
}

#[test]
fn a_paragraph_in_a_floated_section_is_moved_for_its_orphans() {
    // The lines inside a float break as they do in block flow: a paragraph
    // that cannot keep its orphans on the page moves to the next one whole,
    // as in Chromium.
    let laid_out = paragraph_after_a_spacer(
        Some("float:left;width:100px"),
        15.0,
        "orphans:3;widows:2",
        40.0,
    );
    assert_eq!(laid_out.fragments, whole_on_page_1());
}

#[test]
fn a_block_outside_the_laid_out_root_is_not_a_block_flow_paragraph() {
    let mut doc = crate::Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let aside = doc.append_element(Some(body), "aside", Some("display:block"));
    let paragraph = doc.append_element(Some(body), "p", Some("display:block"));
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    layout_pages(&mut doc, &cascade, page).expect("pages");
    let doc = super::paginating(&mut doc, &cascade);
    assert!(super::super::is_block_flow_paragraph(
        &doc, &cascade, paragraph, body
    ));
    // No ancestor of the paragraph is the aside, so it is not in that flow.
    assert!(!super::super::is_block_flow_paragraph(
        &doc, &cascade, paragraph, aside
    ));
}

#[test]
fn a_nested_paragraph_moved_for_its_orphans_takes_its_section_and_positioned_box_along() {
    // `body > (spacer, section[relative] > (paragraph, abs[top:0]))`: the
    // paragraph moves to page 1 for its orphans. The positioned box is not
    // in the flow, so the section moves with the paragraph that begins it,
    // and the box placed against the section's top goes with it (Chromium).
    use crate::layout::test_support::ifc_ahem_fonts;
    let mut doc = crate::Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    doc.append_element(Some(body), "div", Some("display:block;height:15px"));
    let section = doc.append_element(
        Some(body),
        "section",
        Some("display:block;position:relative"),
    );
    let root = doc.append_element(
        Some(section),
        "div",
        Some(
            "display:block;font-family:Ahem;font-size:10px;line-height:10px;width:40px;\
             orphans:3;widows:2",
        ),
    );
    let text = doc.append_text(root, "aaaa bbbb cccc");
    let positioned = doc.append_element(
        Some(section),
        "div",
        Some("display:block;position:absolute;top:0;width:5px;height:5px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade");
    doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 40.0;
    let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
    assert_eq!(
        text_fragments(&doc, &cascade, page, &slices, text),
        whole_on_page_1()
    );
    assert_eq!(absolute_rect(&doc, section).1, 40.0);
    assert_eq!(absolute_rect(&doc, positioned).1, 40.0);
}

/// Each text's fragments, as `text_fragments` reports them.
type RunFragments = Vec<Vec<(u32, Option<PageFragmentLineRange>)>>;

/// `html > body > (spacer, [section >] root, after)` as in
/// `paragraph_after_a_spacer`, with the root's content given as runs of
/// text, each either direct or wrapped in a span. Returns the page count and
/// each run's fragments.
fn inline_runs_after_a_spacer(
    section: Option<&str>,
    runs: &[(bool, &str)],
    root_css: &str,
) -> (usize, RunFragments) {
    use crate::layout::test_support::ifc_ahem_fonts;
    let mut doc = crate::Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    doc.append_element(Some(body), "div", Some("display:block;height:15px"));
    let parent = match section {
        Some(css) => {
            let css = format!("display:block;{css}");
            doc.append_element(Some(body), "section", Some(css.as_str()))
        }
        None => body,
    };
    let style = format!(
        "display:block;font-family:Ahem;font-size:10px;line-height:10px;width:40px;{root_css}"
    );
    let root = doc.append_element(Some(parent), "div", Some(style.as_str()));
    let texts: Vec<_> = runs
        .iter()
        .map(|&(wrapped, text)| {
            let holder = if wrapped {
                doc.append_element(Some(root), "span", Some("display:inline"))
            } else {
                root
            };
            doc.append_text(holder, text)
        })
        .collect();
    doc.append_element(Some(body), "div", Some("display:block;height:5px"));
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade");
    doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 40.0;
    let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
    assert!(doc.nodes[root].is_ifc_root());
    let fragments = texts
        .iter()
        .map(|&text| text_fragments(&doc, &cascade, page, &slices, text))
        .collect();
    (slices.len(), fragments)
}

#[test]
fn a_paragraph_wrapped_in_a_span_that_cannot_hold_its_orphans_moves() {
    // Lines at 15, 25 and 35 on a 40px page, as in the unwrapped case: the
    // span's text has no block of its own, so the paragraph root moves.
    for section in [None, Some("")] {
        let (pages, fragments) =
            inline_runs_after_a_spacer(section, &[(true, "aaaa bbbb cccc")], "orphans:3");
        assert_eq!(pages, 2, "{section:?}");
        assert_eq!(fragments, [whole_on_page_1()], "{section:?}");
    }
}

#[test]
fn an_orphan_owned_by_a_later_text_node_moves_the_paragraph() {
    // The first text owns the two lines that fit; the third orphan line
    // belongs to the span after it, and still counts against the paragraph.
    // Each text reports its own lines.
    for section in [None, Some("")] {
        let (_, fragments) = inline_runs_after_a_spacer(
            section,
            &[(false, "aaaa bbbb "), (true, "cccc")],
            "orphans:3",
        );
        assert_eq!(
            fragments,
            [
                vec![(1, Some(PageFragmentLineRange::new(0, 2)))],
                vec![(1, Some(PageFragmentLineRange::new(0, 1)))],
            ],
            "{section:?}"
        );
    }
}

#[test]
fn a_widow_owned_by_a_later_text_node_moves_the_break_up() {
    // The first text owns the two lines that fit; the widow belongs to the
    // span after it, and still counts against the paragraph, so the break
    // moves up one line and the first text splits across the pages.
    for section in [None, Some("")] {
        let (pages, fragments) = inline_runs_after_a_spacer(
            section,
            &[(false, "aaaa bbbb "), (true, "cccc")],
            "orphans:1;widows:2",
        );
        assert_eq!(pages, 2, "{section:?}");
        assert_eq!(
            fragments,
            [
                vec![
                    (0, Some(PageFragmentLineRange::new(0, 1))),
                    (1, Some(PageFragmentLineRange::new(1, 2))),
                ],
                vec![(1, Some(PageFragmentLineRange::new(0, 1)))],
            ],
            "{section:?}"
        );
    }
}

#[test]
fn a_paragraph_of_several_text_nodes_split_within_its_constraints_stays() {
    // Two lines fit before the break and one follows: with the defaults
    // relaxed to 1, the paragraph keeps its natural split.
    let (_, fragments) = inline_runs_after_a_spacer(
        Some(""),
        &[(false, "aaaa bbbb "), (true, "cccc")],
        "orphans:1;widows:1",
    );
    assert_eq!(fragments[0], [(0, Some(PageFragmentLineRange::new(0, 2)))]);
    assert_eq!(
        fragments[1].last(),
        Some(&(1, Some(PageFragmentLineRange::new(0, 1))))
    );
}

#[test]
fn a_nested_paragraph_breaks_between_earlier_lines_for_its_widows() {
    // Lines at 15, 25 and 35 on a 40px page: with `orphans: 1` the break
    // moves up a line, so "aaaa" stays and the last two lines start page 1.
    // The section grows to hold them and the flow after follows.
    let laid_out = paragraph_after_a_spacer(Some(""), 15.0, "orphans:1;widows:2", 40.0);
    assert_eq!(
        laid_out.fragments,
        [
            (0, Some(PageFragmentLineRange::new(0, 1))),
            (1, Some(PageFragmentLineRange::new(1, 3))),
        ]
    );
    assert_eq!(laid_out.section, (15.0, 45.0));
    assert_eq!(laid_out.after_top, 60.0);
}

/// `html > body > (spacer, flex)`: a 15px spacer, then a row flex container
/// whose first item is the Ahem paragraph ("aaaa bbbb cccc", width 40, line
/// height 10) and whose second item, 5px tall, sits beside it in a 50px
/// container (`wrap` off) or on the next flex line of a 40px one (`wrap` on). Returns the text's fragments and
/// the second item's top.
fn flex_item_paragraph_after_a_spacer(
    wrap: bool,
    root_css: &str,
    second_extra_css: &str,
    between: &str,
) -> (Vec<(u32, Option<PageFragmentLineRange>)>, f32) {
    use crate::layout::test_support::ifc_ahem_fonts;
    let mut doc = crate::Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    doc.append_element(Some(body), "div", Some("display:block;height:15px"));
    let flex_css = if wrap {
        "display:flex;flex-wrap:wrap;width:40px"
    } else {
        "display:flex;flex-wrap:nowrap;width:50px"
    };
    let flex = doc.append_element(Some(body), "div", Some(flex_css));
    let style = format!(
        "display:block;font-family:Ahem;font-size:10px;line-height:10px;width:{};{root_css}",
        if wrap { "100%" } else { "40px" }
    );
    let item = doc.append_element(Some(flex), "div", Some(style.as_str()));
    let text = doc.append_text(item, "aaaa bbbb cccc");
    if !between.is_empty() {
        doc.append_text(flex, between);
    }
    let second_css = format!(
        "display:block;height:5px;width:{};{second_extra_css}",
        if wrap { "100%" } else { "10px" }
    );
    let second = doc.append_element(Some(flex), "div", Some(second_css.as_str()));
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade");
    doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 40.0;
    let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
    assert!(doc.nodes[item].is_ifc_root());
    (
        text_fragments(&doc, &cascade, page, &slices, text),
        absolute_rect(&doc, second).1,
    )
}

#[test]
fn a_flex_item_alone_on_its_line_breaks_between_earlier_lines_for_its_widows() {
    // The item's last two lines start page 1; the next flex line follows.
    let (fragments, second_top) =
        flex_item_paragraph_after_a_spacer(true, "orphans:1;widows:2", "", "");
    assert_eq!(
        fragments,
        [
            (0, Some(PageFragmentLineRange::new(0, 1))),
            (1, Some(PageFragmentLineRange::new(1, 3))),
        ]
    );
    assert_eq!(second_top, 60.0);
}

#[test]
fn a_flex_item_beside_another_breaks_earlier_for_its_widows() {
    // The item's lines move for its widows as a block's do; the item beside
    // it keeps its place on the flex line, as in Chromium.
    let (fragments, second_top) =
        flex_item_paragraph_after_a_spacer(false, "orphans:1;widows:2", "", "");
    assert_eq!(
        fragments,
        [
            (0, Some(PageFragmentLineRange::new(0, 1))),
            (1, Some(PageFragmentLineRange::new(1, 3))),
        ]
    );
    assert_eq!(second_top, 15.0);
}

#[test]
fn widows_taller_than_the_next_page_give_up_lines_at_the_first_break() {
    use crate::layout::test_support::{ahem_paragraph, ifc_ahem_fonts};
    // `words` one-letter words in a 10px-wide paragraph of 10px lines on 40px
    // pages: the lines on each page.
    let lines_on_each_page = |css: &str, words: usize| {
        let text = (0..words)
            .map(|word| char::from(b'a' + word as u8).to_string())
            .collect::<Vec<_>>()
            .join(" ");
        let (mut doc, cascade, root) = ahem_paragraph(&text, &format!("width:10px;{css}"));
        doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
        let mut page = PageBox::new();
        page.width = 100.0;
        page.height = 40.0;
        let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
        let text = doc.nodes[root].children[0];
        text_fragments(&doc, &cascade, page, &slices, text)
            .iter()
            .filter_map(|(_, range)| range.map(|r| (r.end - r.start) as usize))
            .collect::<Vec<_>>()
    };
    // (block style, words, lines on each page). The counts are the lines
    // Chromium prints on each page of `page.pdf`, read with `pdftotext -bbox`.
    // Widows of more lines than a page holds still take lines from the first
    // break, as far as the orphans allow, though the lines then run past the
    // end of the page after it; the breaks after the first stay where they fall.
    let cases: &[(&str, usize, &[usize])] = &[
        ("orphans:1;widows:1", 8, &[4, 4]),
        ("orphans:1;widows:6", 8, &[2, 4, 2]),
        ("orphans:1;widows:6", 6, &[1, 4, 1]),
        ("orphans:1;widows:6", 12, &[4, 4, 4]),
        ("orphans:1;widows:5", 7, &[2, 4, 1]),
        ("orphans:1;widows:8", 10, &[2, 4, 4]),
        ("widows:6", 7, &[2, 4, 1]),
        ("widows:6", 9, &[3, 4, 2]),
    ];
    for (css, words, expected) in cases {
        assert_eq!(
            lines_on_each_page(css, *words),
            *expected,
            "{css} {words} words"
        );
    }
}

#[test]
fn an_absolutely_positioned_child_stays_when_a_flex_item_breaks_earlier() {
    use crate::layout::test_support::ifc_ahem_fonts;
    // As in `flex_item_paragraph_after_a_spacer`, with an absolutely
    // positioned child 35px down the container, below the item's old
    // bottom: it is on no flex line, so the moved lines do not move it.
    let mut doc = crate::Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    doc.append_element(Some(body), "div", Some("display:block;height:15px"));
    let flex = doc.append_element(
        Some(body),
        "div",
        Some("display:flex;flex-wrap:wrap;width:40px;position:relative"),
    );
    let item = doc.append_element(
        Some(flex),
        "div",
        Some(
            "display:block;font-family:Ahem;font-size:10px;line-height:10px;width:100%;orphans:1;widows:2",
        ),
    );
    let text = doc.append_text(item, "aaaa bbbb cccc");
    let positioned = doc.append_element(
        Some(flex),
        "div",
        Some("display:block;position:absolute;top:35px;height:5px;width:5px"),
    );
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade");
    doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 40.0;
    let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
    assert_eq!(
        text_fragments(&doc, &cascade, page, &slices, text),
        [
            (0, Some(PageFragmentLineRange::new(0, 1))),
            (1, Some(PageFragmentLineRange::new(1, 3))),
        ]
    );
    assert_eq!(doc.nodes[positioned].layout.location.y, 35.0);
}

#[test]
fn a_later_text_on_a_moved_line_follows_the_earlier_break() {
    // "aaaa " stays on page 0; the span's text starts on the moved second
    // line, so both its lines begin page 1.
    let (_, fragments) = inline_runs_after_a_spacer(
        Some(""),
        &[(false, "aaaa "), (true, "bbbb cccc")],
        "orphans:1;widows:2",
    );
    assert_eq!(
        fragments,
        [
            vec![(0, Some(PageFragmentLineRange::new(0, 1)))],
            vec![(1, Some(PageFragmentLineRange::new(0, 2)))],
        ]
    );
}

#[test]
fn a_flex_item_sharing_its_line_with_a_lower_item_breaks_earlier_for_its_widows() {
    // The item beside it sits below the paragraph's box through its margin,
    // but on the same flex line, so it is not moved as a later line.
    let (fragments, second_top) =
        flex_item_paragraph_after_a_spacer(false, "orphans:1;widows:2", "margin-top:40px", "");
    assert_eq!(
        fragments,
        [
            (0, Some(PageFragmentLineRange::new(0, 1))),
            (1, Some(PageFragmentLineRange::new(1, 3))),
        ]
    );
    assert_eq!(second_top, 55.0);
}

#[test]
fn a_flex_item_sharing_its_line_through_a_negative_margin_breaks_earlier_for_its_widows() {
    // The second item's outer width is zero, so it fits on the line the
    // item fills; its relative offset only draws it below the item.
    let (fragments, second_top) = flex_item_paragraph_after_a_spacer(
        true,
        "orphans:1;widows:2",
        "width:10px;margin-left:-10px;position:relative;top:40px",
        "",
    );
    assert_eq!(
        fragments,
        [
            (0, Some(PageFragmentLineRange::new(0, 1))),
            (1, Some(PageFragmentLineRange::new(1, 3))),
        ]
    );
    assert_eq!(second_top, 55.0);
}

#[test]
fn a_paragraph_with_a_definite_height_moves_a_line_down_inside_it_for_its_widows() {
    use crate::layout::test_support::ifc_ahem_fonts;
    // Three 10px lines in a 30px tall paragraph 15px down a 40px page would
    // leave one widow. The paragraph's height is its own, so its second line
    // moves to page 1 with the third and the box stays 30px tall; the block
    // after it follows the box.
    let mut doc = crate::Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    doc.append_element(Some(body), "div", Some("display:block;height:15px"));
    let paragraph = doc.append_element(
        Some(body),
        "p",
        Some(
            "display:block;font-family:Ahem;font-size:10px;line-height:10px;width:40px;\
             height:30px;orphans:1;widows:2",
        ),
    );
    let text = doc.append_text(paragraph, "aaaa bbbb cccc");
    let after = doc.append_element(Some(body), "div", Some("display:block;height:5px"));
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade");
    doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 40.0;
    let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
    assert_eq!(
        text_fragments(&doc, &cascade, page, &slices, text),
        [
            (0, Some(PageFragmentLineRange::new(0, 1))),
            (1, Some(PageFragmentLineRange::new(1, 3))),
        ]
    );
    assert_eq!(doc.nodes[paragraph].layout.size.height, 30.0);
    assert_eq!(absolute_rect(&doc, after).1, 45.0);
}

#[test]
fn white_space_between_flex_items_leaves_an_item_alone_on_its_line() {
    // Collapsed white space between items is on no flex line.
    let (fragments, second_top) =
        flex_item_paragraph_after_a_spacer(true, "orphans:1;widows:2", "", "\n  ");
    assert_eq!(
        fragments,
        [
            (0, Some(PageFragmentLineRange::new(0, 1))),
            (1, Some(PageFragmentLineRange::new(1, 3))),
        ]
    );
    assert_eq!(second_top, 60.0);
}

#[test]
fn a_blockified_inline_flex_item_alone_on_its_line_breaks_like_a_flex_one() {
    use crate::layout::test_support::ifc_ahem_fonts;
    // A grid root blockifies its `inline-flex` child into a flex container
    // (CSS Display 3 §2.7), so the paragraph alone on its flex line moves
    // its last two lines to page 1 as it does under `display: flex`. An
    // inline-level `inline-flex` box is monolithic and never gets here.
    let run = |display: &str| {
        let mut doc = crate::Document::new();
        let html = doc.append_element(
            Some(0),
            "html",
            Some("display:grid;grid-template-columns:40px;padding-top:15px"),
        );
        let flex = doc.append_element(
            Some(html),
            "body",
            Some(&format!("{display};flex-wrap:wrap;width:40px")),
        );
        let item = doc.append_element(
            Some(flex),
            "div",
            Some(
                "display:block;font-family:Ahem;font-size:10px;line-height:10px;width:100%;\
                 orphans:1;widows:2",
            ),
        );
        let text = doc.append_text(item, "aaaa bbbb cccc");
        let second = doc.append_element(
            Some(flex),
            "div",
            Some("display:block;height:5px;width:100%"),
        );
        doc.mark_in_document_flags();
        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).expect("cascade");
        doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
        let mut page = PageBox::new();
        page.width = 100.0;
        page.height = 40.0;
        let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
        (
            text_fragments(&doc, &cascade, page, &slices, text),
            absolute_rect(&doc, second).1,
        )
    };

    let flex = run("display:flex");
    assert_eq!(
        flex,
        (
            vec![
                (0, Some(PageFragmentLineRange::new(0, 1))),
                (1, Some(PageFragmentLineRange::new(1, 3))),
            ],
            60.0,
        )
    );
    assert_eq!(run("display:inline-flex"), flex);
}

#[test]
fn a_flex_item_beside_a_display_contents_child_breaks_earlier_for_its_widows() {
    // The items a `display: contents` child lifts onto the lines keep their
    // places beside the item while its lines move for its widows.
    let (fragments, _) =
        flex_item_paragraph_after_a_spacer(true, "orphans:1;widows:2", "display:contents", "");
    assert_eq!(
        fragments,
        [
            (0, Some(PageFragmentLineRange::new(0, 1))),
            (1, Some(PageFragmentLineRange::new(1, 3))),
        ]
    );
}

#[test]
fn a_paragraph_over_three_pages_keeps_its_widows_on_the_last_page() {
    use crate::layout::test_support::ifc_ahem_fonts;
    // Seven 10px lines from 15px down 40px pages break 2/4/1 naturally.
    // With `widows: 2` the last break moves up a line, so the last two lines,
    // which span both texts' runs, start page 2; the section grows to hold
    // them and the flow after follows.
    let mut doc = crate::Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    doc.append_element(Some(body), "div", Some("display:block;height:15px"));
    let section = doc.append_element(Some(body), "section", Some("display:block"));
    let root = doc.append_element(
        Some(section),
        "div",
        Some(
            "display:block;font-family:Ahem;font-size:10px;line-height:10px;width:40px;\
             orphans:1;widows:2",
        ),
    );
    let first = doc.append_text(root, "aaaa bbbb cccc dddd ");
    let span = doc.append_element(Some(root), "span", Some("display:inline"));
    let second = doc.append_text(span, "eeee ffff gggg");
    let after = doc.append_element(Some(body), "div", Some("display:block;height:5px"));
    doc.mark_in_document_flags();
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade");
    doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 40.0;
    let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
    assert_eq!(slices.len(), 3);
    assert_eq!(
        text_fragments(&doc, &cascade, page, &slices, first),
        [
            (0, Some(PageFragmentLineRange::new(0, 2))),
            (1, Some(PageFragmentLineRange::new(2, 4))),
        ]
    );
    assert_eq!(
        text_fragments(&doc, &cascade, page, &slices, second),
        [
            (1, Some(PageFragmentLineRange::new(0, 1))),
            (2, Some(PageFragmentLineRange::new(1, 3))),
        ]
    );
    let (_, section_y, _, section_height) = absolute_rect(&doc, section);
    assert_eq!((section_y, section_height), (15.0, 85.0));
    assert_eq!(absolute_rect(&doc, after).1, 100.0);
}

#[test]
fn the_last_break_stays_when_the_page_before_would_keep_too_few_orphans() {
    use crate::layout::test_support::{ahem_paragraph, ifc_ahem_fonts};
    // Nine 10px lines on 40px pages break 4/4/1. Moving a line from page 1
    // to page 2 leaves it three lines: enough for `orphans: 3`, too few for
    // `orphans: 4`.
    let fragments = |css: &str| {
        let (mut doc, cascade, root) =
            ahem_paragraph("a b c d e f g h i", &format!("width:10px;{css}"));
        doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
        let mut page = PageBox::new();
        page.width = 100.0;
        page.height = 40.0;
        let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
        let text = doc.nodes[root].children[0];
        text_fragments(&doc, &cascade, page, &slices, text)
    };
    assert_eq!(
        fragments("orphans:3;widows:2"),
        [
            (0, Some(PageFragmentLineRange::new(0, 4))),
            (1, Some(PageFragmentLineRange::new(4, 7))),
            (2, Some(PageFragmentLineRange::new(7, 9))),
        ]
    );
    assert_eq!(
        fragments("orphans:4;widows:2"),
        [
            (0, Some(PageFragmentLineRange::new(0, 4))),
            (1, Some(PageFragmentLineRange::new(4, 8))),
            (2, Some(PageFragmentLineRange::new(8, 9))),
        ]
    );
}

#[test]
fn the_last_break_keeps_its_widows_when_the_first_break_leaves_too_few_orphans() {
    use crate::layout::test_support::{ahem_paragraph, ifc_ahem_fonts};
    // Seven 10px lines from 15px down 40px pages break 2/4/1. The two lines
    // on page 0 are fewer than `orphans: 3`, which no break can mend there,
    // but the last break still moves up so page 2 keeps two lines.
    let (mut doc, cascade, root) = ahem_paragraph(
        "a b c d e f g",
        "width:10px;margin-top:15px;orphans:3;widows:2",
    );
    doc.set_font_collection_with_limits(ifc_ahem_fonts(), shodo::limits::Limits::default());
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 40.0;
    let slices = layout_pages(with_ahem(&mut doc), &cascade, page).expect("pages");
    let text = doc.nodes[root].children[0];
    assert_eq!(
        text_fragments(&doc, &cascade, page, &slices, text),
        [
            (0, Some(PageFragmentLineRange::new(0, 2))),
            (1, Some(PageFragmentLineRange::new(2, 5))),
            (2, Some(PageFragmentLineRange::new(5, 7))),
        ]
    );
}

#[test]
fn page_shells_sort_slices_and_assign_flow_ranges() {
    let (document, cascade) = super::hello_world_doc();
    let fallback_page = PageBox::A4;
    let mut last_page_box = PageBox::new();
    last_page_box.width = 200.0;
    last_page_box.height = 100.0;
    let last_geometry = PageFragmentPageGeometry::new(
        2,
        last_page_box,
        PageFragmentInsets::default(),
        PageFragmentInsets::default(),
        PageFragmentRect::new(10.0, 12.0, 180.0, 40.0),
        PageFragmentOrientation::Landscape,
    );
    let slices = [
        PageSlice {
            page_index: 2,
            content_origin_y: 120.0,
            page_name: Some("last".to_string()),
        },
        PageSlice {
            page_index: 1,
            content_origin_y: 70.0,
            page_name: Some("middle-later".to_string()),
        },
        PageSlice {
            page_index: 0,
            content_origin_y: 0.0,
            page_name: Some("first".to_string()),
        },
        PageSlice {
            page_index: 1,
            content_origin_y: 50.0,
            page_name: Some("middle-first".to_string()),
        },
    ];

    let (pages, _) = super::super::build_page_fragments(
        &document,
        &cascade,
        fallback_page,
        &slices,
        &[last_geometry],
    );

    assert_eq!(
        pages.iter().map(|page| page.page_index).collect::<Vec<_>>(),
        [0, 1, 1, 2]
    );
    assert_eq!(pages[0].page_name.as_deref(), Some("first"));
    assert_eq!(pages[1].page_name.as_deref(), Some("middle-first"));
    assert_eq!(pages[2].page_name.as_deref(), Some("middle-later"));
    assert_eq!(pages[3].page_name.as_deref(), Some("last"));
    assert_eq!(pages[0].page_box, fallback_page);
    assert_eq!(pages[1].page_box, fallback_page);
    assert_eq!(pages[2].page_box, fallback_page);
    assert_eq!(pages[3].page_box, last_page_box);
    assert_eq!(pages[0].flow_range, Some((0.0, 50.0)));
    assert_eq!(pages[1].flow_range, Some((50.0, 70.0)));
    assert_eq!(pages[2].flow_range, Some((70.0, 120.0)));
    assert_eq!(pages[3].flow_range, Some((120.0, 160.0)));
}

#[test]
fn page_shells_follow_the_vertical_root_flow_axis() {
    let mut document = Document::new();
    let html = document.append_element(
        Some(0),
        "html",
        Some("display:block;writing-mode:vertical-rl"),
    );
    document.append_element(Some(html), "body", Some("display:block;margin:0"));
    document.mark_in_document_flags();
    let cascade = cascade(&document, &build_rule_tree(&document)).expect("cascade");
    let page_box = PageBox::A4;
    layout_pages(&mut document, &cascade, page_box).expect("pagination");
    let (pages, _) = super::super::build_page_fragments(
        &document,
        &cascade,
        page_box,
        &[PageSlice {
            page_index: 0,
            content_origin_y: 0.0,
            page_name: None,
        }],
        &[],
    );

    assert!(matches!(
        pages[0].flow_axis,
        crate::page_projection::records::FlowAxis::X {
            right_to_left: true,
            width,
            page_width,
        } if width == page_width && page_width == pages[0].content_box.width
    ));
}

#[test]
fn page_shells_fall_back_for_a_non_finite_next_origin() {
    let (document, cascade) = super::hello_world_doc();
    let (pages, _) = super::super::build_page_fragments(
        &document,
        &cascade,
        PageBox::A4,
        &[
            PageSlice {
                page_index: 0,
                content_origin_y: 10.0,
                page_name: None,
            },
            PageSlice {
                page_index: 1,
                content_origin_y: f32::NAN,
                page_name: None,
            },
        ],
        &[],
    );

    assert_eq!(
        pages[0].flow_range,
        Some((10.0, 10.0 + pages[0].content_box.height))
    );
    assert_eq!(pages[1].flow_range, None);
}

#[test]
fn source_collection_keeps_text_roots_sorted_and_prepared() {
    let mut text = usize::MAX;
    let (mut document, cascade, root) = ahem_paragraph_with("width:80px", |doc, root| {
        text = doc.append_text(root, "hello");
    });
    layout_pages(with_ahem(&mut document), &cascade, PageBox::A4).expect("pagination");
    let body = find_body(&document).expect("body");
    let control = PageLayoutControl::default();
    let mut work = column_projection::ProjectionWork::new(
        &control,
        document.fragment_tree.work_limit(document.nodes.len()),
    );

    let sources =
        super::super::walk_sources(&document, &cascade, body, &mut work).expect("page sources");

    let source_ids: Vec<_> = sources.nodes.iter().map(|source| source.node_id).collect();
    assert!(source_ids.windows(2).all(|ids| ids[0] <= ids[1]));
    assert!(source_ids.contains(&NodeId::new(text as u64)));
    assert!(
        sources
            .text_roots
            .iter()
            .any(|text_root| text_root.node == root)
    );
    assert!(sources.paragraph_cache.contains_key(&root));
}
