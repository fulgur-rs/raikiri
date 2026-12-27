//! The lines beside a float with `shape-outside` wrap around its float area
//! instead of its margin box (CSS Shapes 1 §3), while floats still go beside
//! one another by their margin boxes. The expected positions are the ones
//! Chromium computes for the same markup, with no body margin and `10px
//! Ahem` text.

use raikiri_html::{
    FontCollectionBuilder, LayoutOptions, LayoutStatus, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

const AHEM: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/data/text-autospace/Ahem.ttf"
));

/// A 2x1 image whose left pixel is opaque and right pixel transparent.
const HALF: &str = "data:image/png;base64,\
iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAYAAAD0In+KAAAAD0lEQVR4nGNgYGD4D8QMAAUEAQCwBUiSAAAAAElFTkSuQmCC";

/// The left and top of the elements of `body` that have an `id`, on the
/// first page, and the ids in paint order.
fn layout_of(body: &str) -> (Vec<(String, [f32; 2])>, Vec<String>) {
    let html = format!(
        "<!DOCTYPE html><style>@page {{ size: 800px 600px; margin: 0 }} \
         html, body {{ margin: 0 }} body {{ font: 10px/10px Ahem }} \
         i {{ display: inline-block; height: 10px; width: 10px; vertical-align: top }}</style>{body}"
    );
    let fonts = FontCollectionBuilder::new()
        .font_bytes("Ahem", AHEM.to_vec())
        .build()
        .expect("fonts");
    let resources = RenderResources::new().fonts(fonts);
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
    let page = result.pages().next().expect("a page");
    let dom = page.dom();
    let boxes = page
        .fragments()
        .filter_map(|fragment| {
            let id = dom.attr(fragment.node(), "id")?;
            let rect = fragment.rect();
            Some((id.to_owned(), [rect.x, rect.y]))
        })
        .collect();
    let painted = page
        .paint_order()
        .iter()
        .filter_map(|event| match event {
            raikiri_html::PaintEvent::Box(fragment) => {
                dom.attr(fragment.node(), "id").map(str::to_owned)
            }
            _ => None,
        })
        .collect();
    (boxes, painted)
}

fn at(boxes: &[(String, [f32; 2])], id: &str) -> [f32; 2] {
    boxes
        .iter()
        .find(|(name, _)| name == id)
        .unwrap_or_else(|| panic!("no box {id}"))
        .1
}

#[test]
fn lines_wrap_around_a_circle() {
    let (boxes, _) = layout_of(
        "<div style='width: 120px'>\
         <div style='float: left; width: 100px; height: 100px; \
         shape-outside: circle(50%)'></div>\
         <i id=a></i><br><i id=b></i><br><i id=c></i><br><i id=d></i><br>\
         <i id=e></i></div>",
    );
    // The band of a line reaches as far right as the circle does in it:
    // 50 + √(50² − 40²) = 80 on the first line, the full radius in the
    // middle.
    assert_eq!(at(&boxes, "a"), [80.0, 0.0]);
    assert_eq!(at(&boxes, "b"), [90.0, 10.0]);
    assert_eq!(at(&boxes, "e"), [100.0, 40.0]);
}

#[test]
fn a_right_float_takes_its_left_edge_and_a_margin_grows_it() {
    let (boxes, _) = layout_of(
        "<div style='width: 120px'>\
         <div style='float: right; width: 100px; height: 100px; \
         shape-outside: inset(0 0 0 50px); shape-margin: 10px'></div>\
         <i id=a></i></div>",
    );
    // The inset starts at 70 from the left of the container, the margin
    // takes 10 more.
    assert_eq!(at(&boxes, "a"), [0.0, 0.0]);
    let (boxes, _) = layout_of(
        "<div style='width: 120px; text-align: right'>\
         <div style='float: right; width: 100px; height: 100px; \
         shape-outside: inset(0 0 0 50px); shape-margin: 10px'></div>\
         <i id=a></i></div>",
    );
    assert_eq!(at(&boxes, "a"), [50.0, 0.0]);
}

#[test]
fn an_image_shape_takes_its_opaque_pixels() {
    let (boxes, _) = layout_of(&format!(
        "<div style='width: 120px'>\
         <div style='float: left; width: 100px; height: 20px; \
         shape-outside: url({HALF})'></div><i id=a></i></div>"
    ));
    // The image keeps its natural size: one opaque pixel at the top left.
    assert_eq!(at(&boxes, "a"), [1.0, 0.0]);
}

#[test]
fn a_float_in_a_block_flow_shapes_the_paragraph_after_it() {
    let (boxes, _) = layout_of(
        "<div style='width: 120px'>\
         <div style='float: left; width: 100px; height: 100px; \
         shape-outside: polygon(0 0, 40px 0, 40px 100%, 0 100%)'></div>\
         <p style='margin: 0'><i id=a></i></p></div>",
    );
    assert_eq!(at(&boxes, "a"), [40.0, 0.0]);
}

#[test]
fn a_line_too_wide_beside_a_shape_moves_down_until_it_fits() {
    let (boxes, _) = layout_of(
        "<div style='width: 110px'>\
         <div style='float: left; width: 100px; height: 100px; \
         shape-outside: polygon(0 0, 100% 0, 0 100%)'></div>\
         <i id=a style='width: 60px'></i></div>",
    );
    // The triangle leaves 60px from 50px down.
    assert_eq!(at(&boxes, "a"), [50.0, 50.0]);
}

#[test]
fn a_second_float_goes_below_the_first_by_its_margin_box() {
    let (boxes, _) = layout_of(
        "<div style='width: 150px'>\
         <div id=f1 style='float: left; width: 100px; height: 40px; \
         shape-outside: inset(0 90px 0 0)'></div>\
         <div id=f2 style='float: left; width: 100px; height: 40px'></div>\
         <i id=a></i></div>",
    );
    assert_eq!(at(&boxes, "f2"), [0.0, 40.0]);
    assert_eq!(at(&boxes, "a"), [10.0, 0.0]);
}

#[test]
fn the_lines_paint_over_the_float_they_overlap() {
    let (_, painted) = layout_of(
        "<div style='width: 120px'>\
         <div id=f style='float: left; width: 100px; height: 100px; \
         background: red; shape-outside: inset(0 90px 0 0)'></div>\
         <i id=a style='background: blue'></i></div>",
    );
    let float = painted.iter().position(|id| id == "f").expect("float");
    let line = painted.iter().position(|id| id == "a").expect("line box");
    assert!(float < line, "{painted:?}");
}

#[test]
fn viewport_units_in_a_shape_take_the_page_size() {
    let (boxes, _) = layout_of(
        "<div style='width: 120px'>\
         <div style='float: left; width: 100px; height: 100px; \
         shape-outside: inset(0 7.5vw 0 0); shape-margin: 1vw'></div>\
         <i id=a></i></div>",
    );
    // The page is 800px wide: the inset leaves 40px, the margin adds 8.
    assert_eq!(at(&boxes, "a"), [48.0, 0.0]);
}

#[test]
fn a_vertical_float_in_a_horizontal_flow_keeps_its_shape() {
    let (boxes, _) = layout_of(
        "<div style='width: 120px'>\
         <div style='float: left; width: 100px; height: 100px; writing-mode: vertical-rl; \
         shape-outside: polygon(0 0, 40px 0, 40px 100%, 0 100%)'></div>\
         <p style='margin: 0'><i id=a></i></p></div>",
    );
    assert_eq!(at(&boxes, "a"), [40.0, 0.0]);
}
