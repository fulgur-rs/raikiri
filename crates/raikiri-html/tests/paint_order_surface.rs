//! External-consumer coverage for the paint order a painter reads.
//!
//! Every type below is named through `raikiri_html` only, the way a
//! downstream painter that does not depend on the DOM crate would write it.

use raikiri_html::{
    ClipKind, DocumentLayout, GeneratedKind, LayoutOptions, LayoutStatus, PaintEvent,
    RenderResources, WarningKind, layout, parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

fn lay_out(body: &str, style: &str) -> DocumentLayout {
    let html = format!("<!doctype html><style>{style}</style><body>{body}</body>");
    let resources = RenderResources::new();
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

#[test]
fn absolute_box_paints_after_preceding_text() {
    let result = lay_out(
        "<p id=p>text</p><div id=a style='position:absolute;top:0;left:0;\
         width:50px;height:50px;background:red'></div>",
        "",
    );
    let page = result.page(0).unwrap();
    let dom = page.dom();
    let events = page.paint_order();
    let pos = |pred: &dyn Fn(&PaintEvent<'_>) -> bool| events.iter().position(pred).unwrap();
    let text = pos(&|e| {
        matches!(e, PaintEvent::Text(f)
            if dom.parent(f.node()).and_then(|n| dom.attr(n, "id")) == Some("p"))
    });
    let abs = pos(&|e| matches!(e, PaintEvent::Box(f) if dom.attr(f.node(), "id") == Some("a")));
    assert!(text < abs);
}

#[test]
fn paint_order_fragments_belong_to_page() {
    let result = lay_out(
        "<div style='opacity:.5'><p style='height:150px'>a</p></div><img style='width:10px;height:10px'>\
         <div style='position:fixed;top:0'>header</div><p>b</p>",
        "@page { size: 300px 100px; margin: 0 }",
    );
    let mut checked = 0;
    for page in result.pages() {
        let all: Vec<_> = page
            .fragments()
            .map(|f| (f.node(), f.kind(), f.fragment_index()))
            .collect();
        for event in page.paint_order() {
            if let PaintEvent::Box(f) | PaintEvent::Text(f) | PaintEvent::Replaced(f) = event {
                assert!(
                    all.contains(&(f.node(), f.kind(), f.fragment_index())),
                    "page {} event fragment not in fragments()",
                    page.index()
                );
                checked += 1;
            }
        }
    }
    assert!(checked > 0, "no event carries a fragment");
}

#[test]
fn spanning_overflow_box_clips_on_each_page() {
    let result = lay_out(
        "<div style='overflow:hidden'><p style='height:150px'>a</p></div>",
        "@page { size: 300px 100px; margin: 0 }",
    );
    for index in 0..2 {
        let events = result.page(index).unwrap().paint_order();
        assert!(
            events
                .iter()
                .any(|e| matches!(e, PaintEvent::PushClip(_, ClipKind::Overflow))),
            "page {index}"
        );
    }
}

#[test]
fn multicol_records_an_approximation_warning() {
    let result = lay_out("<div style='columns:2'><p>a</p><p>b</p></div>", "");
    let approximated: Vec<_> = result
        .warnings()
        .iter()
        .filter(|w| matches!(w.kind, WarningKind::PaintOrderApproximated))
        .collect();
    assert_eq!(approximated.len(), 1, "{approximated:?}");
    assert!(approximated[0].node_id.is_some());
}

fn lay_out_with_font(body: &str, style: &str) -> DocumentLayout {
    let fonts = raikiri_html::FontCollectionBuilder::new()
        .font_bytes(
            "Ahem",
            include_bytes!("../../raikiri-dom/tests/data/text-autospace/Ahem.ttf").to_vec(),
        )
        .build()
        .unwrap();
    let resources = RenderResources::new().fonts(fonts);
    let html = format!(
        "<!doctype html><style>@page {{size:200px 150px;margin:0}} body {{margin:0;font:10px/10px Ahem}} {style}</style><body>{body}</body>"
    );
    let doc = parse_html_with_resources(html.as_bytes(), &resources).unwrap();
    let status = layout(
        &doc,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().resources(&resources),
    )
    .unwrap();
    let LayoutStatus::Completed(result) = status else {
        panic!("layout must complete")
    };
    result
}

#[test]
fn multiline_inline_boxes_do_not_advertise_one_content_rectangle() {
    let result = lay_out_with_font(
        "<p><span id=wrapped>ABCDEFGHIJKL</span></p>",
        "p{width:30px;word-break:break-all}span{padding:2px;border:1px solid black}",
    );
    let page = result.page(0).unwrap();
    let fragment = page
        .fragments()
        .find(|fragment| page.dom().attr(fragment.node(), "id") == Some("wrapped"))
        .unwrap();
    assert!(
        fragment.paint_rect().height > 20.0,
        "fixture must wrap into several pieces"
    );
    assert_eq!(fragment.content_rect(), None);
}

#[test]
fn supplied_text_lines_include_generated_and_ellipsis_inside_opacity_groups() {
    use raikiri_html::RunSource;
    use std::collections::{HashMap, HashSet};
    let result = lay_out_with_font(
        "<section style='opacity:.5'><p id=generated>Body</p><p id=ellipsis>Long text overflowing</p><p id=wrapped>A<span style='color:red'>B</span>CDEF</p></section>",
        "p {margin:0} #generated::before {content:'Before'} #generated::after {content:'After'} #ellipsis {width:40px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis} #wrapped {width:20px;word-break:break-all}",
    );
    let page = result.page(0).unwrap();
    let runs = page.text_runs();
    assert!(
        runs.iter()
            .any(|run| matches!(run.source, RunSource::Generated(_, _)))
    );
    assert!(
        runs.iter()
            .any(|run| matches!(run.source, RunSource::Ellipsis(_)))
    );
    let expected: HashSet<_> = runs.iter().map(|run| run.line).collect();
    assert!(
        expected.len() >= 5,
        "fixture must contain multiple real lines"
    );
    let mut counts = HashMap::new();
    let mut opacity_depth = 0;
    for event in page.paint_order_for_text_runs(&runs) {
        match event {
            PaintEvent::PushOpacity(alpha) => {
                assert_eq!(alpha, 0.5);
                opacity_depth += 1;
            }
            PaintEvent::PopOpacity => {
                assert!(opacity_depth > 0);
                opacity_depth -= 1;
            }
            PaintEvent::TextLine(line) => {
                assert_eq!(opacity_depth, 1);
                *counts.entry(line).or_insert(0) += 1;
            }
            PaintEvent::Text(_) => panic!("line stream must not repeat fragment text events"),
            _ => {}
        }
    }
    assert_eq!(opacity_depth, 0);
    assert_eq!(counts.keys().copied().collect::<HashSet<_>>(), expected);
    assert!(counts.values().all(|&count| count == 1));
    assert!(
        page.paint_order()
            .iter()
            .any(|event| matches!(event, PaintEvent::Text(_)))
    );
}

#[test]
fn anonymous_and_repeated_lines_have_complete_events_on_each_page() {
    use std::collections::HashSet;
    let result = lay_out_with_font(
        "<header>Fixed</header><div class=flex>Anon<span>Box</span></div><p>First</p><p>Second</p>",
        "@page {size:200px 40px} header {position:fixed;top:0;left:100px;opacity:.5} .flex {display:flex} p {margin:0;height:30px}",
    );
    assert!(result.pages().count() >= 2);
    for page in result.pages() {
        let runs = page.text_runs();
        assert!(!runs.is_empty());
        let expected: HashSet<_> = runs.iter().map(|run| run.line).collect();
        let lines: Vec<_> = page
            .paint_order_for_text_runs(&runs)
            .into_iter()
            .filter_map(|event| match event {
                PaintEvent::TextLine(line) => Some(line),
                PaintEvent::Text(_) => panic!("fragment text in supplied line stream"),
                _ => None,
            })
            .collect();
        assert_eq!(
            lines.len(),
            expected.len(),
            "each page line is emitted once"
        );
        assert_eq!(lines.into_iter().collect::<HashSet<_>>(), expected);
        assert!(
            page.paint_order_for_text_runs(&[])
                .iter()
                .all(|event| !matches!(event, PaintEvent::TextLine(_) | PaintEvent::Text(_)))
        );
    }
}

#[test]
fn supplied_runs_cannot_reorder_intrinsic_text_lines() {
    let result = lay_out_with_font(
        "<p>First<br>Second<br>Third</p>",
        "p {margin:0;line-height:0}",
    );
    let page = result.page(0).unwrap();
    let mut runs = page.text_runs();
    let expected: Vec<_> = page
        .paint_order_for_text_runs(&runs)
        .into_iter()
        .filter_map(|event| match event {
            PaintEvent::TextLine(line) => Some(line),
            _ => None,
        })
        .collect();
    assert!(expected.len() >= 3);
    runs.reverse();
    let actual: Vec<_> = page
        .paint_order_for_text_runs(&runs)
        .into_iter()
        .filter_map(|event| match event {
            PaintEvent::TextLine(line) => Some(line),
            _ => None,
        })
        .collect();
    assert_eq!(actual, expected);
}

#[test]
fn inline_opacity_groups_paint_at_the_positioned_stack_level() {
    assert_eq!(
        box_order("#group {opacity:.5}"),
        [
            "p", "flow", "before", "push", "group", "pop", "after", "above"
        ]
    );
}

#[test]
fn positioned_inline_opacity_groups_keep_their_z_index() {
    assert_eq!(
        box_order("#group {opacity:.5;position:relative;z-index:2}"),
        [
            "p", "flow", "before", "after", "above", "push", "group", "pop"
        ]
    );
    assert_eq!(
        box_order("#group {opacity:.5;position:relative;z-index:-1}"),
        [
            "p", "push", "group", "pop", "flow", "before", "after", "above"
        ]
    );
}

/// The boxes and opacity groups of a paragraph with in-flow, positioned and
/// positive z-index inline-blocks around the `#group` span, in paint order.
fn box_order(group_style: &str) -> Vec<String> {
    let result = lay_out_with_font(
        "<p id=p>A<i id=before></i><span id=group>B</span><i id=above></i>\
         <i id=after></i><i id=flow></i></p>",
        &format!(
            "p {{margin:0}} i {{display:inline-block;width:5px;height:5px;background:red}} \
             #group {{background:blue}} #before, #after {{position:relative}} \
             #above {{position:relative;z-index:1}} {group_style}"
        ),
    );
    let page = result.page(0).unwrap();
    let dom = page.dom();
    let runs = page.text_runs();
    let mut order = Vec::new();
    for event in page.paint_order_for_text_runs(&runs) {
        match event {
            PaintEvent::PushOpacity(_) => order.push("push".to_string()),
            PaintEvent::PopOpacity => order.push("pop".into()),
            PaintEvent::Box(fragment) => {
                if let Some(name) = dom.attr(fragment.node(), "id") {
                    order.push(name.to_string());
                }
            }
            _ => {}
        }
    }
    order
}

#[test]
fn inline_opacity_groups_list_their_content_after_the_paragraph() {
    use std::collections::HashMap;
    let result = lay_out_with_font(
        "<p id=p>Aa <span id=outer>Bb <b id=inner>Cc</b> <i id=atomic></i> Dd</span> Ee</p>",
        "p {margin:0;width:60px} #outer {opacity:.5;background:blue} \
         #inner {opacity:.25;background:green} \
         #atomic {display:inline-block;width:5px;height:5px;background:red}",
    );
    let page = result.page(0).unwrap();
    let dom = page.dom();
    let id = |node| dom.attr(node, "id");
    let runs = page.text_runs();
    let group_of = |text: &str| {
        let run = runs
            .iter()
            .find(|run| run.text.contains(text))
            .unwrap_or_else(|| panic!("no run for {text}"));
        page.text_run_opacity_group(run).and_then(id)
    };
    assert_eq!(group_of("Aa"), None);
    assert_eq!(group_of("Bb"), Some("outer"));
    assert_eq!(group_of("Cc"), Some("inner"));
    assert_eq!(group_of("Dd"), Some("outer"));
    assert_eq!(group_of("Ee"), None);

    // Every run is drawn by exactly one line event, in its own group.
    let run_key = |run: &raikiri_html::PositionedGlyphRun<'_>| {
        (run.line, run.origin.0.to_bits(), run.origin.1.to_bits())
    };
    let mut drawn: HashMap<_, usize> = HashMap::new();
    let mut groups = Vec::new();
    let mut order = Vec::new();
    for event in page.paint_order_for_text_runs(&runs) {
        match event {
            PaintEvent::PushOpacity(alpha) => {
                groups.push(alpha);
                order.push(format!("push {alpha}"));
            }
            PaintEvent::PopOpacity => {
                groups.pop().unwrap();
                order.push("pop".into());
            }
            PaintEvent::Box(fragment) => {
                if let Some(name) = id(fragment.node()) {
                    order.push(format!("box {name}"));
                }
            }
            PaintEvent::TextLine(line) => {
                assert!(groups.is_empty(), "paragraph text inside a group");
                for run in runs.iter().filter(|run| run.line == line) {
                    if page.text_run_opacity_group(run).is_none() {
                        *drawn.entry(run_key(run)).or_default() += 1;
                    }
                }
                order.push("text".into());
            }
            PaintEvent::GroupTextLine(line, group) => {
                let name = id(group).unwrap();
                assert_eq!(
                    groups.len(),
                    if name == "inner" { 2 } else { 1 },
                    "{name} text outside its group"
                );
                for run in runs.iter().filter(|run| run.line == line) {
                    if page.text_run_opacity_group(run) == Some(group) {
                        *drawn.entry(run_key(run)).or_default() += 1;
                    }
                }
                order.push(format!("text {name}"));
            }
            PaintEvent::Text(_) => panic!("fragment text in supplied line stream"),
            _ => {}
        }
    }
    assert!(groups.is_empty());
    assert!(drawn.values().all(|&count| count == 1), "{drawn:?}");
    assert_eq!(drawn.len(), runs.len());
    // One entry per text stream, however many lines it has.
    order.dedup_by(|a, b| a == b && a.starts_with("text"));
    assert_eq!(
        order,
        [
            "box p",
            "text",
            "push 0.5",
            "box outer",
            "text outer",
            "box atomic",
            "push 0.25",
            "box inner",
            "text inner",
            "pop",
            "pop",
        ],
    );

    // Without supplied runs, the text fragments go into their groups too.
    let mut depth = 0;
    let mut texts = Vec::new();
    for event in page.paint_order() {
        match event {
            PaintEvent::PushOpacity(_) => depth += 1,
            PaintEvent::PopOpacity => depth -= 1,
            PaintEvent::Text(fragment) => {
                texts.push((dom.parent(fragment.node()).and_then(id), depth));
            }
            _ => {}
        }
    }
    assert_eq!(
        texts,
        [
            (Some("p"), 0),
            (Some("p"), 0),
            (Some("outer"), 1),
            (Some("outer"), 1),
            (Some("inner"), 2),
        ],
    );
}

#[test]
fn display_contents_elements_form_no_opacity_group() {
    let result = lay_out_with_font(
        "<div style='display:contents;opacity:.5'><p>Block</p></div>\
         <p>A<span style='display:contents;opacity:.5'>B</span>C</p>",
        "p {margin:0}",
    );
    let page = result.page(0).unwrap();
    let runs = page.text_runs();
    assert!(!runs.is_empty());
    assert!(
        runs.iter()
            .all(|run| page.text_run_opacity_group(run).is_none())
    );
    for events in [page.paint_order(), page.paint_order_for_text_runs(&runs)] {
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, PaintEvent::PushOpacity(_))),
            "{events:?}"
        );
    }
}

/// The boxes, text and opacity groups of a paragraph, in paint order: `box
/// <id>`, `text` for the paragraph's own lines, `text <id>` for a group's,
/// `push` and `pop`. A pseudo-element group's text is `text pseudo`.
fn content_order(body: &str, style: &str) -> Vec<String> {
    let result = lay_out_with_font(body, &format!("p {{margin:0}} {style}"));
    let page = result.page(0).unwrap();
    let dom = page.dom();
    let runs = page.text_runs();
    let mut order: Vec<String> = Vec::new();
    for event in page.paint_order_for_text_runs(&runs) {
        match event {
            PaintEvent::PushOpacity(_) => order.push("push".into()),
            PaintEvent::PopOpacity => order.push("pop".into()),
            PaintEvent::Box(fragment) => {
                if let Some(name) = dom.attr(fragment.node(), "id") {
                    order.push(format!("box {name}"));
                }
            }
            PaintEvent::TextLine(_) => order.push("text".into()),
            PaintEvent::GroupTextLine(_, group) => {
                order.push(format!(
                    "text {}",
                    dom.attr(group, "id").unwrap_or("pseudo")
                ));
            }
            _ => {}
        }
    }
    order
}

/// A group with a negative stack level paints below the paragraph's own
/// inline content (CSS 2.1 Appendix E step 3).
#[test]
fn negative_inline_opacity_groups_paint_below_the_paragraph_text() {
    assert_eq!(
        content_order(
            "<p id=p>A<span id=group>B</span></p>",
            "#group {opacity:.5;position:relative;z-index:-1;background:blue}",
        ),
        ["box p", "push", "box group", "text group", "pop", "text"]
    );
}

/// Inside a group, a nested group with a negative stack level paints above
/// the group's own box and below the rest of its content.
#[test]
fn negative_nested_opacity_groups_paint_above_their_group_box() {
    assert_eq!(
        content_order(
            "<p id=p>A<span id=outer>B<span id=inner>C</span>D</span></p>",
            "#outer {opacity:.5;background:blue} \
             #inner {opacity:.25;position:relative;z-index:-1;background:red}",
        ),
        [
            "box p",
            "text",
            "push",
            "box outer",
            "push",
            "box inner",
            "text inner",
            "pop",
            "text outer",
            "pop"
        ]
    );
}

/// A translucent `::before` with a negative stack level paints below the
/// paragraph's text.
#[test]
fn negative_pseudo_opacity_groups_paint_below_the_paragraph_text() {
    let style = "#p::before {content:'X';opacity:.5;position:relative;z-index:-1}";
    assert_eq!(
        content_order("<p id=p>A</p>", style),
        ["box p", "push", "text pseudo", "pop", "text"]
    );
}

/// In an anonymous paragraph, too, a group with a negative stack level
/// paints below the paragraph's text, and below the block inside the
/// paragraph, which paints below that text.
#[test]
fn negative_opacity_groups_paint_below_anonymous_paragraph_text() {
    assert_eq!(
        content_order(
            "<div id=d>A<span id=group>B</span><p id=p>C</p></div>",
            "#group {opacity:.5;position:relative;z-index:-1}",
        ),
        [
            "box d",
            "push",
            "box group",
            "text group",
            "pop",
            "box p",
            "text",
            "text"
        ]
    );
}

/// A `::before` positioned with a negative stack level paints below the
/// block inside its paragraph, and the paragraph's other text above it,
/// even without an opacity of its own.
#[test]
fn negative_pseudo_elements_paint_below_paragraph_blocks() {
    assert_eq!(
        content_order(
            "<div id=d>A<p id=p>C</p></div>",
            "#d::before {content:'X';position:relative;z-index:-1}",
        ),
        ["box d", "text pseudo", "box p", "text", "text"]
    );
}

/// A negative `::before` of a span that forms a stacking context stays in
/// that span's group, which paints with the positioned boxes, after the
/// inline content of the stacking context.
#[test]
fn negative_pseudo_elements_inside_inline_stacking_contexts_stay_in_the_lines() {
    assert_eq!(
        content_order(
            "<div id=d>A<span id=s>B</span><p id=p>C</p></div>",
            "#s {position:relative;z-index:0} \
             #s::before {content:'X';position:relative;z-index:-1}",
        ),
        ["box d", "box p", "text", "text", "box s", "text s"]
    );
}

/// Like `content_order`, with each group's opacity and each text line's
/// index: `push <alpha>`, `text <line>` and `text <id> <line>`.
fn line_order(body: &str, style: &str) -> Vec<String> {
    let result = lay_out_with_font(body, &format!("p {{margin:0}} {style}"));
    let page = result.page(0).unwrap();
    let dom = page.dom();
    let runs = page.text_runs();
    let mut order: Vec<String> = Vec::new();
    for event in page.paint_order_for_text_runs(&runs) {
        match event {
            PaintEvent::PushOpacity(alpha) => order.push(format!("push {alpha}")),
            PaintEvent::PopOpacity => order.push("pop".into()),
            PaintEvent::Box(fragment) => {
                if let Some(name) = dom.attr(fragment.node(), "id") {
                    order.push(format!("box {name}"));
                }
            }
            PaintEvent::GeneratedBox(generated) => {
                order.push(format!("generated {}", generated.line.index));
            }
            PaintEvent::LineBox(piece) => {
                let name = dom.attr(piece.fragment.node(), "id").unwrap_or("?");
                order.push(format!("box {name} {}", piece.line.index));
            }
            PaintEvent::TextLine(line) => order.push(format!("text {}", line.index)),
            PaintEvent::GroupTextLine(line, group) => {
                order.push(format!(
                    "text {} {}",
                    dom.attr(group, "id").unwrap_or("pseudo"),
                    line.index
                ));
            }
            _ => {}
        }
    }
    order
}

/// A box that is not visible lists no decoration of its own, whether it is a
/// block, a table part, a line piece of a split inline element or a generated
/// box, while the boxes inside it that are visible still list theirs.
#[test]
fn boxes_that_are_not_visible_list_no_decoration() {
    for keyword in ["hidden", "collapse"] {
        let hidden = format!("visibility:{keyword};background:red");
        assert_eq!(
            line_order(
                &format!(
                    "<div id=d style='{hidden}'>\
                     <div id=e style='visibility:visible;background:blue'>A</div></div>"
                ),
                "",
            ),
            ["box e", "text 0"]
        );
        // A cell takes `collapse` from its row, as it takes `hidden`.
        assert_eq!(
            line_order(
                &format!(
                    "<table><tr id=r style='{hidden}'><td id=c>A</td></tr>\
                     <tr><td id=v>B</td></tr></table>"
                ),
                "",
            ),
            ["box v", "text 0"]
        );
        assert_eq!(
            line_order(
                &format!("<p id=p>A<span id=s style='{hidden}'>B<br>C</span></p>"),
                "#p::first-line {opacity:.5}",
            ),
            ["box p", "push 0.5", "text 0", "pop"]
        );
        assert_eq!(
            line_order(
                "<p id=p>A</p>",
                &format!("#p::before {{content:'X';{hidden}}}"),
            ),
            ["box p", "text 0"]
        );
    }
    assert_eq!(
        line_order(
            "<p id=p>A</p>",
            "#p::before {content:'X';visibility:visible;background:red}",
        ),
        ["box p", "generated 0", "text 0"]
    );
}

/// A replaced element that is not visible lists no decoration but still lists
/// its content: an SVG root keeps its vector source so that descendants that
/// set `visibility:visible` can paint, and an image is withheld by
/// `Page::raster_image` instead.
#[test]
fn a_replaced_element_that_is_not_visible_still_lists_its_content() {
    for keyword in ["hidden", "collapse"] {
        let result = lay_out(
            &format!(
                "<svg id=s width='20' height='10' \
                 style='display:block;background:red;visibility:{keyword}'>\
                 <rect width='10' height='10' visibility='visible'/></svg>"
            ),
            "@page { size: 100px 100px; margin: 0 }",
        );
        let page = result.page(0).unwrap();
        let dom = page.dom();
        let events = page.paint_order();
        let is_svg = |node| dom.attr(node, "id") == Some("s");
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, PaintEvent::Box(f) if is_svg(f.node()))),
            "{keyword}: the root lists no decoration"
        );
        let content = events
            .iter()
            .find_map(|e| match e {
                PaintEvent::Replaced(f) if is_svg(f.node()) => Some(f),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{keyword}: the root lists its content"));
        assert!(
            page.inline_svg(content).unwrap().is_some(),
            "{keyword}: the root keeps its vector source"
        );
    }
}

/// A translucent `::first-line` composites the first line's content as one
/// group, listed after the paragraph's other lines, and splits the groups
/// of the inline elements on it.
#[test]
fn translucent_first_line_lists_the_first_line_in_a_group() {
    assert_eq!(
        line_order("<p id=p>A<br>B</p>", "#p::first-line {opacity:.5}"),
        ["box p", "text 1", "push 0.5", "text 0", "pop"]
    );
    assert_eq!(
        line_order(
            "<p id=p>A<span id=s>B<br>C</span><i id=i>D</i></p>",
            "#p::first-line {opacity:.5} #s, #i {opacity:.25;background:red}",
        ),
        [
            "box p",
            "push 0.5",
            "text 0",
            "push 0.25",
            "box s 0",
            "text s 0",
            "pop",
            "pop",
            "push 0.25",
            "box s 1",
            "text s 1",
            "pop",
            "push 0.25",
            "box i",
            "text i 1",
            "pop"
        ]
    );
}

/// A `::before` on the first line is inside the `::first-line` group, with
/// its decoration.
#[test]
fn translucent_first_line_holds_generated_content() {
    assert_eq!(
        line_order(
            "<p id=p>A<br>B</p>",
            "#p::first-line {opacity:.5} #p::before {content:'X';background:red}",
        ),
        [
            "box p",
            "text 1",
            "push 0.5",
            "generated 0",
            "text 0",
            "pop"
        ]
    );
}

/// Groups only on the first line are listed in the `::first-line` group
/// alone, nested groups included, and translucent pseudo-elements on the
/// first line too.
#[test]
fn translucent_first_line_holds_the_groups_on_its_line() {
    assert_eq!(
        line_order(
            "<p id=p><b id=b>A<i id=i>B</i></b><br>C</p>",
            "#p::first-line {opacity:.5} #b, #i {opacity:.25}",
        ),
        [
            "box p",
            "text 1",
            "push 0.5",
            "push 0.25",
            "box b",
            "text b 0",
            "push 0.25",
            "box i",
            "text i 0",
            "pop",
            "pop",
            "pop"
        ]
    );
    assert_eq!(
        line_order(
            "<p id=p>A<br>B</p>",
            "#p::first-line {opacity:.5} #p::before {content:'X';opacity:.25;background:red}",
        ),
        [
            "box p",
            "text 1",
            "push 0.5",
            "text 0",
            "push 0.25",
            "generated 0",
            "text pseudo 0",
            "pop",
            "pop"
        ]
    );
}

/// A group whose only content outside the first line is a box laid out
/// beside the lines, such as a float, is listed with the other lines.
#[test]
fn translucent_first_line_leaves_floats_to_the_other_lines() {
    assert_eq!(
        line_order(
            "<p id=p><b id=b>A<i id=i></i></b><br>C</p>",
            "#p::first-line {opacity:.5} #b {opacity:.25} \
             #i {float:left;width:5px;height:5px;background:red}",
        ),
        [
            "box p",
            "text 1",
            "push 0.5",
            "push 0.25",
            "box b",
            "text b 0",
            "pop",
            "pop",
            "push 0.25",
            "box i",
            "pop"
        ]
    );
}

/// An atomic inline on the first line is inside the `::first-line` group,
/// in the group of the inline element around it when there is one; one on
/// a later line is listed with the other lines.
#[test]
fn translucent_first_line_holds_its_atomic_inlines() {
    assert_eq!(
        line_order(
            "<p id=p>A<i id=a></i><br>B<i id=z></i></p>",
            "#p::first-line {opacity:.5} \
             #a, #z {display:inline-block;width:5px;height:5px;background:red}",
        ),
        [
            "box p", "text 1", "box z", "push 0.5", "text 0", "box a", "pop"
        ]
    );
    assert_eq!(
        line_order(
            "<p id=p><b id=b>A<i id=a></i></b><br>B</p>",
            "#p::first-line {opacity:.5} #b {opacity:.25} \
             #a {display:inline-block;width:5px;height:5px;background:red}",
        ),
        [
            "box p",
            "text 1",
            "push 0.5",
            "push 0.25",
            "box b",
            "text b 0",
            "box a",
            "pop",
            "pop"
        ]
    );
}

/// A first line on another page lists no group here, even when an atomic
/// inline on it is inside an inline opacity group.
#[test]
fn translucent_first_line_on_another_page_lists_no_group() {
    let lines = "B<br>".repeat(30);
    let result = lay_out_with_font(
        &format!("<p id=p><b id=b>A<i id=a></i></b><br>{lines}</p>"),
        "p {margin:0} #p::first-line {opacity:.5} #b {opacity:.25} \
         #a {display:inline-block;width:5px;height:5px;background:red}",
    );
    let page = result.page(1).unwrap();
    let runs = page.text_runs();
    let events = page.paint_order_for_text_runs(&runs);
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, PaintEvent::PushOpacity(_))),
        "{events:?}"
    );
}

/// An inline element on the first line and on later ones is split by line:
/// its piece on the first line is in the `::first-line` group, and the
/// others are with the rest of the paragraph, in place of its box.
#[test]
fn translucent_first_line_splits_the_boxes_of_inline_elements_by_line() {
    assert_eq!(
        line_order(
            "<p id=p><b id=b>A<br>B</b></p>",
            "#p::first-line {opacity:.5} #b {opacity:.25;background:red}",
        ),
        [
            "box p",
            "push 0.5",
            "push 0.25",
            "box b 0",
            "text b 0",
            "pop",
            "pop",
            "push 0.25",
            "box b 1",
            "text b 1",
            "pop"
        ]
    );
    assert_eq!(
        line_order(
            "<p id=p>A<span id=s>B<br>C</span></p>",
            "#p::first-line {opacity:.5} #s {background:red}",
        ),
        [
            "box p", "box s 1", "text 1", "push 0.5", "box s 0", "text 0", "pop"
        ]
    );
    let result = lay_out_with_font(
        "<p id=p>A<span id=s>B<br>C</span></p>",
        "p {margin:0} #p::first-line {opacity:.5} #s {background:red;padding:0 3px}",
    );
    let page = result.page(0).unwrap();
    let runs = page.text_runs();
    let pieces: Vec<_> = page
        .paint_order_for_text_runs(&runs)
        .into_iter()
        .filter_map(|event| match event {
            PaintEvent::LineBox(piece) => Some(piece),
            _ => None,
        })
        .collect();
    let [rest, first] = pieces[..] else {
        panic!("{pieces:?}");
    };
    assert_eq!((first.line.index, rest.line.index), (0, 1));
    assert!((first.has_start_edge, first.has_end_edge) == (true, false));
    assert!((rest.has_start_edge, rest.has_end_edge) == (false, true));
    assert!(first.rect.y < rest.rect.y, "{first:?} {rest:?}");
    let whole = first.fragment.paint_rect();
    for piece in [first, rest] {
        assert!(
            piece.rect.y >= whole.y
                && piece.rect.y + piece.rect.height <= whole.y + whole.height + 0.01
        );
    }
}

/// The piece of a split inline element on the first line carries the values
/// the `::first-line` gives the element, and its pieces on later lines carry
/// the element's own.
#[test]
fn split_inline_line_pieces_carry_the_first_line_values() {
    let result = lay_out_with_font(
        "<p id=p>A<span id=s>B<br>C</span></p>",
        "p {margin:0} #p::first-line {opacity:.5;color:rgb(255,0,0)} \
         #s {background:blue;border:1px solid currentColor}",
    );
    let page = result.page(0).unwrap();
    let runs = page.text_runs();
    let color_of = |index: usize| {
        let piece = page
            .paint_order_for_text_runs(&runs)
            .into_iter()
            .find_map(|event| match event {
                PaintEvent::LineBox(piece) if piece.line.index == index => Some(piece),
                _ => None,
            })
            .unwrap();
        let color = piece.style.color;
        (color.r, color.g, color.b)
    };
    assert_eq!(color_of(0), (255, 0, 0));
    assert_eq!(color_of(1), (0, 0, 0));
}

/// An inline element only on the first line is listed by a piece, whose
/// values are the ones the `::first-line` gives the element, so that
/// `currentColor` in its borders follows the line's color. An element on a
/// later line keeps its box.
#[test]
fn inline_element_only_on_the_first_line_carries_the_first_line_values() {
    let result = lay_out_with_font(
        "<p id=p>A<span id=s>B</span><br><span id=t>C</span></p>",
        "p {margin:0} #p::first-line {color:rgb(255,0,0)} span {border:1px solid currentColor}",
    );
    let page = result.page(0).unwrap();
    let dom = page.dom();
    let events = page.paint_order();
    let pieces: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            PaintEvent::LineBox(piece) => Some(piece),
            _ => None,
        })
        .collect();
    let [piece] = pieces[..] else {
        panic!("{pieces:?}");
    };
    assert_eq!(dom.attr(piece.fragment.node(), "id"), Some("s"));
    assert_eq!(piece.line.index, 0);
    assert_eq!((piece.has_start_edge, piece.has_end_edge), (true, true));
    let color = piece.style.color;
    assert_eq!((color.r, color.g, color.b), (255, 0, 0));
    let boxes: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            PaintEvent::Box(fragment) => dom.attr(fragment.node(), "id"),
            _ => None,
        })
        .collect();
    assert!(boxes.contains(&"t"), "{boxes:?}");
    assert!(!boxes.contains(&"s"), "{boxes:?}");
}

/// Without a translucent `::first-line`, an inline element on the first line
/// and on later ones is split by line when the `::first-line` changes its
/// values: its first piece takes them and the others keep its own.
#[test]
fn opaque_first_line_splits_the_boxes_it_restyles() {
    let result = lay_out_with_font(
        "<p id=p>A<span id=s>B<br>C</span></p>",
        "p {margin:0} #p::first-line {color:rgb(255,0,0)} #s {border:1px solid currentColor}",
    );
    let page = result.page(0).unwrap();
    let runs = page.text_runs();
    let events = page.paint_order_for_text_runs(&runs);
    let colors: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            PaintEvent::LineBox(piece) => {
                let color = piece.style.color;
                Some((piece.line.index, (color.r, color.g, color.b)))
            }
            _ => None,
        })
        .collect();
    assert_eq!(colors, [(0, (255, 0, 0)), (1, (0, 0, 0))], "{events:?}");
    let dom = page.dom();
    assert!(
        !events.iter().any(|event| matches!(
            event,
            PaintEvent::Box(fragment) if dom.attr(fragment.node(), "id") == Some("s")
        )),
        "{events:?}"
    );
}

/// An inline element keeps its box where the `::first-line` leaves its color
/// and font size alone, as with other inherited values, or where the element
/// sets them itself.
#[test]
fn inline_element_with_the_same_color_and_size_keeps_its_box() {
    for (first_line, own) in [
        ("font-weight:bold", ""),
        ("color:rgb(255,0,0)", "color:blue"),
    ] {
        assert_eq!(
            line_order(
                "<p id=p>A<span id=s>B</span></p>",
                &format!("#p::first-line {{{first_line}}} #s {{border:1px solid;{own}}}"),
            ),
            ["box p", "box s", "text 0"],
            "{first_line} {own}"
        );
    }
}

/// A translucent `::first-line` holds the piece of an element it restyles
/// even where the element has no box on later lines.
#[test]
fn translucent_first_line_holds_the_pieces_it_restyles() {
    assert_eq!(
        line_order(
            "<p id=p>A<span id=s>B</span><br>C</p>",
            "#p::first-line {opacity:.5;color:rgb(255,0,0)} #s {background:blue}",
        ),
        ["box p", "text 1", "push 0.5", "box s 0", "text 0", "pop"]
    );
}

/// The pieces of a restyled element are in the columns and on the pages
/// where its lines are.
#[test]
fn restyled_pieces_follow_their_lines_over_columns_and_pages() {
    let colors = |page: &raikiri_html::Page<'_>| {
        let runs = page.text_runs();
        page.paint_order_for_text_runs(&runs)
            .into_iter()
            .filter_map(|event| match event {
                PaintEvent::LineBox(piece) => {
                    let color = piece.style.color;
                    Some((piece.line.index, (color.r, color.g, color.b)))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let result = lay_out_with_font(
        "<div style='columns:2;column-gap:0;width:100px;height:10px'>\
         <p id=p>A<span id=s>B<br>C</span></p></div>",
        "p {margin:0} #p::first-line {color:rgb(255,0,0)} #s {background:blue}",
    );
    let page = result.page(0).unwrap();
    let runs = page.text_runs();
    let text = runs.iter().find(|run| run.text == "C").unwrap();
    let first = page
        .paint_order_for_text_runs(&runs)
        .into_iter()
        .find_map(|event| match event {
            PaintEvent::LineBox(piece) if piece.line == text.line => Some(piece),
            _ => None,
        })
        .unwrap();
    assert_eq!(first.rect.x, text.origin.0);
    assert_eq!(colors(&page), [(0, (255, 0, 0)), (1, (0, 0, 0))]);
    let result = lay_out_with_font(
        "<p id=p>A<span id=s>B<br>C<br>D<br>E</span></p>",
        "@page {size:200px 20px;margin:0} p {margin:0} \
         #p::first-line {color:rgb(255,0,0)} #s {background:blue}",
    );
    assert_eq!(
        colors(&result.page(0).unwrap()),
        [(0, (255, 0, 0)), (1, (0, 0, 0))]
    );
    assert_eq!(
        colors(&result.page(1).unwrap()),
        [(2, (0, 0, 0)), (3, (0, 0, 0))]
    );
}

/// A `::before` on the first line carries the values the `::first-line` gives
/// it, and a `::after` on a later line its own.
#[test]
fn generated_boxes_carry_the_first_line_values_on_the_first_line() {
    let result = lay_out_with_font(
        "<p id=p>A<br>B</p>",
        "p {margin:0} #p::first-line {color:rgb(255,0,0)} \
         #p::before, #p::after {content:'X';background:blue}",
    );
    let page = result.page(0).unwrap();
    let runs = page.text_runs();
    let color_of = |kind: GeneratedKind| {
        let generated = page
            .paint_order_for_text_runs(&runs)
            .into_iter()
            .find_map(|event| match event {
                PaintEvent::GeneratedBox(generated) if generated.kind == kind => Some(generated),
                _ => None,
            })
            .unwrap();
        let color = generated.style.color;
        (generated.line.index, (color.r, color.g, color.b))
    };
    assert_eq!(color_of(GeneratedKind::Before), (0, (255, 0, 0)));
    assert_eq!(color_of(GeneratedKind::After), (1, (0, 0, 0)));
}

/// The line pieces of a split inline element are clipped like its box, and
/// an element without prepared pieces keeps its box.
#[test]
fn split_inline_line_pieces_keep_their_clips() {
    let result = lay_out_with_font(
        "<div style='overflow:hidden;height:15px'><p id=p>A<span id=s>B<br>C</span></p></div>",
        "p {margin:0} #p::first-line {opacity:.5} #s {background:red}",
    );
    let page = result.page(0).unwrap();
    let runs = page.text_runs();
    let events = page.paint_order_for_text_runs(&runs);
    let pieces: Vec<usize> = events
        .iter()
        .enumerate()
        .filter_map(|(index, event)| matches!(event, PaintEvent::LineBox(_)).then_some(index))
        .collect();
    assert_eq!(pieces.len(), 2, "{events:?}");
    let open_clips = |end: usize| {
        events[..end].iter().fold(0i32, |open, event| match event {
            PaintEvent::PushClip(_, ClipKind::Overflow) => open + 1,
            PaintEvent::PopClip => open - 1,
            _ => open,
        })
    };
    for index in pieces {
        assert_eq!(open_clips(index), 1, "{events:?}");
    }
    // Inside columns, a piece is where its line's text is.
    let result = lay_out_with_font(
        "<div style='columns:2;column-gap:0;width:100px;height:10px'>\
         <p id=p>A<span id=s>B<br>C</span></p></div>",
        "p {margin:0} #p::first-line {opacity:.5} #s {background:red}",
    );
    let page = result.page(0).unwrap();
    let runs = page.text_runs();
    let text = runs.iter().find(|run| run.text == "C").unwrap();
    let piece = page
        .paint_order_for_text_runs(&runs)
        .into_iter()
        .find_map(|event| match event {
            PaintEvent::LineBox(piece) if piece.line == text.line => Some(piece),
            _ => None,
        })
        .unwrap();
    assert_eq!(piece.rect.x, text.origin.0);
    assert!(piece.rect.y < text.origin.1 && text.origin.1 <= piece.rect.y + piece.rect.height);
    // Vertical lines have pieces as horizontal ones do.
    assert_eq!(
        line_order(
            "<p id=p style='writing-mode:vertical-rl'>A<span id=s>B<br>C</span></p>",
            "#p::first-line {opacity:.5} #s {background:red}",
        ),
        line_order(
            "<p id=p>A<span id=s>B<br>C</span></p>",
            "#p::first-line {opacity:.5} #s {background:red}",
        )
    );
    // A paragraph without runs, turned inside columns, has no pieces.
    assert_eq!(
        line_order(
            "<div style='columns:2;height:40px'><div style='transform:rotate(10deg)'>\
             <p id=p>A<span id=s>B<br>C</span></p></div></div>",
            "#p::first-line {opacity:.5} #s {background:red}",
        )
        .iter()
        .filter(|event| event.starts_with("box s"))
        .collect::<Vec<_>>(),
        ["box s"]
    );
}

/// The boxes of the document element and the opacity groups a page paints.
fn root_box_and_group_counts(style: &str) -> (usize, usize) {
    let result = lay_out(
        "<div style='width:100px;height:100px;background:red'></div>",
        &format!("@page {{size:100px 100px;margin:0}} body {{margin:0}} {style}"),
    );
    let page = result.page(0).unwrap();
    let dom = page.dom();
    let events = page.paint_order();
    let roots = events
        .iter()
        .filter(|event| matches!(event, PaintEvent::Box(f) if dom.parent(f.node()).is_none_or(|p| dom.parent(p).is_none())))
        .count();
    let groups = events
        .iter()
        .filter(|event| matches!(event, PaintEvent::PushOpacity(_)))
        .count();
    (roots, groups)
}

#[test]
fn root_with_display_contents_keeps_its_box_and_opacity_group() {
    let block = root_box_and_group_counts("html {opacity:.5}");
    let contents = root_box_and_group_counts("html {display:contents;opacity:.5}");
    assert_eq!(block.1, 1, "{block:?}");
    assert_eq!(contents, block);
}

#[test]
fn text_of_a_root_with_display_contents_paints_inside_its_opacity_group() {
    let text_depths = |style: &str| {
        let result = lay_out_with_font("<p>Text</p>", &format!("p {{margin:0}} {style}"));
        let page = result.page(0).unwrap();
        let runs = page.text_runs();
        let mut depth = 0;
        let mut depths = Vec::new();
        for event in page.paint_order_for_text_runs(&runs) {
            match event {
                PaintEvent::PushOpacity(_) => depth += 1,
                PaintEvent::PopOpacity => depth -= 1,
                PaintEvent::TextLine(_) => depths.push(depth),
                _ => {}
            }
        }
        depths
    };
    let block = text_depths("html {opacity:.5}");
    assert_eq!(block, [1]);
    assert_eq!(text_depths("html {display:contents;opacity:.5}"), block);
}
