//! `raikiri_html::Page::paint_order` against the order this painter walks
//! the body in.
//!
//! Each fixture is laid out once through `raikiri_html::layout`; for every
//! page the body walk is traced with `trace_paint_order` and both sequences
//! are reduced to a common shape before they are compared.

use raikiri_dom::Document;
use raikiri_html::{
    ClipKind, DocumentLayout, FontCollectionBuilder, FragmentKind, LayoutConfig, LayoutOptions,
    LayoutStatus, NodeKind, Page, PageDefaults, PaintEvent, RenderFonts, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_paint::{PaintTraceEvent, trace_paint_order};

const AHEM: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../raikiri-dom/tests/data/text-autospace/Ahem.ttf"
));

const TOLERANCE: f64 = 1e-3;

fn fonts() -> RenderFonts {
    FontCollectionBuilder::new()
        .font_bytes("Ahem", AHEM.to_vec())
        .build()
        .expect("fonts")
}

/// A small page so a few paragraphs overflow onto later pages.
const PAGE: &str = "@page { size: 300px 200px; margin: 20px }";

fn lay_out(body: &str, css: &str) -> DocumentLayout {
    let html = format!(
        "<!doctype html><html><head><style>{PAGE} \
         body {{ font: 10px/10px Ahem }} {css}</style></head><body>{body}</body></html>"
    );
    let resources = RenderResources::new().fonts(fonts());
    let doc = parse_html_with_resources(html.as_bytes(), &resources).expect("parse");
    let status = layout(
        &doc,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().resources(&resources),
    )
    .expect("layout");
    let LayoutStatus::Completed(result) = status else {
        panic!("expected a complete layout");
    };
    result
}

/// The common shape both sequences are reduced to. Clips and opacity groups
/// carry no node: the public events do not name the element they belong to.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    PushClip,
    PopClip,
    PushOpacity,
    PopOpacity,
    Box(usize),
    Replaced(usize),
    Text(usize),
}

fn trace(page: &Page<'_>) -> Vec<PaintTraceEvent> {
    let (document, cascade, page_box, origin) = page.paint_inputs();
    trace_paint_order(document, cascade, page_box, origin, Some(page.name())).expect("trace")
}

/// The walker's steps, normalized without column clips and their closing
/// pops so this trace compares the remaining paint traversal.
///
/// An overflow clip that lies wholly outside the page hides everything
/// inside it, so such a clip and the steps it encloses are left out: the
/// walker still visits that subtree, but draws nothing of it on the page.
fn walker_steps(page: &Page<'_>) -> Vec<Step> {
    let page_box = page.geometry().page_box;
    let (page_w, page_h) = (f64::from(page_box.width), f64::from(page_box.height));
    let off_page =
        |[x0, y0, x1, y1]: [f64; 4]| x1 <= 0.0 || y1 <= 0.0 || x0 >= page_w || y0 >= page_h;
    let mut steps = Vec::new();
    // Each open clip: whether it is a column clip.
    let mut clips: Vec<bool> = Vec::new();
    // How many of the open clips lie wholly outside the page.
    let mut hidden = 0usize;
    // The depth of `clips` at which each off-page clip was opened.
    let mut hidden_at: Vec<usize> = Vec::new();
    for event in trace(page) {
        match event {
            PaintTraceEvent::PushOverflowClip(_, rect) => {
                clips.push(false);
                if off_page(rect) {
                    hidden += 1;
                    hidden_at.push(clips.len());
                } else if hidden == 0 {
                    steps.push(Step::PushClip);
                }
            }
            PaintTraceEvent::PushFragmentainerClip(_) => clips.push(true),
            PaintTraceEvent::PopClip => {
                if hidden_at.last() == Some(&clips.len()) {
                    hidden_at.pop();
                    hidden -= 1;
                    clips.pop();
                    continue;
                }
                if !clips.pop().expect("a clip to close") && hidden == 0 {
                    steps.push(Step::PopClip);
                }
            }
            _ if hidden > 0 => {}
            PaintTraceEvent::PushOpacity(..) => steps.push(Step::PushOpacity),
            PaintTraceEvent::PopOpacity => steps.push(Step::PopOpacity),
            PaintTraceEvent::Box(node) => steps.push(Step::Box(node)),
            PaintTraceEvent::Replaced(node) => steps.push(Step::Replaced(node)),
            PaintTraceEvent::Text(node) => steps.push(Step::Text(node)),
        }
    }
    steps
}

/// The paragraph a text node's lines belong to: the node itself when it is
/// a paragraph root, else its nearest paragraph root ancestor.
fn paragraph_root(document: &Document, node: usize) -> usize {
    document
        .inclusive_ancestors(node)
        .find(|&id| document.get_node(id).is_some_and(|n| n.is_ifc_root()))
        .unwrap_or(node)
}

fn node_index(id: raikiri_html::NodeId) -> usize {
    usize::try_from(id.0).expect("node id")
}

/// The public list's steps. Inline element boxes are dropped (the walker
/// draws them with the lines and does not record them), and the text of one
/// paragraph is one step, as the walker draws a paragraph's lines at once.
/// Per-cell table background clips wrap repeated decoration events in the
/// public API; the native trace records one box event for the same table part.
fn api_steps(page: &Page<'_>) -> Vec<Step> {
    let (document, _, _, _) = page.paint_inputs();
    let mut steps = Vec::new();
    let mut table_background_clip = false;
    let mut table_background_nodes = std::collections::HashSet::new();
    for event in page.paint_order() {
        let step = match event {
            PaintEvent::PushClip(_, ClipKind::Fragmentainer) => {
                panic!("column clips are not listed yet")
            }
            PaintEvent::PushClip(_, ClipKind::TableCell) => {
                table_background_clip = true;
                continue;
            }
            PaintEvent::PopClip if table_background_clip => {
                table_background_clip = false;
                continue;
            }
            PaintEvent::PushClip(..) => Step::PushClip,
            PaintEvent::PopClip => Step::PopClip,
            PaintEvent::PushOpacity(_) => Step::PushOpacity,
            PaintEvent::PopOpacity => Step::PopOpacity,
            // The walker records no step for a transform.
            PaintEvent::PushTransform(_) | PaintEvent::PopTransform => continue,
            // The walker draws a table part's outer shadows with its box.
            PaintEvent::OuterBoxShadow(_) => continue,
            PaintEvent::Box(fragment) => {
                let node = node_index(fragment.node());
                if table_background_clip && !table_background_nodes.insert(node) {
                    continue;
                }
                if document
                    .get_node(node)
                    .is_some_and(|n| n.kind() == NodeKind::Element && n.in_ifc_subtree())
                {
                    continue;
                }
                Step::Box(node)
            }
            PaintEvent::Replaced(fragment) => Step::Replaced(node_index(fragment.node())),
            PaintEvent::Text(fragment) => {
                Step::Text(paragraph_root(document, node_index(fragment.node())))
            }
            // The walker draws the box of an inline `::before` or `::after`
            // with its paragraph's lines.
            PaintEvent::GeneratedBox(fragment) => {
                Step::Text(paragraph_root(document, node_index(fragment.line.root)))
            }
            _ => panic!("unexpected event {event:?}"),
        };
        if matches!(step, Step::Text(_)) && steps.last() == Some(&step) {
            continue;
        }
        steps.push(step);
    }
    steps
}

/// Names the node of each step so a failure message is readable.
fn describe(page: &Page<'_>, steps: &[Step]) -> String {
    let (document, _, _, _) = page.paint_inputs();
    let name = |node: usize| {
        document.get_node(node).map_or_else(
            || "?".to_owned(),
            |n| match (n.tag_name(), n.attribute("id")) {
                (Some(tag), Some(id)) => format!("<{tag} id={id}>"),
                (Some(tag), None) => format!("<{tag}>"),
                _ => format!("{:?}", n.kind()),
            },
        )
    };
    steps
        .iter()
        .map(|step| match *step {
            Step::Box(n) => format!("  Box({n}) {}", name(n)),
            Step::Replaced(n) => format!("  Replaced({n}) {}", name(n)),
            Step::Text(n) => format!("  Text({n}) {}", name(n)),
            other => format!("  {other:?}"),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The node of the element with `id`.
fn by_id(result: &DocumentLayout, id: &str) -> usize {
    let page = result.pages().next().expect("a page");
    let (document, _, _, _) = page.paint_inputs();
    (0..document.node_count())
        .find(|&node| {
            document
                .get_node(node)
                .is_some_and(|n| n.attribute("id") == Some(id))
        })
        .unwrap_or_else(|| panic!("no element with id {id}"))
}

/// The `<body>` element's node.
fn body_node(page: &Page<'_>) -> usize {
    let (document, _, _, _) = page.paint_inputs();
    (0..document.node_count())
        .find(|&node| {
            document
                .get_node(node)
                .is_some_and(|n| n.tag_name() == Some("body"))
        })
        .expect("a body element")
}

/// Omit root and body recording steps when their used boxes miss the page.
/// The walker records them on every page; the API lists only real fragments.
fn walker_steps_on_body_pages(page: &Page<'_>) -> Vec<Step> {
    let root = page.paint_inputs().0.document_element_index();
    let body = body_node(page);
    let on_page: std::collections::HashSet<_> = page
        .fragments()
        .filter(|fragment| fragment.kind() == FragmentKind::Box)
        .map(|fragment| node_index(fragment.node()))
        .collect();
    walker_steps(page).into_iter().filter(|step| {
        !matches!(step, Step::Box(id) if (Some(*id) == root || *id == body) && !on_page.contains(id))
    }).collect()
}

/// Compares both sequences on every page and returns the layout so a
/// fixture can assert its own premises (how many pages, which page names).
fn assert_same_order(body: &str, css: &str) -> DocumentLayout {
    let result = lay_out(body, css);
    assert!(result.page_count() > 0, "no pages for {body}");
    let mut paints_a_box = false;
    for page in result.pages() {
        let api = api_steps(&page);
        let walker = walker_steps_on_body_pages(&page);
        paints_a_box |= walker.iter().any(|step| matches!(step, Step::Box(_)));
        assert!(
            walker == api,
            "page {} of {body}\nwalker:\n{}\npaint_order:\n{}",
            page.index(),
            describe(&page, &walker),
            describe(&page, &api),
        );
    }
    assert!(paints_a_box, "{body} paints no box");
    result
}

/// Asserts that a fixture meant to span pages does.
fn assert_multi_page(result: &DocumentLayout) {
    assert!(
        result.page_count() > 1,
        "expected several pages, got {}",
        result.page_count()
    );
}

#[test]
fn repeated_table_headers_keep_native_and_public_subtree_order() {
    let rows = "<tr><td>X</td></tr>".repeat(9);
    for header in ["H", "<span style='overflow:hidden;display:block'>H</span>"] {
        let result = assert_same_order(
            &format!(
                "<table style='opacity:0.5'><thead style='background:red'><tr><th>{header}</th></tr></thead><tbody style='background:blue'>{rows}</tbody></table>"
            ),
            "@page{size:100px 100px;margin:0}body{margin:0}table{border-spacing:0}td,th{padding:0;width:20px;vertical-align:top}th{height:10px;font-weight:400}td{height:20px}",
        );
        assert_eq!(result.page_count(), 3);
    }
}

/// A row group's per-cell background clips cover only the cells in the
/// group's slice on the page, and a group with nothing to paint has none.
#[test]
fn table_part_cell_clips_stay_on_their_page() {
    let rows = "<tr><td>X</td></tr>".repeat(9);
    let css = "@page{size:100px 100px;margin:0}body{margin:0}table{border-spacing:2px}td{padding:0;width:20px;height:18px}";
    let clips = |page: &Page<'_>| {
        page.paint_order()
            .into_iter()
            .filter(|event| matches!(event, PaintEvent::PushClip(_, ClipKind::TableCell)))
            .count()
    };
    let result = assert_same_order(
        &format!("<table><tbody style='background:blue'>{rows}</tbody></table>"),
        css,
    );
    assert!(result.page_count() > 1);
    let per_page: Vec<usize> = result.pages().map(|page| clips(&page)).collect();
    // Five rows fit on a page; a row cut by the page edge counts on both.
    assert!(per_page.iter().all(|&count| count <= 6), "{per_page:?}");
    assert!(per_page.iter().sum::<usize>() >= 9, "{per_page:?}");
    let plain = assert_same_order(&format!("<table><tbody>{rows}</tbody></table>"), css);
    assert!(plain.pages().all(|page| clips(&page) == 0));
}

/// The outer shadows of a separated-borders row or row group are listed
/// once, outside the per-cell clips of its background, which would clip
/// them away. The collapsing model ignores them (CSS Backgrounds 3 §7.1).
#[test]
fn separated_table_part_shadows_precede_the_cell_clips() {
    let css = "@page{size:100px 100px;margin:0}body{margin:0}table{border-spacing:2px}td{padding:0;width:20px;height:18px}";
    let shadows = |result: &DocumentLayout| {
        let page = result.page(0).unwrap();
        let events = page.paint_order();
        let first_clip = events
            .iter()
            .position(|event| matches!(event, PaintEvent::PushClip(_, ClipKind::TableCell)));
        let shadows: Vec<_> = events
            .iter()
            .enumerate()
            .filter_map(|(index, event)| match event {
                PaintEvent::OuterBoxShadow(fragment) => Some((index, fragment.node())),
                _ => None,
            })
            .collect();
        if let (Some(&(index, _)), Some(clip)) = (shadows.first(), first_clip) {
            assert!(index < clip, "the shadow precedes the cell clips");
        }
        shadows.len()
    };
    let body = "<table><tr style='box-shadow:4px 4px red;background:blue'><td>X</td><td>Y</td></tr>\
                <tbody style='box-shadow:inset 0 0 0 2px red'><tr><td>Z</td></tr></tbody></table>";
    let separate = assert_same_order(body, css);
    assert_eq!(shadows(&separate), 1);
    let collapse = assert_same_order(body, &format!("{css}table{{border-collapse:collapse}}"));
    assert_eq!(shadows(&collapse), 0);
}

/// Root and body boxes reach every page their paragraphs go on to.
#[test]
fn body_box_on_every_page() {
    let paragraphs: String = (0..20).map(|i| format!("<p>paragraph {i}</p>")).collect();
    let result = lay_out(
        &paragraphs,
        "body { border: 3px solid black; background: #eee }",
    );
    assert_eq!(result.page_count(), 3);
    for page in result.pages() {
        let body = body_node(&page);
        let root = page
            .paint_inputs()
            .0
            .document_element_index()
            .expect("document element");
        let walker = walker_steps(&page);
        let api = api_steps(&page);
        assert_eq!(
            walker.get(..2),
            Some([Step::Box(root), Step::Box(body)].as_slice()),
            "page {}",
            page.index()
        );
        assert_eq!(walker, api, "page {}", page.index());
    }
}

#[test]
fn paragraphs_over_several_pages() {
    let body: String = (0..30).map(|i| format!("<p>paragraph {i}</p>")).collect();
    let result = assert_same_order(&body, "");
    assert_multi_page(&result);
}

#[test]
fn absolute_after_a_paragraph() {
    assert_same_order(
        "<div style=\"position: relative\"><p>some text that wraps over a line or two</p>\
         <div style=\"position: absolute; top: 0; left: 0; width: 50px; height: 20px; \
         background: red\">abs</div></div>",
        "",
    );
}

#[test]
fn z_index_siblings() {
    assert_same_order(
        "<div style=\"position: relative\">\
         <div style=\"position: relative; z-index: 2; background: red\">two</div>\
         <div style=\"position: relative; z-index: -1; background: blue\">minus</div>\
         <div style=\"position: relative; background: green\">auto</div>\
         <div style=\"background: gray\">flow</div>\
         <div style=\"position: relative; z-index: 0; background: teal\">zero</div>\
         </div>",
        "",
    );
}

#[test]
fn flex_order_and_z_index() {
    assert_same_order(
        "<div style=\"display: flex\">\
         <div style=\"order: 2; background: red\">a</div>\
         <div style=\"order: -1; background: blue\">b</div>\
         <div style=\"position: relative; z-index: 1; order: -2; background: green\">c</div>\
         <div style=\"background: gray\">d</div>\
         </div>",
        "",
    );
}

/// A flex or grid item with an integer `z-index` forms a stacking context
/// even when it is not positioned (CSS Flexbox 1 §4.3, CSS Grid 1 §9.5), so it
/// paints by stack level among the positioned boxes of the enclosing stacking
/// context, not at its place in the flow.
#[test]
fn z_indexed_flex_and_grid_items_interleave_with_positioned_boxes_by_stack_level() {
    for container in ["display: flex", "display: grid"] {
        let result = same_order(&format!(
            "<div id=low style=\"position: relative; z-index: 0; height: 5px; background: pink\"></div>\
             <div style=\"{container}\"><div id=item style=\"z-index: 1; height: 5px; background: hotpink\"></div></div>\
             <div id=high style=\"position: relative; z-index: 2; height: 5px; background: gold\"></div>"
        ));
        let [low, item, high] = ["low", "item", "high"].map(|id| by_id(&result, id));
        assert!(
            step_at(&result, Step::Box(low)) < step_at(&result, Step::Box(item)),
            "{container}"
        );
        assert!(
            step_at(&result, Step::Box(item)) < step_at(&result, Step::Box(high)),
            "{container}"
        );
    }
}

/// Items of one container with the same `z-index` keep the order the
/// container's `order` gives them.
#[test]
fn z_indexed_flex_items_of_one_level_keep_the_flex_order() {
    let result = same_order(
        "<div style=\"display: flex\">\
         <div id=a style=\"z-index: 1; order: 2; height: 5px; background: red\"></div>\
         <div id=b style=\"z-index: 1; order: 1; height: 5px; background: blue\"></div>\
         <div id=c style=\"z-index: 2; order: 0; height: 5px; background: green\"></div>\
         </div>",
    );
    let [a, b, c] = ["a", "b", "c"].map(|id| by_id(&result, id));
    assert!(step_at(&result, Step::Box(b)) < step_at(&result, Step::Box(a)));
    assert!(step_at(&result, Step::Box(a)) < step_at(&result, Step::Box(c)));
}

/// A z-indexed item takes the tree-order tie with positioned boxes of its own
/// level: after an earlier one, before a later one.
#[test]
fn a_z_indexed_flex_item_at_level_zero_ties_with_positioned_boxes_in_tree_order() {
    let result = same_order(
        "<div id=early style=\"position: relative; z-index: 0; height: 5px; background: pink\"></div>\
         <div style=\"display: flex\"><div id=item style=\"z-index: 0; height: 5px; background: hotpink\"></div></div>\
         <div id=late style=\"position: relative; z-index: 0; height: 5px; background: gold\"></div>",
    );
    let [early, item, late] = ["early", "item", "late"].map(|id| by_id(&result, id));
    assert!(step_at(&result, Step::Box(early)) < step_at(&result, Step::Box(item)));
    assert!(step_at(&result, Step::Box(item)) < step_at(&result, Step::Box(late)));
}

/// An item inside a positioned box with `z-index: auto` is part of the
/// enclosing stacking context, so its level sorts with the boxes around that
/// box.
#[test]
fn a_z_indexed_flex_item_in_a_positioned_auto_box_sorts_with_the_boxes_around_it() {
    let result = same_order(
        "<div id=low style=\"position: relative; z-index: 0; height: 5px; background: pink\"></div>\
         <div style=\"position: relative\"><div style=\"display: flex\">\
         <div id=item style=\"z-index: 1; height: 5px; background: hotpink\"></div></div></div>\
         <div id=high style=\"position: relative; z-index: 2; height: 5px; background: gold\"></div>",
    );
    let [low, item, high] = ["low", "item", "high"].map(|id| by_id(&result, id));
    assert!(step_at(&result, Step::Box(low)) < step_at(&result, Step::Box(item)));
    assert!(step_at(&result, Step::Box(item)) < step_at(&result, Step::Box(high)));
}

/// The level of an item inside another z-indexed item counts only within that
/// item's stacking context.
#[test]
fn a_z_indexed_flex_item_in_a_z_indexed_item_stays_in_its_stacking_context() {
    let result = same_order(
        "<div style=\"display: flex\">\
         <div id=outer style=\"z-index: 1; height: 5px\"><div style=\"display: flex\">\
         <div id=inner style=\"z-index: 9; height: 5px; background: hotpink\"></div></div></div></div>\
         <div id=between style=\"position: relative; z-index: 2; height: 5px; background: gold\"></div>",
    );
    let [outer, inner, between] = ["outer", "inner", "between"].map(|id| by_id(&result, id));
    assert!(step_at(&result, Step::Box(outer)) < step_at(&result, Step::Box(inner)));
    assert!(step_at(&result, Step::Box(inner)) < step_at(&result, Step::Box(between)));
}

#[test]
fn float_and_in_flow_siblings() {
    assert_same_order(
        "<div><div style=\"float: left; width: 40px; height: 40px; background: red\">f</div>\
         <div style=\"background: blue\">in flow block</div>\
         <p>text beside <span style=\"background: yellow\">the</span> float</p></div>",
        "",
    );
}

/// CSS 2.1 Appendix E paints every in-flow block background of a layer
/// before the inline content of those blocks, and positioned boxes after
/// both. Text overflowing an empty block stays above the next block's
/// background, and below a later positioned box.
#[test]
fn overflowing_text_paints_above_later_block_backgrounds() {
    let result = assert_same_order(
        "<div id=a style=\"height: 0\">over flow</div>\
         <div id=b style=\"height: 20px; background: yellow\"></div>\
         <div id=c style=\"position: relative; height: 5px; background: lime\"></div>\
         <div id=d style=\"background: gray\">after</div>\
         <div id=e style=\"overflow: hidden; background: teal\"><p id=f>clipped</p></div>",
        "",
    );
    let page = result.pages().next().expect("a page");
    let steps = walker_steps(&page);
    let at = |step: Step| {
        steps
            .iter()
            .position(|s| *s == step)
            .unwrap_or_else(|| panic!("{step:?} in {}", describe(&page, &steps)))
    };
    let [a, b, c, d, e, f] = ["a", "b", "c", "d", "e", "f"].map(|id| by_id(&result, id));
    assert!(at(Step::Box(b)) < at(Step::Text(a)));
    assert!(at(Step::Text(a)) < at(Step::Box(c)));
    assert!(at(Step::Box(d)) < at(Step::Text(d)));
    // A clipping block closes its own layer, so its content stays inside
    // the clip, before the blocks that follow it.
    assert!(at(Step::Box(e)) < at(Step::Text(f)));
}

/// Floats and in-flow blocks that clip paint below the inline content of
/// their layer (CSS 2.1 Appendix E steps 4, 5 and 7), and blocks inside an
/// inline-block or a table cell defer their content like any other block.
#[test]
fn floats_clipping_blocks_and_atomic_containers_keep_text_above() {
    let result = assert_same_order(
        "<div id=a style=\"height: 0\">over flow</div>\
         <div id=b style=\"float: left; width: 50px; height: 20px; background: yellow\"></div>\
         <div id=c style=\"overflow: hidden; height: 20px; background: teal\"></div>",
        "",
    );
    let page = result.pages().next().expect("a page");
    let steps = walker_steps(&page);
    let at = |step: Step| {
        steps
            .iter()
            .position(|s| *s == step)
            .unwrap_or_else(|| panic!("{step:?} in {}", describe(&page, &steps)))
    };
    let [a, b, c] = ["a", "b", "c"].map(|id| by_id(&result, id));
    assert!(at(Step::Box(b)) < at(Step::Text(a)));
    assert!(at(Step::Box(c)) < at(Step::Text(a)));

    let result = assert_same_order(
        "<div style=\"display: inline-block; width: 80px\">\
         <div id=e style=\"height: 0\">inside</div>\
         <div id=f style=\"height: 20px; background: gray\"></div></div>\
         <table><tr><td><div id=h style=\"height: 0\">cell</div>\
         <div id=i style=\"height: 20px; background: lime\"></div></td></tr></table>",
        "",
    );
    let page = result.pages().next().expect("a page");
    let steps = walker_steps(&page);
    let at = |step: Step| {
        steps
            .iter()
            .position(|s| *s == step)
            .unwrap_or_else(|| panic!("{step:?} in {}", describe(&page, &steps)))
    };
    let [e, f, h, i] = ["e", "f", "h", "i"].map(|id| by_id(&result, id));
    assert!(at(Step::Box(f)) < at(Step::Text(e)));
    assert!(at(Step::Box(i)) < at(Step::Text(h)));
}

/// A `display: contents` element has no box, so the blocks inside it defer
/// their content and stay in the layer of its parent.
#[test]
fn display_contents_stays_inside_the_deferral_layer() {
    let result = assert_same_order(
        "<div id=a style=\"height: 0\">over flow</div>\
         <section style=\"display: contents\">\
         <div id=b style=\"height: 0\">inner</div>\
         <div id=c style=\"height: 20px; background: teal\"></div></section>",
        "",
    );
    let page = result.pages().next().expect("a page");
    let steps = walker_steps(&page);
    let at = |step: Step| {
        steps
            .iter()
            .position(|s| *s == step)
            .unwrap_or_else(|| panic!("{step:?} in {}", describe(&page, &steps)))
    };
    let [a, b, c] = ["a", "b", "c"].map(|id| by_id(&result, id));
    assert!(at(Step::Box(c)) < at(Step::Text(a)));
    assert!(at(Step::Box(c)) < at(Step::Text(b)));
}

/// Compares both sequences of a fixture without extra style.
fn same_order(body: &str) -> DocumentLayout {
    assert_same_order(body, "")
}

/// The position of `step` in the walker's sequence of the first page.
fn step_at(result: &DocumentLayout, step: Step) -> usize {
    let page = result.pages().next().expect("a page");
    let steps = walker_steps(&page);
    steps
        .iter()
        .position(|s| *s == step)
        .unwrap_or_else(|| panic!("{step:?} in {}", describe(&page, &steps)))
}

/// A block that clips hands its text to the enclosing layer inside its
/// clip, so a later block's background stays below the clipped text.
#[test]
fn clipped_text_paints_above_later_block_backgrounds() {
    let result = same_order(
        "<div id=a style=\"overflow: hidden; height: 20px\">\
         <div id=b style=\"height: 0\">clip text</div></div>\
         <div id=c style=\"margin-top: -10px; height: 20px; background: teal\"></div>",
    );
    let [a, b, c] = ["a", "b", "c"].map(|id| by_id(&result, id));
    assert!(step_at(&result, Step::Box(a)) < step_at(&result, Step::Box(c)));
    assert!(step_at(&result, Step::Box(c)) < step_at(&result, Step::Text(b)));
    let page = result.pages().next().expect("a page");
    let steps = walker_steps(&page);
    let text = step_at(&result, Step::Text(b));
    assert_eq!(steps[text - 1], Step::PushClip);
    assert_eq!(steps[text + 1], Step::PopClip);
}

/// A positioned box inside a clipping block waits for the end of the
/// enclosing layer, still inside the block's clip.
#[test]
fn positioned_boxes_in_clipping_blocks_keep_the_clip() {
    let result = same_order(
        "<div id=a style=\"overflow: hidden; height: 20px\">\
         <div id=b style=\"position: relative; height: 5px; background: red\"></div></div>\
         <div id=c style=\"height: 20px; background: teal\"></div>",
    );
    let [b, c] = ["b", "c"].map(|id| by_id(&result, id));
    assert!(step_at(&result, Step::Box(c)) < step_at(&result, Step::Box(b)));
    let page = result.pages().next().expect("a page");
    let steps = walker_steps(&page);
    assert_eq!(steps[step_at(&result, Step::Box(b)) - 1], Step::PushClip);
}

/// A flex or grid container that clips forms no stacking context, so its
/// items with a stack level paint in the enclosing one: above a later box of
/// level zero, still inside the container's clip.
#[test]
fn z_indexed_items_in_clipping_flex_and_grid_containers_keep_the_clip() {
    for display in ["flex", "grid"] {
        for item in ["position: relative; z-index: 1", "z-index: 1"] {
            let result = same_order(&format!(
                "<div style=\"display: {display}; overflow: hidden\">\
                 <div id=p style=\"{item}; width: 30px; height: 20px; background: hotpink\"></div></div>\
                 <div id=g style=\"position: relative; z-index: 0; height: 20px; \
                 margin-top: -20px; background: gold\"></div>"
            ));
            let [p, g] = ["p", "g"].map(|id| by_id(&result, id));
            let context = format!("{display} {item}");
            assert!(
                step_at(&result, Step::Box(g)) < step_at(&result, Step::Box(p)),
                "{context}"
            );
            let page = result.pages().next().expect("a page");
            let steps = walker_steps(&page);
            assert_eq!(
                steps[step_at(&result, Step::Box(p)) - 1],
                Step::PushClip,
                "{context}"
            );
        }
    }
}

/// A clipping flex container inside another flex container hands its items on
/// to the enclosing stacking context too, unless it is a stacking context
/// itself.
#[test]
fn clipping_flex_containers_in_flex_containers_hand_their_items_on() {
    let item = "width: 30px; height: 20px; background: hotpink";
    let result = same_order(&format!(
        "<div style=\"display: flex\"><div style=\"display: flex; overflow: hidden\">\
         <div id=p style=\"z-index: 1; {item}\"></div></div></div>\
         <div id=g style=\"position: relative; z-index: 0; height: 20px; \
         margin-top: -20px; background: gold\"></div>"
    ));
    let [p, g] = ["p", "g"].map(|id| by_id(&result, id));
    assert!(step_at(&result, Step::Box(g)) < step_at(&result, Step::Box(p)));
    // With an integer `z-index` the container is a stacking context, which
    // keeps the item at its own level, below the later item of level two.
    let result = same_order(&format!(
        "<div style=\"display: flex\"><div style=\"display: flex; overflow: hidden; z-index: 1\">\
         <div id=p style=\"z-index: 5; {item}\"></div></div>\
         <div id=r style=\"z-index: 2; margin-left: -30px; {item}\"></div></div>"
    ));
    let [p, r] = ["p", "r"].map(|id| by_id(&result, id));
    assert!(step_at(&result, Step::Box(p)) < step_at(&result, Step::Box(r)));
}

/// A clipping flex or grid container that forms a stacking context keeps its
/// items in it, below a later box of a higher level.
#[test]
fn clipping_flex_and_grid_stacking_contexts_keep_their_items() {
    for display in ["flex", "grid"] {
        for context in ["opacity: 0.5", "transform: translateX(5px)"] {
            let result = same_order(&format!(
                "<div style=\"display: {display}; overflow: hidden; {context}\">\
                 <div id=p style=\"z-index: 5; width: 30px; height: 20px; background: hotpink\"></div></div>\
                 <div id=r style=\"position: relative; z-index: 2; height: 20px; \
                 margin-top: -20px; background: gold\"></div>"
            ));
            let [p, r] = ["p", "r"].map(|id| by_id(&result, id));
            assert!(
                step_at(&result, Step::Box(p)) < step_at(&result, Step::Box(r)),
                "{display} {context}"
            );
        }
    }
}

/// A positioned box with `z-index: auto` forms no stacking context, so the
/// items of a clipping flex container inside it sort by stack level with the
/// boxes before and after it.
#[test]
fn z_indexed_items_in_clipping_flex_containers_interleave_by_stack_level() {
    let result = same_order(
        "<div><div id=x style=\"position: relative; z-index: 20; height: 5px; background: teal\"></div></div>\
         <div style=\"position: relative\"><div style=\"display: flex; overflow: hidden\">\
         <div id=z style=\"z-index: 15; width: 30px; height: 5px; background: lime\"></div></div></div>\
         <div><div id=y style=\"position: relative; z-index: 10; height: 5px; background: purple\"></div></div>",
    );
    let [x, z, y] = ["x", "z", "y"].map(|id| by_id(&result, id));
    assert!(step_at(&result, Step::Box(y)) < step_at(&result, Step::Box(z)));
    assert!(step_at(&result, Step::Box(z)) < step_at(&result, Step::Box(x)));
    let page = result.pages().next().expect("a page");
    let steps = walker_steps(&page);
    assert_eq!(steps[step_at(&result, Step::Box(z)) - 1], Step::PushClip);
}

/// A float paints its own content, but the positioned boxes inside it
/// belong to the enclosing layer and paint after its text.
#[test]
fn positioned_boxes_in_floats_paint_after_the_layer_text() {
    let result = same_order(
        "<div id=a style=\"height: 0\">over</div>\
         <div id=f style=\"float: left; width: 50px; height: 20px; background: gray\">\
         <div id=p style=\"position: relative; height: 5px; background: red\"></div></div>",
    );
    let [a, f, p] = ["a", "f", "p"].map(|id| by_id(&result, id));
    assert!(step_at(&result, Step::Box(f)) < step_at(&result, Step::Text(a)));
    assert!(step_at(&result, Step::Text(a)) < step_at(&result, Step::Box(p)));
}

/// An inline-block forms no stacking context, so the positioned boxes inside
/// it join the enclosing stacking context and interleave with those of a
/// later inline-block by stack level.
#[test]
fn positioned_boxes_in_inline_blocks_interleave_by_stack_level() {
    let result = same_order(
        "<div><span style=\"display: inline-block; width: 30px\">\
         <div id=a style=\"position: relative; z-index: 10; height: 5px; background: purple\"></div>\
         <div id=b style=\"position: relative; z-index: 20; height: 5px; background: teal\"></div>\
         </span><span style=\"display: inline-block; width: 30px\">\
         <div id=c style=\"position: relative; z-index: 15; height: 15px; background: lime\"></div>\
         </span></div>",
    );
    let [a, b, c] = ["a", "b", "c"].map(|id| by_id(&result, id));
    assert!(step_at(&result, Step::Box(a)) < step_at(&result, Step::Box(c)));
    assert!(step_at(&result, Step::Box(c)) < step_at(&result, Step::Box(b)));
}

/// A positioned box with `z-index: auto` forms no stacking context, so the
/// positioned boxes inside it, even behind a clip, sort by stack level with
/// the boxes before and after it.
#[test]
fn positioned_boxes_in_z_auto_positioned_boxes_interleave_by_stack_level() {
    let result = same_order(
        "<div><div id=x style=\"position: relative; z-index: 20; height: 5px; background: teal\"></div></div>\
         <div style=\"overflow: hidden\"><div id=p style=\"position: relative; height: 5px; background: gray\">\
         <div id=q style=\"position: relative\">\
         <div id=z style=\"position: relative; z-index: 15; height: 5px; background: lime\"></div>\
         </div></div></div>\
         <div><div id=y style=\"position: relative; z-index: 10; height: 5px; background: purple\"></div></div>",
    );
    let [x, p, z, y] = ["x", "p", "z", "y"].map(|id| by_id(&result, id));
    assert!(step_at(&result, Step::Box(p)) < step_at(&result, Step::Box(y)));
    assert!(step_at(&result, Step::Box(y)) < step_at(&result, Step::Box(z)));
    assert!(step_at(&result, Step::Box(z)) < step_at(&result, Step::Box(x)));
    let page = result.pages().next().expect("a page");
    let steps = walker_steps(&page);
    assert_eq!(steps[step_at(&result, Step::Box(z)) - 1], Step::PushClip);
}

/// How many clips are open around `step` in the walker's sequence of the
/// first page.
fn clip_depth_at(result: &DocumentLayout, step: Step) -> usize {
    let page = result.pages().next().expect("a page");
    let steps = walker_steps(&page);
    let at = step_at(result, step);
    steps[..at].iter().fold(0, |depth, step| match step {
        Step::PushClip => depth + 1,
        Step::PopClip => depth - 1,
        _ => depth,
    })
}

/// An overflow clip does not cut an absolutely positioned box whose
/// containing block is outside the clipping block (CSS 2.1 §11.1.1), however
/// many clips lie between, but cuts one whose containing block is the block
/// or a box inside it.
#[test]
fn an_absolute_box_with_its_containing_block_outside_a_clip_leaves_it() {
    let clipped = |style: &str, id: &str| {
        let result = same_order(&format!(
            "<div style=\"position: relative; height: 30px\">\
             <div style=\"overflow: hidden; height: 10px; {style}\">\
             <div style=\"overflow: hidden; height: 5px\">\
             <div id=a style=\"position: absolute; width: 20px; height: 20px; background: red\"></div>\
             </div></div></div>"
        ));
        clip_depth_at(&result, Step::Box(by_id(&result, id)))
    };
    // The containing block is above both clips.
    assert_eq!(clipped("", "a"), 0);
    // The block between the clips is the containing block, so only the
    // inner clip is left behind.
    assert_eq!(clipped("position: relative", "a"), 1);
}

/// The block whose clip it is can itself be the containing block, and a
/// fixed box belongs to the page unless a transform or a filter makes a box
/// its containing block.
#[test]
fn a_clip_cuts_the_boxes_it_contains_and_leaves_those_of_the_page() {
    let depth = |style: &str, position: &str| {
        let result = same_order(&format!(
            "<div style=\"position: relative; height: 30px\">\
             <div style=\"overflow: hidden; height: 10px; {style}\">\
             <div id=a style=\"position: {position}; width: 20px; height: 20px; background: red\"></div>\
             </div></div>"
        ));
        clip_depth_at(&result, Step::Box(by_id(&result, "a")))
    };
    assert_eq!(depth("position: relative", "absolute"), 1);
    assert_eq!(depth("transform: translate(0)", "absolute"), 1);
    assert_eq!(depth("", "absolute"), 0);
    assert_eq!(depth("", "fixed"), 0);
    // A relative box stays in the flow its ancestors clip.
    assert_eq!(depth("", "relative"), 1);
    // A transform is the containing block of the fixed box too.
    assert_eq!(depth("transform: translate(0)", "fixed"), 1);
}

/// The boxes that leave a clip and those it keeps can sit side by side, and
/// the clip of a flex or grid container leaves them alone just as a block's
/// does.
#[test]
fn a_clip_opens_again_around_the_boxes_it_keeps_between_those_it_leaves() {
    for display in ["block", "flex", "grid"] {
        let result = same_order(&format!(
            "<div style=\"position: relative; height: 30px\">\
             <div style=\"display: {display}; overflow: hidden; height: 10px\">\
             <div id=a style=\"position: absolute; width: 20px; height: 20px\"></div>\
             <div id=b style=\"position: relative; width: 20px; height: 20px\"></div>\
             <div id=c style=\"position: absolute; width: 20px; height: 20px\"></div>\
             </div></div>"
        ));
        let depths =
            ["a", "b", "c"].map(|id| clip_depth_at(&result, Step::Box(by_id(&result, id))));
        assert_eq!(depths, [0, 1, 0], "{display}");
        let order = ["a", "b", "c"].map(|id| step_at(&result, Step::Box(by_id(&result, id))));
        assert!(order[0] < order[1] && order[1] < order[2], "{display}");
    }
}

/// An inline element with an opacity below one forms a stacking context, so
/// the positioned boxes of an inline-block inside it paint in its group,
/// below those of a later inline-block with a lower stack level. Both
/// sequences list the group at a different place among the inline-blocks
/// (see the known difference below), so each is checked on its own.
#[test]
fn positioned_boxes_in_inline_blocks_stay_in_an_inline_opacity_group() {
    let result = lay_out(
        "<div><span style=\"opacity: 0.5\"><span style=\"display: inline-block; width: 30px\">\
         <div id=a style=\"position: relative; z-index: 20; height: 5px; background: teal\"></div>\
         </span></span><span style=\"display: inline-block; width: 30px\">\
         <div id=b style=\"position: relative; z-index: 15; height: 15px; background: lime\"></div>\
         </span></div>",
        "",
    );
    let [a, b] = ["a", "b"].map(|id| by_id(&result, id));
    let page = result.pages().next().expect("a page");
    for steps in [walker_steps(&page), api_steps(&page)] {
        let at = |step| {
            steps
                .iter()
                .position(|s| *s == step)
                .unwrap_or_else(|| panic!("{step:?} in {}", describe(&page, &steps)))
        };
        let (at_a, at_b) = (at(Step::Box(a)), at(Step::Box(b)));
        assert!(at_a < at_b, "{}", describe(&page, &steps));
        assert_eq!(
            steps[..at_a]
                .iter()
                .filter(|s| **s == Step::PushOpacity)
                .count(),
            1
        );
        assert!(steps[at_a..at_b].contains(&Step::PopOpacity));
    }
}

/// The backgrounds of a table and its cells are block backgrounds of the
/// layer: text before the table and in earlier cells stays above them.
#[test]
fn table_backgrounds_paint_below_the_layer_text() {
    let result = same_order(
        "<div id=a style=\"height: 0\">over</div>\
         <table id=t style=\"border-spacing: 0; background: lime\"><tr>\
         <td id=c1 style=\"width: 20px\">overflowing_text</td>\
         <td id=c2 style=\"width: 20px; background: teal\"></td></tr></table>",
    );
    let [a, t, c1, c2] = ["a", "t", "c1", "c2"].map(|id| by_id(&result, id));
    assert!(step_at(&result, Step::Box(t)) < step_at(&result, Step::Text(a)));
    assert!(step_at(&result, Step::Box(c2)) < step_at(&result, Step::Text(c1)));
    assert!(step_at(&result, Step::Text(a)) < step_at(&result, Step::Text(c1)));

    // A cell that clips paints its background below the earlier cells' text
    // too.
    let result = same_order(
        "<table style=\"border-spacing: 0\"><tr>\
         <td id=c1 style=\"width: 20px\">overflowing_text</td>\
         <td id=c2 style=\"width: 20px; overflow: hidden; background: teal\">x</td></tr></table>",
    );
    let [c1, c2] = ["c1", "c2"].map(|id| by_id(&result, id));
    assert!(step_at(&result, Step::Box(c2)) < step_at(&result, Step::Text(c1)));
    assert!(step_at(&result, Step::Text(c1)) < step_at(&result, Step::Text(c2)));

    // An inline table keeps its cells' text above its cells' backgrounds
    // too, inside its own layer.
    let result = same_order(
        "<div>a <span style=\"display: inline-table; border-spacing: 0\">\
         <span style=\"display: table-row\">\
         <span id=c1 style=\"display: table-cell; width: 20px\">overflowing_text</span>\
         <span id=c2 style=\"display: table-cell; width: 20px; background: teal\"></span>\
         </span></span></div>",
    );
    let [c1, c2] = ["c1", "c2"].map(|id| by_id(&result, id));
    assert!(step_at(&result, Step::Box(c2)) < step_at(&result, Step::Text(c1)));
}

/// A block inside a paragraph's inline content paints its background before
/// the paragraph's lines, whether the paragraph defers its content or not.
#[test]
fn blocks_inside_paragraphs_paint_before_the_lines() {
    for style in ["height: 0", "position: relative; height: 0"] {
        let result = same_order(&format!(
            "<div id=m style=\"{style}\">over\
             <div id=k style=\"background: gray; height: 10px\">inner</div>tail</div>"
        ));
        let [m, k] = ["m", "k"].map(|id| by_id(&result, id));
        assert!(step_at(&result, Step::Box(k)) < step_at(&result, Step::Text(m)));
        assert!(step_at(&result, Step::Text(m)) < step_at(&result, Step::Text(k)));
    }
}

/// A paragraph with content positioned below its blocks paints that
/// content, then the blocks, then the rest of its lines, whether it defers
/// its content or not.
#[test]
fn blocks_inside_paragraphs_paint_between_negative_content_and_the_lines() {
    for page_css in ["", NARROW_PAGE] {
        for style in ["", "position: relative; z-index: 0"] {
            let result = assert_same_order(
                &format!(
                    "<div id=m style=\"{style}\">over\
                     <span style=\"position: relative; z-index: -1\">x</span>\
                     <div id=k style=\"background: gray; height: 10px\"></div>tail</div>"
                ),
                page_css,
            );
            let [m, k] = ["m", "k"].map(|id| by_id(&result, id));
            let page = result.pages().next().expect("a page");
            let steps = walker_steps(&page);
            let at = step_at(&result, Step::Box(k));
            assert_eq!(steps[at - 1], Step::Text(m), "{page_css} {style}");
            assert_eq!(steps[at + 1], Step::Text(m), "{page_css} {style}");
        }
    }
}

/// The text of a `::before` positioned below a paragraph's blocks is traced
/// before the blocks, like the paragraph's other text positioned there.
#[test]
fn negative_pseudo_text_is_traced_before_the_blocks() {
    let css = "#m::before { content: 'x'; position: relative; z-index: -1 }";
    for page_css in ["", NARROW_PAGE] {
        for style in ["", "position: relative; z-index: 0"] {
            let result = assert_same_order(
                &format!(
                    "<div id=m style=\"{style}\">over\
                     <div id=k style=\"background: gray; height: 10px\"></div>tail</div>"
                ),
                &format!("{page_css} {css}"),
            );
            let [m, k] = ["m", "k"].map(|id| by_id(&result, id));
            let page = result.pages().next().expect("a page");
            let steps = walker_steps(&page);
            let at = step_at(&result, Step::Box(k));
            assert_eq!(steps[at - 1], Step::Text(m), "{page_css} {style}");
            assert_eq!(steps[at + 1], Step::Text(m), "{page_css} {style}");
        }
    }
}

/// The text of a `::before` inside an inline element positioned below a
/// paragraph's blocks is traced once, before the blocks.
#[test]
fn pseudo_text_inside_negative_inline_content_is_traced_before_the_blocks() {
    let result = assert_same_order(
        "<div id=m><span id=s style=\"position: relative; z-index: -1\"></span>\
         <div id=k style=\"background: gray; height: 10px\"></div></div>",
        "#s::before { content: 'x' }",
    );
    let [m, k] = ["m", "k"].map(|id| by_id(&result, id));
    let page = result.pages().next().expect("a page");
    let steps = walker_steps(&page);
    let texts = steps.iter().filter(|s| **s == Step::Text(m)).count();
    assert_eq!(texts, 1, "{}", describe(&page, &steps));
    assert!(step_at(&result, Step::Text(m)) < step_at(&result, Step::Box(k)));
}

/// A paragraph whose only text is positioned below its blocks traces that
/// text once, before the blocks.
#[test]
fn negative_text_alone_is_traced_before_the_blocks() {
    let result = same_order(
        "<div id=m><span style=\"position: relative; z-index: -1\">x</span>\
         <div id=k style=\"background: gray; height: 10px\"></div></div>",
    );
    let [m, k] = ["m", "k"].map(|id| by_id(&result, id));
    let page = result.pages().next().expect("a page");
    let steps = walker_steps(&page);
    let texts = steps.iter().filter(|s| **s == Step::Text(m)).count();
    assert_eq!(texts, 1, "{}", describe(&page, &steps));
    assert!(step_at(&result, Step::Text(m)) < step_at(&result, Step::Box(k)));
}

/// A box in a paragraph's lines that closes the deferred text of the
/// paragraph's blocks paints above that text.
#[test]
fn closing_boxes_in_paragraph_lines_paint_above_block_text() {
    let result = same_order(
        "<div id=m style=\"position: relative\">over<div id=k style=\"height: 0\">inner</div>\
         <span id=o style=\"display: inline-block; opacity: 0.5; background: blue\">x</span></div>",
    );
    let [k, o] = ["k", "o"].map(|id| by_id(&result, id));
    assert!(step_at(&result, Step::Text(k)) < step_at(&result, Step::Box(o)));
}

/// A positioned box waits for the end of its layer, so a block that
/// follows its parent paints its background below it.
#[test]
fn positioned_boxes_paint_after_later_block_backgrounds() {
    let result = same_order(
        "<div><div id=a style=\"height: 0\">over</div>\
         <div id=r style=\"position: relative; height: 5px; background: red\"></div>\
         <div id=o style=\"opacity: 0.5; height: 5px; background: blue\"></div></div>\
         <div id=d style=\"height: 20px; background: gray\"></div>",
    );
    let [a, r, o, d] = ["a", "r", "o", "d"].map(|id| by_id(&result, id));
    assert!(step_at(&result, Step::Box(d)) < step_at(&result, Step::Text(a)));
    assert!(step_at(&result, Step::Text(a)) < step_at(&result, Step::Box(r)));
    assert!(step_at(&result, Step::Text(a)) < step_at(&result, Step::Box(o)));
}

/// Positioned boxes inside a flex container or a flex item keep tree order
/// with the positioned boxes before them.
#[test]
fn positioned_boxes_in_flex_containers_keep_tree_order() {
    let green = "<div id=g style=\"position: absolute; width: 10px; height: 10px; \
                 background: green\"></div>";
    for inner in [green.to_string(), format!("<div>{green}</div>")] {
        let result = same_order(&format!(
            "<div style=\"position: relative; height: 20px\">\
             <div id=r style=\"position: absolute; width: 20px; height: 20px; background: red\"></div>\
             <div style=\"display: flex; height: 20px\">{inner}</div></div>\
             <div id=d style=\"height: 20px; background: gray\"></div>"
        ));
        let [r, g, d] = ["r", "g", "d"].map(|id| by_id(&result, id));
        assert!(step_at(&result, Step::Box(d)) < step_at(&result, Step::Box(g)));
        assert!(step_at(&result, Step::Box(r)) < step_at(&result, Step::Box(g)));
    }
}

/// The walker draws an inline element's background with the paragraph's
/// lines and records only the paragraph's `Text`; `paint_order` lists the
/// inline element's `Box` on its own, before the paragraph's text. The
/// comparison above drops such boxes for that reason.
#[test]
fn known_difference_inline_boxes_listed_before_text() {
    let result = lay_out(
        "<p id=p>text beside <span id=s style=\"background: yellow\">the</span> float</p>",
        "",
    );
    let span = by_id(&result, "s");
    let paragraph = by_id(&result, "p");
    let page = result.pages().next().expect("a page");
    let (document, _, _, _) = page.paint_inputs();
    let walker = trace(&page);
    assert!(!walker.contains(&PaintTraceEvent::Box(span)));
    assert!(walker.contains(&PaintTraceEvent::Text(paragraph)));
    let events = page.paint_order();
    let span_box = events
        .iter()
        .position(|e| matches!(e, PaintEvent::Box(f) if node_index(f.node()) == span))
        .expect("the span's box is listed");
    let first_text = events
        .iter()
        .position(|e| {
            matches!(e, PaintEvent::Text(f)
                if paragraph_root(document, node_index(f.node())) == paragraph)
        })
        .expect("the paragraph's text is listed");
    assert!(span_box < first_text);
}

const NESTED_CLIPS: &str = "<div style=\"opacity: 0.5; background: red\">\
     <div style=\"overflow: hidden; height: 30px; padding: 3px; border: 2px solid black\">\
     <div style=\"opacity: 0.7; overflow: clip; width: 100px; height: 20px\">\
     <p>clipped text that goes on and on</p></div></div></div>";

#[test]
fn nested_opacity_and_overflow() {
    assert_same_order(NESTED_CLIPS, "");
}

#[test]
fn overflow_hidden_box_across_pages() {
    let inner: String = (0..25).map(|i| format!("<p>line {i}</p>")).collect();
    let result = assert_same_order(
        &format!("<div style=\"overflow: hidden; background: #eee\">{inner}</div>"),
        "",
    );
    assert_multi_page(&result);
}

#[test]
fn fixed_header_on_every_page() {
    let body: String = (0..30).map(|i| format!("<p>paragraph {i}</p>")).collect();
    let result = assert_same_order(
        &format!(
            "<div style=\"position: fixed; top: 0; left: 0; background: yellow\">header</div>\
             {body}"
        ),
        "",
    );
    assert_multi_page(&result);
}

#[test]
fn img_and_inline_svg() {
    assert_same_order(
        "<p>before <img src=\"data:image/png;base64,\" width=\"10\" height=\"10\" \
         style=\"background: red\"> \
         <svg width=\"10\" height=\"10\"><rect width=\"5\" height=\"5\"/></svg> after</p>\
         <img style=\"display: block; width: 20px; height: 20px\" src=\"missing.png\">",
        "",
    );
}

#[test]
fn visibility_hidden_table() {
    assert_same_order(
        "<table style=\"visibility: hidden; border: 1px solid; background: red\">\
         <tr><td style=\"visibility: visible; background: blue\">cell</td>\
         <td>hidden</td></tr></table>",
        "",
    );
}

#[test]
fn body_with_a_border() {
    let body: String = (0..20).map(|i| format!("<p>paragraph {i}</p>")).collect();
    let result = assert_same_order(&body, "body { border: 3px solid black; background: #eee }");
    assert_multi_page(&result);
}

#[test]
fn named_page() {
    let result = assert_same_order(
        "<p>first</p><div style=\"page: wide; background: red\">wide \
         <div style=\"float: left; width: 20px; height: 20px; background: blue\"></div>\
         text</div><p>last</p>",
        "@page wide { size: 400px 200px }",
    );
    assert!(
        result.pages().any(|page| page.name() == Some("wide")),
        "no page is named wide"
    );
}

#[test]
fn absolute_paragraph_box_precedes_its_first_line() {
    let result = assert_same_order(
        "<div style='position:relative;height:300px'><div style='position:absolute;top:75px'>\
         <p id='first'>A</p><p>B</p></div></div>",
        "@page { size:100px 100px; margin:0 } body { margin:0; font:20px/30px Ahem } p { margin:0 }",
    );
    let first = by_id(&result, "first");
    let pages: Vec<_> = result.pages().collect();
    let before = walker_steps(&pages[0]);
    assert!(before.contains(&Step::Box(first)));
    assert!(!before.contains(&Step::Text(first)));
    assert!(walker_steps(&pages[1]).contains(&Step::Text(first)));
}

#[test]
fn absolute_inline_groups_follow_their_page_owned_lines() {
    for level in [-1, 1] {
        let result = assert_same_order(
            &format!(
                "<div style='position:relative;height:300px'><div style='position:absolute;top:75px'>\
                <p><span style='position:relative;z-index:{level}'>A<br>B</span><br>\
                <span style='position:relative;z-index:1'>C<br>D</span></p></div></div>"
            ),
            "@page { size:100px 100px; margin:0 } body { margin:0; font:20px/30px Ahem } p { margin:0 }",
        );
        assert!(result.page_count() >= 3);
    }
}

#[test]
fn absolute_continuation() {
    let inner: String = (0..25).map(|i| format!("<p>line {i}</p>")).collect();
    let result = assert_same_order(
        &format!(
            "<div style=\"position: absolute; top: 0; left: 0; border: 2px solid; \
             background: #eee\">{inner}</div>"
        ),
        "",
    );
    assert_multi_page(&result);
}

#[test]
fn relative_box_paints_at_its_public_fragment_coordinates() {
    for (insets, reference_insets, x, y) in [
        ("left:-10px;top:-10px", "left:0;top:0", 15.0, 25.0),
        ("left:10px;top:12px", "left:20px;top:22px", 35.0, 47.0),
        ("right:10px;bottom:10px", "left:0;top:0", 15.0, 25.0),
    ] {
        let body = "<div class='parent'><div id='child'>X<div class='nested'></div></div></div>";
        let css = "@page { margin:0 } body { margin:0 } .parent { position:absolute;left:10px;top:20px;width:100px;height:80px;padding:10px;border:5px solid red } #child { width:20px;height:20px;background:green;border:2px solid black } .nested { width:10px;height:10px;background:blue }";
        let result = lay_out(
            body,
            &format!("{css} #child {{ position:relative;{insets} }}"),
        );
        let child = by_id(&result, "child");
        let page = result.pages().next().expect("a page");
        let rect = page
            .fragments()
            .find(|fragment| {
                fragment.kind() == FragmentKind::Box && node_index(fragment.node()) == child
            })
            .expect("child fragment")
            .paint_rect();
        assert_eq!(
            (rect.x, rect.y, rect.width, rect.height),
            (x, y, 24.0, 24.0)
        );

        let pixels = |page: Page<'_>| {
            let (document, cascade, page_box, origin) = page.paint_inputs();
            anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
                |scene| {
                    raikiri_paint::paint_single_page_with_origin(
                        scene, document, cascade, page_box, origin,
                    )
                    .expect("paint");
                },
                300,
                200,
            )
        };
        let reference = lay_out(
            body,
            &format!("{css} #child {{ position:absolute;{reference_insets} }}"),
        );
        assert_eq!(
            pixels(page),
            pixels(reference.pages().next().expect("reference page")),
            "background, border, text and descendants for {insets}"
        );
    }
}

/// The paint rectangle of the box `id` on the first page, as
/// `(x, y, width, height)`.
fn paint_rect_of(result: &DocumentLayout, id: &str) -> (f32, f32, f32, f32) {
    let node = by_id(result, id);
    let page = result.pages().next().expect("a page");
    let rect = page
        .fragments()
        .find(|fragment| {
            fragment.kind() == FragmentKind::Box && node_index(fragment.node()) == node
        })
        .expect("box fragment")
        .paint_rect();
    (rect.x, rect.y, rect.width, rect.height)
}

/// `inset` and the flow-relative `inset-*` properties place an absolutely
/// positioned box exactly where the physical offsets they stand for would.
#[test]
fn inset_properties_place_an_absolute_box_like_the_physical_offsets() {
    let css = "@page { margin:0 } body { margin:0 } \
         .parent { position:absolute;left:10px;top:20px;width:100px;height:80px;padding:10px;border:5px solid red } \
         #child { position:absolute;background:green }";
    let body = "<div class='parent'><div id='child'></div></div>";
    let placed = |child_css: &str| {
        let result = lay_out(body, &format!("{css} #child {{ {child_css} }}"));
        paint_rect_of(&result, "child")
    };

    // The parent's padding box is 120 by 100 at (15, 25).
    assert_eq!(placed("inset:0"), (15.0, 25.0, 120.0, 100.0));
    assert_eq!(
        placed("inset:0"),
        placed("top:0;right:0;bottom:0;left:0"),
        "inset: 0 is the four zero offsets"
    );
    assert_eq!(placed("inset:5px 10px"), (25.0, 30.0, 100.0, 90.0));
    assert_eq!(
        placed("inset:5px 10px"),
        placed("top:5px;right:10px;bottom:5px;left:10px"),
    );
    assert_eq!(
        placed("inset:1px 2px 3px 4px"),
        placed("top:1px;right:2px;bottom:3px;left:4px"),
    );
    assert_eq!(
        placed("inset-inline:10px 20px;inset-block:5px 15px"),
        placed("left:10px;right:20px;top:5px;bottom:15px"),
    );
    assert_eq!(
        placed(
            "inset-inline-start:10px;inset-inline-end:20px;inset-block-start:5px;inset-block-end:15px"
        ),
        (25.0, 30.0, 90.0, 80.0),
    );
    // A later physical offset overrides the matching side of `inset`.
    assert_eq!(placed("inset:0;left:30px"), (45.0, 25.0, 90.0, 100.0));
}

/// Under `direction: rtl` the inline-start inset is the right offset.
#[test]
fn inline_start_inset_follows_direction() {
    let css = "@page { margin:0 } body { margin:0 } \
         .parent { position:absolute;left:10px;top:20px;width:100px;height:80px;padding:10px;border:5px solid red } \
         #child { position:absolute;width:20px;height:20px;background:green }";
    let body = "<div class='parent'><div id='child'></div></div>";
    let placed = |child_css: &str| {
        let result = lay_out(body, &format!("{css} #child {{ {child_css} }}"));
        paint_rect_of(&result, "child")
    };
    // The block offsets stay `auto`, so the box keeps its static position
    // (the parent's content box starts at y = 35).
    assert_eq!(placed("inset-inline-start:10px"), (25.0, 35.0, 20.0, 20.0));
    assert_eq!(
        placed("direction:rtl;inset-inline-start:10px"),
        placed("right:10px"),
    );
    assert_eq!(
        placed("direction:rtl;inset-inline-start:10px"),
        (105.0, 35.0, 20.0, 20.0),
    );
}

/// Lines that run past a fixed-height overflow box are clipped away, so they
/// add no pages and the box paints in the order the walker draws it.
#[test]
fn overflow_box_content_past_the_box_adds_no_pages() {
    let inner: String = (0..25).map(|i| format!("<p>line {i}</p>")).collect();
    let result = assert_same_order(
        &format!(
            "<p>x</p><div style=\"overflow: hidden; height: 100px; background: #eee\">\
             {inner}</div><p>after</p>"
        ),
        "",
    );
    assert_eq!(result.page_count(), 1);
}

/// As above with an opacity group on the box: the group is opened and closed
/// once, on the only page.
#[test]
fn translucent_overflow_box_content_past_the_box_adds_no_pages() {
    let inner: String = (0..25).map(|i| format!("<p>line {i}</p>")).collect();
    let result = assert_same_order(
        &format!(
            "<p>x</p><div style=\"opacity: 0.5; overflow: hidden; height: 100px\">\
             {inner}</div><p>after</p>"
        ),
        "",
    );
    assert_eq!(result.page_count(), 1);
    let steps = api_steps(&result.pages().next().expect("a first page"));
    assert_eq!(
        steps
            .iter()
            .filter(|step| **step == Step::PushOpacity)
            .count(),
        1,
        "{steps:?}",
    );
    assert_eq!(
        steps
            .iter()
            .filter(|step| **step == Step::PopOpacity)
            .count(),
        1,
        "{steps:?}",
    );
}

/// A forced break inside an overflow box that runs past the page still
/// starts a page, so the box continues on the next one with its clip, in the
/// same order in the walker and the public list. (A box that ends on the page
/// is printed whole, without the break.)
#[test]
fn overflow_box_split_by_a_forced_break_continues_on_the_next_page() {
    let result = assert_same_order(
        "<p>x</p><div style=\"overflow: hidden; height: 2000px; background: #eee\">\
         <p>line 0</p><p style=\"break-before: page\">line 1</p><p>line 2</p></div>\
         <p>after</p>",
        "",
    );
    assert_multi_page(&result);
    let page = result.pages().nth(1).expect("a second page");
    assert!(
        trace(&page)
            .iter()
            .any(|event| matches!(event, PaintTraceEvent::PushOverflowClip(..)))
    );
}

/// A paragraph root whose only line holds a canvas and whitespace: no
/// visible text, so neither list has the paragraph's text.
#[test]
fn inline_content_directly_in_body() {
    assert_same_order("<canvas width=10 height=10></canvas> ", "");
}

/// The walker's overflow clip rectangles on `page` and the public list's,
/// in order.
fn clip_rects(page: &Page<'_>) -> (Vec<[f64; 4]>, Vec<[f64; 4]>) {
    let walker: Vec<[f64; 4]> = trace(page)
        .into_iter()
        .filter_map(|event| match event {
            PaintTraceEvent::PushOverflowClip(_, rect) => Some(rect),
            _ => None,
        })
        .collect();
    let api: Vec<[f64; 4]> = page
        .paint_order()
        .into_iter()
        .filter_map(|event| match event {
            PaintEvent::PushClip(clip, ClipKind::Overflow) => {
                let r = clip.rect;
                Some([
                    f64::from(r.x),
                    f64::from(r.y),
                    f64::from(r.x + r.width),
                    f64::from(r.y + r.height),
                ])
            }
            _ => None,
        })
        .collect();
    (walker, api)
}

fn assert_rects_match(walker: &[[f64; 4]], api: &[[f64; 4]], context: &str) {
    assert_eq!(
        walker.len(),
        api.len(),
        "{context}: walker {walker:?}, paint_order {api:?}"
    );
    for (w, a) in walker.iter().zip(api) {
        for (x, y) in w.iter().zip(a) {
            assert!(
                (x - y).abs() < TOLERANCE,
                "{context}: walker {w:?}, paint_order {a:?}"
            );
        }
    }
}

/// The walker's overflow clip rectangles and the public list's, in order.
#[test]
fn overflow_clip_keeps_padding_and_excludes_border_in_both_paths() {
    let result = lay_out(
        "<div style='position:absolute;left:10px;top:20px;width:100px;height:50px;padding:10px;border:5px solid red;overflow:hidden'><div style='width:10px;height:10px;background:green'></div></div>",
        "@page { margin: 0 } body { margin: 0 }",
    );
    let page = result.pages().next().expect("a page");
    let (walker, api) = clip_rects(&page);
    let expected = [[15.0, 25.0, 135.0, 95.0]];
    assert_eq!(walker, expected);
    assert_eq!(api, expected);
}

#[test]
fn overflow_clip_rectangles_match() {
    let result = lay_out(NESTED_CLIPS, "");
    assert_eq!(result.page_count(), 1);
    let page = result.pages().next().expect("a page");
    let (walker, api) = clip_rects(&page);
    // The middle box's clip opens again around the translucent box, which
    // waits for the end of the outer group's layer.
    assert_eq!(walker.len(), 3, "{walker:?}");
    assert_rects_match(&walker, &api, "page 0");
}

/// Every page's overflow clip rectangles, compared exactly: the walker
/// clips to the whole box's padding box, which runs past the page where a
/// page break cuts the box.
fn assert_clip_rects_on_every_page(body: &str) {
    let result = lay_out(body, "");
    assert!(result.page_count() > 1, "{} pages", result.page_count());
    for page in result.pages() {
        let (walker, api) = clip_rects(&page);
        // The clip opens around the box's subtree, and again around the
        // text it defers to the end of the enclosing layer when the page
        // has any.
        let has_text = walker_steps(&page)
            .iter()
            .any(|step| matches!(step, Step::Text(_)));
        assert_eq!(
            walker.len(),
            1 + usize::from(has_text),
            "page {}: {walker:?}",
            page.index()
        );
        assert_rects_match(&walker, &api, &format!("page {}", page.index()));
    }
}

/// A padded overflow box whose content fits the first page and whose
/// padding runs over several pages, so a break cuts it there.
#[test]
fn overflow_clip_rectangles_match_across_pages() {
    let inner: String = (0..25).map(|i| format!("<p>line {i}</p>")).collect();
    assert_clip_rects_on_every_page(&format!(
        "<div style=\"overflow: hidden; padding: 15px; border: 4px solid\">{inner}</div>"
    ));
}

/// A padded overflow box that starts close to the bottom of a page: the part
/// before the break is shorter than the page margin plus the padding. The
/// first line fits after the padding; a box whose first line did not would
/// move to the next page whole.
#[test]
fn overflow_clip_rectangles_match_for_a_box_starting_near_a_page_bottom() {
    let inner: String = (0..5)
        .map(|i| format!("<p style=\"margin: 0\">line {i}</p>"))
        .collect();
    for spacer in [110, 120] {
        assert_clip_rects_on_every_page(&format!(
            "<div style=\"height: {spacer}px\"></div>\
             <div style=\"overflow: hidden; padding: 15px; border: 4px solid\">{inner}</div>"
        ));
    }
}

/// A box moved whole to a later page leaves no overflow clip on the page
/// where neither it nor its descendants have a fragment.
#[test]
fn an_overflow_box_moved_whole_leaves_no_clip_on_the_previous_page() {
    let inner: String = (0..5).map(|i| format!("<p>line {i}</p>")).collect();
    for spacer in [130, 150] {
        let result = lay_out(
            &format!(
                "<div style='height:{spacer}px'></div>\
             <div style='overflow:hidden;padding:15px;border:4px solid;break-inside:avoid'>{inner}</div>"
            ),
            "",
        );
        assert!(result.page_count() > 1);
        let first = result.pages().next().expect("first page");
        let (walker, api) = clip_rects(&first);
        assert!(api.is_empty(), "box moved away from page zero");
        assert_rects_match(&walker, &api, &format!("spacer {spacer}, page zero"));
        for page in result.pages().skip(1) {
            let (walker, api) = clip_rects(&page);
            assert!(!api.is_empty(), "the moved subtree still needs its clip");
            assert_rects_match(
                &walker,
                &api,
                &format!("spacer {spacer}, page {}", page.index()),
            );
        }
    }
}

#[test]
fn an_absent_overflow_box_still_clips_a_negative_offset_child() {
    for position in ["relative", "absolute"] {
        let result = lay_out(
            &format!(
                "<div style='height:220px'></div>\
             <div style='position:absolute;top:180px;left:10px;width:100px;height:40px;overflow:hidden'>\
             <div style='position:{position};top:-180px;width:20px;height:20px;background:red'></div></div>"
            ),
            "",
        );
        let first = result.pages().next().expect("first page");
        assert!(
            trace(&first)
                .iter()
                .any(|event| matches!(event, PaintTraceEvent::PushOverflowClip(..)))
        );
        assert_eq!(
            pixels_of(&render_first_page(&result), [255, 0, 0]),
            0,
            "{position}"
        );
    }
}

#[test]
fn absent_overflow_boxes_do_not_hide_children_with_external_containing_blocks() {
    for position in ["absolute", "fixed"] {
        let result = lay_out(
            &format!(
                "<div style='height:180px'></div>\
             <div style='overflow:hidden;width:100px;height:40px'>\
             <div style='position:{position};left:10px;top:10px;width:20px;height:20px;background:lime'></div></div>"
            ),
            "",
        );
        assert_eq!(
            pixels_of(&render_first_page(&result), [0, 255, 0]),
            400,
            "{position}"
        );
    }
}

#[test]
fn a_hidden_clipping_table_keeps_its_visible_transformed_cell() {
    let result = lay_out(
        "<div style='display:table;visibility:hidden;overflow:hidden;border-spacing:0;transform:translate(12px,7px)'>\
         <div style='display:table-row'><div style='display:table-cell;visibility:visible;width:20px;height:20px;background:lime'></div></div></div>",
        "",
    );
    let page = result.pages().next().expect("first page");
    assert!(
        trace(&page)
            .iter()
            .any(|event| matches!(event, PaintTraceEvent::PushOverflowClip(..)))
    );
    let pixels = render_first_page(&result);
    assert_eq!(pixels_of(&pixels, [0, 255, 0]), 400);
    let reference = lay_out(
        "<div style='display:table;visibility:hidden;overflow:visible;border-spacing:0;transform:translate(12px,7px)'>\
         <div style='display:table-row'><div style='display:table-cell;visibility:visible;width:20px;height:20px;background:lime'></div></div></div>",
        "",
    );
    assert_eq!(
        pixels,
        render_first_page(&reference),
        "capturing the empty ancestor must not apply its transform twice"
    );
}

#[test]
fn empty_overflow_scopes_are_removed_from_the_recorded_scene_as_well_as_the_trace() {
    use kurbo::Shape;
    let inner: String = (0..5).map(|i| format!("<p>line {i}</p>")).collect();
    let result = lay_out(
        &format!(
            "<div style='height:130px'></div>\
         <div style='overflow:hidden;padding:15px;border:4px solid;break-inside:avoid'>{inner}</div>"
        ),
        "",
    );
    let page = result.pages().next().expect("first page");
    let (document, cascade, page_box, origin) = page.paint_inputs();
    let mut scene = anyrender::Scene::new();
    raikiri_paint::paint_single_page_with_origin(&mut scene, document, cascade, page_box, origin)
        .expect("paint");
    for command in scene.commands {
        if let anyrender::recording::RenderCommand::PushClipLayer(clip) = command {
            assert_ne!(
                clip.clip.bounding_box(),
                kurbo::Rect::new(32.0, 184.0, 268.0, 324.0)
            );
        }
    }
}

/// A box whose bottom padding is cut by a page break.
#[test]
fn overflow_clip_rectangles_match_for_padding_cut_by_a_break() {
    assert_clip_rects_on_every_page(
        "<div style=\"height: 120px\"></div>\
         <div style=\"overflow: hidden; padding-bottom: 150px; height: 20px\"><p style=\"margin: 0\">a</p></div>",
    );
}

/// A text node laid out as an anonymous flex item draws its own lines.
#[test]
fn flex_item_text() {
    assert_same_order("<div style='display:flex'>text</div>", "");
}

/// The walker clips a multi-column container's columns, and the comparison
/// leaves those clips out with the pops that close them.
#[test]
fn walker_column_clips_are_left_out_of_the_comparison() {
    let result = lay_out(
        "<div style='columns:2; height:60px'><div style='display:grid'>a</div>\
         <p>b</p><p>c</p><p>d</p><p>e</p><p>f</p><p>g</p><p>h</p></div>",
        "",
    );
    let page = result.pages().next().expect("one page");
    let raw = trace(&page);
    assert!(
        raw.iter()
            .any(|e| matches!(e, PaintTraceEvent::PushFragmentainerClip(_))),
        "{raw:?}"
    );
    let steps = walker_steps(&page);
    let pushes = steps.iter().filter(|s| matches!(s, Step::PushClip)).count();
    let pops = steps.iter().filter(|s| matches!(s, Step::PopClip)).count();
    assert_eq!(pushes, pops, "{steps:?}");
}

/// Boxes beside the lines of a paragraph with inline opacity groups are
/// traced where the painter places them: a box with a negative stack level
/// below the text, the others inside the groups around them. (The walker
/// traces a paragraph's text once, so the group holds no text here.)
#[test]
fn atomic_inlines_beside_inline_opacity_groups() {
    assert_same_order(
        "<p>A<i style=\"display:inline-block;width:5px;height:5px;position:relative;\
         z-index:-1;background:red\"></i>B<span style=\"opacity:.5\">\
         <b style=\"display:inline-block;width:5px;height:5px;background:blue\"></b></span></p>",
        "",
    );
}

/// A flex or grid item with an integer `z-index` forms a stacking context,
/// so the positioned boxes inside it stay below a later item with a higher
/// stack level.
#[test]
fn z_indexed_flex_and_grid_items_keep_their_positioned_boxes() {
    for display in ["flex", "grid"] {
        let result = same_order(&format!(
            "<div style=\"display: {display}\">\
             <div id=x style=\"z-index: 1; width: 20px; height: 20px\">\
             <div id=p style=\"position: relative; height: 5px; background: red\"></div></div>\
             <div id=y style=\"z-index: 2; margin-left: -20px; width: 20px; height: 20px; \
             background: teal\"></div></div>"
        ));
        let [p, y] = ["p", "y"].map(|id| by_id(&result, id));
        assert!(
            step_at(&result, Step::Box(p)) < step_at(&result, Step::Box(y)),
            "{display}"
        );
    }
}

/// Content positioned below the blocks inside an inline box that forms a
/// stacking context stays in that box, so the paragraph's blocks still
/// paint before its lines.
#[test]
fn negative_content_inside_inline_stacking_contexts_keeps_blocks_before_the_lines() {
    let result = same_order(
        "<div id=m>over<span style=\"position: relative; z-index: 0\">\
         <span style=\"position: relative; z-index: -1\">x</span></span>\
         <div id=k style=\"background: gray; height: 10px\"></div></div>",
    );
    let [m, k] = ["m", "k"].map(|id| by_id(&result, id));
    assert!(step_at(&result, Step::Box(k)) < step_at(&result, Step::Text(m)));
}

/// The column properties do not apply to a flex box (CSS Multi-column
/// Layout 1, 2), so the text overflowing an item's block still paints above
/// the later block's background, as it does in a flex box without them.
#[test]
fn column_properties_on_a_flex_box_keep_overflowing_text_above_later_backgrounds() {
    let result = same_order(
        "<div style=\"display: flex; columns: 2\"><div>\
         <div id=b style=\"height: 0\">overflowing text</div>\
         <div id=c style=\"height: 20px; background: teal\"></div></div></div>",
    );
    let [b, c] = ["b", "c"].map(|id| by_id(&result, id));
    assert!(step_at(&result, Step::Box(c)) < step_at(&result, Step::Text(b)));
}

/// Positioned boxes held by different boxes paint in stack level order, and
/// a box moved out of a clip keeps it.
#[test]
fn stacking_contexts_across_boxes_keep_native_and_public_order() {
    let item = "position:relative;width:10px;height:10px;background:red";
    for outer in ["display:flex", "overflow:hidden"] {
        assert_same_order(
            &format!(
                "<div style='display:flex'><div style='{outer}'>\
                 <div style='{item};z-index:10'></div>\
                 <div style='{item};z-index:20'></div></div>\
                 <div><div style='{item};z-index:15'></div></div></div>"
            ),
            "",
        );
    }
    assert_same_order(
        &format!(
            "<div><div style='overflow:hidden'><div style='{item};z-index:10'></div>\
             <div style='{item};z-index:20'></div></div>\
             <div><div style='{item};z-index:15'></div></div></div>"
        ),
        "",
    );
    assert_same_order(
        &format!(
            "<div><div style='{item};z-index:20'></div></div>\
             <div><div style='{item};z-index:10'></div></div>\
             <div><div style='position:relative'>\
             <div style='{item};z-index:20'></div></div></div>"
        ),
        "",
    );
}

/// The pixels of the first page of `result`, 300×200 like [`PAGE`].
fn render_first_page(result: &DocumentLayout) -> Vec<u8> {
    let page = result.pages().next().expect("a page");
    render_page(&page)
}

fn render_page(page: &Page<'_>) -> Vec<u8> {
    let (document, cascade, page_box, origin) = page.paint_inputs();
    let mut scene = anyrender::Scene::new();
    raikiri_paint::paint_single_page_with_origin(&mut scene, document, cascade, page_box, origin)
        .expect("paint");
    anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| {
            use anyrender::PaintScene;
            out.append_scene(scene, kurbo::Affine::IDENTITY);
        },
        300,
        200,
    )
}

/// How many pixels of `pixels` are exactly `rgb`.
fn pixels_of(pixels: &[u8], rgb: [u8; 3]) -> usize {
    pixels
        .chunks_exact(4)
        .filter(|pixel| pixel[..3] == rgb)
        .count()
}

#[test]
fn negative_flex_items_paint_below_following_block_backgrounds() {
    negative_items_paint_below_block_backgrounds("flex");
}

#[test]
fn negative_grid_items_paint_below_following_block_backgrounds() {
    negative_items_paint_below_block_backgrounds("grid");
}

fn negative_items_paint_below_block_backgrounds(display: &str) {
    let result = same_order(&format!(
        "<div style='display:{display};height:20px'>\
         <div id=item style='width:50px;height:20px;margin-left:20px;background:red;z-index:-1'></div>\
         </div><div id=flow style='background:gray;height:20px;width:50px;margin-top:-20px'></div>"
    ));
    let [item, flow] = ["item", "flow"].map(|id| by_id(&result, id));
    let pixels = render_first_page(&result);
    assert_eq!(pixels_of(&pixels, [128, 128, 128]), 1000);
    assert_eq!(pixels_of(&pixels, [255, 0, 0]), 400);
    assert!(step_at(&result, Step::Box(item)) < step_at(&result, Step::Box(flow)));
}

#[test]
fn negative_items_paint_below_their_non_stacking_container_background() {
    for display in ["flex", "grid"] {
        let result = same_order(&format!(
            "<div id=container style='display:{display};width:100px;height:20px;background:blue'>\
             <div id=item style='width:50px;height:20px;margin-left:20px;background:red;z-index:-1'></div></div>"
        ));
        let pixels = render_first_page(&result);
        assert_eq!(pixels_of(&pixels, [255, 0, 0]), 0, "{display}");
        assert_eq!(pixels_of(&pixels, [0, 0, 255]), 2000, "{display}");
        assert!(
            step_at(&result, Step::Box(by_id(&result, "item")))
                < step_at(&result, Step::Box(by_id(&result, "container")))
        );
    }
}

#[test]
fn negative_items_of_different_containers_interleave_with_positioned_negatives() {
    for display in ["flex", "grid"] {
        let result = same_order(&format!(
            "<div id=positioned style='position:relative;z-index:-2;width:50px;height:20px;background:blue'></div>\
             <div style='display:{display};height:20px;margin-top:-20px'>\
             <div id=high style='z-index:-1;width:50px;height:20px;background:red'></div></div>\
             <div style='display:{display};height:20px;margin-top:-20px'>\
             <div id=low style='z-index:-3;width:50px;height:20px;background:lime'></div></div>"
        ));
        let [low, positioned, high] = ["low", "positioned", "high"].map(|id| by_id(&result, id));
        assert!(step_at(&result, Step::Box(low)) < step_at(&result, Step::Box(positioned)));
        assert!(step_at(&result, Step::Box(positioned)) < step_at(&result, Step::Box(high)));
        let pixels = render_first_page(&result);
        assert_eq!(pixels_of(&pixels, [255, 0, 0]), 1000, "{display}");
    }
}

#[test]
fn negative_items_keep_overflow_clips_when_moved_below_their_container() {
    for display in ["flex", "grid"] {
        let result = same_order(&format!(
            "<div style='overflow:hidden;width:30px;height:20px'>\
             <div style='display:{display};width:100px;height:20px'>\
             <div style='width:50px;height:20px;margin-left:20px;background:red;z-index:-1'></div></div></div>"
        ));
        assert_eq!(
            pixels_of(&render_first_page(&result), [255, 0, 0]),
            200,
            "{display}"
        );
    }
}

#[test]
fn negative_items_stay_inside_their_ancestor_stacking_context() {
    for context in [
        "opacity:0.5",
        "transform:translateX(1px)",
        "position:relative;z-index:0",
    ] {
        let result = same_order(&format!(
            "<div id=context style='{context};height:20px;background:blue'>\
             <div style='display:flex;height:20px'><div id=item style='z-index:-1;width:50px;height:20px;background:red'></div></div>\
             </div><div id=flow style='height:20px;margin-top:-20px;background:lime'></div>"
        ));
        let [context, flow, item] = ["context", "flow", "item"].map(|id| by_id(&result, id));
        assert!(step_at(&result, Step::Box(flow)) < step_at(&result, Step::Box(context)));
        assert!(step_at(&result, Step::Box(context)) < step_at(&result, Step::Box(item)));
    }
}

#[test]
fn negative_items_keep_their_positive_descendants() {
    let result = same_order(
        "<div style='display:flex;height:20px'><div style='z-index:-1;width:50px;height:20px;margin-left:20px;background:red'>\
         <div style='position:relative;z-index:10;width:30px;height:20px;background:lime'></div></div></div>\
         <div style='background:gray;height:20px;width:50px;margin-top:-20px'></div>",
    );
    let pixels = render_first_page(&result);
    assert_eq!(pixels_of(&pixels, [128, 128, 128]), 1000);
    assert_eq!(pixels_of(&pixels, [0, 255, 0]), 0);
    assert_eq!(pixels_of(&pixels, [255, 0, 0]), 400);
}

#[test]
fn negative_inline_elements_blockified_as_items_paint_below_block_backgrounds() {
    for display in ["flex", "grid"] {
        let result = same_order(&format!(
            "<div style='display:{display};width:100px;height:20px;background:blue'>\
             <span style='width:50px;height:20px;margin-left:20px;background:red;z-index:-1'></span></div>"
        ));
        assert_eq!(
            pixels_of(&render_first_page(&result), [255, 0, 0]),
            0,
            "{display}"
        );
    }
}

#[test]
fn negative_items_in_positioned_auto_boxes_join_the_root_before_its_normal_content() {
    let result = same_order(
        "<div style='position:relative'><div style='display:flex;height:20px'>\
         <div id=item style='z-index:-1;width:50px;height:20px;margin-left:20px;background:red'></div></div></div>\
         <div id=flow style='height:20px;width:50px;margin-top:-20px;background:gray'></div>",
    );
    assert!(
        step_at(&result, Step::Box(by_id(&result, "item")))
            < step_at(&result, Step::Box(by_id(&result, "flow")))
    );
    assert_eq!(
        pixels_of(&render_first_page(&result), [128, 128, 128]),
        1000
    );
}

#[test]
fn negative_items_at_one_level_keep_tree_order_across_positioned_auto_ancestors() {
    let result = same_order(
        "<div style='position:relative'><div style='display:flex;height:20px'>\
         <div id=early style='z-index:-1;width:50px;height:20px;background:red'></div></div></div>\
         <div style='display:flex;height:20px;margin-top:-20px'>\
         <div id=late style='z-index:-1;width:50px;height:20px;background:blue'></div></div>",
    );
    assert!(
        step_at(&result, Step::Box(by_id(&result, "early")))
            < step_at(&result, Step::Box(by_id(&result, "late")))
    );
    assert_eq!(pixels_of(&render_first_page(&result), [0, 0, 255]), 1000);
}

#[test]
fn negative_items_at_one_level_keep_their_container_order() {
    for display in ["flex", "grid"] {
        let result = same_order(&format!(
            "<div style='display:{display};height:20px'>\
             <div id=late style='z-index:-1;order:2;width:50px;height:20px;background:red'></div>\
             <div id=early style='z-index:-1;order:1;width:50px;height:20px;background:blue'></div></div>"
        ));
        assert!(
            step_at(&result, Step::Box(by_id(&result, "early")))
                < step_at(&result, Step::Box(by_id(&result, "late")))
        );
    }
}

#[test]
fn negative_items_inside_inline_opacity_groups_paint_below_container_backgrounds() {
    let body = "<div><span style='opacity:0.5'><span style='display:inline-flex;width:100px;height:20px;background:blue'>\
         <span style='width:50px;height:20px;background:red;z-index:-1'></span></span></span></div>";
    let result = same_order(body);
    let reference = lay_out(
        &body.replace("background:red", "background:transparent"),
        "",
    );
    assert_eq!(render_first_page(&result), render_first_page(&reference));
}

#[test]
fn negative_items_on_translucent_first_lines_stay_inside_the_first_line_group() {
    let body = "<div id=paragraph>X<span id=container style='display:inline-flex;width:100px;height:20px;background:blue'>\
        <span id=item style='z-index:-1;width:50px;height:20px;background:red'></span></span></div>";
    let css = "#paragraph::first-line { opacity:0.5 }";
    let result = lay_out(body, css);
    let paragraph = by_id(&result, "paragraph");
    let page = result.pages().next().unwrap();
    assert_eq!(
        raikiri_dom::paint_rules::first_line_opacity_layer(page.paint_inputs().0, paragraph),
        Some(0.5)
    );
    let runs = page.text_runs();
    let events = page.paint_order_for_text_runs(&runs);
    let at = |id| {
        events.iter().position(|event| matches!(event, PaintEvent::Box(fragment) if node_index(fragment.node()) == by_id(&result, id))).unwrap()
    };
    assert!(at("item") < at("container"));
    let reference = lay_out(
        &body
            .replace("background:red", "background:transparent")
            .replace("z-index:-1", "z-index:auto"),
        css,
    );
    assert!(render_first_page(&result) == render_first_page(&reference));
}

#[test]
fn negative_inline_groups_and_items_share_their_enclosing_inline_level_order() {
    let content = "<span id=low style='position:relative;z-index:-2;color:lime;background:lime'>XXX</span>\
        <span style='display:inline-flex;width:30px;height:10px;margin-left:-30px'>\
        <span id=item style='z-index:-1;width:30px;height:10px;background:red'></span></span>";
    for (first_line, positioned_root) in [(false, false), (true, false), (true, true)] {
        let (body, css) = if first_line {
            (
                format!(
                    "<div id=paragraph style='{}'>{content}</div>",
                    if positioned_root {
                        "position:relative;z-index:0"
                    } else {
                        ""
                    }
                ),
                "#paragraph::first-line { opacity:0.5 }",
            )
        } else {
            (
                format!("<div><span style='opacity:0.5'>{content}</span></div>"),
                "",
            )
        };
        let result = lay_out(&body, css);
        let page = result.pages().next().unwrap();
        let source_before = api_steps(&page);
        let runs = page.text_runs();
        let events = if first_line {
            page.paint_order_for_text_runs(&runs)
        } else {
            page.paint_order()
        };
        let at = |id| {
            events
                .iter()
                .position(|event| match event {
                    PaintEvent::Box(fragment) => node_index(fragment.node()) == by_id(&result, id),
                    PaintEvent::LineBox(piece) => {
                        node_index(piece.fragment.node()) == by_id(&result, id)
                    }
                    _ => false,
                })
                .unwrap()
        };
        assert!(at("low") < at("item"), "first_line={first_line}");
        assert_eq!(source_before, api_steps(&page));
    }
}

#[test]
fn first_line_pseudo_groups_sort_with_negative_items() {
    for pseudo in ["before", "after"] {
        let body = "<div id=paragraph><span style='display:inline-flex;width:30px;height:10px'>\
            <span id=item style='z-index:-1;width:30px;height:10px;background:red'></span></span></div>";
        let css = format!(
            "#paragraph::first-line {{ opacity:0.5 }} #paragraph::{pseudo} {{ content:'XXX';position:relative;z-index:-2;background:lime }}"
        );
        let result = lay_out(body, &css);
        let page = result.pages().next().unwrap();
        let runs = page.text_runs();
        let events = page.paint_order_for_text_runs(&runs);
        let low = events.iter().position(|event| matches!(event, PaintEvent::GeneratedBox(piece) if piece.kind == if pseudo == "before" { raikiri_html::GeneratedKind::Before } else { raikiri_html::GeneratedKind::After })).unwrap();
        let item = events.iter().position(|event| matches!(event, PaintEvent::Box(fragment) if node_index(fragment.node()) == by_id(&result, "item"))).unwrap();
        assert!(low < item, "{pseudo}");
    }
}

#[test]
fn first_letters_keep_their_first_line_inline_stacking_owner() {
    let result = lay_out(
        "<div id=paragraph><span id=low style='position:relative;z-index:-2'>XXX</span>\
         <span style='display:inline-flex;width:30px;height:10px'><span style='z-index:-1;width:30px;height:10px;background:red'></span></span></div>",
        "#paragraph::first-line { opacity:0.5 } #paragraph::first-letter { font-size:20px }",
    );
    let page = result.pages().next().unwrap();
    let runs = page.text_runs();
    let letter = runs
        .iter()
        .find(|run| (run.font_size - 20.0).abs() < 0.01)
        .expect("a first-letter run");
    assert_eq!(
        page.text_run_opacity_group(letter).map(node_index),
        Some(by_id(&result, "low"))
    );
}

#[test]
fn split_negative_inline_groups_keep_first_line_and_rest_owners_after_cache_reuse() {
    let body = "<div id=paragraph><span id=low style='position:relative;z-index:-2;background:lime'>XXX\
        <span style='display:inline-flex;width:30px;height:10px'><span id=first style='z-index:-1;width:30px;height:10px;background:red'></span></span>\
        <br>XXX<span style='display:inline-flex;width:30px;height:10px'><span id=rest style='z-index:-1;width:30px;height:10px;background:red'></span></span></span></div>";
    let css = "#paragraph::first-line { opacity:0.5 } #paragraph::first-letter { font-size:20px } #low::before { content:'X' }";
    for source_first in [false, true] {
        let result = lay_out(body, css);
        let page = result.pages().next().unwrap();
        let source = source_first.then(|| api_steps(&page));
        let runs = page.text_runs();
        let events = page.paint_order_for_text_runs(&runs);
        let prepared = format!("{events:?}");
        let mut opacities = Vec::new();
        let mut pieces = Vec::new();
        for event in &events {
            match event {
                PaintEvent::PushOpacity(alpha) => opacities.push(*alpha),
                PaintEvent::PopOpacity => {
                    opacities.pop().unwrap();
                }
                PaintEvent::LineBox(piece)
                    if node_index(piece.fragment.node()) == by_id(&result, "low") =>
                {
                    pieces.push(opacities.contains(&0.5));
                }
                _ => {}
            }
        }
        assert!(pieces.contains(&true));
        assert!(pieces.contains(&false));
        let source_after = api_steps(&page);
        if let Some(source) = source {
            assert_eq!(source, source_after);
        }
        assert_eq!(
            prepared,
            format!("{:?}", page.paint_order_for_text_runs(&runs))
        );
    }
}

#[test]
fn negative_items_in_separate_atomic_boxes_sort_inside_one_inline_group() {
    let body = "<div><span style='opacity:0.5'>\
        <span style='display:inline-flex;width:100px;height:20px'>\
        <span id=high style='z-index:-1;width:50px;height:20px;background:red'></span></span>\
        <span style='display:inline-flex;width:100px;height:20px;margin-left:-100px'>\
        <span id=low style='z-index:-2;width:50px;height:20px;background:lime'></span></span>\
        </span></div>";
    let result = same_order(body);
    let reference = lay_out(
        &body.replace("background:lime", "background:transparent"),
        "",
    );
    assert_eq!(render_first_page(&result), render_first_page(&reference));
}

#[test]
fn negative_items_inside_inline_stacking_contexts_paint_before_their_text() {
    let body = "<div id=paragraph><span style='position:relative;z-index:0;color:lime'>XXX\
         <span style='display:inline-flex;width:50px;height:10px;margin-left:-30px'>\
         <span id=item style='z-index:-1;width:30px;height:10px;background:red'></span></span></span></div>";
    // The native debug trace already lists this text after atomic boxes.
    // Check the public order and the actual ink independently.
    let result = lay_out(body, "");
    let native = trace(&result.pages().next().unwrap());
    let item_id = by_id(&result, "item");
    assert!(
        native
            .iter()
            .any(|event| matches!(event, PaintTraceEvent::Box(id) if *id == item_id))
    );
    let events = api_steps(&result.pages().next().unwrap());
    let item = events
        .iter()
        .position(|step| *step == Step::Box(by_id(&result, "item")))
        .unwrap();
    let text = events
        .iter()
        .position(|step| *step == Step::Text(by_id(&result, "paragraph")))
        .unwrap();
    assert!(item < text);
    let reference = lay_out(
        &body.replace("background:red", "background:transparent"),
        "",
    );
    let expected_green = pixels_of(&render_first_page(&reference), [0, 255, 0]);
    assert!(expected_green > 0);
    assert_eq!(
        pixels_of(&render_first_page(&result), [0, 255, 0]),
        expected_green
    );
}

#[test]
fn negative_items_do_not_change_a_separate_context_with_only_positioned_negatives() {
    let body = "<div style='display:flex;height:20px'><div id=item style='z-index:-1;width:30px;height:20px;background:red'></div></div>\
        <div style='opacity:0.5;position:relative;height:20px'>\
        <div id=positioned style='position:absolute;z-index:-2;width:30px;height:20px;background:lime'></div>\
        <div style='width:30px;height:20px;background:gray'></div></div>";
    same_order(body);
}

#[test]
fn negative_items_keep_the_relative_auto_ancestors_coordinate_space() {
    let body = "<div style='position:relative;left:7px;top:3px;overflow:hidden;width:50px;height:20px'>\
        <div style='display:flex;height:20px;background:lime'>\
        <div style='z-index:-1;width:50px;height:20px;background:red'></div></div></div>";
    let result = same_order(body);
    let reference = lay_out(
        &body.replace("background:red", "background:transparent"),
        "",
    );
    assert_eq!(render_first_page(&result), render_first_page(&reference));
}

#[test]
fn tracing_a_paragraph_split_across_columns_keeps_fragment_scopes() {
    let result = lay_out(
        "<div style='columns:3;column-fill:auto;height:80px;orphans:3;widows:3'>\
        <div>a<br>b<br>c<br></div><div><div>d<br>e<br>f<br>g<br>h<br>i<br>j<br></div></div></div>",
        "body { font:16px/1 Ahem }",
    );
    let events = trace(&result.pages().next().unwrap());
    let mut depth = 0;
    let mut clips = 0;
    for event in events {
        match event {
            PaintTraceEvent::PushFragmentainerClip(_) => {
                depth += 1;
                clips += 1;
            }
            PaintTraceEvent::PushOverflowClip(..) => depth += 1,
            PaintTraceEvent::PopClip => {
                assert!(depth > 0);
                depth -= 1;
            }
            _ => {}
        }
    }
    assert!(clips >= 2);
    assert_eq!(depth, 0);
}

#[test]
fn tracing_a_box_sliced_across_columns_records_its_column_clips() {
    // A box with no lines broken across columns paints whole in each, cut
    // by the column, with what it holds.
    let result = lay_out(
        "<div style='columns:2;column-fill:auto;height:80px'>\
        <div style='height:150px;border-top:5px solid;background:lime'></div></div>",
        "",
    );
    let events = trace(&result.pages().next().unwrap());
    let clips = events
        .iter()
        .filter(|event| matches!(event, PaintTraceEvent::PushFragmentainerClip(_)))
        .count();
    assert!(clips >= 2, "{events:?}");
}

#[test]
fn empty_clips_before_negative_items_keep_scope_tracking_balanced() {
    let result = same_order(
        "<div style='height:0;overflow:hidden'><div style='display:flex'>\
         <div style='z-index:-1;width:50px;height:20px;background:red'></div></div></div>\
         <div style='display:flex'><div style='z-index:-1;width:50px;height:20px;background:blue'></div></div>",
    );
    assert_eq!(pixels_of(&render_first_page(&result), [0, 0, 255]), 1000);
}

#[test]
fn off_page_empty_clips_do_not_invalidate_negative_scope_tracking() {
    let result = assert_same_order(
        "<div style='height:0;overflow:hidden;margin-top:-500px'><div style='display:flex'>\
         <div style='z-index:-1;width:50px;height:20px;background:red'></div></div></div>\
         <div style='display:flex;margin-top:500px'><div style='z-index:-1;width:50px;height:20px;background:blue'></div></div>",
        "body { padding-top:1px }",
    );
    assert_eq!(pixels_of(&render_first_page(&result), [0, 0, 255]), 1000);
}

#[test]
fn negative_inline_text_groups_sort_below_negative_items_of_higher_levels() {
    let body = "<div style='height:20px'><span style='position:relative;z-index:-2;font:20px/20px Ahem;color:lime;background:lime'>XXX</span></div>\
        <div style='display:flex;height:20px;margin-top:-20px'><div style='z-index:-1;width:60px;height:20px;background:red'></div></div>";
    let result = same_order(body);
    let reference = lay_out(
        &body.replace("color:lime;background:lime", "visibility:hidden"),
        "",
    );
    assert!(render_first_page(&result) == render_first_page(&reference));
}

#[test]
fn negative_pseudo_text_groups_sort_below_negative_items_of_higher_levels() {
    let body = "<div class=source style='height:20px'></div>\
        <div style='display:flex;height:20px;margin-top:-20px'><div style='z-index:-1;width:60px;height:20px;background:red'></div></div>";
    for pseudo in ["before", "after"] {
        let css = format!(
            ".source::{pseudo} {{ content:'XXX';position:relative;z-index:-2;font:20px/20px Ahem;color:lime;background:lime }}"
        );
        let result = assert_same_order(body, &css);
        let reference = lay_out(
            body,
            &css.replace("color:lime;background:lime", "visibility:hidden"),
        );
        assert!(
            render_first_page(&result) == render_first_page(&reference),
            "{pseudo}"
        );
    }
}

#[test]
fn negative_items_keep_clips_in_transformed_stacking_contexts() {
    let result = same_order(
        "<div style='transform:translateX(3px);overflow:hidden;width:30px;height:20px'>\
         <div style='display:flex;width:100px;height:20px'>\
         <div style='z-index:-1;margin-left:20px;width:50px;height:20px;background:red'></div></div></div>",
    );
    assert_eq!(pixels_of(&render_first_page(&result), [255, 0, 0]), 200);
}

#[test]
fn fragmented_stacking_contexts_keep_negative_items_inside_their_layers() {
    let body = "<div style='columns:2;column-gap:20px;width:120px;height:60px'>\
        <div id=context style='display:grid;opacity:0.5;width:50px;height:40px'>\
        <div style='z-index:-1;grid-area:1/1;width:50px;height:40px;background:red'></div>\
        <div style='grid-area:1/1;width:50px;height:40px;background:blue'>a</div>\
        </div><p>b</p><p>c</p><p>d</p><p>e</p><p>f</p><p>g</p><p>h</p></div>";
    let result = lay_out(body, "");
    let context = by_id(&result, "context");
    assert!(trace(&result.pages().next().unwrap()).iter().any(|event| {
        matches!(event, PaintTraceEvent::PushFragmentainerClip(id) if *id == context)
    }));
    let reference = lay_out(
        &body
            .replace("background:red", "background:transparent")
            .replace("z-index:-1", "z-index:auto"),
        "",
    );
    assert!(render_first_page(&result) == render_first_page(&reference));
}

#[test]
fn negative_items_stay_below_container_backgrounds_on_every_page() {
    let result = same_order(
        "<div style='display:flex;width:100px;height:300px;background:blue'>\
         <div style='z-index:-1;width:50px;height:300px;background:red'></div></div>",
    );
    assert_multi_page(&result);
    for page in result.pages() {
        let pixels = render_page(&page);
        assert_eq!(pixels_of(&pixels, [255, 0, 0]), 0, "page {}", page.index());
        assert!(pixels_of(&pixels, [0, 0, 255]) > 0);
    }
}

#[test]
fn static_non_items_with_negative_z_index_stay_in_the_normal_layer() {
    let result = same_order(
        "<div style='z-index:-99;width:50px;height:20px;background:blue'></div>\
         <div style='display:flex;height:20px;margin-top:-20px'>\
         <div style='z-index:-1;width:50px;height:20px;background:red'></div></div>",
    );
    let pixels = render_first_page(&result);
    assert_eq!(pixels_of(&pixels, [0, 0, 255]), 1000);
    assert_eq!(pixels_of(&pixels, [255, 0, 0]), 0);
}

/// Page margins that leave a content box at most half as wide as the page,
/// to which flowed text is clipped.
const NARROW_PAGE: &str = "@page { margin: 20px 80px }";

/// A block inside a paragraph covers the text positioned below it and stays
/// below the paragraph's other text, also on a page that clips the text to
/// its content box.
#[test]
fn paragraph_blocks_cover_negative_text_and_stay_below_the_rest() {
    for page in ["", NARROW_PAGE] {
        for style in ["", "position: relative; z-index: 0"] {
            let result = lay_out(
                &format!(
                    "<div style=\"{style}; color: black\">AA\
                     <span style=\"position: relative; z-index: -1; color: red\">BB</span>CC\
                     <div style=\"background: blue; height: 30px; margin-top: -20px\"></div></div>"
                ),
                page,
            );
            let pixels = render_first_page(&result);
            assert_eq!(pixels_of(&pixels, [255, 0, 0]), 0, "{page} {style}");
            assert_eq!(pixels_of(&pixels, [0, 0, 0]), 400, "{page} {style}");
        }
    }
}

/// Lines clipped to the page content box hold no boxes, so an atomic inline
/// inside a translucent inline element paints in an opacity group of its own.
#[test]
fn atomic_inline_in_a_translucent_span_paints_in_its_own_group_on_a_clipping_page() {
    let result = assert_same_order(
        "<div>A<span style=\"opacity: 0.5\"><span style=\"display: inline-block; \
         width: 10px; height: 10px; background: lime\"></span></span></div>",
        NARROW_PAGE,
    );
    let page = result.pages().next().expect("a page");
    let steps = walker_steps(&page);
    let push = steps
        .iter()
        .position(|step| *step == Step::PushOpacity)
        .expect("a group");
    assert!(
        matches!(steps[push + 1], Step::Box(_)) && steps[push + 2] == Step::PopOpacity,
        "{}",
        describe(&page, &steps)
    );
}

/// Inline elements positioned below a paragraph's blocks paint in stack
/// level order, not tree order.
#[test]
fn negative_inline_elements_paint_by_stack_level() {
    let result = lay_out(
        "<div>A<span style=\"position: relative; z-index: -1; color: lime\">BB</span>\
         <span style=\"position: relative; z-index: -2; left: -20px; color: red\">CC</span></div>",
        "",
    );
    let pixels = render_first_page(&result);
    assert_eq!(pixels_of(&pixels, [255, 0, 0]), 0);
    assert_eq!(pixels_of(&pixels, [0, 255, 0]), 200);
}

/// A `::before` positioned with a negative stack level paints below the
/// block inside its paragraph, which stays below the paragraph's other
/// text.
#[test]
fn paragraph_blocks_cover_negative_pseudo_elements() {
    let css = "#m::before { content: 'BB'; position: relative; z-index: -1; color: red }";
    for page in ["", NARROW_PAGE] {
        for style in ["", "position: relative; z-index: 0"] {
            let body = format!(
                "<div id=m style=\"{style}; color: black\">AA\
                 <div style=\"background: blue; height: 30px; margin-top: -20px\"></div></div>"
            );
            let pixels = render_first_page(&lay_out(&body, &format!("{page} {css}")));
            assert_eq!(pixels_of(&pixels, [255, 0, 0]), 0, "{page} {style}");
            assert_eq!(pixels_of(&pixels, [0, 0, 0]), 200, "{page} {style}");
        }
    }
}

/// A sticky `::before` stays in its paragraph's lines like a relative one
/// (CSS Positioned Layout 3 §3.4): it paints its text, below the block
/// inside the paragraph with a negative stack level and above it otherwise,
/// in the same order in both painters.
#[test]
fn sticky_pseudo_elements_paint_in_their_lines_by_stack_level() {
    for (z_index, red) in [("auto", 200), ("1", 200), ("-1", 0)] {
        let css = format!(
            "#m::before {{ content: 'BB'; position: sticky; z-index: {z_index}; color: red }}"
        );
        let body = "<div id=m style=\"color: black\">AA\
                    <div style=\"background: blue; height: 30px; margin-top: -20px\"></div></div>";
        let pixels = render_first_page(&lay_out(body, &css));
        assert_eq!(pixels_of(&pixels, [255, 0, 0]), red, "{z_index}");
        assert_same_order(body, &css);
    }
}

/// A sticky `::before`, or a relative one with a stack level of zero or
/// more, forms a stacking context that paints after the rest of its
/// paragraph's inline content, so it covers the later span that overlaps
/// it, in both painters.
#[test]
fn stacking_pseudo_elements_paint_over_the_later_text_of_their_paragraph() {
    for position in ["sticky", "sticky; z-index: 2", "relative; z-index: 0"] {
        let css = format!("#m::before {{ content: 'AA'; position: {position}; color: red }}");
        let body = "<div id=m><span style=\"margin-left: -10px; color: lime\">BB</span></div>";
        let pixels = render_first_page(&lay_out(body, &css));
        let reddish = pixels
            .chunks_exact(4)
            .filter(|p| p[0] > p[1] && p[0] > p[2])
            .count();
        let greenish = pixels
            .chunks_exact(4)
            .filter(|p| p[1] > p[0] && p[1] > p[2])
            .count();
        assert_eq!((reddish, greenish), (200, 100), "{position}");
        assert_same_order(body, &css);
    }
    // Inside a translucent span, the sticky pseudo-element still forms a
    // group of its own, which paints after the rest of the span's content.
    // A `display: contents` one generates no box to form a stacking context
    // with, so the later span paints over it.
    for (body, css, expected) in [
        (
            "<div><span id=m style=\"opacity: 0.5\"><span style=\"margin-left: -10px; color: lime\">BB</span></span></div>",
            "#m::before { content: 'AA'; position: sticky; color: red }",
            (200, 100),
        ),
        (
            "<div id=m><span style=\"margin-left: -10px; color: lime\">BB</span></div>",
            "#m::before { content: 'AA'; display: contents; position: sticky; color: red }",
            (100, 200),
        ),
    ] {
        let result = lay_out(body, css);
        let pixels = render_first_page(&result);
        let reddish = pixels
            .chunks_exact(4)
            .filter(|p| p[0] > p[1] && p[0] > p[2])
            .count();
        let greenish = pixels
            .chunks_exact(4)
            .filter(|p| p[1] > p[0] && p[1] > p[2])
            .count();
        assert_eq!((reddish, greenish), expected, "{css}");
        // The public order lists the pseudo-element's content last when it
        // paints over the later span.
        let page = result.pages().next().expect("a page");
        let generated: Vec<_> = page
            .paint_order()
            .into_iter()
            .filter_map(|event| match event {
                PaintEvent::Text(_) => Some(false),
                PaintEvent::GeneratedBox(_) => Some(true),
                _ => None,
            })
            .collect();
        assert_eq!(
            generated,
            [expected == (100, 200), expected == (200, 100)],
            "{css}"
        );
    }
}

/// A `display: contents` element forms no stacking context, so the negative
/// span inside it still paints below the paragraph's block in both orders.
#[test]
fn negative_content_inside_display_contents_paints_below_the_blocks() {
    let result = same_order(
        "<div id=m>over<span style=\"display: contents; position: relative; z-index: 0\">\
         <span style=\"position: relative; z-index: -1\">x</span></span>\
         <div id=k style=\"background: gray; height: 10px\"></div>tail</div>",
    );
    let [m, k] = ["m", "k"].map(|id| by_id(&result, id));
    let page = result.pages().next().expect("a page");
    let steps = walker_steps(&page);
    let at = step_at(&result, Step::Box(k));
    assert_eq!(steps[at - 1], Step::Text(m));
    assert_eq!(steps[at + 1], Step::Text(m));
}

/// A translucent `::first-line` group holds the negative content it wraps,
/// so in both orders that content paints above the paragraph's blocks with
/// the rest of the first line.
/// Content spread over later lines still paints below the blocks.
#[test]
fn negative_content_on_a_translucent_first_line_paints_above_the_blocks() {
    for (body, css) in [
        (
            "<div id=m>over <span style=\"position: relative; z-index: -1\">x</span>\
             <div id=k style=\"background: gray; height: 10px\"></div>tail <b style=\"padding: 1px\">b</b> \
             <i style=\"display: inline-block\">i</i> <em style=\"position: absolute\">a</em> \
             <ruby>r<rt>t</rt></ruby></div>",
            "#m::first-line { opacity: 0.5 }",
        ),
        (
            "<div id=m>over<div id=k style=\"background: gray; height: 10px\"></div>tail</div>",
            "#m::first-line { opacity: 0.5 } \
             #m::before { content: 'x'; position: relative; z-index: -1 }",
        ),
    ] {
        let result = assert_same_order(body, css);
        let [m, k] = ["m", "k"].map(|id| by_id(&result, id));
        let page = result.pages().next().expect("a page");
        let steps = walker_steps(&page);
        let at = step_at(&result, Step::Box(k));
        assert!(
            !steps[..at].contains(&Step::Text(m)),
            "{css}: {}",
            describe(&page, &steps)
        );
    }
    let result = assert_same_order(
        "<div id=m>over <span style=\"position: relative; z-index: -1\">x<br>y</span>\
         <div id=k style=\"background: gray; height: 10px\"></div>tail</div>",
        "#m::first-line { opacity: 0.5 }",
    );
    let [m, k] = ["m", "k"].map(|id| by_id(&result, id));
    let page = result.pages().next().expect("a page");
    let steps = walker_steps(&page);
    assert_eq!(steps[step_at(&result, Step::Box(k)) - 1], Step::Text(m));
}

/// The negative span on a translucent first line paints over the block
/// that follows it in the paragraph.
#[test]
fn negative_text_on_a_translucent_first_line_covers_the_blocks() {
    let blue = |color: &str| {
        let result = lay_out(
            &format!(
                "<div id=m>AA<span style=\"position: relative; z-index: -1; color: {color}\">BB</span>\
                 <div style=\"background: blue; height: 30px; margin-top: -20px\"></div></div>"
            ),
            "#m::first-line { opacity: 0.5 }",
        );
        pixels_of(&render_first_page(&result), [0, 0, 255])
    };
    assert!(blue("red") < blue("transparent"));
}

/// A block-level `::after` on a later line than a translucent first line
/// paints below the paragraph's block, even with no content of its own.
#[test]
fn negative_block_pseudo_elements_after_a_translucent_first_line_paint_below_the_blocks() {
    let css = "#m::first-line { opacity: 0.5 } \
               #m::after { content: ''; display: block; height: 5px; background: red; \
               position: relative; z-index: -1 }";
    let result = assert_same_order(
        "<div id=m>one<br>two<div id=k style=\"background: gray; height: 10px\"></div>tail</div>",
        css,
    );
    let [m, k] = ["m", "k"].map(|id| by_id(&result, id));
    let page = result.pages().next().expect("a page");
    let steps = walker_steps(&page);
    assert_eq!(steps[step_at(&result, Step::Box(k)) - 1], Step::Text(m));
    // The block covers the `::after` drawn over it.
    let result = lay_out(
        "<div id=m>one<br>two\
         <div style=\"background: gray; height: 40px; margin-bottom: -40px\"></div></div>",
        css,
    );
    assert_eq!(pixels_of(&render_first_page(&result), [255, 0, 0]), 0);
}

/// The negative content inside a translucent inline element stays in the
/// element's group, a stacking context (CSS Color 4 §3.3): the group paints
/// above the paragraph's block, its opacity applied once, also when nested
/// in another group.
#[test]
fn negative_content_in_inline_opacity_groups_stays_in_the_group() {
    let body = |outer: &str, inner: &str| {
        format!(
            "<div style=\"color: black\">AA<span style=\"opacity: {outer}\">C\
             <span style=\"opacity: {inner}\">\
             <span style=\"position: relative; z-index: -1; color: red\">BB</span></span>C</span>\
             <div style=\"background: blue; height: 30px; margin-top: -20px\"></div></div>"
        )
    };
    // Red at the group's opacity over the blue block: 128 for one half,
    // 64 for two nested halves, nothing for a transparent group.
    for (outer, inner, red) in [("0.5", "1", 128), ("0.5", "0.5", 64), ("0", "1", 0)] {
        let result = lay_out(&body(outer, inner), "");
        let pixels = render_first_page(&result);
        let over_blue = pixels_of(&pixels, [red, 0, 255 - red]);
        if red == 0 {
            assert_eq!(over_blue, 6632, "{outer} {inner}");
        } else {
            assert_eq!(over_blue, 200, "{outer} {inner}");
        }
        // Both orders paint the block first: the public order lists the
        // group, with its text, after it; the native trace, which records
        // a paragraph's text once, lists that text after it.
        let page = result.pages().next().expect("a page");
        for steps in [api_steps(&page), walker_steps(&page)] {
            let block = steps
                .iter()
                .rposition(|step| matches!(step, Step::Box(_)))
                .expect("the block");
            assert!(
                steps[..block]
                    .iter()
                    .all(|step| !matches!(step, Step::Text(_) | Step::PushOpacity)),
                "{outer} {inner}: {}",
                describe(&page, &steps)
            );
        }
        let api = api_steps(&page);
        let push = api
            .iter()
            .position(|step| *step == Step::PushOpacity)
            .expect("a group");
        assert!(
            matches!(api[push + 1], Step::Text(_)),
            "{}",
            describe(&page, &api)
        );
    }
}

#[test]
fn z_indexed_spans_in_inline_stacking_contexts_paint_in_level_order() {
    // The earlier span has the higher level, so it covers the later one
    // where they overlap, inside an enclosing inline stacking context that
    // paints as a group.
    for outer in [
        "opacity: 0.5",
        "position: relative; z-index: -1",
        "position: relative; z-index: 0",
        "position: relative; z-index: 3",
    ] {
        let result = lay_out(
            &format!(
                "<div><span style=\"{outer}\">\
                 <span id=a style=\"position: relative; z-index: 1; color: red\">AA</span>\
                 <span id=b style=\"position: relative; z-index: -1; left: -10px; color: lime\">BB</span>\
                 </span></div>"
            ),
            "",
        );
        let pixels = render_first_page(&result);
        let reddish = pixels
            .chunks_exact(4)
            .filter(|p| p[0] > p[1] && p[0] > p[2])
            .count();
        let greenish = pixels
            .chunks_exact(4)
            .filter(|p| p[1] > p[0] && p[1] > p[2])
            .count();
        assert_eq!((reddish, greenish), (200, 100), "{outer}");
        // The public order lists the later span's text first.
        let page = result.pages().next().expect("a page");
        let (document, _, _, _) = page.paint_inputs();
        let texts: Vec<_> = page
            .paint_order()
            .into_iter()
            .filter_map(|event| match event {
                PaintEvent::Text(fragment) => document.parent_of(node_index(fragment.node())),
                _ => None,
            })
            .collect();
        assert_eq!(texts, [by_id(&result, "b"), by_id(&result, "a")], "{outer}");
    }
}

#[test]
fn a_z_indexed_span_paints_over_the_later_text_of_its_paragraph() {
    // The positioned span forms a stacking context, which paints after the
    // paragraph's other inline content, so it covers the later span that
    // overlaps it.
    let result = lay_out(
        "<div><span id=a style=\"position: relative; z-index: 0; color: red\">AA</span>\
         <span id=b style=\"margin-left: -10px; color: lime\">BB</span></div>",
        "",
    );
    let pixels = render_first_page(&result);
    let reddish = pixels
        .chunks_exact(4)
        .filter(|p| p[0] > p[1] && p[0] > p[2])
        .count();
    let greenish = pixels
        .chunks_exact(4)
        .filter(|p| p[1] > p[0] && p[1] > p[2])
        .count();
    assert_eq!((reddish, greenish), (200, 100));
    let page = result.pages().next().expect("a page");
    let (document, _, _, _) = page.paint_inputs();
    let texts: Vec<_> = page
        .paint_order()
        .into_iter()
        .filter_map(|event| match event {
            PaintEvent::Text(fragment) => document.parent_of(node_index(fragment.node())),
            _ => None,
        })
        .collect();
    assert_eq!(texts, [by_id(&result, "b"), by_id(&result, "a")]);
}

/// The red and lime pixels of the first page.
fn red_and_lime(result: &DocumentLayout) -> (usize, usize) {
    let pixels = render_first_page(result);
    let count = |color: fn(&[u8]) -> bool| pixels.chunks_exact(4).filter(|p| color(p)).count();
    (
        count(|p| p[0] > 200 && p[1] < 50),
        count(|p| p[1] > 200 && p[0] < 50),
    )
}

/// The boxes and text owners of the first page in public paint order.
fn painted_nodes(result: &DocumentLayout) -> Vec<usize> {
    let page = result.pages().next().expect("a page");
    let (document, _, _, _) = page.paint_inputs();
    page.paint_order()
        .into_iter()
        .filter_map(|event| match event {
            PaintEvent::Box(fragment) => Some(node_index(fragment.node())),
            PaintEvent::Text(fragment) => document.parent_of(node_index(fragment.node())),
            _ => None,
        })
        .collect()
}

#[test]
fn z_indexed_inline_content_paints_by_level_among_the_boxes_after_its_paragraph() {
    // The span and the inline block form stacking contexts in the root's,
    // with a higher level than the positioned block that follows their
    // paragraph, so they cover it where it overlaps them.
    for inline in [
        "<span id=a style=\"position: relative; z-index: 2; background: red; color: red\">AAAA</span>",
        "<span id=a style=\"position: relative; z-index: 2; display: inline-block; \
         width: 40px; height: 10px; vertical-align: top; background: red\"></span>",
    ] {
        let result = assert_same_order(
            &format!(
                "<div>{inline}</div><div id=b style=\"position: relative; z-index: 1; \
                 margin-top: -10px; width: 20px; height: 10px; background: lime\"></div>"
            ),
            "",
        );
        assert_eq!(red_and_lime(&result), (400, 0), "{inline}");
        let order = painted_nodes(&result);
        let at = |id| order.iter().position(|&node| node == by_id(&result, id));
        assert!(at("b") < at("a"), "{inline}: {order:?}");
    }
}

#[test]
fn z_indexed_inline_content_keeps_tree_order_with_positioned_boxes_of_its_level() {
    // At the same level, positioned content paints in tree order: the span
    // covers the box before its paragraph, and the box after the paragraph
    // covers the span, though the paragraph's lines paint after both boxes'
    // backgrounds.
    let span = "<span id=a style=\"position: relative; z-index: 0; background: red; color: red\">AAAA</span>";
    let block = |id: &str, margin: &str| {
        format!(
            "<div id={id} style=\"position: relative; margin-top: {margin}; width: 20px; \
             height: 10px; background: lime\"></div>"
        )
    };
    let before = assert_same_order(
        &format!(
            "{}<p style=\"margin: -10px 0 0\">{span}</p>",
            block("b", "0")
        ),
        "",
    );
    assert_eq!(red_and_lime(&before), (400, 0));
    let after = assert_same_order(
        &format!("<p style=\"margin: 0\">{span}</p>{}", block("b", "-10px")),
        "",
    );
    assert_eq!(red_and_lime(&after), (200, 200));
}

#[test]
fn z_indexed_inline_content_keeps_the_clip_of_its_lines() {
    // Margins wider than the page area clip the lines to it; the span that
    // paints with the positioned boxes keeps that clip.
    let result = assert_same_order(
        "<div><span id=a style=\"position: relative; z-index: 2; background: red; \
         color: red\">AAAA</span></div><div id=b style=\"position: relative; z-index: 1; \
         margin-top: -10px; width: 20px; height: 10px; background: lime\"></div>",
        "@page { margin: 20px 80px }",
    );
    assert_eq!(red_and_lime(&result), (400, 0));
}

#[test]
fn z_indexed_inline_content_inside_a_multicol_container_stays_in_the_lines() {
    // A multicol container keeps the positioned boxes inside it in place,
    // so the inline content stays with its lines too, around a block
    // inside the span and beside an atomic inline.
    assert_same_order(
        "<div style=\"columns: 2\"><p>x<span style=\"position: relative; z-index: 1\">\
         AA<span style=\"display: block\">b</span></span></p></div>",
        "",
    );
    let result = lay_out(
        "<div style=\"columns: 2\"><p><span style=\"display: inline-block; width: 10px; \
         height: 10px; background: lime\"></span><span style=\"position: relative; \
         z-index: 1; color: red\">AA</span></p></div>",
        "",
    );
    assert_eq!(red_and_lime(&result), (200, 100));
}

#[test]
fn z_indexed_inline_content_stays_in_the_lines_beside_a_z_indexed_pseudo_element() {
    // The lines order the groups of a `::before` and a span by stack level,
    // so the higher `::before` covers the span moved over it.
    let result = assert_same_order(
        "<div id=p><span style=\"position: relative; z-index: 1; left: -20px; \
         color: lime\">AA</span></div><div style=\"position: relative; height: 10px\"></div>",
        "#p::before { content: \"AA\"; position: relative; z-index: 2; color: red }",
    );
    assert_eq!(red_and_lime(&result), (200, 0));
}

#[test]
fn z_indexed_inline_content_stays_in_the_lines_of_a_translucent_first_line() {
    // The group of the translucent first line holds the span's part on it,
    // so the span paints with the lines on both of them.
    assert_same_order(
        "<div id=p style=\"width: 60px\">x <span style=\"position: relative; \
         z-index: 1\">AAA AAAA</span></div>\
         <div style=\"position: relative; height: 10px; background: lime\"></div>",
        "#p::first-line { opacity: 0.5 }",
    );
}

#[test]
fn positioned_flex_items_keep_order_modified_order() {
    // Flex items paint in order-modified document order (CSS Flexbox 1
    // §5.4), so the earlier item placed last covers the one placed first.
    let result = assert_same_order(
        "<div style=\"display: flex\">\
         <div id=a style=\"order: 2; position: relative; left: -20px; width: 20px; \
         height: 10px; background: red\"></div>\
         <div id=b style=\"order: 1; position: relative; width: 20px; height: 10px; \
         background: lime\"></div></div>",
        "",
    );
    assert_eq!(red_and_lime(&result), (200, 0));
}

#[test]
fn z_indexed_inline_content_stays_in_the_lines_beside_an_empty_block_pseudo_element() {
    // An empty block-level `::before` has no line fragment, but its group
    // still orders by stack level with the inline block's in the lines. The
    // pixels show it; the native trace records the box of a block-level
    // pseudo-element with the lines at another step than the public list.
    let result = lay_out(
        "<div id=p><span style=\"display: inline-block; position: relative; z-index: 1; \
         top: -10px; width: 20px; height: 10px; background: lime\"></span></div>\
         <div style=\"position: relative; height: 10px\"></div>",
        "#p::before { content: \"\"; display: block; position: relative; z-index: 2; \
         width: 20px; height: 10px; background: red }",
    );
    assert_eq!(red_and_lime(&result), (200, 0));
}

#[test]
fn z_indexed_inline_content_holding_a_block_stays_in_the_lines() {
    // The block inside the span paints with the paragraph's blocks, which
    // the span's group does not carry, so the span's text stays in the lines
    // with it, before the later positioned box.
    let result = assert_same_order(
        "<div id=p><span style=\"position: relative; z-index: 2\">A\
         <span style=\"display: block\">b</span></span></div>\
         <div id=b style=\"position: relative; z-index: 1; height: 10px\"></div>",
        "",
    );
    let [p, b] = ["p", "b"].map(|id| by_id(&result, id));
    assert!(step_at(&result, Step::Text(p)) < step_at(&result, Step::Box(b)));
}

/// A box that is not visible lists no decoration of its own in either order,
/// while a visible box inside it does. The row stays `hidden`: a collapsed
/// row takes its own path through both lists. A replaced element with a table
/// display that is not visible paints nothing in either order.
#[test]
fn boxes_that_are_not_visible_keep_native_and_public_order() {
    for keyword in ["hidden", "collapse"] {
        let result = assert_same_order(
            &format!(
                "<div id=a style='visibility:{keyword};background:red'>\
                 <div id=b style='visibility:visible;background:blue'>x</div></div>\
                 <table><tr id=r style='visibility:hidden;background:red'>\
                 <td id=c>y</td></tr></table>\
                 <svg id=s width='20' height='10' \
                 style='display:table;visibility:{keyword};background:red'>\
                 <rect width='10' height='10' visibility='visible'/></svg>"
            ),
            "",
        );
        let page = result.pages().next().expect("a page");
        let boxes: Vec<usize> = page
            .paint_order()
            .into_iter()
            .filter_map(|event| match event {
                PaintEvent::Box(fragment) => Some(node_index(fragment.node())),
                _ => None,
            })
            .collect();
        for hidden in ["a", "r", "c", "s"] {
            assert!(!boxes.contains(&by_id(&result, hidden)), "{hidden}");
        }
        assert!(boxes.contains(&by_id(&result, "b")));
    }
}

#[test]
fn hidden_table_overflow_scopes_keep_only_painting_content() {
    for visibility in ["hidden", "collapse"] {
        for display in ["block", "table"] {
            assert_same_order(
                &format!(
                    "<svg width='20' height='10' style='display:{display};visibility:{visibility}'>\
                     <rect width='10' height='10' visibility='visible'/></svg>"
                ),
                "",
            );
        }
        for child_visibility in ["hidden", "visible"] {
            assert_same_order(
                &format!(
                    "<div style='display:table;visibility:{visibility};overflow:hidden'>\
                     <div style='visibility:{child_visibility}'>x</div></div>"
                ),
                "",
            );
        }
    }
    for visibility in ["visible", "hidden"] {
        assert_same_order(
            &format!(
                "<div style='visibility:{visibility};overflow:hidden;width:20px;height:10px'></div>"
            ),
            "",
        );
    }
}

#[test]
fn fitting_column_boxes_keep_public_order_and_balanced_native_clips() {
    for display in ["grid", "table"] {
        for overflow in ["", "overflow:hidden"] {
            let body = format!(
                "<article style='column-count:2;column-gap:10px;column-fill:auto;width:170px;height:40px;{overflow}'>\
                 <div style='display:{display};height:40px;box-shadow:0 6px blue'>\
                 <div style='height:50px;background:lime'></div></div></article>"
            );
            let result = assert_same_order(&body, "body{margin:0}");
            for page in result.pages() {
                // Legacy column-height clips are native-only approximations.
                assert!(!page.paint_order().iter().any(|event| matches!(
                    event,
                    PaintEvent::PushClip(_, ClipKind::Fragmentainer)
                )));
                let mut depth = 0i32;
                for event in trace(&page) {
                    match event {
                        PaintTraceEvent::PushOverflowClip(..)
                        | PaintTraceEvent::PushFragmentainerClip(_) => depth += 1,
                        PaintTraceEvent::PopClip => depth -= 1,
                        _ => {}
                    }
                    assert!(depth >= 0);
                }
                assert_eq!(depth, 0);
            }
        }
    }
}

/// The bounding box of the `rgb` pixels of `pixels`, a 300px wide page,
/// from the page area's corner, with their count.
fn painted_area(pixels: &[u8], rgb: [u8; 3]) -> (usize, [usize; 4]) {
    let mut area = [usize::MAX, usize::MAX, 0, 0];
    let mut count = 0;
    for (index, pixel) in pixels.chunks_exact(4).enumerate() {
        if pixel[..3] == rgb {
            let (x, y) = (
                (index % 300).saturating_sub(20),
                (index / 300).saturating_sub(20),
            );
            area = [
                area[0].min(x),
                area[1].min(y),
                area[2].max(x),
                area[3].max(y),
            ];
            count += 1;
        }
    }
    (count, area)
}

/// An absolutely positioned box broken across columns, whose containing
/// block is outside an overflow clip, is not cut by the clip (CSS 2.1
/// §11.1.1), also when empty blocks without a block size carry it. The
/// areas are Chromium's, from the corner of the page area.
#[test]
fn boxes_broken_across_columns_leave_the_clips_of_blocks_inside_their_containing_block() {
    let columns = "columns:2;column-gap:0;width:200px";
    let green = "position:absolute;width:100%;height:200px;background:lime";
    for (carriers, expected) in [
        // css/css-multicol/multicol-contained-absolute.html.
        ("<div style='overflow:hidden'>", (20000, [0, 0, 199, 99])),
        ("<div>", (20000, [0, 0, 199, 99])),
        // White space and boxes that are not rendered carry nothing.
        (
            "<div style='overflow:hidden'> <i style='display:none'>x</i> ",
            (20000, [0, 0, 199, 99]),
        ),
        (
            "<div style='overflow:hidden;opacity:0.999'>",
            (20000, [0, 0, 199, 99]),
        ),
        (
            "<div style='overflow:hidden'><div style='overflow:clip'>",
            (20000, [0, 0, 199, 99]),
        ),
        // A clip of the containing block itself cuts the box.
        (
            "<div style='overflow:hidden;position:relative'>",
            (0, [usize::MAX, usize::MAX, 0, 0]),
        ),
    ] {
        let closing = "</div>".repeat(carriers.matches("<div").count());
        let result = lay_out(
            &format!(
                "<div style='margin:-8px'><div style='{columns}'>\
                 <div style='position:relative;height:200px'>{carriers}<div style='{green}'></div>{closing}</div></div></div>"
            ),
            "",
        );
        assert_eq!(
            painted_area(&render_first_page(&result), [0, 255, 0]),
            expected,
            "{carriers}"
        );
    }
    // Carrying blocks moved inline move the box with them, and a box inside
    // a monolithic scroll container stays in it.
    for (body, expected) in [
        (
            "<div style='position:relative;height:200px'><div style='overflow:hidden;margin-left:30px'>\
             <div style='position:absolute;width:50px;height:200px;background:lime'></div></div></div>",
            (10000, [30, 0, 179, 99]),
        ),
        (
            "<div style='position:relative;height:200px;padding-left:5px'><div style='margin-left:30px'>\
             <div style='overflow:hidden;margin-left:10px'>\
             <div style='position:absolute;width:20px;height:200px;background:lime'></div></div></div></div>",
            (4000, [45, 0, 164, 99]),
        ),
        (
            "<div style='position:relative;height:50px;overflow:auto'><div style='overflow:hidden'>\
             <div style='position:absolute;width:50px;height:150px;background:lime'></div></div></div>\
             <div style='height:150px'></div>",
            (2500, [0, 0, 49, 49]),
        ),
    ] {
        let result = lay_out(
            &format!("<div style='margin:-8px'><div style='{columns}'>{body}</div></div>"),
            "",
        );
        assert_eq!(
            painted_area(&render_first_page(&result), [0, 255, 0]),
            expected,
            "{body}"
        );
    }
    // A box that starts lower and narrower keeps its place in both columns.
    let result = lay_out(
        &format!(
            "<div style='margin:-8px'><div style='{columns}'><div style='position:relative;height:200px'>\
             <div style='overflow:hidden'><div style='overflow:clip'>\
             <div style='position:absolute;top:20px;left:10px;width:50px;height:160px;background:lime'></div>\
             </div></div></div></div></div>"
        ),
        "",
    );
    assert_eq!(
        painted_area(&render_first_page(&result), [0, 255, 0]),
        (8000, [10, 0, 159, 99])
    );
}

/// A fixed box inside a positioned block that clips, and an absolutely
/// positioned box inside a block that clips and forms a stacking context,
/// leave the clip when their containing block is outside it. The areas are
/// Chromium's.
#[test]
fn boxes_painted_in_the_layer_of_a_clipping_block_leave_its_clip() {
    let fixed = "position:fixed;top:30px;left:30px;width:60px;height:60px;background:lime";
    for (body, expected) in [
        (
            format!(
                "<div style='position:relative;overflow:hidden;height:20px;width:50px'><div style='{fixed}'></div></div>"
            ),
            (3600, [30, 30, 89, 89]),
        ),
        (
            format!(
                "<div style='position:relative;z-index:1;overflow:hidden;height:20px;width:50px'><div style='{fixed}'></div></div>"
            ),
            (3600, [30, 30, 89, 89]),
        ),
        (
            "<div style='position:relative;height:100px'><div style='overflow:hidden;opacity:0.999'>\
             <div style='position:absolute;width:100px;height:100px;background:lime'></div></div></div>"
                .to_string(),
            (10000, [0, 0, 99, 99]),
        ),
    ] {
        let body = format!("<div style='margin:-8px'>{body}</div>");
        let result = assert_same_order(&body, "");
        assert_eq!(
            painted_area(&render_first_page(&result), [0, 255, 0]),
            expected,
            "{body}"
        );
    }
}

/// The page-area clips around the text lines of each page, as the top and
/// bottom of each.
fn page_area_cuts(result: &DocumentLayout) -> Vec<Vec<(f32, f32)>> {
    result
        .pages()
        .map(|page| {
            let runs = page.text_runs();
            let events = page.paint_order_for_text_runs(&runs);
            events
                .windows(2)
                .filter_map(|pair| match pair {
                    [
                        PaintEvent::PushClip(clip, ClipKind::PageArea),
                        PaintEvent::TextLine(_)
                        | PaintEvent::GroupTextLine(..)
                        | PaintEvent::GeneratedBox(_),
                    ] => {
                        assert!(!clip.clip_x);
                        Some((clip.rect.y, clip.rect.y + clip.rect.height))
                    }
                    _ => None,
                })
                .collect()
        })
        .collect()
}

#[test]
fn a_line_taller_than_the_page_area_is_cut_to_it_on_each_page() {
    // The page area is 160px tall; the 200px line reaches the next page.
    let result = lay_out("<div style='font:200px/200px Ahem'>a</div><div>a</div>", "");
    let cuts = page_area_cuts(&result);
    assert!(cuts.len() >= 2, "{cuts:?}");
    assert_eq!(cuts[0].len(), 1, "{cuts:?}");
    assert!((cuts[0][0].1 - 180.0).abs() < 1e-3, "{cuts:?}");
    assert!(cuts[0][0].0 < -200.0, "{cuts:?}");
    assert_eq!(cuts[1].len(), 1, "{cuts:?}");
    assert!((cuts[1][0].0 - 20.0).abs() < 1e-3, "{cuts:?}");
    assert!(cuts[1][0].1 > 400.0, "{cuts:?}");
}

#[test]
fn lines_inside_the_page_area_are_not_cut() {
    let result = lay_out("<p>a</p><p>b</p>", "");
    assert!(page_area_cuts(&result).iter().all(Vec::is_empty));
}

#[test]
fn a_generated_box_on_a_line_taller_than_the_page_area_is_cut_with_it() {
    let result = lay_out(
        "<div id=tall style='font:200px/200px Ahem'>a</div><div>a</div>",
        "#tall::before { content: 'b'; background: blue }",
    );
    let cuts = page_area_cuts(&result);
    // The line's text and the pseudo-element's box, on each page.
    assert_eq!(cuts[0].len(), 2, "{cuts:?}");
    assert_eq!(cuts[1].len(), 2, "{cuts:?}");
}

#[test]
fn a_relative_offset_cuts_a_line_only_where_layout_moves_it() {
    // A block's relative offset moves its 150px line, at 8px, to 28px in
    // the flow, past the 160px page area: the line is cut at the page
    // area's bottom edge and goes on at the top edge of the next page.
    let result = lay_out(
        "<div style='position:relative;top:20px;font:150px/150px Ahem'>a</div>",
        "",
    );
    let cuts = page_area_cuts(&result);
    assert!(cuts.len() >= 2, "{cuts:?}");
    assert_eq!(cuts[0].len(), 1, "{cuts:?}");
    assert!((cuts[0][0].1 - 180.0).abs() < 1e-3, "{cuts:?}");
    assert_eq!(cuts[1].len(), 1, "{cuts:?}");
    assert!((cuts[1][0].0 - 20.0).abs() < 1e-3, "{cuts:?}");
    // A float's offset is only painted: its line stays on the first page
    // where layout placed it, so no page area cuts it.
    let result = lay_out(
        "<div style='float:left;position:relative;top:20px;font:150px/150px Ahem'>a</div>",
        "",
    );
    assert!(page_area_cuts(&result).iter().all(Vec::is_empty));
}
