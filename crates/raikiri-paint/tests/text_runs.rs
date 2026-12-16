//! `raikiri_html::Page::text_runs` against what this painter draws.
//!
//! Each fixture is laid out once through `raikiri_html::layout`; every page is
//! then painted into a recording scene from the same layout, and the glyph
//! positions the runs describe are compared with the recorded glyph draws.

use anyrender::Scene;
use anyrender::recording::RenderCommand;
use kurbo::Point;
use raikiri_dom::PositionedLines;
use raikiri_html::{
    DocumentLayout, FontCollectionBuilder, FragmentKind, GeneratedKind, LayoutConfig,
    LayoutOptions, LayoutStatus, NodeId, NodeKind, Page, PageDefaults, PaintTransform,
    PositionedGlyphRun, RenderFonts, RenderResources, RunSource, WarningKind, layout,
    parse_html_with_resources,
};
use raikiri_paint::paint_single_page_with_origin_and_page;
use std::collections::{HashMap, HashSet};

const AHEM: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../raikiri-dom/tests/data/text-autospace/Ahem.ttf"
));
const NOTO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../raikiri-html/tests/data/NotoSansTest-Regular.ttf"
));

const TOLERANCE: f64 = 1e-3;

fn fonts() -> RenderFonts {
    FontCollectionBuilder::new()
        .font_bytes("Ahem", AHEM.to_vec())
        .font_bytes("Noto Sans Test", NOTO.to_vec())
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

/// `(glyph id, x, y)` of every glyph the painter draws for `page`.
fn drawn(page: &Page<'_>, page_count: u32) -> Vec<(u32, f64, f64)> {
    let (document, cascade, page_box, origin) = page.paint_inputs();
    let mut scene = Scene::new();
    paint_single_page_with_origin_and_page(
        &mut scene,
        document,
        cascade,
        page_box,
        origin,
        page.index(),
        page_count,
        page.index() % 2 == 1,
    )
    .expect("paint");
    // The runs are in the coordinates inside the root's transform.
    let root = page
        .root_box()
        .and_then(|root| root.transform)
        .map_or(kurbo::Affine::IDENTITY, |t| {
            kurbo::Affine::new([t.a, t.b, t.c, t.d, t.e, t.f].map(f64::from)).inverse()
        });
    let mut out = Vec::new();
    for command in &scene.commands {
        if let RenderCommand::GlyphRun(run) = command {
            for glyph in &run.glyphs {
                let point =
                    root * run.transform * Point::new(f64::from(glyph.x), f64::from(glyph.y));
                out.push((glyph.id, point.x, point.y));
            }
        }
    }
    out
}

/// `(glyph id, x, y)` of the glyphs of `run` on the page, from its origin,
/// advances, offsets and transform.
fn expanded(run: &PositionedGlyphRun<'_>) -> Vec<(u32, f64, f64)> {
    let mut pen = run.origin;
    run.glyphs
        .iter()
        .map(|glyph| {
            let point = (pen.0 + glyph.x_offset, pen.1 + glyph.y_offset);
            let (x, y) = run
                .transform
                .map_or(point, |transform| transform.apply(point));
            if run.vertical {
                pen.1 += glyph.advance;
            } else {
                pen.0 += glyph.advance;
            }
            (glyph.id, f64::from(x), f64::from(y))
        })
        .collect()
}

/// Whether the painter draws the glyphs of `run`. Characters no font covers
/// are shaped with a stub face that has no `head` table and no outlines, so
/// their runs take space but draw nothing.
fn drawable(run: &PositionedGlyphRun<'_>) -> bool {
    use skrifa::raw::TableProvider;
    skrifa::FontRef::from_index(run.font.data.as_bytes(), run.font.index)
        .and_then(|font| font.head())
        .is_ok()
}

fn close(a: &(u32, f64, f64), b: &(u32, f64, f64)) -> bool {
    a.0 == b.0 && (a.1 - b.1).abs() < TOLERANCE && (a.2 - b.2).abs() < TOLERANCE
}

/// Every glyph of every run is drawn on its page where the run puts it, and
/// every glyph drawn inside the page's content box is in a run, unless it is
/// on a line that straddles the page boundary and belongs to another page.
fn assert_runs_match_paint(result: &DocumentLayout) -> usize {
    let mut total = 0;
    // Each page's runs, moved into the shared flow space.
    let flow: Vec<(u32, f64, f64)> = result
        .pages()
        .flat_map(|page| {
            let (_, _, _, origin) = page.paint_inputs();
            let shift = f64::from(origin) - f64::from(page.geometry().content_box.y);
            page.text_runs()
                .iter()
                .filter(|run| drawable(run))
                .flat_map(expanded)
                .map(move |(id, x, y)| (id, x, y + shift))
                .collect::<Vec<_>>()
        })
        .collect();
    for page in result.pages() {
        let runs = page.text_runs();
        let expected: Vec<_> = runs
            .iter()
            .filter(|run| drawable(run))
            .flat_map(expanded)
            .collect();
        let mut drawn = drawn(&page, result.page_count());
        for glyph in &expected {
            let found = drawn.iter().position(|other| close(glyph, other));
            let Some(found) = found else {
                panic!(
                    "page {}: glyph {glyph:?} of the runs is not drawn; drawn: {drawn:?}",
                    page.index()
                );
            };
            drawn.swap_remove(found);
        }
        // Glyphs of other pages' lines are drawn too, clipped away; only the
        // ones inside this page's content box must be accounted for.
        let content = page.geometry().content_box;
        let stray: Vec<_> = drawn
            .iter()
            .filter(|(_, _, y)| {
                *y > f64::from(content.y) && *y <= f64::from(content.y + content.height)
            })
            .filter(|glyph| {
                let (_, _, _, origin) = page.paint_inputs();
                let shift = f64::from(origin) - f64::from(content.y);
                let in_flow = (glyph.0, glyph.1, glyph.2 + shift);
                !flow.iter().any(|other| close(&in_flow, other))
            })
            .collect();
        assert!(
            stray.is_empty(),
            "page {}: drawn glyphs missing from the runs: {stray:?}",
            page.index()
        );
        total += runs.iter().map(|run| run.glyphs.len()).sum::<usize>();
    }
    total
}

/// Identifies a run by the slice of processed text it covers.
fn key(text: &str) -> (usize, usize) {
    (text.as_ptr() as usize, text.len())
}

/// For every run of every paragraph that is not repeated: its key, its
/// paragraph root, and its line index.
fn all_runs(result: &DocumentLayout) -> HashMap<(usize, usize), (usize, usize)> {
    let page = result.pages().next().expect("a page");
    let (document, cascade, _, _) = page.paint_inputs();
    let mut out = HashMap::new();
    for root in 0..document.node_count() {
        if !document
            .get_node(root)
            .is_some_and(|node| node.is_ifc_root())
        {
            continue;
        }
        let Some(lines) = PositionedLines::new(document, cascade, root, None) else {
            continue;
        };
        for line in lines.lines() {
            for run in &line.runs {
                let text = &line.line.text()[run.run.text_range()];
                out.insert(key(text), (root, line.index));
            }
        }
    }
    out
}

/// The union of the pages' runs is every run of the document once, and each
/// text run lies on a line its page's text fragment covers.
fn assert_runs_partition_the_document(result: &DocumentLayout) {
    let all = all_runs(result);
    let mut seen = HashSet::new();
    for page in result.pages() {
        let (document, _, _, _) = page.paint_inputs();
        let fragments: HashMap<NodeId, std::ops::Range<u32>> = page
            .fragments()
            .filter(|fragment| fragment.kind() == FragmentKind::Text)
            .filter_map(|fragment| Some((fragment.node(), fragment.line_range()?)))
            .collect();
        for run in page.text_runs() {
            let run_key = key(run.text);
            assert!(
                seen.insert(run_key),
                "page {}: run {:?} appears twice",
                page.index(),
                run.text
            );
            let &(root, line) = all.get(&run_key).expect("a run of the document");
            let RunSource::Text(node) = run.source else {
                continue;
            };
            // A text node of only white space has no fragment.
            if page
                .dom()
                .text(node)
                .is_some_and(|text| text.trim().is_empty())
            {
                continue;
            }
            let lines = document
                .ifc_text_lines(node.0 as usize)
                .expect("text node lines");
            assert_eq!(lines.root, root);
            let local = lines
                .lines
                .iter()
                .position(|owned| owned.line == line)
                .expect("the run's line is one of its text node's lines")
                as u32;
            let range = fragments.get(&node).expect("a text fragment on the page");
            assert!(
                range.contains(&local),
                "page {}: line {local} of {node:?} is outside {range:?}",
                page.index()
            );
        }
    }
    assert_eq!(seen.len(), all.len(), "every run appears on some page");
}

/// Byte ranges of the glyphs start at 0, never go backwards in logical order,
/// and end at the end of the run's text.
fn assert_text_ranges_cover_the_text(result: &DocumentLayout) {
    for page in result.pages() {
        for run in page.text_runs() {
            let mut ranges: Vec<_> = run.glyphs.iter().map(|g| g.text_range.clone()).collect();
            ranges.sort_by_key(|range| (range.start, range.end));
            let first = ranges.first().expect("a glyph");
            assert_eq!(first.start, 0, "{:?}", run.text);
            assert_eq!(ranges.last().expect("a glyph").end, run.text.len());
            for pair in ranges.windows(2) {
                assert!(pair[0].start == pair[1].start || pair[0].end == pair[1].start);
            }
            for range in &ranges {
                assert!(run.text.get(range.clone()).is_some());
            }
        }
    }
}

fn check(result: &DocumentLayout) -> usize {
    let glyphs = assert_runs_match_paint(result);
    assert_runs_partition_the_document(result);
    assert_text_ranges_cover_the_text(result);
    glyphs
}

fn paragraphs(count: usize, words: usize) -> String {
    (0..count)
        .map(|i| format!("<p>{}</p>", vec![format!("w{i}x"); words].join(" ")))
        .collect()
}

#[test]
fn single_page_paragraphs_match_paint() {
    let result = lay_out(&paragraphs(3, 4), "");
    assert_eq!(result.page_count(), 1);
    assert!(check(&result) > 0);
}

#[test]
fn overflowing_paragraphs_match_paint_on_every_page() {
    let result = lay_out(&paragraphs(12, 30), "");
    assert!(result.page_count() >= 3, "{} pages", result.page_count());
    check(&result);
    for page in result.pages() {
        assert!(!page.text_runs().is_empty(), "page {}", page.index());
    }
}

#[test]
fn forced_page_breaks_match_paint() {
    let result = lay_out(
        "<p>first page</p><p style=\"break-before:page\">second page</p>\
         <p style=\"break-before:page\">third page</p>",
        "",
    );
    assert_eq!(result.page_count(), 3);
    check(&result);
    let texts: Vec<Vec<&str>> = result
        .pages()
        .map(|page| page.text_runs().iter().map(|run| run.text).collect())
        .collect();
    assert_eq!(texts[1].concat().trim(), "second page");
}

#[test]
fn mixed_inline_styles_match_paint_and_carry_their_colors() {
    let result = lay_out(
        "<p>plain <b>bold</b> <span style=\"color: rgb(0, 128, 0)\">green</span> \
         <i>italic</i></p>",
        "",
    );
    check(&result);
    let page = result.pages().next().expect("page");
    let runs = page.text_runs();
    for run in &runs {
        let RunSource::Text(node) = run.source else {
            panic!("only text runs expected");
        };
        assert_eq!(run.color, page.computed(node).expect("computed").color);
    }
    let green = runs
        .iter()
        .find(|run| run.text == "green")
        .expect("the green run");
    assert_eq!((green.color.r, green.color.g, green.color.b), (0, 128, 0));
    let bold = runs
        .iter()
        .find(|run| run.text == "bold")
        .expect("the bold run");
    // Ahem has no bold face; the painter emboldens it.
    assert!(bold.synthesis.embolden);
    let ids: HashSet<_> = runs.iter().map(|run| run.font.id).collect();
    assert_eq!(ids.len(), 1, "every run is in the Ahem face");
    assert_eq!(runs[0].font.data.as_bytes(), AHEM);
    assert_eq!((*runs[0].font.data.to_arc()).as_ref(), AHEM);
}

#[test]
fn generated_content_runs_match_paint_with_the_pseudo_element_color() {
    let result = lay_out(
        "<p id=\"p\">body text</p>",
        "#p::before { content: \"before \"; color: rgb(0, 0, 255) } \
         #p::after { content: \" after\"; color: rgb(255, 0, 0) }",
    );
    check(&result);
    let page = result.pages().next().expect("page");
    let runs = page.text_runs();
    let generated = runs
        .iter()
        .find(|run| matches!(run.source, RunSource::Generated(_, GeneratedKind::Before)))
        .expect("a ::before run");
    assert_eq!(generated.text.trim(), "before");
    let RunSource::Generated(element, _) = generated.source else {
        unreachable!();
    };
    assert_eq!(page.dom().attr(element, "id"), Some("p"));
    assert_eq!(
        (generated.color.r, generated.color.g, generated.color.b),
        (0, 0, 255)
    );
    let after = runs
        .iter()
        .find(|run| matches!(run.source, RunSource::Generated(_, GeneratedKind::After)))
        .expect("an ::after run");
    assert_eq!(after.text.trim(), "after");
    assert_eq!((after.color.r, after.color.g, after.color.b), (255, 0, 0));
    let text = runs
        .iter()
        .find(|run| matches!(run.source, RunSource::Text(_)))
        .expect("a text run");
    assert_eq!((text.color.r, text.color.g, text.color.b), (0, 0, 0));
}

#[test]
fn body_margin_runs_match_paint() {
    let result = lay_out(
        &format!("{}<div><p>nested paragraph</p></div>", paragraphs(8, 20)),
        "body { margin: 20px }",
    );
    assert!(result.page_count() >= 2);
    check(&result);
}

#[test]
fn body_text_with_a_margin_matches_paint() {
    let result = lay_out("text directly in the body", "body { margin: 20px }");
    assert!(check(&result) > 0);
    let page = result.pages().next().expect("page");
    let content = page.geometry().content_box;
    assert_eq!(page.text_runs()[0].origin.0, content.x + 20.0);
}

/// The box fragment of the element with id `id` on the first page.
fn box_rect(result: &DocumentLayout, id: &str) -> raikiri_html::PaintRect {
    let page = result.pages().next().expect("page");
    let node = by_id(&page, id);
    let fragment = page
        .fragments()
        .find(|fragment| fragment.node() == node && fragment.kind() == FragmentKind::Box)
        .unwrap_or_else(|| panic!("no box fragment for {id}"));
    assert_eq!(fragment.paint_rect(), fragment.rect());
    fragment.rect()
}

#[test]
fn ua_body_margin_places_block_content_like_the_painter() {
    let result = lay_out(
        "<p id='p'>para</p><div id='full' style='width: 100%; height: 5px'></div>",
        "p { margin: 0 }",
    );
    assert!(check(&result) > 0);
    let page = result.pages().next().expect("page");
    let content = page.geometry().content_box;
    let p = box_rect(&result, "p");
    assert_eq!((p.x, p.width), (content.x + 8.0, content.width - 16.0));
    let full = box_rect(&result, "full");
    assert_eq!(
        (full.x, full.width),
        (content.x + 8.0, content.width - 16.0)
    );
    assert_eq!(page.text_runs()[0].origin.0, content.x + 8.0);
}

#[test]
fn ua_body_margin_places_direct_body_text_with_or_without_a_background() {
    for css in ["", "body { background-color: rgb(255, 255, 0) }"] {
        let result = lay_out("text directly in the body", css);
        assert!(check(&result) > 0);
        let page = result.pages().next().expect("page");
        let content = page.geometry().content_box;
        assert_eq!(page.text_runs()[0].origin.0, content.x + 8.0, "{css:?}");
    }
}

#[test]
fn zero_and_percentage_body_margins_place_content_like_the_painter() {
    for (css, margin) in [("body { margin: 0 }", 0.0), ("body { margin: 0 10% }", 0.1)] {
        let result = lay_out("<p id='p'>para</p>", css);
        assert!(check(&result) > 0);
        let page = result.pages().next().expect("page");
        let content = page.geometry().content_box;
        let inset = content.width * margin;
        let p = box_rect(&result, "p");
        assert!((p.x - (content.x + inset)).abs() < 1e-3, "{css}: {p:?}");
        assert!(
            (p.width - (content.width - 2.0 * inset)).abs() < 1e-3,
            "{css}: {p:?}"
        );
        assert!((page.text_runs()[0].origin.0 - p.x).abs() < 1e-3, "{css}");
    }
}

#[test]
fn right_to_left_body_margin_keeps_content_off_the_right_edge() {
    let result = lay_out(
        "<div id='box' style='width: 50px; height: 5px'></div><p>\u{5d0}\u{5d1}</p>",
        "body { direction: rtl; margin: 0 20px 0 4px }",
    );
    assert!(check(&result) > 0);
    let page = result.pages().next().expect("page");
    let content = page.geometry().content_box;
    let right = content.x + content.width - 20.0;
    let block = box_rect(&result, "box");
    assert_eq!(block.x + block.width, right);
    let run = &page.text_runs()[0];
    assert!((run.origin.0 + run.advance - right).abs() < 1e-3, "{run:?}");
}

#[test]
fn right_to_left_runs_match_paint_left_to_right() {
    let result = lay_out(
        "<p dir=\"rtl\">\u{5d0}\u{5d1}\u{5d2} \u{5d3}\u{5d4} abc</p>",
        "",
    );
    check(&result);
    let page = result.pages().next().expect("page");
    for run in page.text_runs() {
        // Every glyph has a 1em advance (Ahem's, or the stub face's for the
        // Hebrew letters no font covers), so glyphs listed left to right sit
        // exactly at their accumulated advances.
        for glyph in &run.glyphs {
            assert!(glyph.x_offset.abs() < 1e-3, "{run:?}");
        }
    }
}

#[test]
fn proportional_font_runs_match_paint() {
    let result = lay_out(
        &paragraphs(6, 25),
        "p { font-family: 'Noto Sans Test'; font-size: 13px; line-height: 17px }",
    );
    check(&result);
}

/// A line taller than the page area is drawn on every page it reaches, so
/// each of those pages lists its runs. Below other content, the line starts
/// the next page, so the first page has none of its runs.
#[test]
fn a_line_taller_than_the_page_is_in_the_runs_of_every_page_it_reaches() {
    let result = lay_out(
        "<p>before</p><p style=\"line-height: 250px; margin: 0\">tall</p><p>after</p>",
        "",
    );
    assert_eq!(result.page_count(), 3);
    for page in result.pages() {
        let tall = page
            .text_runs()
            .iter()
            .filter(|run| run.text == "tall")
            .count();
        let expected = usize::from(page.index() > 0);
        assert_eq!(tall, expected, "page {}", page.index());
    }
    assert!(assert_runs_match_paint(&result) > 0);
}

/// A line taller than a short first page also reaches into a following,
/// taller page, which draws it and so lists its runs.
#[test]
fn a_line_taller_than_a_short_first_page_is_in_the_runs_of_the_next_page() {
    let result = lay_out(
        "<p style=\"line-height: 80px; margin: 0\">tall</p><p>after</p>",
        "@page :first { size: 300px 100px } body { margin: 0 }",
    );
    assert_eq!(result.page_count(), 2);
    for page in result.pages() {
        let tall = page
            .text_runs()
            .iter()
            .filter(|run| run.text == "tall")
            .count();
        assert_eq!(tall, 1, "page {}", page.index());
    }
    assert!(assert_runs_match_paint(&result) > 0);
}

#[test]
fn repeated_paragraphs_appear_on_every_page() {
    let result = lay_out(
        &format!(
            "<div style=\"position: fixed; top: 5px; left: 7px\">header</div>{}",
            paragraphs(10, 30)
        ),
        "",
    );
    assert!(result.page_count() >= 2);
    for page in result.pages() {
        let headers = page
            .text_runs()
            .into_iter()
            .filter(|run| run.text == "header")
            .count();
        assert_eq!(headers, 1, "page {}", page.index());
    }
    assert_runs_match_paint(&result);
}

/// The text node ids under the element with `id`.
fn text_nodes(page: &Page<'_>, id: &str) -> HashSet<NodeId> {
    fn find(dom: &raikiri_html::DomView<'_>, node: NodeId, id: &str) -> Option<NodeId> {
        if dom.attr(node, "id") == Some(id) {
            return Some(node);
        }
        dom.children(node).find_map(|child| find(dom, child, id))
    }
    fn collect(dom: &raikiri_html::DomView<'_>, node: NodeId, out: &mut HashSet<NodeId>) {
        if dom.kind(node) == Some(NodeKind::Text) {
            out.insert(node);
        }
        for child in dom.children(node) {
            collect(dom, child, out);
        }
    }
    let dom = page.dom();
    let root = find(&dom, dom.root(), id).expect("element");
    let mut out = HashSet::new();
    collect(&dom, root, &mut out);
    out
}

fn assert_omitted(body: &str, css: &str, id: &str) {
    let result = lay_out(body, css);
    let page = result.pages().next().expect("page");
    let omitted = text_nodes(&page, id);
    assert!(!omitted.is_empty());
    for page in result.pages() {
        for run in page.text_runs() {
            if let RunSource::Text(node) = run.source {
                assert!(!omitted.contains(&node), "{:?} was reported", run.text);
            }
        }
    }
    assert!(
        page.text_runs().iter().any(|run| run.text.contains("kept")),
        "the other paragraph keeps its runs"
    );
    let warnings: Vec<_> = result
        .warnings()
        .iter()
        .filter(|warning| matches!(warning.kind, WarningKind::TextRunsOmitted))
        .collect();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    let root = warnings[0].node_id.expect("the paragraph root");
    let dom = page.dom();
    assert!(
        dom.attr(root, "id") == Some(id) || omitted.iter().any(|&n| dom.parent(n) == Some(root))
    );
}

#[test]
fn a_vertical_document_has_runs_on_every_page() {
    let paragraphs = vec!["<p>vertical words fill many lines here</p>"; 30].join("");
    let result = lay_out(&paragraphs, "html { writing-mode: vertical-rl }");
    assert!(result.page_count() > 2);
    for page in result.pages() {
        assert!(!page.text_runs().is_empty(), "page {}", page.index());
    }
    assert!(assert_runs_match_paint(&result) > 0);
    assert_runs_partition_the_document(&result);
}

#[test]
fn vertical_margin_box_runs_match_paint() {
    for mode in ["vertical-rl", "sideways-lr"] {
        for orientation in ["mixed", "upright"] {
            let result = lay_out(
                "<p>kept</p>",
                &format!(
                    "@page {{ @left-middle {{ content: 'Ab cd'; font: 10px/10px Ahem; \
                     writing-mode: {mode}; text-orientation: {orientation} }} }}"
                ),
            );
            let page = result.pages().next().expect("a page");
            let runs: Vec<_> = page
                .margin_boxes()
                .iter()
                .flat_map(|margin_box| margin_box.text_runs())
                .map(|run| (run.vertical, run.glyph_transform.is_some(), expanded(&run)))
                .collect();
            assert!(
                !runs.is_empty() && runs.iter().all(|run| run.0),
                "{mode} {orientation}"
            );
            assert_eq!(
                runs.iter().any(|run| run.1),
                orientation == "mixed" || mode == "sideways-lr"
            );
            let drawn = drawn(&page, result.page_count());
            for glyph in runs.iter().flat_map(|run| &run.2) {
                assert!(
                    drawn.iter().any(|other| close(glyph, other)),
                    "{mode} {orientation}: {glyph:?} is not drawn: {drawn:?}"
                );
            }
        }
    }
}

/// The outline transforms of the glyphs the painter draws for `page`, by
/// glyph id, apart from the identity.
fn drawn_glyph_transforms(page: &Page<'_>, page_count: u32) -> Vec<(u32, [f64; 4])> {
    let (document, cascade, page_box, origin) = page.paint_inputs();
    let mut scene = Scene::new();
    paint_single_page_with_origin_and_page(
        &mut scene,
        document,
        cascade,
        page_box,
        origin,
        page.index(),
        page_count,
        page.index() % 2 == 1,
    )
    .expect("paint");
    let mut out = Vec::new();
    for command in &scene.commands {
        if let RenderCommand::GlyphRun(run) = command
            && let Some(transform) = run.glyph_transform
        {
            let [a, b, c, d, _, _] = transform.as_coeffs();
            out.extend(run.glyphs.iter().map(|glyph| (glyph.id, [a, b, c, d])));
        }
    }
    out
}

/// Every glyph of a run with a glyph transform is drawn turned by it, and
/// every turned glyph the painter draws is in such a run.
fn assert_glyph_transforms_match_paint(result: &DocumentLayout) -> usize {
    let mut turned = 0;
    for page in result.pages() {
        let mut expected: Vec<(u32, [f64; 4])> = page
            .text_runs()
            .iter()
            .filter(|run| drawable(run))
            .filter_map(|run| {
                let t = run.glyph_transform?;
                let coeffs = [t.a, t.b, t.c, t.d].map(f64::from);
                Some(run.glyphs.iter().map(move |glyph| (glyph.id, coeffs)))
            })
            .flatten()
            .collect();
        let mut drawn = drawn_glyph_transforms(&page, result.page_count());
        expected.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
        drawn.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
        assert_eq!(expected.len(), drawn.len(), "page {}", page.index());
        for (expected, drawn) in expected.iter().zip(&drawn) {
            assert_eq!(expected.0, drawn.0);
            assert!(
                expected
                    .1
                    .iter()
                    .zip(drawn.1)
                    .all(|(a, b)| (a - b).abs() < TOLERANCE),
                "page {}: {expected:?} drawn as {drawn:?}",
                page.index()
            );
        }
        turned += expected.len();
    }
    turned
}

#[test]
fn vertical_paragraphs_match_paint() {
    for mode in ["vertical-rl", "vertical-lr", "sideways-rl", "sideways-lr"] {
        for orientation in ["mixed", "upright", "sideways"] {
            for direction in ["ltr", "rtl"] {
                let result = lay_out(
                    &format!(
                        "<p>kept</p><div style=\"writing-mode: {mode}; text-orientation: \
                         {orientation}; direction: {direction}; height: 60px\"><p>vertical \
                         <span style=\"font-family: 'Noto Sans Test'\">text</span> lines \
                         <b style=\"position: relative; top: 2px\">moved</b></p></div>"
                    ),
                    "",
                );
                assert!(
                    !result
                        .warnings()
                        .iter()
                        .any(|warning| matches!(warning.kind, WarningKind::TextRunsOmitted))
                );
                assert!(
                    assert_runs_match_paint(&result) > 10,
                    "{mode} {orientation} {direction}"
                );
                let turned = assert_glyph_transforms_match_paint(&result);
                // Sideways text is turned; upright text is not.
                assert_eq!(
                    turned > 0,
                    orientation != "upright" || mode.starts_with("sideways")
                );
                let runs: Vec<_> = result.pages().flat_map(|page| page.text_runs()).collect();
                assert!(runs.iter().all(|run| run.vertical || run.text == "kept"));
            }
        }
    }
}

#[test]
fn multicol_paragraphs_match_native_glyph_placements() {
    let result = lay_out(
        &format!(
            "<p>kept</p><div id=\"m\" style=\"columns: 2; height: 40px\">{}</div>",
            vec!["word"; 40].join(" ")
        ),
        "",
    );
    assert!(
        !result
            .warnings()
            .iter()
            .any(|warning| matches!(warning.kind, WarningKind::TextRunsOmitted))
    );
    assert!(assert_runs_match_paint(&result) > 0);
}

#[test]
fn transformed_text_matches_paint() {
    assert_cases_match_paint(&[
        (
            "<p>kept</p><div style=\"transform: translateX(5px) rotate(10deg)\"><p>moved</p></div>",
            "",
        ),
        (
            "<div style=\"transform: scale(1.5, 0.5); transform-origin: 10px 20%\"><p>scaled</p></div>",
            "",
        ),
        (
            "<div style=\"transform: skewX(12deg) skewY(5deg)\"><p>a <span>skewed</span> b</p></div>",
            "",
        ),
        (
            "<div style=\"transform: matrix(0.8, 0.3, -0.2, 1.1, 7, 3)\"><p>matrix</p></div>",
            "",
        ),
        // Transforms and offsets nest: the inner transform turns about the
        // inner box after the outer offsets moved it.
        (
            "<div style=\"transform: translate(3.3px, 4px)\"><div style=\"position: relative; \
             left: 2.5px; transform: rotate(-20deg)\"><div style=\"float: left; position: relative; \
             top: 3px; transform: scale(0.75) rotate(30deg)\">turned</div></div></div>",
            "",
        ),
        (
            "<ul style=\"transform: rotate(5deg)\"><li>item</li></ul>",
            "",
        ),
        // A repeated table header turns about its own copy on each page.
        (
            "<table><thead><tr><th style=\"transform: rotate(10deg)\">head</th></tr></thead>\
             <tbody><tr><td style=\"height: 1500px\">body</td></tr></tbody></table>",
            "",
        ),
        (
            "<p>a <span style=\"display: inline-block; transform: rotate(45deg)\">box</span> b</p>",
            "",
        ),
        // An atomic pseudo-element turns its text about its own box, inside
        // the transforms around it.
        (
            "<p id=\"p\">text</p>",
            "#p::before { content: \"before\"; display: inline-block; \
             transform: rotate(20deg) translate(3px, 2px) } \
             #p::after { content: \"after\"; display: inline-block; position: relative; \
             left: 4px; opacity: 0.5; transform: scale(1.5); transform-origin: 0 100% }",
        ),
        (
            "<div style=\"transform: rotate(-7deg)\"><p id=\"p\">a <span>b</span></p></div>",
            "#p span::after { content: \"x\"; display: inline-block; transform: skewX(15deg) }",
        ),
        // A box broken across pages turns about its box on each page.
        (
            &format!(
                "<div style=\"transform: rotate(3deg)\">{}</div>",
                paragraphs(12, 6)
            ),
            "",
        ),
        // The painter moves a multi-column container with its column clips.
        (
            &format!(
                "<p>kept</p><div style=\"columns: 2; height: 40px; transform: rotate(4deg)\">\
                 <p>{}</p></div>",
                vec!["word"; 40].join(" ")
            ),
            "",
        ),
        (
            "<p>kept</p><div style=\"overflow: hidden; height: 30px; transform: rotate(8deg)\">\
             <p>a</p></div>",
            "",
        ),
    ]);
}

#[test]
fn singularly_transformed_paragraphs_have_no_runs_and_a_warning() {
    assert_omitted(
        "<p>kept</p><div style=\"transform: scale(0)\"><p id=\"t\">gone</p></div>",
        "",
        "t",
    );
}

#[test]
fn turned_paragraphs_in_columns_have_no_runs_and_a_warning() {
    assert_omitted(
        &format!(
            "<p>kept</p><div style=\"columns: 2; height: 40px\">\
             <div style=\"transform: rotate(10deg)\"><p id=\"t\">{}</p></div></div>",
            vec!["word"; 40].join(" ")
        ),
        "",
        "t",
    );
}

#[test]
fn fixed_boxes_placed_by_other_insets_have_no_runs_and_a_warning() {
    // The painter does not resolve percentage insets.
    assert_omitted(
        "<p>kept</p><div id=\"f\" style=\"position: fixed; bottom: 5%; right: 7px\">moved</div>",
        "",
        "f",
    );
    // Nor auto insets: it pins the box to the page area's corner instead of
    // the static position.
    assert_omitted(
        "<p>kept</p><div id=\"f\" style=\"position: fixed; left: 5px\">moved</div>",
        "",
        "f",
    );
}

#[test]
fn fixed_boxes_placed_by_right_and_bottom_match_paint() {
    assert_cases_match_paint(&[
        (
            &format!(
                "<p>kept</p><div style=\"position: fixed; bottom: 5px; right: 7px\">moved</div>{}",
                paragraphs(12, 6)
            ),
            "",
        ),
        (
            &format!(
                "<div style=\"margin-left: 30px\"><div>\
                 <div style=\"position: fixed; bottom: 5px; right: 7px\">moved</div></div></div>{}",
                paragraphs(12, 6)
            ),
            "",
        ),
    ]);
}

#[test]
fn nested_column_paragraphs_match_paint() {
    let result = lay_out(
        &format!(
            "<p>kept</p><div style=\"columns: 2\"><div style=\"columns: 2\">\
             <p id=\"n\">{}</p></div></div>",
            vec!["word"; 30].join(" ")
        ),
        "",
    );
    assert!(
        !result
            .warnings()
            .iter()
            .any(|warning| matches!(warning.kind, WarningKind::TextRunsOmitted))
    );
    // Both inner columns of the paragraph are reported, where paint draws them.
    assert!(assert_runs_match_paint(&result) > 0);
    let nested = text_nodes(&result.pages().next().expect("page"), "n");
    let words: usize = result
        .pages()
        .flat_map(|page| page.text_runs())
        .filter(|run| matches!(run.source, RunSource::Text(node) if nested.contains(&node)))
        .map(|run| run.text.split_whitespace().count())
        .sum();
    assert_eq!(words, 30, "every word is reported once");
}

#[test]
fn the_own_text_of_a_nested_column_container_matches_paint() {
    // The text sits in the inner container itself, so each of its lines
    // belongs to one of the inner columns whichever outer column the
    // container is placed in.
    for outer in ["", "height: 60px; column-fill: auto;"] {
        let result = lay_out(
            &format!(
                "<p>kept</p><div style=\"columns: 2; {outer}\"><div id=\"n\" style=\"columns: 2\">{}</div></div>",
                vec!["word"; 30].join(" ")
            ),
            "",
        );
        assert!(
            !result
                .warnings()
                .iter()
                .any(|warning| matches!(warning.kind, WarningKind::TextRunsOmitted))
        );
        assert!(assert_runs_match_paint(&result) > 0);
        let nested = text_nodes(&result.pages().next().expect("page"), "n");
        let words: usize = result
            .pages()
            .flat_map(|page| page.text_runs())
            .filter(|run| matches!(run.source, RunSource::Text(node) if nested.contains(&node)))
            .map(|run| run.text.split_whitespace().count())
            .sum();
        assert_eq!(words, 30, "every word is reported once ({outer})");
    }
}

#[test]
fn a_nested_container_continued_in_later_outer_columns_matches_paint() {
    let result = lay_out(
        &format!(
            "<div style=\"columns: 2; column-fill: auto; height: 50px\">\
             <p>kept</p><div style=\"columns: 2\"><p id=\"n\">{}</p></div></div>",
            vec!["word"; 15].join(" ")
        ),
        "p { margin: 0 }",
    );
    assert!(
        !result
            .warnings()
            .iter()
            .any(|warning| matches!(warning.kind, WarningKind::TextRunsOmitted))
    );
    // The paragraph's lines in the second outer column are reported where
    // paint draws them.
    assert!(assert_runs_match_paint(&result) > 0);
    let page = result.pages().next().expect("page");
    let nested = text_nodes(&page, "n");
    let runs: Vec<_> = result
        .pages()
        .flat_map(|page| page.text_runs())
        .filter(|run| matches!(run.source, RunSource::Text(node) if nested.contains(&node)))
        .collect();
    let words: usize = runs
        .iter()
        .map(|run| run.text.split_whitespace().count())
        .sum();
    assert_eq!(words, 15, "every word is reported once");
    // Every baseline sits inside the 50px tall outer columns, which start
    // below the 20px page margin and the 8px body margin, and the paragraph
    // reaches the second outer column.
    assert!(runs.iter().all(|run| run.origin.1 < 78.0));
    assert!(runs.iter().any(|run| run.origin.0 > 150.0));
}

#[test]
fn hyphenated_lines_match_paint() {
    let result = lay_out(
        "<p style=\"width: 60px; hyphens: manual\">aaaa\u{ad}bbbb\u{ad}cccc dd\u{ad}ee</p>",
        "",
    );
    check(&result);
    let page = result.pages().next().expect("page");
    assert!(
        page.text_runs()
            .iter()
            .any(|run| run.text.contains('\u{ad}'))
    );
}

#[test]
fn hidden_text_is_neither_painted_nor_reported() {
    let result = lay_out(
        "<p>shown</p><p style='visibility:hidden'>secret</p>\
         <p style='visibility:collapse'>folded</p>\
         <p style='visibility:hidden'><span style='visibility:visible'>seen</span></p>",
        "",
    );
    let page = result.pages().next().unwrap();
    let texts: Vec<&str> = page.text_runs().iter().map(|run| run.text).collect();
    assert_eq!(texts, ["shown", "seen"]);
    // Painted glyphs equal the reported ones: "shown" and "seen".
    assert_eq!(check(&result), 9);
}

/// The node whose `id` attribute is `id`.
fn by_id(page: &Page<'_>, id: &str) -> NodeId {
    let dom = page.dom();
    let mut stack = vec![dom.root()];
    while let Some(node) = stack.pop() {
        if dom.attr(node, "id") == Some(id) {
            return node;
        }
        stack.extend(dom.children(node));
    }
    panic!("no element with id {id}");
}

/// Bounding boxes `(x, y, width, height)` of every fill the painter draws.
fn filled(page: &Page<'_>, page_count: u32) -> Vec<(f64, f64, f64, f64)> {
    let (document, cascade, page_box, origin) = page.paint_inputs();
    let mut scene = Scene::new();
    paint_single_page_with_origin_and_page(
        &mut scene,
        document,
        cascade,
        page_box,
        origin,
        page.index(),
        page_count,
        page.index() % 2 == 1,
    )
    .expect("paint");
    scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::Fill(fill) => {
                let bounds = kurbo::Shape::bounding_box(&(fill.transform * fill.shape.clone()));
                Some((bounds.x0, bounds.y0, bounds.width(), bounds.height()))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn paint_rects_follow_the_body_margin_like_the_painter() {
    let result = lay_out(
        "<p id='flow'>flow</p>\
         <div id='abs' style='position: absolute; top: 120px; left: 30px; width: 50px; height: 12px; \
          background-color: rgb(255, 0, 0)'></div>",
        "body { margin: 20px } \
         p { margin: 0; width: 120px; height: 10px; padding: 4px; background-color: rgb(0, 0, 255) }",
    );
    let page = result.pages().next().unwrap();
    let fragment = |id: &str| {
        let node = by_id(&page, id);
        page.fragments()
            .find(|fragment| fragment.node() == node && fragment.kind() == FragmentKind::Box)
            .unwrap_or_else(|| panic!("no box fragment for {id}"))
    };
    let body = page
        .fragments()
        .find(|fragment| {
            fragment.kind() == FragmentKind::Box
                && page.dom().local_name(fragment.node()) == Some("body")
        })
        .expect("body fragment");
    let flow = fragment("flow");
    let abs = fragment("abs");

    // Layout already places the in-flow child inside the body's left margin,
    // while the absolute child keeps its offset from the page content box.
    let content = page.geometry().content_box;
    assert_eq!(body.paint_rect(), body.rect());
    assert_eq!(flow.paint_rect(), flow.rect());
    assert_eq!(abs.paint_rect(), abs.rect());
    assert_eq!(flow.rect().x, content.x + 20.0);
    assert_eq!(abs.rect().x, content.x + 30.0);

    // The painter fills both backgrounds exactly at their paint rects.
    let fills = filled(&page, result.page_count());
    for (name, fragment) in [("flow", flow), ("abs", abs)] {
        let r = fragment.paint_rect();
        let expected = (
            f64::from(r.x),
            f64::from(r.y),
            f64::from(r.width),
            f64::from(r.height),
        );
        assert!(
            fills.iter().any(|fill| {
                (fill.0 - expected.0).abs() < TOLERANCE
                    && (fill.1 - expected.1).abs() < TOLERANCE
                    && (fill.2 - expected.2).abs() < TOLERANCE
                    && (fill.3 - expected.3).abs() < TOLERANCE
            }),
            "{name}: no fill at {expected:?} among {fills:?}"
        );
    }

    // The paragraph's text starts at its paint rect's content edge.
    let run = page
        .text_runs()
        .into_iter()
        .find(|run| run.text == "flow")
        .expect("the paragraph's run");
    assert!((run.origin.0 - (flow.paint_rect().x + 4.0)).abs() < 1e-3);
}

#[test]
fn ellipsis_runs_match_paint_and_name_their_block() {
    let result = lay_out(
        "<p id=\"p\">aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa</p>",
        "#p { width: 100px; white-space: nowrap; overflow: hidden; \
         text-overflow: ellipsis; color: rgb(0, 0, 255) }",
    );
    assert_runs_match_paint(&result);
    let page = result.pages().next().expect("page");
    let runs = page.text_runs();
    let ellipsis = runs
        .iter()
        .find(|run| matches!(run.source, RunSource::Ellipsis(_)))
        .expect("an ellipsis run");
    let RunSource::Ellipsis(block) = ellipsis.source else {
        unreachable!();
    };
    assert_eq!(page.dom().attr(block, "id"), Some("p"));
    // Ahem has U+2026, so the ellipsis is one glyph.
    assert_eq!(ellipsis.text, "\u{2026}");
    assert_eq!(ellipsis.glyphs.len(), 1);
    assert_eq!(ellipsis.glyphs[0].text_range, 0..3);
    assert_eq!(
        (ellipsis.color.r, ellipsis.color.g, ellipsis.color.b),
        (0, 0, 255)
    );
    let text = runs
        .iter()
        .find(|run| matches!(run.source, RunSource::Text(_)))
        .expect("the kept text");
    assert!(text.origin.0 < ellipsis.origin.0);
}

#[test]
fn decoration_api_matches_the_builtin_painter_on_each_page() {
    use kurbo::Shape;
    let layout = lay_out(
        "<p>a<span style='font-size:6px;vertical-align:super'>b</span>c</p><p style='break-before:page'>de</p>",
        "p {text-decoration:underline overline line-through red;text-underline-offset:2px}",
    );
    assert_eq!(layout.page_count(), 2);
    for page in layout.pages() {
        let expected: Vec<_> = page
            .text_runs()
            .into_iter()
            .flat_map(|r| r.decorations)
            .collect();
        assert!(!expected.is_empty());
        let (document, cascade, page_box, origin) = page.paint_inputs();
        let mut scene = Scene::new();
        paint_single_page_with_origin_and_page(
            &mut scene,
            document,
            cascade,
            page_box,
            origin,
            page.index(),
            layout.page_count(),
            page.index() % 2 == 1,
        )
        .unwrap();
        let mut rectangles: Vec<_> = scene
            .commands
            .iter()
            .filter_map(|command| {
                let RenderCommand::Fill(fill) = command else {
                    return None;
                };
                (fill.brush == anyrender::Paint::Solid(peniko::Color::from_rgba8(255, 0, 0, 255)))
                    .then(|| {
                        fill.transform
                            .transform_rect_bbox(fill.shape.bounding_box())
                    })
            })
            .collect();
        for line in expected {
            let center = f64::from(line.y);
            let matching = rectangles.iter().position(|rect| {
                (rect.x0 - f64::from(line.x_start)).abs() < TOLERANCE
                    && (rect.x1 - f64::from(line.x_end)).abs() < TOLERANCE
                    && ((rect.y0 + rect.y1) * 0.5 - center).abs() < TOLERANCE
                    && (rect.height() - f64::from(line.thickness)).abs() < TOLERANCE
            });
            assert!(
                matching.is_some(),
                "page {}: missing {line:?}; painted {rectangles:?}",
                page.index()
            );
            rectangles.swap_remove(matching.unwrap());
        }
    }
}

#[test]
fn line_identity_groups_split_runs_but_distinguishes_coincident_lines_and_paragraphs() {
    let layout = lay_out(
        "<p>A<span style='color:red'>B</span>CD</p><p>EF</p>",
        "p {width:20px;margin:0;font:10px/0 Ahem;word-break:break-all}",
    );
    let runs = layout.page(0).unwrap().text_runs();
    let run = |text| runs.iter().find(|run| run.text == text).unwrap();
    let (a, b, cd, ef) = (run("A"), run("B"), run("CD"), run("EF"));
    assert_eq!(a.line, b.line);
    assert_eq!(a.line.root, cd.line.root);
    assert_eq!(cd.line.index, a.line.index + 1);
    assert_ne!(a.line.root, ef.line.root);
    assert_eq!(a.origin.1, cd.origin.1);
}

/// Lays out each `(body, css)` case and checks that its runs are where the
/// painter draws them, with no paragraph omitted.
fn assert_cases_match_paint(cases: &[(&str, &str)]) {
    for (body, css) in cases {
        let result = lay_out(body, css);
        let omitted: Vec<_> = result
            .warnings()
            .iter()
            .filter(|warning| matches!(warning.kind, WarningKind::TextRunsOmitted))
            .collect();
        assert!(omitted.is_empty(), "{body}: {omitted:?}");
        assert!(assert_runs_match_paint(&result) > 0, "{body}");
    }
}

/// A marker whose item's first line starts on the next page stays at the
/// bottom of the item's first page, in the painter as in the page's runs.
#[test]
fn a_marker_whose_first_line_moves_on_matches_paint() {
    assert_cases_match_paint(&[
        (
            "<ol><li style=\"padding-top: 145px\">A</li></ol>",
            "body { margin: 0 }",
        ),
        (
            "<ol><li style=\"padding-top: 150px; line-height: 30px\">A</li></ol>",
            "body { margin: 0 }",
        ),
        // An item that starts on a later page keeps its marker there when a
        // relative offset moves it above the page's top.
        (
            "<div style=\"height: 165px\"></div>\
             <ol><li style=\"position: relative; top: -20px\">A</li></ol>",
            "body { margin: 0 }",
        ),
        // Translations that paint adds move the marker with its item, after
        // its line's page is decided where layout put it.
        (
            "<ol><li style=\"padding-top: 130px; position: relative; top: 15px\">A</li></ol>",
            "body { margin: 0 }",
        ),
        (
            "<ol><li style=\"padding-top: 130px; transform: translateY(15px)\">A</li></ol>",
            "body { margin: 0 }",
        ),
        (
            "<div style=\"transform: translateY(15px)\">\
             <ol><li style=\"padding-top: 130px\">A</li></ol></div>",
            "body { margin: 0 }",
        ),
        // A repeated table header draws its marker on every page.
        (
            "<table><thead><tr><td><ol><li>H</li></ol></td></tr></thead><tbody>\
             <tr><td style=\"height: 120px\">a</td></tr>\
             <tr><td style=\"height: 120px\">b</td></tr>\
             <tr><td style=\"height: 120px\">c</td></tr></tbody></table>",
            "body { margin: 0 }",
        ),
    ]);
}

/// A fixed list repeats on every page with its marker.
#[test]
fn a_fixed_list_draws_its_marker_on_every_page() {
    let result = lay_out(
        "<ol style=\"position: fixed; top: 0\"><li>A</li></ol>\
         <div style=\"height: 500px\"></div>",
        "body { margin: 0 }",
    );
    assert!(result.page_count() > 1);
    let glyphs: Vec<_> = result
        .pages()
        .map(|page| drawn(&page, result.page_count()))
        .collect();
    // The marker's glyphs and the item's letter.
    assert!(glyphs[0].len() > 1);
    for page in &glyphs[1..] {
        assert_eq!(page, &glyphs[0]);
    }
}

#[test]
fn relatively_positioned_text_matches_paint() {
    let words = vec!["word"; 40].join(" ");
    assert_cases_match_paint(&[
        // Offsets that layout applies: inline elements, blocks in flow,
        // flex items and boxes on lines.
        (
            "<p>a <span style=\"position: relative; left: 5px; top: 3px\">x \
             <b style=\"position: relative; top: 2px\">y</b></span> b</p>",
            "",
        ),
        (
            "<p>a <span style=\"position: relative; left: 5px\">x \
             <span style=\"display: inline-block; position: relative; top: 2px\">in</span></span></p>",
            "",
        ),
        (
            "<div style=\"position: relative; bottom: 5px; right: 7px\"><p>moved</p></div>",
            "",
        ),
        (
            "<div style=\"display: flex\"><div style=\"position: relative; left: 9px\">moved</div></div>",
            "",
        ),
        // Offsets that the painter applies: the body, floats and table parts.
        (
            "<p>moved</p>",
            "body { position: relative; left: 6px; top: 4px }",
        ),
        // The runs leave out the root's transform, which the painter draws
        // the whole page through, also for a fixed box.
        ("<p>moved</p>", "html { transform: translateX(20px) }"),
        (
            &format!(
                "<div style=\"position: fixed; top: 5px; left: 5px\">fixed</div>{}",
                paragraphs(12, 6)
            ),
            "html { transform: translateX(20px) }",
        ),
        (
            "<div style=\"float: left; width: 100px; position: relative; left: 9px; top: 4px\">moved</div><p>after</p>",
            "",
        ),
        (
            "<table><tr><td style=\"position: relative; left: 10%; top: 4px\">moved</td></tr></table>",
            "",
        ),
        (
            "<ul style=\"float: left; position: relative; left: 6px; top: 3px\"><li>item</li></ul>",
            "",
        ),
        (
            &format!(
                "<div style=\"float: left; position: relative; top: 7px\">{}</div>",
                paragraphs(12, 6)
            ),
            "",
        ),
        (
            &format!(
                "<div style=\"columns: 2; height: 40px\"><div style=\"float: left; width: 60px; \
                 position: relative; left: 4px; top: 3px\">{words}</div></div>"
            ),
            "",
        ),
    ]);
}

#[test]
fn translated_text_matches_paint() {
    assert_cases_match_paint(&[
        (
            "<div style=\"transform: translate(10%, 3px); width: 100px\"><p>moved</p></div>",
            "",
        ),
        (
            "<div style=\"transform: translateY(5px)\"><div style=\"position: relative; left: 3px; \
             transform: translateX(2px)\"><p>moved</p></div></div>",
            "",
        ),
        (
            "<div style=\"transform: translate(3px, 4px)\"><div style=\"float: left; position: relative; \
             left: 2px\">moved</div></div>",
            "",
        ),
        (
            "<ul style=\"transform: translateX(6px)\"><li>item</li></ul>",
            "",
        ),
        (
            &format!(
                "<div style=\"transform: translateY(7px)\">{}</div>",
                paragraphs(12, 6)
            ),
            "",
        ),
    ]);
}

#[test]
fn generated_boxes_move_with_their_text_like_the_painter() {
    for css in [
        "span { position: relative; left: 5px; top: 2px }",
        "div { float: left; position: relative; left: 5px; top: 2px }",
        "div { transform: translate(5px, 2px) }",
    ] {
        let result = lay_out(
            "<div><span>A</span></div>",
            &format!("{css} span::before {{ content: 'X'; background: red }}"),
        );
        assert!(assert_runs_match_paint(&result) > 0, "{css}");
        let page = result.pages().next().expect("page");
        let runs = page.text_runs();
        // The paint order moves the decoration with the transforms around it.
        let mut transforms = vec![PaintTransform::IDENTITY];
        let mut rects = Vec::new();
        for event in page.paint_order_for_text_runs(&runs) {
            match event {
                raikiri_html::PaintEvent::PushTransform(transform) => {
                    transforms.push(*transforms.last().unwrap() * transform);
                }
                raikiri_html::PaintEvent::PopTransform => {
                    transforms.pop();
                }
                raikiri_html::PaintEvent::GeneratedBox(piece) => {
                    let transform = transforms.last().unwrap();
                    assert_eq!(
                        (transform.a, transform.b, transform.c, transform.d),
                        (1.0, 0.0, 0.0, 1.0)
                    );
                    let mut rect = piece.rect;
                    (rect.x, rect.y) = transform.apply((rect.x, rect.y));
                    rects.push(rect);
                }
                _ => {}
            }
        }
        assert_eq!(rects.len(), 1, "{css}");
        let rect = rects[0];
        let expected = (
            f64::from(rect.x),
            f64::from(rect.y),
            f64::from(rect.width),
            f64::from(rect.height),
        );
        let fills = filled(&page, result.page_count());
        assert!(
            fills.iter().any(|fill| {
                (fill.0 - expected.0).abs() < TOLERANCE
                    && (fill.1 - expected.1).abs() < TOLERANCE
                    && (fill.2 - expected.2).abs() < TOLERANCE
                    && (fill.3 - expected.3).abs() < TOLERANCE
            }),
            "{css}: {expected:?} is not filled; fills: {fills:?}"
        );
    }
}

/// `count` short paragraphs.
fn short_paragraphs(count: usize) -> String {
    (0..count).map(|i| format!("<p>para {i}</p>")).collect()
}

#[test]
fn relatively_positioned_fragments_and_moved_boxes_in_clips_match_paint() {
    let inset = "position: relative; left: 4px; top: 3px";
    assert_cases_match_paint(&[
        (
            &format!(
                "<div style=\"columns: 2\"><div style=\"{inset}\"><p>a</p>\
                 <p style=\"break-before: column\">b</p></div></div>"
            ),
            "",
        ),
        (
            &format!(
                "<div style=\"columns: 2\"><div style=\"{inset}\">{}\
                 <h1 style=\"column-span: all\">s</h1>{}</div></div>",
                short_paragraphs(4),
                short_paragraphs(4)
            ),
            "",
        ),
        (
            &format!(
                "<div style=\"columns: 2\"><div style=\"{inset}\">{}</div></div>",
                short_paragraphs(40)
            ),
            "",
        ),
        // A box moved inside a clip leaves the clip in place.
        (
            &format!(
                "<div style=\"overflow: hidden; height: 30px\">\
                 <div style=\"transform: translate(4px, 3px)\">{}</div></div>",
                short_paragraphs(3)
            ),
            "",
        ),
        // A single column has no column clip to move.
        (
            &format!(
                "<div style=\"column-count: 1; transform: translate(4px, 3px)\">{}</div>",
                short_paragraphs(3)
            ),
            "",
        ),
        (
            &format!(
                "<div style=\"column-width: 1000px; transform: translate(4px, 3px)\">{}</div>",
                short_paragraphs(3)
            ),
            "",
        ),
    ]);
}

#[test]
fn percentage_translated_column_fragments_have_no_runs_and_a_warning() {
    // The painter resolves the percentages against each column fragment.
    let result = lay_out(
        "<p>kept</p><div style=\"columns: 2\"><div style=\"transform: translate(10%, 10%)\">\
         <p>a</p><h1 style=\"column-span: all\">s</h1><p>b</p></div></div>",
        "",
    );
    let texts: Vec<_> = result
        .pages()
        .flat_map(|page| page.text_runs())
        .map(|run| run.text.to_owned())
        .collect();
    assert_eq!(texts, ["kept"]);
    let warnings: Vec<_> = result
        .warnings()
        .iter()
        .filter(|warning| matches!(warning.kind, WarningKind::TextRunsOmitted))
        .collect();
    assert_eq!(warnings.len(), 3, "{warnings:?}");
    assert!(
        warnings
            .iter()
            .all(|warning| warning.details.contains("column fragments")),
        "{warnings:?}"
    );
}

#[test]
fn text_under_a_moved_clip_matches_paint() {
    // The paint order moves these clips with their box or its moved
    // ancestor, as the painter does.
    assert_cases_match_paint(&[
        (
            "<p>kept</p><div style=\"transform: translate(4px, 3px)\">\
             <div style=\"overflow: hidden; height: 30px\"><p>a</p></div></div>",
            "",
        ),
        (
            "<p>kept</p><div style=\"overflow: hidden; height: 30px; transform: translate(4px, 3px)\">\
             <p>a</p></div>",
            "",
        ),
        (
            &format!(
                "<p>kept</p><div style=\"columns: 2; height: 40px; transform: translate(4px, 3px)\">\
                 <p>{}</p></div>",
                vec!["word"; 40].join(" ")
            ),
            "",
        ),
    ]);
}

#[test]
fn text_under_a_moved_clip_in_columns_has_no_runs_and_a_warning() {
    // Inside columns, the paint order keeps the clips at their layout
    // location, and the painter moves them with their box.
    assert_omitted(
        &format!(
            "<p>kept</p><div style=\"columns: 2; height: 40px\"><div style=\"transform: translate(4px, 3px)\">\
             <div style=\"overflow: hidden; height: 30px\"><p id=\"i\">{}</p></div></div></div>",
            vec!["word"; 40].join(" ")
        ),
        "",
        "i",
    );
}

#[test]
fn a_column_fragment_clip_moves_with_its_own_offset() {
    // The painter clips each column fragment of a padded paragraph where it
    // draws that fragment, its own offset included, so the clip keeps the
    // lines it holds.
    assert_cases_match_paint(&[(
        &format!(
            "<p>kept</p><div style=\"columns: 2; height: 40px\">\
             <p id=\"f\" style=\"position: relative; left: 4px; top: 3px; padding: 2px 0\">{}</p></div>",
            vec!["word"; 40].join(" ")
        ),
        "",
    )]);
}

#[test]
fn a_translated_plain_paragraph_in_columns_matches_paint() {
    // The columns of a plain paragraph are not clipped, so the translation
    // only moves its lines.
    assert_cases_match_paint(&[(
        &format!(
            "<p>kept</p><div style=\"columns: 2; height: 40px\">\
             <p id=\"f\" style=\"transform: translate(4px, 3px)\">{}</p></div>",
            vec!["word"; 40].join(" ")
        ),
        "",
    )]);
}

#[test]
fn fixed_boxes_in_nested_and_moved_boxes_match_paint() {
    // Layout places a fixed box against the page area, wherever it sits in
    // the tree, and the painter places it from its insets.
    assert_cases_match_paint(&[
        (
            &format!(
                "<p>kept</p><div style=\"margin: 15px 0 0 30px; padding: 4px\">\
                 <div style=\"position: fixed; top: 5px; left: 5px\">fixed</div></div>{}",
                paragraphs(12, 6)
            ),
            "",
        ),
        (
            &format!(
                "<p>kept</p><div style=\"position: relative; left: 4px; top: 3px\">\
                 <div style=\"position: fixed; top: 5px; left: 5px\">fixed</div></div>{}",
                paragraphs(12, 6)
            ),
            "",
        ),
        (
            &format!(
                "<p>kept</p><div style=\"float: left; position: relative; left: 4px\">\
                 <div style=\"position: fixed; top: 5px; left: 5px\">fixed</div></div>{}",
                paragraphs(12, 6)
            ),
            "",
        ),
        (
            &format!(
                "{}<div style=\"margin-left: 20px\">\
                 <div style=\"position: fixed; top: 5px; left: 5px; width: 50%\">fixed</div></div>",
                paragraphs(12, 6)
            ),
            "",
        ),
        // Fixed boxes inside paragraphs, which the inline engine lays out.
        (
            &format!(
                "<div style=\"margin-left: 30px\"><p>text \
                 <span style=\"position: fixed; left: 5px; top: 6px\">fx</span> more</p></div>{}",
                paragraphs(12, 6)
            ),
            "",
        ),
        (
            &format!(
                "<div style=\"margin-left: 30px\"><p>text <b>bold \
                 <span style=\"position: fixed; right: 5px; bottom: 6px\">fx</span></b> more</p></div>{}",
                paragraphs(12, 6)
            ),
            "",
        ),
        (
            "text <span style=\"position: fixed; right: 5px; bottom: 6px\">fx</span> more",
            "",
        ),
        // A right-to-left page area places an over-constrained box from
        // `right`.
        (
            &format!(
                "<div style=\"margin-right: 30px\">\
                 <div style=\"position: fixed; left: 10px; right: 20px; top: 5px; width: 100px\">fixed</div></div>{}",
                paragraphs(12, 6)
            ),
            "html { direction: rtl }",
        ),
        // Margins move a fixed box away from its insets in layout and paint.
        (
            &format!(
                "<div style=\"margin-left: 30px\">\
                 <div style=\"position: fixed; left: 5px; top: 6px; margin: 7px 0 0 9px\">fixed</div></div>{}",
                paragraphs(12, 6)
            ),
            "",
        ),
        (
            &format!(
                "<div style=\"margin-left: 30px\">\
                 <div style=\"position: fixed; right: 5px; bottom: 6px; width: 80px; \
                 margin: 0 10px 10px 0\">fixed</div></div>{}",
                paragraphs(12, 6)
            ),
            "",
        ),
    ]);
}

#[test]
fn end_inset_fixed_boxes_have_no_runs_when_page_areas_differ() {
    // Layout places the box against the first page area, while the painter
    // places it from its `bottom` inset against each page's.
    assert_omitted(
        &format!(
            "<p>kept</p><div id=\"x\" style=\"position: fixed; bottom: 5px; left: 5px\">fixed</div>{}",
            paragraphs(12, 6)
        ),
        "@page :first { margin-bottom: 40px }",
        "x",
    );
}

#[test]
fn over_constrained_rtl_fixed_boxes_have_no_runs_when_page_areas_differ() {
    // A right-to-left page area places the box from `right`, against each
    // page's area.
    assert_omitted(
        &format!(
            "<p>kept</p><div id=\"x\" style=\"position: fixed; left: 5px; right: 5px; \
             top: 5px; width: 50px\">fixed</div>{}",
            paragraphs(12, 6)
        ),
        "html { direction: rtl } @page :first { margin-bottom: 40px }",
        "x",
    );
}

#[test]
fn fixed_boxes_in_transformed_boxes_have_no_runs_and_a_warning() {
    // The transformed box is the fixed box's containing block, so the
    // painter does not repeat it on every page.
    assert_omitted(
        &format!(
            "<p>kept</p><div style=\"transform: translateX(3px)\">\
             <div id=\"x\" style=\"position: fixed; top: 5px; left: 5px\">fixed</div></div>{}",
            paragraphs(12, 6)
        ),
        "",
        "x",
    );
}

#[test]
fn transforms_of_inline_boxes_do_not_omit_fixed_text() {
    // A non-replaced inline box is not transformable, so its transform
    // neither moves the fixed box nor becomes its containing block.
    let result = lay_out(
        "<span style=\"transform: translate(4px, 3px)\">\
         <span style=\"position: fixed; left: 5px; top: 6px\">fixed</span></span>",
        "",
    );
    assert!(
        result
            .warnings()
            .iter()
            .all(|warning| !matches!(warning.kind, WarningKind::TextRunsOmitted)),
        "{:?}",
        result.warnings()
    );
    let page = result.pages().next().expect("page");
    assert!(page.text_runs().iter().any(|run| run.text == "fixed"));
}

#[test]
fn turned_paragraphs_in_flex_or_grid_boxes_with_column_properties_keep_their_runs() {
    // CSS Multi-column Layout 1, 2: the column properties apply only to
    // block containers, so these boxes have no columns to clip the text to.
    for display in ["flex", "grid"] {
        let result = lay_out(
            &format!(
                "<div style=\"display: {display}; columns: 2; height: 40px\">\
                 <div style=\"transform: rotate(10deg)\"><p>turned</p></div></div>"
            ),
            "",
        );
        let page = result.pages().next().expect("page");
        assert!(
            page.text_runs()
                .iter()
                .any(|run| run.text.contains("turned")),
            "{display}"
        );
        check(&result);
    }
}
