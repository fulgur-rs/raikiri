//! The transforms of `raikiri_html::Page::paint_order` against where this
//! painter draws boxes and clips.
//!
//! Each fixture is laid out once through `raikiri_html::layout`. The corners
//! of every marked box and of every overflow clip in the paint order are
//! moved through the enclosing transform events, and the painter must fill
//! or clip a shape with those corners.

use anyrender::Scene;
use anyrender::recording::RenderCommand;
use kurbo::{Affine, BezPath, PathEl, Point};
use raikiri_html::{
    ClipKind, DocumentLayout, FontCollectionBuilder, LayoutConfig, LayoutOptions, LayoutStatus,
    Page, PageDefaults, PaintEvent, PaintRect, PaintTransform, RenderFonts, RenderResources,
    layout, parse_html_with_resources,
};
use raikiri_paint::paint_single_page_with_origin_and_page;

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

fn lay_out(body: &str, css: &str) -> DocumentLayout {
    let html = format!(
        "<!doctype html><html><head><style>@page {{ size: 300px 200px; margin: 20px }} \
         body {{ font: 10px/10px Ahem }} .b {{ background: rgb(255, 0, 0) }} {css}\
         </style></head><body>{body}</body></html>"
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

/// The vertices of `path` under `transform`.
fn vertices(transform: Affine, path: &BezPath) -> Vec<Point> {
    path.elements()
        .iter()
        .filter_map(|element| match *element {
            PathEl::MoveTo(point) | PathEl::LineTo(point) => Some(transform * point),
            _ => None,
        })
        .collect()
}

/// Record the native paint of `page`.
fn native_scene(page: &Page<'_>, page_count: u32) -> Scene {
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
}

/// The vertices of native fills and clips on `page`.
fn painted(page: &Page<'_>, page_count: u32) -> (Vec<Vec<Point>>, Vec<Vec<Point>>) {
    let scene = native_scene(page, page_count);
    let mut fills = Vec::new();
    let mut clips = Vec::new();
    for command in &scene.commands {
        match command {
            RenderCommand::Fill(fill) => {
                fills.push(vertices(fill.transform, &fill.shape));
            }
            RenderCommand::PushClipLayer(clip) => clips.push(vertices(clip.transform, &clip.clip)),
            _ => {}
        }
    }
    (fills, clips)
}

/// The corners of `rect` under `transform`.
fn corners(transform: PaintTransform, rect: PaintRect) -> Vec<Point> {
    [
        (rect.x, rect.y),
        (rect.x + rect.width, rect.y),
        (rect.x + rect.width, rect.y + rect.height),
        (rect.x, rect.y + rect.height),
    ]
    .into_iter()
    .map(|point| {
        let (x, y) = transform.apply(point);
        Point::new(f64::from(x), f64::from(y))
    })
    .collect()
}

/// Whether one of `shapes` has every point of `expected` as a vertex.
fn has_shape(shapes: &[Vec<Point>], expected: &[Point]) -> bool {
    shapes.iter().any(|shape| {
        expected.iter().all(|point| {
            shape
                .iter()
                .any(|vertex| vertex.distance(*point) < TOLERANCE)
        })
    })
}

/// Every marked box and every overflow clip of every page is where the
/// painter draws it. Returns how many were checked.
fn assert_matches_paint(body: &str, css: &str) -> usize {
    let result = lay_out(body, css);
    let mut checked = 0;
    for page in result.pages() {
        let (fills, clips) = painted(&page, result.page_count());
        let dom = page.dom();
        let mut transforms = vec![PaintTransform::IDENTITY];
        for event in page.paint_order() {
            let transform = *transforms.last().unwrap();
            match event {
                PaintEvent::PushTransform(own) => transforms.push(transform * own),
                PaintEvent::PopTransform => {
                    transforms.pop().expect("an open transform");
                }
                PaintEvent::Box(fragment) if dom.attr(fragment.node(), "class") == Some("b") => {
                    // The painter fills the whole box; a fragment shares the
                    // edges that the page does not cut.
                    let mut expected = corners(transform, fragment.paint_rect());
                    if fragment.is_last_fragment() == Some(false) {
                        expected.truncate(2);
                    }
                    if fragment.is_first_fragment() == Some(false) {
                        expected.drain(..2);
                    }
                    assert!(
                        has_shape(&fills, &expected),
                        "{body}: page {}: box {expected:?} is not filled; fills: {fills:?}",
                        page.index()
                    );
                    checked += 1;
                }
                // A generated box with the marked background, painted in
                // one piece.
                PaintEvent::GeneratedBox(piece)
                    if piece.style.background_color.r == 255
                        && piece.style.background_color.g == 0
                        && piece.has_start_edge
                        && piece.has_end_edge =>
                {
                    let expected = corners(transform, piece.rect);
                    assert!(
                        has_shape(&fills, &expected),
                        "{body}: page {}: generated box {expected:?} is not filled; fills: {fills:?}",
                        page.index()
                    );
                    checked += 1;
                }
                PaintEvent::PushClip(clip, ClipKind::Overflow) => {
                    let expected = corners(transform, clip.rect);
                    assert!(
                        has_shape(&clips, &expected),
                        "{body}: page {}: clip {expected:?} is not pushed; clips: {clips:?}",
                        page.index()
                    );
                    checked += 1;
                }
                _ => {}
            }
        }
        assert_eq!(transforms.len(), 1, "{body}: every transform is closed");
    }
    checked
}

#[test]
fn transformed_boxes_match_paint() {
    for body in [
        "<div class=\"b\" style=\"height: 20px; transform: rotate(30deg)\"></div>",
        "<div class=\"b\" style=\"height: 20px; transform: translate(7px, 3px)\"></div>",
        "<div class=\"b\" style=\"height: 20px; transform: scale(0.5, 2); transform-origin: 0 0\"></div>",
        "<div class=\"b\" style=\"height: 20px; transform: skew(10deg, 5deg)\"></div>",
        "<div class=\"b\" style=\"height: 20px; transform: matrix(0.8, 0.3, -0.2, 1.1, 7, 3)\"></div>",
        // The inner box turns about itself after the outer offsets.
        "<div class=\"b\" style=\"height: 60px; transform: translate(4px, 6px)\">\
         <div class=\"b\" style=\"position: relative; left: 3px; height: 40px; transform: rotate(-20deg)\">\
         <div class=\"b\" style=\"float: left; position: relative; top: 2px; width: 30px; height: 20px; \
         transform: rotate(45deg) scale(0.5)\"></div></div></div>",
        // Floats and table parts are moved by their relative offsets at
        // paint time.
        "<div class=\"b\" style=\"float: left; position: relative; left: 5px; top: 4px; width: 40px; \
         height: 20px\"></div>",
        "<table><tr><td class=\"b\" style=\"position: relative; left: 6px; top: 2px\">cell</td></tr></table>",
        // Inline elements that layout blockifies, and form controls, are
        // transformable.
        "<span class=\"b\" style=\"float: left; width: 30px; height: 20px; transform: rotate(20deg)\"></span>",
        "<span class=\"b\" style=\"position: absolute; width: 30px; height: 20px; \
         transform: translate(5px, 3px)\"></span>",
        "<button class=\"b\" style=\"display: inline; width: 30px; height: 20px; border: 0; padding: 0; \
         transform: rotate(15deg)\"></button>",
        // A box broken across pages turns about its box on each page.
        "<div class=\"b\" style=\"height: 300px; transform: rotate(2deg)\"></div>",
        // Percentages resolve against the box, in any function of the list.
        "<div class=\"b\" style=\"height: 20px; transform: translate(10%, 5px) rotate(10deg) \
         translateX(3px) translateY(25%) scaleX(0.9) scaleY(1.1)\"></div>",
        // A box above the page still turns the descendants that reach it.
        "<div style=\"position: absolute; top: -100px; left: 20px; width: 60px; height: 50px; \
         transform: rotate(30deg)\"><div class=\"b\" style=\"position: absolute; top: 120px; \
         width: 20px; height: 20px\"></div></div>",
        // `transform-box: content-box` and `fill-box` turn the box about its
        // content box and resolve percentages against it.
        "<div class=\"b\" style=\"height: 20px; padding: 3px 5px 7px 2px; border: solid rgb(0, 0, 255); \
         border-width: 4px 1px 2px 6px; transform: rotate(30deg) translate(10%, 25%); \
         transform-origin: 0 0; transform-box: content-box\"></div>",
        "<div class=\"b\" style=\"width: 50px; height: 20px; padding: 6px; transform: rotate(-15deg); \
         transform-box: fill-box\"></div>",
        // A table header turns about its own copy on each page.
        "<table><thead><tr><th class=\"b\" style=\"transform: rotate(10deg)\">head</th></tr></thead>\
         <tbody><tr><td style=\"height: 250px\">body</td></tr></tbody></table>",
    ] {
        assert!(assert_matches_paint(body, "") > 0, "{body}");
    }
}

#[test]
fn content_box_reference_turns_about_the_content_box() {
    // With `transform-origin: 0 0`, the reference box's top left corner stays
    // where layout put it: the content box's for `content-box` and
    // `fill-box`, the border box's for the other values.
    for (transform_box, inset) in [
        ("content-box", (8.0, 7.0)),
        ("fill-box", (8.0, 7.0)),
        ("border-box", (0.0, 0.0)),
        ("stroke-box", (0.0, 0.0)),
        ("view-box", (0.0, 0.0)),
    ] {
        let result = lay_out(
            &format!(
                "<div class=\"b\" style=\"width: 40px; height: 20px; padding: 4px 0 0 5px; \
                 border: solid rgb(0, 0, 255); border-width: 3px 0 0 3px; \
                 transform: rotate(90deg); transform-origin: 0 0; transform-box: {transform_box}\"></div>"
            ),
            "",
        );
        let page = result.pages().next().expect("page");
        let dom = page.dom();
        let mut transform = None;
        let mut rect = None;
        for event in page.paint_order() {
            match event {
                PaintEvent::PushTransform(own) => transform = Some(own),
                PaintEvent::Box(fragment) if dom.attr(fragment.node(), "class") == Some("b") => {
                    rect = Some(fragment.paint_rect());
                }
                _ => {}
            }
        }
        let (transform, rect) = (transform.expect("transform"), rect.expect("box"));
        let corner = (rect.x + inset.0, rect.y + inset.1);
        let (x, y) = transform.apply(corner);
        assert!(
            (x - corner.0).abs() < 1e-3 && (y - corner.1).abs() < 1e-3,
            "{transform_box}: {corner:?} moved to {:?}",
            (x, y)
        );
    }
}

#[test]
fn content_box_reference_resolves_translation_percentages() {
    // A transform that only translates moves the box by percentages of the
    // reference box: half of the 40px content box, or of the 52px border box.
    let painted_x = |transform_box: &str| {
        let body = format!(
            "<div class=\"b\" style=\"width: 40px; height: 20px; padding: 0 5px 0 4px; \
             border: solid rgb(0, 0, 255); border-width: 0 1px 0 2px; \
             translate: 50%; transform-box: {transform_box}\"></div>"
        );
        assert!(assert_matches_paint(&body, "") > 0, "{body}");
        let result = lay_out(&body, "");
        let page = result.pages().next().expect("page");
        let dom = page.dom();
        let mut transforms = vec![PaintTransform::IDENTITY];
        for event in page.paint_order() {
            let transform = *transforms.last().unwrap();
            match event {
                PaintEvent::PushTransform(own) => transforms.push(transform * own),
                PaintEvent::PopTransform => {
                    transforms.pop();
                }
                PaintEvent::Box(fragment) if dom.attr(fragment.node(), "class") == Some("b") => {
                    let rect = fragment.paint_rect();
                    return transform.apply((rect.x, rect.y)).0;
                }
                _ => {}
            }
        }
        panic!("{transform_box}: no box");
    };
    let content = painted_x("content-box");
    let border = painted_x("border-box");
    assert!((border - content - 6.0).abs() < 1e-3, "{content} {border}");
}

#[test]
fn a_table_cell_content_box_reference_keeps_the_alignment_room() {
    // The room that `vertical-align` leaves around a cell's content is part
    // of the cell's content box: with no border or padding of its own, the
    // cell's content box is its border box.
    let painted_y = |transform_box: &str| {
        let body = format!(
            "<table style=\"border-spacing: 0\"><tr><td class=\"b\" style=\"height: 100px; \
             padding: 0; vertical-align: middle; background: rgb(0, 0, 255); \
             translate: 0 50%; transform-box: {transform_box}\">\
             <div style=\"width: 30px; height: 20px\"></div></td></tr></table>"
        );
        assert!(assert_matches_paint(&body, "") > 0, "{body}");
        let result = lay_out(&body, "");
        let page = result.pages().next().expect("page");
        let dom = page.dom();
        let mut transforms = vec![PaintTransform::IDENTITY];
        for event in page.paint_order() {
            let transform = *transforms.last().unwrap();
            match event {
                PaintEvent::PushTransform(own) => transforms.push(transform * own),
                PaintEvent::PopTransform => {
                    transforms.pop();
                }
                PaintEvent::Box(fragment) if dom.attr(fragment.node(), "class") == Some("b") => {
                    let rect = fragment.paint_rect();
                    return transform.apply((rect.x, rect.y)).1;
                }
                _ => {}
            }
        }
        panic!("{transform_box}: no box");
    };
    let content = painted_y("content-box");
    let border = painted_y("border-box");
    assert!((border - content).abs() < 1e-3, "{content} {border}");
}

#[test]
fn transformed_pseudo_elements_match_paint() {
    for (body, css) in [
        (
            "<p>text</p>",
            "p::before { content: 'x'; display: inline-block; background: rgb(255, 0, 0); \
             transform: rotate(30deg) }",
        ),
        (
            "<div style=\"transform: translate(4px, 3px) rotate(-10deg)\"><p>text</p></div>",
            "p::after { content: 'x'; display: inline-block; width: 20px; height: 15px; \
             position: relative; left: 3px; opacity: 0.5; background: rgb(255, 0, 0); \
             transform: scale(0.5, 1.5) skewX(10deg); transform-origin: 25% 0 }",
        ),
        // The pseudo-element's content box is its reference box.
        (
            "<p>text</p>",
            "p::before { content: 'x'; display: inline-block; padding: 4px 2px 0 6px; \
             background: rgb(255, 0, 0); transform: rotate(20deg); transform-origin: 0 0; \
             transform-box: content-box }",
        ),
        // An image alone in `content` replaces an inline pseudo-element,
        // which makes it transformable.
        (
            "<p>text</p>",
            "p::before { content: url(\"data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%2210%22%20height=%2210%22/%3E\"); \
             background: rgb(255, 0, 0); transform: rotate(15deg) }",
        ),
    ] {
        assert!(assert_matches_paint(body, css) > 0, "{body} {css}");
    }
}

#[test]
fn clips_inside_transforms_match_paint() {
    for body in [
        "<div style=\"overflow: hidden; height: 20px; transform: rotate(10deg)\"><p>clipped</p></div>",
        "<div style=\"transform: translate(5px, 2px)\"><div style=\"overflow: hidden; height: 20px; \
         transform: scale(1.5)\"><p>clipped</p></div></div>",
    ] {
        assert!(assert_matches_paint(body, "") > 0, "{body}");
    }
}

#[test]
fn transformed_bodies_match_paint() {
    for css in [
        "body { transform: rotate(3deg) }",
        "body { transform: translate(4px, 2px) scale(0.9) }",
        "body { padding: 5px 3px; transform: rotate(4deg); transform-origin: 0 0; \
         transform-box: content-box }",
    ] {
        assert!(
            assert_matches_paint("<div class=\"b\" style=\"height: 20px\"></div>", css) > 0,
            "{css}"
        );
    }
}

#[test]
fn boxes_with_singular_transforms_are_left_out() {
    let result = lay_out(
        "<div class=\"b\" style=\"height: 20px; transform: scale(0, 1)\"><p>gone</p></div>",
        "",
    );
    let page = result.pages().next().expect("page");
    let dom = page.dom();
    assert!(!page.paint_order().iter().any(|event| {
        matches!(event, PaintEvent::Box(fragment) if dom.attr(fragment.node(), "class") == Some("b"))
    }));
    // Only the page background is filled.
    let (fills, _) = painted(&page, result.page_count());
    assert_eq!(fills.len(), 1, "{fills:?}");
}

#[test]
fn boxes_inside_columns_keep_their_layout_location() {
    // The column clips are listed at the content they clip, so the paint
    // order does not move the boxes inside columns.
    let result = lay_out(
        "<div style=\"columns: 2; height: 40px\"><div class=\"b\" style=\"height: 10px; \
         transform: translate(3px, 2px)\"></div></div>",
        "",
    );
    let page = result.pages().next().expect("page");
    assert!(
        !page
            .paint_order()
            .iter()
            .any(|event| matches!(event, PaintEvent::PushTransform(_)))
    );
}

#[test]
fn boxes_broken_across_columns_keep_their_layout_location() {
    // Each column fragment resolves a percentage against itself, which the
    // paint order does not express.
    let result = lay_out(
        "<div style=\"columns: 2\"><div class=\"b\" style=\"transform: translateY(10%)\">\
         <p>a</p><p>b</p><p>c</p><p>d</p></div></div>",
        "",
    );
    let page = result.pages().next().expect("page");
    assert!(
        !page
            .paint_order()
            .iter()
            .any(|event| matches!(event, PaintEvent::PushTransform(_)))
    );
}

#[test]
fn fixed_boxes_leave_the_relative_offsets_around_them() {
    // The painter places a fixed box in the page area, apart from the
    // relative offset the float around it is painted with.
    let result = lay_out(
        "<div class=\"b\" style=\"float: left; position: relative; left: 5px; top: 4px; \
         width: 40px; height: 20px\"><div id=\"fixed\" style=\"position: fixed; left: 5px; \
         top: 5px; width: 10px; height: 10px; background: blue\"></div></div>",
        "",
    );
    let page = result.pages().next().expect("page");
    let dom = page.dom();
    let mut transforms = vec![PaintTransform::IDENTITY];
    let mut seen = 0;
    for event in page.paint_order() {
        let transform = *transforms.last().unwrap();
        match event {
            PaintEvent::PushTransform(own) => transforms.push(transform * own),
            PaintEvent::PopTransform => {
                transforms.pop().expect("an open transform");
            }
            PaintEvent::Box(fragment) if dom.attr(fragment.node(), "class") == Some("b") => {
                assert_eq!(transform, PaintTransform::translate(5.0, 4.0));
                seen += 1;
            }
            PaintEvent::Box(fragment) if dom.attr(fragment.node(), "id") == Some("fixed") => {
                assert_eq!(transform, PaintTransform::IDENTITY);
                seen += 1;
            }
            _ => {}
        }
    }
    assert_eq!(seen, 2);
}

#[test]
fn fixed_boxes_inside_a_fixed_containing_block_match_paint() {
    // Each ancestor is the containing block of the fixed box (CSS Transforms
    // 1 §3, CSS Will Change 1 §2, CSS Containment 2 §3.2), so layout places
    // the fixed box against it and the painter must not move it to the page
    // area.
    for ancestor in [
        "will-change: transform",
        "will-change: filter",
        "contain: layout",
        "filter: opacity(1)",
    ] {
        let body = format!(
            "<div style=\"margin: 50px 0 0 30px; width: 100px; height: 60px; {ancestor}\">\
             <div class=\"b\" style=\"position: fixed; left: 5px; top: 7px; width: 10px; \
             height: 10px\"></div></div>"
        );
        assert_eq!(assert_matches_paint(&body, ""), 1, "{body}");
    }
}

#[test]
fn fixed_boxes_ignore_containing_blocks_above_the_body() {
    // Layout looks for the containing block of a fixed box from the body
    // down, so the root element never contains it, and the painter places
    // the box in the page area apart from the body's relative offset.
    for root in ["will-change: transform", "contain: layout"] {
        let css = format!("html {{ {root} }} body {{ position: relative; top: 20px }}");
        let body = "<div class=\"b\" style=\"position: fixed; left: 5px; top: 7px; width: 10px; \
                    height: 10px\"></div>";
        assert_eq!(assert_matches_paint(body, &css), 1, "{css}");
    }
}

/// The commands the painter records for the first page of `body`.
fn recorded(body: &str, css: &str) -> String {
    let document = lay_out(body, css);
    let page = document.page(0).expect("page");
    let (document, cascade, page_box, origin) = page.paint_inputs();
    let mut scene = Scene::new();
    paint_single_page_with_origin_and_page(
        &mut scene, document, cascade, page_box, origin, 0, 1, false,
    )
    .expect("paint");
    // Each layout loads its own copy of the font, so blob ids differ.
    let mut text = format!("{:?}", scene.commands);
    while let Some(start) = text.find("Blob { id: ") {
        let end = start + text[start..].find(',').expect("blob id");
        text.replace_range(start..end, "Blob");
    }
    text
}

#[test]
fn transforms_on_inline_boxes_change_nothing() {
    // CSS Transforms 1 §3: a non-replaced inline box is not transformable,
    // so its transform neither moves it nor makes it a stacking context.
    let body = "<p><span class=s>xx</span> yy <span class=r>zz</span></p>";
    let css = ".s { background: red; border-radius: 4px; padding: 0 3px } \
               .r { position: relative; left: -20px; background: lime }";
    assert_eq!(
        recorded(body, &format!("{css} .s {{ transform: translateX(5px) }}")),
        recorded(body, css),
    );
}

#[test]
fn transformed_boxes_keep_their_rounded_corners() {
    // CSS Backgrounds 3 §5 rounds the corners of the border box whatever
    // transform it is painted through, as Chromium does. Atomic inline boxes
    // and atomic `::before` boxes follow the same rule.
    let image = "url(\"data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20width=%2210%22%20height=%2210%22/%3E\")";
    for (body, css) in [
        (
            "<div class=b></div>",
            ".b { width: 40px; height: 30px; transform: rotate(10deg) }".to_string(),
        ),
        (
            "<p>a<span class=b></span>b</p>",
            ".b { display: inline-block; width: 20px; height: 10px; \
             background: red; transform: rotate(10deg) }"
                .to_string(),
        ),
        (
            "<p>ab</p>",
            format!(
                "p::before {{ content: {image}; padding: 2px; background: red; \
                 transform: rotate(10deg) }}"
            ),
        ),
    ] {
        let rounded = recorded(
            body,
            &format!("{css} .b, p::before {{ border-radius: 4px }}"),
        );
        assert_ne!(rounded, recorded(body, &css), "{css}");
        assert!(
            rounded.contains("CurveTo"),
            "{css}: the fill has round corners"
        );
    }
}

/// The RGBA pixels of the first page of `body`, 300x200.
fn raster(body: &str, css: &str) -> Vec<u8> {
    let document = lay_out(body, css);
    let page = document.page(0).expect("page");
    let scene = native_scene(&page, 1);
    anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| anyrender::PaintScene::append_scene(out, scene, Affine::IDENTITY),
        300,
        200,
    )
}

#[test]
fn transformed_and_filtered_circles_stay_round() {
    // A 40px circle placed at (20, 20) by the page margin. Each transform or
    // filter keeps its center red and the corners of its border box clear:
    // under `scale(2)` about its center the border box spans 0..80, and
    // rotating a circle about its center leaves it where it was.
    for (style, center, corner) in [
        ("transform: translateX(30px)", (70, 40), (51, 21)),
        ("transform: rotate(45deg)", (40, 40), (21, 21)),
        ("transform: scale(2)", (40, 40), (3, 3)),
        ("filter: opacity(1)", (40, 40), (21, 21)),
    ] {
        let pixels = raster(
            "<div class=b></div>",
            &format!(
                "body {{ margin: 0 }} .b {{ width: 40px; height: 40px; border-radius: 20px; \
                 {style} }}"
            ),
        );
        let at = |(x, y): (usize, usize)| &pixels[(y * 300 + x) * 4..][..4];
        assert_eq!(at(center), [255, 0, 0, 255], "{style}: center");
        assert_ne!(at(corner), [255, 0, 0, 255], "{style}: corner");
    }
}

#[test]
fn blockified_table_columns_take_their_transform() {
    // CSS Display 3 §2.7: a grid item's `table-column` is blockified, so the
    // box is transformable.
    let body = "<div style=\"display: grid\"><div class=c></div></div>";
    let css = ".c { display: table-column; background: red; height: 10px }";
    assert_ne!(
        recorded(body, &format!("{css} .c {{ transform: translateX(5px) }}")),
        recorded(body, css),
    );
}

#[path = "paint_transform/pseudo_tests.rs"]
mod pseudo_tests;

/// An offset path moves the box in both painters: 20% of the way around
/// a 600px loop (the closing edge is 250px) is 120px along its first edge.
#[test]
fn offset_path_moves_the_box() {
    let body = "<div class=\"b\" style=\"position: absolute; left: 0; top: 0; width: 100px; height: 40px; transform-origin: 0 0; offset-path: path('m 0 0 h 200 v 150 z'); offset-distance: 20%\"></div>";
    assert_eq!(assert_matches_paint(body, ""), 1);
    let result = lay_out(body, "");
    let page = result.pages().next().unwrap();
    let (fills, _) = painted(&page, result.page_count());
    // The page margin puts the unmoved box at (20, 20).
    let moved = |x: f64| [Point::new(x, 20.0), Point::new(x + 100.0, 60.0)];
    assert!(has_shape(&fills, &moved(140.0)), "fills: {fills:?}");
    assert!(!has_shape(&fills, &moved(20.0)), "fills: {fills:?}");
}

#[path = "paint_transform/offset_tests.rs"]
mod offset_tests;
