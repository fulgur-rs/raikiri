//! An absolutely positioned or fixed `::before` or `::after` is a box of its
//! own (CSS 2.1 §9.6, §12.1): it is placed against its containing block with
//! its offsets, sizes, margins, borders and padding, from its static
//! position where its offsets are `auto` (CSS 2.1 §10.3.7, §10.6.4), and it
//! paints its background at its stack level.
//!
//! The expected border boxes `[x, y, width, height]` are where Chromium
//! paints the pseudo-element's background for the same markup in an 800px by
//! 600px viewport with no body margin.

use raikiri_html::{
    FontCollectionBuilder, GeneratedKind, LayoutOptions, LayoutStatus, PaintEvent, RenderResources,
    layout, parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

fn lay_out(body: &str) -> raikiri_html::DocumentLayout {
    let fonts = FontCollectionBuilder::new()
        .font_bytes(
            "Ahem",
            include_bytes!("../../raikiri-dom/tests/data/text-autospace/Ahem.ttf").to_vec(),
        )
        .build()
        .unwrap();
    let resources = RenderResources::new().fonts(fonts);
    let html = format!(
        "<!doctype html><style>@page{{size:800px 600px;margin:0}}body{{margin:0;font:10px/10px Ahem}}</style>{body}"
    );
    let parsed = parse_html_with_resources(html.as_bytes(), &resources).unwrap();
    let LayoutStatus::Completed(result) = layout(
        &parsed,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().resources(&resources),
    )
    .unwrap() else {
        panic!("completed layout")
    };
    result
}

/// The border boxes `[x, y, width, height]` of the generated boxes of
/// `kind` that paint on the first page, in paint order.
fn generated_boxes(body: &str, kind: GeneratedKind) -> Vec<[f32; 4]> {
    let document = lay_out(body);
    let page = document.page(0).unwrap();
    let runs = page.text_runs();
    page.paint_order_for_text_runs(&runs)
        .iter()
        .filter_map(|event| match event {
            PaintEvent::GeneratedBox(piece) if piece.kind == kind => {
                let rect = piece.rect;
                Some([rect.x, rect.y, rect.width, rect.height])
            }
            _ => None,
        })
        .collect()
}

fn assert_boxes(rows: &[(&str, GeneratedKind, [f32; 4])]) {
    let failures: Vec<_> = rows
        .iter()
        .filter_map(|&(body, kind, want)| {
            let got = generated_boxes(body, kind);
            let matches = got.len() == 1
                && got[0]
                    .iter()
                    .zip(want)
                    .all(|(got, want)| (got - want).abs() <= 0.5);
            (!matches).then(|| format!("{body}\n  expected {want:?}\n  got {got:?}"))
        })
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

const BEFORE: GeneratedKind = GeneratedKind::Before;
const AFTER: GeneratedKind = GeneratedKind::After;

#[test]
fn an_out_of_flow_pseudo_element_is_placed_against_its_containing_block() {
    assert_boxes(&[
        // Offsets from the top left and the bottom right corners.
        (
            "<style>.p::before{content:'';position:absolute;top:10px;left:20px;width:30px;height:40px;background:#f00}</style><div class=p style='position:relative;width:200px;height:100px'>A</div>",
            BEFORE,
            [20.0, 10.0, 30.0, 40.0],
        ),
        (
            "<style>.p::after{content:'';position:absolute;bottom:10px;right:20px;width:30px;height:40px;background:#f00}</style><div class=p style='position:relative;width:200px;height:100px'>A</div>",
            AFTER,
            [150.0, 50.0, 30.0, 40.0],
        ),
        // The containing block is the padding box of the nearest positioned
        // ancestor, past the element.
        (
            "<style>.p::before{content:'';position:absolute;top:0;left:0;width:30px;height:40px;background:#f00}</style><div style='position:relative;margin:20px;padding:10px'><div class=p style='margin:15px'><div>A</div></div></div>",
            BEFORE,
            [20.0, 20.0, 30.0, 40.0],
        ),
        // A percentage resolves against the containing block's padding box.
        (
            "<style>.p::before{content:'';position:absolute;top:0;left:0;width:50%;height:25%;background:#f00}</style><div class=p style='position:relative;width:300px;height:200px;padding:10px'>A</div>",
            BEFORE,
            [0.0, 0.0, 160.0, 55.0],
        ),
        // An automatic width shrinks to the content, inside the padding and
        // border.
        (
            "<style>.p::before{content:'xx';position:absolute;top:5px;left:5px;padding:3px;border:2px solid #00f;background:#f00}</style><div class=p style='position:relative;width:300px;height:100px'>A</div>",
            BEFORE,
            [5.0, 5.0, 30.0, 20.0],
        ),
        // Opposite offsets and margins size the box.
        (
            "<style>.p::before{content:'';position:absolute;top:0;right:0;bottom:0;left:0;margin:10px;background:#f00}</style><div class=p style='position:relative;width:200px;height:100px'>A</div>",
            BEFORE,
            [10.0, 10.0, 180.0, 80.0],
        ),
        // A fixed box is placed against the viewport.
        (
            "<style>.p::before{content:'';position:fixed;top:30px;left:40px;width:30px;height:40px;background:#f00}</style><div style='margin:50px'><div class=p>A</div></div>",
            BEFORE,
            [40.0, 30.0, 30.0, 40.0],
        ),
        // A floated element holds it like any other.
        (
            "<style>.p::before{content:'';position:absolute;top:10px;left:10px;width:30px;height:40px;background:#f00}</style><div class=p style='position:relative;width:200px;height:100px;float:left'>A</div>",
            BEFORE,
            [10.0, 10.0, 30.0, 40.0],
        ),
    ]);
}

#[test]
fn an_out_of_flow_pseudo_element_without_offsets_keeps_its_static_position() {
    assert_boxes(&[
        // Where the `::before` would start the lines of its element.
        (
            "<style>.p::before{content:'';position:absolute;width:30px;height:40px;background:#f00}</style><div style='height:15px'></div><div class=p style='position:relative;padding:5px 7px'>AAA</div>",
            BEFORE,
            [7.0, 20.0, 30.0, 40.0],
        ),
        // Where the `::after` would follow the text.
        (
            "<style>.p::after{content:'';position:absolute;width:30px;height:40px;background:#f00}</style><div style='height:15px'></div><div class=p style='position:relative;padding:5px 7px'>AAA</div>",
            AFTER,
            [37.0, 20.0, 30.0, 40.0],
        ),
        // Before the block-level children of its element.
        (
            "<style>.p::before{content:'';position:absolute;width:30px;height:40px;background:#f00}</style><div style='position:relative;margin:20px;padding:10px'><div class=p style='margin:15px'><div>A</div></div></div>",
            BEFORE,
            [45.0, 45.0, 30.0, 40.0],
        ),
        // On a line after the block-level children of its element, which
        // aligns an inline-level one to its end.
        (
            "<style>.p::after{content:'';position:absolute;width:30px;height:40px;background:#f00}</style><div class=p style='position:relative;text-align:right;width:300px'><div>A</div></div>",
            AFTER,
            [300.0, 10.0, 30.0, 40.0],
        ),
        (
            "<style>.p::after{content:'';display:block;position:absolute;width:30px;height:40px;background:#f00}</style><div class=p style='position:relative;text-align:right;width:300px'><div>A</div></div>",
            AFTER,
            [0.0, 10.0, 30.0, 40.0],
        ),
        // After the text of an inline element.
        (
            "<style>.p::after{content:'';position:absolute;width:30px;height:40px;background:#f00}</style><div style='padding:20px;position:relative'>AA <span class=p>BB</span> CC</div>",
            AFTER,
            [70.0, 20.0, 30.0, 40.0],
        ),
    ]);
}

#[test]
fn flex_grid_and_inline_elements_hold_out_of_flow_pseudo_elements() {
    assert_boxes(&[
        (
            "<style>.p::before{content:'';position:absolute;top:10px;left:10px;width:30px;height:40px;background:#f00}</style><div class=p style='display:flex;position:relative;width:300px;height:100px'><div>A</div></div>",
            BEFORE,
            [10.0, 10.0, 30.0, 40.0],
        ),
        (
            "<style>.p::before{content:'';position:absolute;top:10px;left:10px;width:30px;height:40px;background:#f00}</style><div class=p style='display:grid;position:relative;width:300px;height:100px'><div>A</div></div>",
            BEFORE,
            [10.0, 10.0, 30.0, 40.0],
        ),
        // A positioned inline element is the containing block.
        (
            "<style>.p::after{content:'';position:absolute;top:0;left:0;width:30px;height:40px;background:#f00}</style><div style='padding:20px'>AA <span class=p style='position:relative'>BB</span> CC</div>",
            AFTER,
            [50.0, 20.0, 30.0, 40.0],
        ),
    ]);
}
/// The paint order on the first page: `box W` for an element's box of
/// width `W`, `before` for the box of a `::before`, and `text` for a text
/// run.
fn paint_order(body: &str) -> Vec<String> {
    let document = lay_out(body);
    let page = document.page(0).unwrap();
    let runs = page.text_runs();
    page.paint_order_for_text_runs(&runs)
        .iter()
        .filter_map(|event| match event {
            PaintEvent::Box(fragment) => Some(format!("box {}", fragment.rect().width)),
            PaintEvent::GeneratedBox(piece) if piece.kind == BEFORE => Some("before".into()),
            PaintEvent::Text(_) | PaintEvent::TextLine(_) => Some("text".into()),
            _ => None,
        })
        .collect()
}

/// The `::before` of an element whose children are blocks is a box among
/// those children: a float paints after the blocks' backgrounds and before
/// their lines, a positioned box after the lines, one with a negative stack
/// level with its own text before the blocks, and a flex item in its `order`
/// among the other items (CSS 2.1 Appendix E, CSS Flexbox 1 §5.4).
#[test]
fn the_pseudo_element_box_of_an_element_with_block_children_paints_in_order() {
    let body = |style: &str, owner: &str| {
        format!(
            "<style>.p::before{{content:'x';{style};width:30px;height:40px;background:red}}</style>\
             <div class=p style='{owner}position:relative;width:300px;height:100px'>\
             <div style='width:200px;flex:none;background:blue'>A</div>\
             <div style='width:100px;height:10px;flex:none;background:green'></div></div>"
        )
    };
    for (style, owner, expected) in [
        (
            "float:left",
            "",
            &["box 300", "box 200", "box 100", "before", "text", "text"][..],
        ),
        (
            "position:absolute",
            "",
            &["box 300", "box 200", "box 100", "text", "before", "text"][..],
        ),
        (
            "position:absolute;z-index:-1",
            "",
            &["box 300", "before", "text", "box 200", "box 100", "text"][..],
        ),
        (
            "position:absolute;z-index:2",
            "",
            &["box 300", "box 200", "box 100", "text", "before", "text"][..],
        ),
        (
            "order:1",
            "display:flex;",
            &["box 300", "box 200", "text", "box 100", "before", "text"][..],
        ),
        (
            "position:absolute",
            "display:flex;",
            &["box 300", "box 200", "text", "box 100", "before", "text"][..],
        ),
    ] {
        let order = paint_order(&body(style, owner));
        // The page and the body come first.
        assert_eq!(&order[2..], expected, "{owner}{style}");
    }
}

/// The box of a `::before` paints on its page among many children of its
/// element, most of them on later pages, which the page leaves unvisited.
#[test]
fn an_out_of_flow_pseudo_element_paints_among_children_on_other_pages() {
    let empty = "<div style='height:100px'></div>".repeat(40);
    assert_boxes(&[(
        &format!(
            "<style>.p::before{{content:'';position:absolute;top:10px;left:20px;\
             width:30px;height:40px;background:red}}</style>\
             <div class=p style='position:relative'>{empty}</div>"
        ),
        BEFORE,
        [20.0, 10.0, 30.0, 40.0],
    )]);
}

/// A fixed `::before` whose containing block is the viewport repeats on
/// every page (CSS 2.1 §9.6.1), at the same place on each.
#[test]
fn a_viewport_fixed_pseudo_element_repeats_on_every_page() {
    for spacer in ["", "<div style='height:700px'></div>"] {
        let document = lay_out(&format!(
            "<style>.p::before{{content:'';position:fixed;top:10px;left:20px;\
             width:30px;height:40px;background:red}}</style>\
             {spacer}<div class=p style='height:1200px'></div>",
        ));
        let pages: Vec<_> = document
            .pages()
            .map(|page| {
                let runs = page.text_runs();
                page.paint_order_for_text_runs(&runs)
                    .iter()
                    .filter_map(|event| match event {
                        PaintEvent::GeneratedBox(piece) if piece.kind == BEFORE => {
                            let rect = piece.rect;
                            Some([rect.x, rect.y, rect.width, rect.height])
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        let count = pages.len();
        assert_eq!(
            pages,
            vec![vec![[20.0, 10.0, 30.0, 40.0]]; count],
            "{spacer}"
        );
        assert!(count >= 2, "{spacer}");
    }
    // A transformed element contains its fixed descendants (CSS Transforms
    // 1 §3), and so does a filtered inline element (CSS Filter Effects 1
    // §3), so the box stays with the element on its first page.
    for markup in [
        "<div style='height:1200px'>a <span class=p style='filter:blur(0)'>b</span></div>",
        "<div class=p style='height:1200px;transform:translateX(0)'></div>",
    ] {
        let document = lay_out(&format!(
            "<style>.p::before{{content:'';position:fixed;top:10px;left:20px;\
         width:30px;height:40px;background:red}}</style>{markup}",
        ));
        let counts: Vec<_> = document
        .pages()
        .map(|page| {
            let runs = page.text_runs();
            page.paint_order_for_text_runs(&runs)
                .iter()
                .filter(|event| matches!(event, PaintEvent::GeneratedBox(piece) if piece.kind == BEFORE))
                .count()
        })
        .collect();
        assert_eq!(counts[0], 1, "{markup}");
        assert!(
            counts[1..].iter().all(|&count| count == 0),
            "{markup} {counts:?}"
        );
    }
}

/// The opacity of an out-of-flow `::before` composites its box as a group
/// (CSS Color 4 §3.3), as it does for a floated one.
#[test]
fn an_out_of_flow_pseudo_element_paints_inside_its_opacity() {
    for style in ["position:absolute", "position:fixed", "float:left"] {
        let document = lay_out(&format!(
            "<style>.p::before{{content:'';{style};opacity:0.5;\
             width:30px;height:40px;background:red}}</style>\
             <div class=p style='position:relative'></div>"
        ));
        let page = document.page(0).unwrap();
        let runs = page.text_runs();
        let events: Vec<_> = page
            .paint_order_for_text_runs(&runs)
            .iter()
            .filter_map(|event| match event {
                PaintEvent::PushOpacity(alpha) => Some(format!("push {alpha}")),
                PaintEvent::PopOpacity => Some("pop".into()),
                PaintEvent::GeneratedBox(piece) if piece.kind == BEFORE => Some("before".into()),
                _ => None,
            })
            .collect();
        assert_eq!(events, ["push 0.5", "before", "pop"], "{style}");
    }
}

/// The transform of an out-of-flow `::before` moves its box (CSS
/// Transforms 1 §3), as it does for a floated one.
#[test]
fn an_out_of_flow_pseudo_element_paints_inside_its_transform() {
    for style in ["position:absolute", "position:fixed", "float:left"] {
        let document = lay_out(&format!(
            "<style>.p::before{{content:'';{style};transform:translateX(50px);\
             width:30px;height:40px;background:red}}</style>\
             <div class=p style='position:relative'></div>"
        ));
        let page = document.page(0).unwrap();
        let runs = page.text_runs();
        let events: Vec<_> = page
            .paint_order_for_text_runs(&runs)
            .iter()
            .filter_map(|event| match event {
                PaintEvent::PushTransform(_) => Some("push"),
                PaintEvent::PopTransform => Some("pop"),
                PaintEvent::GeneratedBox(piece) if piece.kind == BEFORE => Some("before"),
                _ => None,
            })
            .collect();
        assert_eq!(events, ["push", "before", "pop"], "{style}");
    }
}

/// The box of a `::before` with a negative stack level paints, with its own
/// text, before the in-flow blocks among the children of its element, also
/// when the element is not positioned and its lines wait for the blocks'
/// backgrounds (CSS 2.1 Appendix E step 3).
#[test]
fn a_negative_level_pseudo_element_box_paints_before_the_blocks() {
    let order = paint_order(
        "<style>.p::before{content:'x';position:absolute;z-index:-1;\
         width:30px;height:40px;background:red}</style>\
         <div class=p style='width:300px'>\
         <div style='width:200px;background:blue'>A</div>\
         <div style='width:100px;height:10px;background:green'></div></div>",
    );
    assert_eq!(
        &order[2..],
        ["box 300", "before", "text", "box 200", "box 100", "text"]
    );
}

/// The box of a `::before` with a negative stack level laid out beside the
/// lines of a paragraph paints, with its own text, before those lines (CSS
/// 2.1 Appendix E steps 3 and 7).
#[test]
fn a_negative_level_pseudo_element_box_paints_before_the_lines() {
    for owner in ["div", "span"] {
        let order = paint_order(&format!(
            "<style>.p{{position:relative}}.p::before{{content:'x';position:absolute;\
             z-index:-1;width:30px;height:40px;background:red}}</style>\
             <div style='width:300px'><{owner} class=p>A</{owner}></div>"
        ));
        // The box of the `::before` and its text paint before the text of
        // the paragraph.
        let order: Vec<_> = order
            .iter()
            .filter(|event| !event.starts_with("box"))
            .collect();
        assert_eq!(order, ["before", "text", "text"], "{owner}");
    }
}

/// The box of an out-of-flow `::before` of a positioned inline element with
/// a stack level paints inside that element's stacking context, at the
/// element's level, whatever its own level (CSS 2.1 Appendix E step 8).
#[test]
fn an_out_of_flow_pseudo_element_paints_inside_its_inline_stacking_context() {
    let order = paint_order(
        "<style>.p{position:relative;z-index:0}.p::before{content:'';\
         position:absolute;z-index:2;width:30px;height:40px;background:red}</style>\
         <div><span class=p>A</span></div>\
         <div style='position:absolute;z-index:1;width:60px;height:60px;background:blue'></div>",
    );
    let at = |name: &str| order.iter().position(|event| event == name).unwrap();
    assert!(at("before") < at("box 60"), "{order:?}");
}

/// The box of an out-of-flow `::before` of a translucent inline element
/// paints inside that element's opacity (CSS Color 4 §3.3).
#[test]
fn an_out_of_flow_pseudo_element_paints_inside_its_inline_element_opacity() {
    let document = lay_out(
        "<style>.p::before{content:'';position:absolute;top:0;left:0;\
         width:30px;height:40px;background:red}</style>\
         <div>a <span class=p style='opacity:0.5'>b</span></div>",
    );
    let page = document.page(0).unwrap();
    let runs = page.text_runs();
    let mut depth = 0;
    let mut inside = Vec::new();
    for event in page.paint_order_for_text_runs(&runs) {
        match event {
            PaintEvent::PushOpacity(_) => depth += 1,
            PaintEvent::PopOpacity => depth -= 1,
            PaintEvent::GeneratedBox(piece) if piece.kind == BEFORE => inside.push(depth),
            _ => {}
        }
    }
    assert_eq!(inside, [1]);
}

/// The clip of an element that does not contain its out-of-flow `::before`
/// leaves the pseudo-element's box alone (CSS Overflow 3 §3).
#[test]
fn an_out_of_flow_pseudo_element_escapes_its_elements_clip() {
    for (position, content) in [
        ("fixed", "<div>a</div>"),
        ("absolute", "<div>a</div>"),
        ("absolute", "a"),
    ] {
        let document = lay_out(&format!(
            "<style>.p::before{{content:'';position:{position};top:50px;left:20px;\
             width:30px;height:20px;background:red}}</style>\
             <div class=p style='overflow:hidden;height:10px'>{content}</div>"
        ));
        let page = document.page(0).unwrap();
        let runs = page.text_runs();
        let mut depth = 0;
        let mut inside = Vec::new();
        for event in page.paint_order_for_text_runs(&runs) {
            match event {
                PaintEvent::PushClip(..) => depth += 1,
                PaintEvent::PopClip => depth -= 1,
                PaintEvent::GeneratedBox(piece) if piece.kind == BEFORE => inside.push(depth),
                _ => {}
            }
        }
        assert_eq!(inside, [0], "{position} {content}");
    }
}
