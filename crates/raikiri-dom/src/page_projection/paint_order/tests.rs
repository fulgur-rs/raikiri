use super::*;
use crate::{PageSlice, layout_pages};
use raikiri_traits::PageBox;

/// A document whose parts fall on different pages of a 300 by 100 page:
/// a translucent block, a clipped block, a list, a table and a float.
fn spread_document() -> (Document, CascadeResult, Vec<PageSlice>) {
    let mut document = Document::new();
    let body = document.append_element(
        Some(0),
        "body",
        Some("display:block;margin:0;font:10px/10px Ahem"),
    );
    let block = |document: &mut Document, parent, style: &str| {
        document.append_element(Some(parent), "div", Some(style))
    };
    let translucent = block(&mut document, body, "display:block;opacity:.5");
    let text = block(&mut document, translucent, "display:block;width:10px");
    document.append_text(text, ["X"; 12].join(" "));
    let clipped = block(
        &mut document,
        body,
        "display:block;overflow:hidden;height:60px;background:blue",
    );
    let inner = block(&mut document, clipped, "display:block;width:10px");
    document.append_text(inner, ["X"; 8].join(" "));
    let list = document.append_element(Some(body), "ol", Some("display:block;margin:0"));
    for _ in 0..6 {
        let item =
            document.append_element(Some(list), "li", Some("display:list-item;margin-left:20px"));
        document.append_text(item, "X");
    }
    let table = block(&mut document, body, "display:table");
    for _ in 0..4 {
        let row = block(&mut document, table, "display:table-row");
        let cell = block(&mut document, row, "display:table-cell;background:green");
        document.append_text(cell, "X X");
    }
    let wrapper = block(&mut document, body, "display:block");
    let float = block(
        &mut document,
        wrapper,
        "float:left;width:20px;height:20px;background:red",
    );
    document.append_text(float, "X");
    document.append_text(wrapper, ["X"; 6].join(" "));
    document.mark_in_document_flags();
    let fonts = crate::build_wpt_font_collection(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/text-autospace"
    )))
    .unwrap();
    document.set_font_collection(fonts);
    let cascade =
        raikiri_style::cascade(&document, &raikiri_style::build_rule_tree(&document)).unwrap();
    let mut page_box = PageBox::new();
    page_box.width = 300.0;
    page_box.height = 100.0;
    let slices = layout_pages(&mut document, &cascade, page_box).unwrap();
    document
        .project_pages(&cascade, page_box, &slices, &[])
        .unwrap();
    (document, cascade, slices)
}

#[test]
fn skipping_subtrees_without_events_keeps_every_page_order() {
    let (document, cascade, slices) = spread_document();
    assert!(slices.len() >= 3, "{} pages", slices.len());
    let mut skipped = false;
    for slice in &slices {
        let page = slice.page_index;
        let runs = document.page_text_runs(&cascade, page);
        let mut lines = TextLines::default();
        for run in &runs {
            let paragraph = lines.paragraphs.entry(run.line.root).or_default();
            if !paragraph.contains(&run.line) {
                paragraph.push(run.line);
            }
        }
        for lines in [None, Some(&lines)] {
            let full = document.page_paint_order_impl(&cascade, page, lines, false);
            let pruned = document.page_paint_order_impl(&cascade, page, lines, true);
            assert_eq!(format!("{pruned:?}"), format!("{full:?}"), "page {page}");
        }
        let position = document
            .page_projection
            .pages
            .iter()
            .position(|fragment| fragment.page_index == page)
            .unwrap();
        let fragment = &document.page_projection.pages[position];
        let mut items = PageItems {
            by_node: HashMap::new(),
            content_box: fragment.content_box,
            overflow_clips: document.overflow_clips_on_page(fragment),
            generated_boxes: document.page_projection.generated_boxes.get(&page),
            inline_boxes: document.page_projection.inline_boxes.get(&page),
            generated_images: document.page_projection.generated_images.get(&page),
            cascade: &cascade,
            document: &document,
            page: fragment,

            source_lines: None,
            paragraph_presence: Default::default(),
            full_paragraph_listing: false,
            paragraph_listings: Default::default(),
            paragraph_nodes: Default::default(),
            paragraph_slots: Default::default(),
        };
        for item in &fragment.items {
            items
                .by_node
                .entry(item.node_id.0 as usize)
                .or_default()
                .push(item);
        }
        let entered = document
            .page_paint_nodes(&items, page, Some(&lines))
            .unwrap();
        skipped |= entered.len() < document.nodes.len();
    }
    assert!(skipped, "some page should leave a subtree out");
}

#[test]
fn an_opacity_group_off_the_page_is_still_listed() {
    let (document, cascade, slices) = spread_document();
    let last = slices.last().unwrap().page_index;
    let events = document.page_paint_order_impl(&cascade, last, None, true);
    // The translucent block is on the first page only, and its group is
    // listed empty on the last page as before.
    assert!(
        events
            .iter()
            .any(|event| matches!(event, PaintEvent::PushOpacity(_))),
        "{events:?}"
    );
}

#[test]
fn an_untraceable_event_source_walks_every_node() {
    let (mut document, cascade, _) = spread_document();
    document
        .page_projection
        .opacity_layers
        .push(usize::MAX >> 2);
    let fragment = &document.page_projection.pages[0];
    let items = PageItems {
        by_node: HashMap::new(),
        content_box: fragment.content_box,
        overflow_clips: BTreeMap::new(),
        generated_boxes: None,
        inline_boxes: None,
        generated_images: None,
        cascade: &cascade,
        document: &document,
        page: fragment,

        source_lines: None,
        paragraph_presence: Default::default(),
        full_paragraph_listing: false,
        paragraph_listings: Default::default(),
        paragraph_nodes: Default::default(),
        paragraph_slots: Default::default(),
    };
    assert!(document.page_paint_nodes(&items, 0, None).is_none());
}

/// A paragraph whose `::first-letter` takes the leading quote of each of
/// `spans` translucent spans, laid out and projected on one page.
fn first_letter_spans(spans: usize) -> (Document, raikiri_style::CascadeResult) {
    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", Some("display:block"));
    let style = document.append_element(Some(html), "style", Some("display:none"));
    document.append_text(style, "p::first-letter{opacity:.5}");
    let body = document.append_element(
        Some(html),
        "body",
        Some("display:block;margin:0;font:10px/10px Ahem"),
    );
    let paragraph = document.append_element(Some(body), "p", Some("display:block;margin:0"));
    for _ in 0..spans {
        let span = document.append_element(Some(paragraph), "span", Some("opacity:.5"));
        document.append_text(span, "\"");
    }
    document.append_text(paragraph, "X X");
    document.mark_in_document_flags();
    let fonts = crate::build_wpt_font_collection(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/text-autospace"
    )))
    .unwrap();
    document.set_font_collection(fonts);
    let cascade =
        raikiri_style::cascade(&document, &raikiri_style::build_rule_tree(&document)).unwrap();
    let mut page_box = PageBox::new();
    page_box.width = 300.0;
    page_box.height = 100.0;
    let slices = layout_pages(&mut document, &cascade, page_box).unwrap();
    document
        .project_pages(&cascade, page_box, &slices, &[])
        .unwrap();
    (document, cascade)
}

#[test]
fn run_groups_share_one_letter_table_per_paragraph() {
    let (document, cascade) = first_letter_spans(3);
    let runs = document.page_text_runs(&cascade, 0);
    assert!(runs.iter().any(|run| run.letter_box.is_some()), "{runs:?}");
    for run in &runs {
        document.text_run_opacity_group(&cascade, run);
    }
    let root = usize::try_from(runs[0].line.root.0).unwrap();
    let cache = document.page_projection.letter_groups.0.borrow();
    assert_eq!(cache.0, cascade.element_generation());
    assert_eq!(cache.1.len(), 1);
    let table = Arc::clone(&cache.1[&(root, false)]);
    drop(cache);
    assert!(Arc::ptr_eq(
        &table,
        &document.cached_letter_groups(&cascade, root)
    ));
    assert!(!table.approximated);
    assert!(document.paint_order_approximations(&cascade).is_empty());
}

#[test]
fn letter_groups_past_the_id_limit_stay_inside_one_parent_group() {
    let spans = crate::generated_content::MAX_LETTER_GROUPS + 1;
    let (document, cascade) = first_letter_spans(spans);
    let runs = document.page_text_runs(&cascade, 0);
    let root = usize::try_from(runs[0].line.root.0).unwrap();
    let table = document.letter_groups(&cascade, root);
    assert_eq!(table.fragments.len(), spans + 1);
    let mut parents = HashMap::new();
    for &(own, held) in table.fragments.values() {
        if let Some(own) = own {
            assert_eq!(table.around(own), held);
            assert_eq!(*parents.entry(own).or_insert(held), held);
        }
    }
    // The paragraph reports that the fragments past the limit composite
    // with an approximate opacity.
    assert!(table.approximated);
    assert_eq!(
        document.paint_order_approximations(&cascade),
        [(NodeId::new(root as u64), LETTER_GROUP_LIMIT)]
    );
    // The last span's quote and the paragraph's own letter come past the
    // limit, each with no group of its own inside its parent to share.
    assert_eq!(
        table
            .fragments
            .values()
            .filter(|(own, _)| own.is_none())
            .count(),
        2
    );
}

#[test]
fn letter_groups_up_to_the_id_limit_keep_their_own_opacity() {
    let limit = crate::generated_content::MAX_LETTER_GROUPS;
    // Each span's quote and the paragraph's own letter form one group each.
    for spans in [limit - 2, limit - 1] {
        let (document, cascade) = first_letter_spans(spans);
        let runs = document.page_text_runs(&cascade, 0);
        let root = usize::try_from(runs[0].line.root.0).unwrap();
        let table = document.letter_groups(&cascade, root);
        assert_eq!(table.fragments.len(), spans + 1);
        let mut seen = HashSet::new();
        for &(own, held) in table.fragments.values() {
            let own = own.expect("a group of its own");
            assert!(seen.insert(own), "group {own} opened twice");
            assert_eq!(table.opacity(own), Some(0.5));
            assert_eq!(table.around(own), held);
        }
        assert!(!table.approximated, "{spans} spans");
        assert!(document.paint_order_approximations(&cascade).is_empty());
    }
}

/// A document with nodes the paint walk passes over, a `head` and an element
/// with `display: none`, around the text it paints, laid out on one page.
/// Returns the document, its cascade and the painted text node.
fn document_with_hidden_nodes() -> (Document, CascadeResult, usize) {
    let mut document = Document::new();
    let element = |document: &mut Document, parent, tag, style| {
        document.append_element(Some(parent), tag, Some(style))
    };
    let html = element(&mut document, 0, "html", "display:block");
    let head = element(&mut document, html, "head", "display:none");
    let title = element(&mut document, head, "title", "display:none");
    document.append_text(title, "X");
    let body = element(
        &mut document,
        html,
        "body",
        "display:block;margin:0;font:10px/10px Ahem",
    );
    let hidden = element(&mut document, body, "div", "display:none");
    document.append_text(hidden, "X");
    let shown = element(&mut document, body, "div", "display:block");
    let text = document.append_text(shown, "X");
    document.mark_in_document_flags();
    let fonts = crate::build_wpt_font_collection(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/text-autospace"
    )))
    .unwrap();
    document.set_font_collection(fonts);
    let cascade =
        raikiri_style::cascade(&document, &raikiri_style::build_rule_tree(&document)).unwrap();
    let mut page_box = PageBox::new();
    page_box.width = 300.0;
    page_box.height = 100.0;
    let slices = layout_pages(&mut document, &cascade, page_box).unwrap();
    document
        .project_pages(&cascade, page_box, &slices, &[])
        .unwrap();
    (document, cascade, text)
}

#[test]
fn nodes_that_are_not_rendered_list_nothing_when_every_node_is_walked() {
    let (document, cascade, text) = document_with_hidden_nodes();
    let walked = document.page_paint_order_impl(&cascade, 0, None, false);
    let texts: Vec<NodeId> = walked
        .iter()
        .filter_map(|event| match event {
            PaintEvent::Text(fragment) => Some(fragment.node()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, [NodeId::new(text as u64)], "{walked:?}");
    let pruned = document.page_paint_order_impl(&cascade, 0, None, true);
    assert_eq!(format!("{pruned:?}"), format!("{walked:?}"));
}

mod paragraph_cache_tests;

#[test]
fn wide_sibling_lists_keep_deferred_boundaries_and_page_order() {
    use crate::layout::ifc::test_support::{ahem_fonts, sheet_fixture};
    let fixture = sheet_fixture("", "line-height:10px", |doc, root| {
        for i in 0..100 {
            let style = match i {
                23 => "display:flex",
                54 => "display:block;position:relative;z-index:1",
                _ => "display:block",
            };
            let child = doc.append_element(Some(root), "div", Some(style));
            doc.append_text(child, "X");
        }
    });
    let (mut doc, cascade, root) = (fixture.doc, fixture.cascade, fixture.root);
    doc.set_font_collection(ahem_fonts());
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let slices = layout_pages(&mut doc, &cascade, page).unwrap();
    assert!(slices.len() >= 10);
    doc.project_pages(&cascade, page, &slices, &[]).unwrap();
    for slice in slices.iter().rev() {
        let index = slice.page_index;
        let runs = doc.page_text_runs(&cascade, index);
        let mut lines = TextLines::default();
        for run in &runs {
            lines
                .paragraphs
                .entry(run.line.root)
                .or_default()
                .push(run.line);
        }
        for supplied in [None, Some(&lines)] {
            let full = doc.page_paint_order_impl(&cascade, index, supplied, false);
            let sparse = doc.page_paint_order_impl(&cascade, index, supplied, true);
            assert_eq!(format!("{sparse:?}"), format!("{full:?}"), "page {index}");
        }
    }
    let cache = doc.page_projection.child_orders.borrow();
    let order = &cache.parents[&root];
    let children = &doc.get_node(root).unwrap().children;
    assert_eq!(order.positions.len(), 98);
    assert_eq!(order.select(&HashSet::new()), [children[23], children[54]]);
    let entered = HashSet::from([children[80], children[23], children[3]]);
    assert_eq!(
        order.select(&entered),
        [children[3], children[80], children[23], children[54]]
    );
}

fn wide_document(children: usize, inline: bool) -> (Document, CascadeResult, Vec<PageSlice>) {
    let mut document = Document::new();
    let body = document.append_element(
        Some(0),
        "body",
        Some("display:block;margin:0;font:10px/10px Ahem"),
    );
    for index in 0..children {
        // The special blocks are all near the start, so that a longer
        // document adds only plain blocks.
        let style = match index {
            1 | 51 => "display:block;position:relative;z-index:1;height:10px",
            12 | 62 => "display:block;opacity:.5;height:10px",
            23 | 73 => "display:block;position:relative;top:2px;height:10px",
            34 | 84 => "float:left;width:10px;height:10px;background:red",
            45 | 95 => "display:flex;position:relative;z-index:-1;height:10px",
            2 => "position:absolute;top:0;z-index:2;width:10px;height:10px",
            60 => "display:block;position:relative;overflow:hidden;height:10px",
            97 => "position:absolute;top:0;z-index:1;width:10px;height:10px",
            _ => "display:block;height:10px;background:green",
        };
        let child = document.append_element(Some(body), "div", Some(style));
        document.append_text(child, "X");
        if index == 60 {
            let level = document.append_element(
                Some(child),
                "div",
                Some("display:block;position:relative;z-index:5;height:5px"),
            );
            document.append_text(level, "X");
        }
        if inline && index == 3 {
            let child = document.append_element(
                Some(body),
                "span",
                Some("display:inline-block;width:10px;height:10px"),
            );
            document.append_text(child, "X");
        }
    }
    let table = document.append_element(Some(body), "div", Some("display:table"));
    for _ in 0..40 {
        let row = document.append_element(Some(table), "div", Some("display:table-row"));
        let cell = document.append_element(Some(row), "div", Some("display:table-cell"));
        document.append_text(cell, "X");
    }
    document.mark_in_document_flags();
    let fonts = crate::build_wpt_font_collection(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/text-autospace"
    )))
    .unwrap();
    document.set_font_collection(fonts);
    let cascade =
        raikiri_style::cascade(&document, &raikiri_style::build_rule_tree(&document)).unwrap();
    let mut page_box = PageBox::new();
    page_box.width = 300.0;
    page_box.height = 100.0;
    let slices = layout_pages(&mut document, &cascade, page_box).unwrap();
    document
        .project_pages(&cascade, page_box, &slices, &[])
        .unwrap();
    (document, cascade, slices)
}

/// The walk of one page and the children it visited.
fn visited_on_page(
    document: &Document,
    cascade: &CascadeResult,
    page: u32,
    skip_empty: bool,
) -> (String, usize) {
    walk::VISITS.with(|visits| visits.set(0));
    let events = document.page_paint_order_impl(cascade, page, None, skip_empty);
    (
        format!("{events:?}"),
        walk::VISITS.with(|visits| visits.get()),
    )
}

#[test]
fn children_of_a_wide_box_are_visited_only_where_they_are_on_the_page() {
    for inline in [false, true] {
        let (document, cascade, slices) = wide_document(200, inline);
        assert!(slices.len() >= 20, "{} pages", slices.len());
        let mut most = 0;
        for slice in &slices {
            let page = slice.page_index;
            let (full, _) = visited_on_page(&document, &cascade, page, false);
            let (pruned, visits) = visited_on_page(&document, &cascade, page, true);
            assert_eq!(pruned, full, "page {page}, inline {inline}");
            most = most.max(visits);
        }
        // Ten blocks share a page; the walk also visits the few children
        // kept on every page and the boxes around the page's content. All
        // 200 blocks and 40 rows would be far more.
        assert!(most < 60, "{most} visits on one page, inline {inline}");
    }
}

#[test]
fn a_page_visits_as_many_children_in_a_long_document_as_in_a_short_one() {
    for inline in [false, true] {
        let visits = |children| {
            let (document, cascade, _) = wide_document(children, inline);
            visited_on_page(&document, &cascade, 1, true).1
        };
        let (short, long) = (visits(100), visits(1000));
        // Both documents have the same blocks kept on every page; the walk of
        // a page does not visit the other blocks of a longer document.
        assert!(
            long <= short + 2,
            "{short} visits in the short document, {long} in the long one, inline {inline}"
        );
    }
}
