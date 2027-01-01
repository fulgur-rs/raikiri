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

#[test]
fn reference_boxes_keep_the_border_radius() {
    let float = |style: &str| {
        let (boxes, _) = layout_of(&format!(
            "<div style='width: 200px'><div style='float: left; width: 80px; height: 80px; \
             border: 5px solid; padding: 5px; {style}'></div><i id=a></i></div>"
        ));
        at(&boxes, "a")[0]
    };
    // Chromium rounds the corners of the margin box and of the padding box
    // with the radii of the border box: 117.3 and 88.2, here rounded up to
    // whole pixels.
    assert_eq!(
        float("margin: 10px; border-radius: 20px; shape-outside: margin-box"),
        118.0
    );
    assert_eq!(
        float("margin: 10px; border-radius: 5px; shape-outside: margin-box"),
        120.0
    );
    assert_eq!(
        float("border-radius: 20px; shape-outside: padding-box"),
        89.0
    );
    assert_eq!(
        float("border-radius: 1px; shape-outside: border-box"),
        100.0
    );
}

#[test]
fn a_content_box_starts_inside_the_border_and_padding() {
    let (boxes, _) = layout_of(
        "<div style='width: 200px'>\
         <div style='float: left; width: 100px; height: 100px; padding-left: 20px; \
         border-left: 30px solid; shape-outside: content-box'></div>\
         <i id=a></i></div>",
    );
    assert_eq!(at(&boxes, "a"), [150.0, 0.0]);
    // An empty content box takes no room from the lines.
    let (boxes, _) = layout_of(
        "<div style='width: 200px'>\
         <div style='float: left; width: 0; height: 100px; padding: 0 20px; \
         shape-outside: content-box'></div><i id=a></i></div>",
    );
    assert_eq!(at(&boxes, "a"), [0.0, 0.0]);
}

#[test]
fn lines_wrap_around_an_ellipse() {
    let (boxes, _) = layout_of(
        "<div style='width: 200px'>\
         <div style='float: left; width: 100px; height: 100px; \
         shape-outside: ellipse(50px 30px)'></div>\
         <i id=a></i><br><i id=b></i><br><i id=c></i></div>",
    );
    // The ellipse spans 20 to 80 down; Chromium puts the third line at 87.3.
    assert_eq!(at(&boxes, "a"), [0.0, 0.0]);
    assert_eq!(at(&boxes, "c"), [88.0, 20.0]);
}

#[test]
fn an_image_shape_needs_a_float() {
    let (boxes, _) = layout_of(&format!(
        "<div style='width: 120px'><div style='width: 100px; height: 20px; \
         shape-outside: url({HALF})'></div><i id=a></i></div>"
    ));
    assert_eq!(at(&boxes, "a"), [0.0, 20.0]);
}

#[test]
fn lines_beside_a_shape_and_a_plain_float() {
    let html = |side: &str| {
        format!(
            "<div style='width: 200px'>\
             <div style='float: left; width: 100px; height: 20px; \
             shape-outside: inset(0 90px 0 0)'></div>\
             <div style='float: {side}; width: 50px; height: 100px'></div>\
             <i id=a></i><br><i id=b></i><br><i id=c></i></div>"
        )
    };
    // A right float leaves the lines beside the shape where they are.
    let (boxes, _) = layout_of(&html("right"));
    assert_eq!(at(&boxes, "a"), [10.0, 0.0]);
    assert_eq!(at(&boxes, "b"), [10.0, 10.0]);
    assert_eq!(at(&boxes, "c"), [0.0, 20.0]);
    // A left float goes beside the margin box of the shaped one, and the
    // lines start after it.
    let (boxes, _) = layout_of(&html("left"));
    for id in ["a", "b", "c"] {
        assert_eq!(at(&boxes, id)[0], 150.0, "{id}");
    }
}

#[test]
fn a_right_shaped_float_placed_on_a_line_shapes_it() {
    let (boxes, _) = layout_of(
        "<div style='width: 120px'><i id=a></i>\
         <div style='float: right; width: 100px; height: 100px; \
         shape-outside: inset(0 0 0 50px)'></div>\
         <i id=b></i><br><i id=c></i></div>",
    );
    assert_eq!(at(&boxes, "a"), [0.0, 0.0]);
    assert_eq!(at(&boxes, "b"), [10.0, 0.0]);
    assert_eq!(at(&boxes, "c"), [0.0, 10.0]);
}

#[test]
fn the_nearer_of_two_right_floats_ends_the_line() {
    let (boxes, _) = layout_of(
        "<div style='width: 200px; text-align: right'>\
         <div style='float: right; width: 100px; height: 20px; \
         shape-outside: inset(0 0 0 90px)'></div>\
         <div style='float: right; width: 50px; height: 10px'></div>\
         <p style='margin: 0'><i id=a></i><br><i id=b></i><br><i id=c></i></p></div>",
    );
    assert_eq!(at(&boxes, "a"), [40.0, 0.0]);
    assert_eq!(at(&boxes, "b"), [180.0, 10.0]);
    assert_eq!(at(&boxes, "c"), [190.0, 20.0]);
}

#[test]
fn a_shape_past_the_margin_box_takes_room_up_to_its_side() {
    let (boxes, _) = layout_of(
        "<div style='width: 300px'>\
         <div style='float: left; width: 100px; height: 100px; \
         shape-outside: circle(10px at 200px 50px)'></div>\
         <i id=a></i><br><i id=b></i><br><i id=c></i><br><i id=d></i><br><i id=e></i></div>",
    );
    assert_eq!(at(&boxes, "d"), [0.0, 30.0]);
    assert_eq!(at(&boxes, "e"), [100.0, 40.0]);
    let (boxes, _) = layout_of(
        "<div style='width: 300px'>\
         <div style='float: right; width: 100px; height: 100px; \
         shape-outside: circle(10px at -50px 50px)'></div>\
         <i id=a></i><br><i id=b></i><br><i id=c></i><br><i id=d></i><br>\
         <i id=e style='width: 250px'></i></div>",
    );
    assert_eq!(at(&boxes, "e"), [0.0, 60.0]);
}

#[test]
fn a_float_with_no_width_left_by_its_margins_takes_no_room() {
    let (boxes, _) = layout_of(
        "<div style='width: 300px'>\
         <div style='float: left; width: 10px; height: 100px; margin-left: -20px; \
         shape-outside: circle(50px)'></div>\
         <i id=a></i><br><i id=b></i><br><i id=c></i><br><i id=d></i><br><i id=e></i></div>",
    );
    for id in ["a", "b", "c", "d", "e"] {
        assert_eq!(at(&boxes, id)[0], 0.0, "{id}");
    }
}

#[test]
fn a_huge_shape_with_a_margin_is_clipped_before_it_is_sampled() {
    let (boxes, _) = layout_of(
        "<div style='width: 200px'>\
         <div style='float: left; width: 100px; height: 100px; \
         shape-outside: polygon(0 0, 1000000000px 0, 0 100px); shape-margin: 1px'></div>\
         <i id=a></i></div>",
    );
    assert_eq!(at(&boxes, "a"), [100.0, 0.0]);
}

#[test]
fn a_tall_shape_with_no_room_beside_it_moves_the_line_past_its_float() {
    let (boxes, _) = layout_of(
        "<div style='width: 120px'>\
         <div style='float: left; width: 100px; height: 10000px; \
         shape-outside: inset(0)'></div>\
         <i id=a style='width: 60px'></i></div>",
    );
    // The line steps a bounded number of pixels down the shape, then goes
    // below the float, which is past the first page.
    assert!(boxes.iter().all(|(id, _)| id != "a"), "{boxes:?}");
}

#[test]
fn a_tentative_shape_that_misses_the_line_takes_none_of_it() {
    let (boxes, _) = layout_of(
        "<div style='width: 300px'><i id=a></i>\
         <div style='float: left; width: 100px; height: 100px; \
         shape-outside: inset(0 90px 0 0)'></div>\
         <div style='float: left; width: 100px; height: 100px; \
         shape-outside: inset(50px 0 0)'></div><i id=b></i></div>",
    );
    // The second shape starts below the first line, so the line is not
    // pushed past its margin box (Chromium keeps it within the first 20px).
    for id in ["a", "b"] {
        let [x, y] = at(&boxes, id);
        assert!(x <= 20.0 && y == 0.0, "{id}: {x}, {y}");
    }
}

#[test]
fn a_huge_curved_shape_flattens_into_a_bounded_outline() {
    for shape in ["circle(1e30px)", "ellipse(1e30px 1e29px)"] {
        let (boxes, _) = layout_of(&format!(
            "<div style='width: 200px'>\
             <div style='float: left; width: 100px; height: 100px; \
             shape-outside: {shape}'></div><i id=a></i></div>"
        ));
        // The shape covers the whole margin box, so the line starts after it.
        assert_eq!(at(&boxes, "a"), [100.0, 0.0], "{shape}");
    }
}

#[test]
fn a_shape_with_no_area_takes_no_room() {
    let first = |shape: &str| {
        let (boxes, _) = layout_of(&format!(
            "<div style='width: 200px'>\
             <div style='float: left; width: 100px; height: 100px; \
             shape-outside: {shape}'></div><i id=a></i></div>"
        ));
        at(&boxes, "a")
    };
    // The lines Chromium lays out beside these shapes.
    for shape in [
        "circle(0px at 50px 5px)",
        "ellipse(0px 20px at 50px 5px)",
        "polygon(0 0, 50px 0, 60px 0)",
        "inset(5px 100px 5px 0)",
    ] {
        assert_eq!(first(shape), [0.0, 0.0], "{shape}");
    }
    // A margin widens the empty shape into an area, and a polygon with an
    // area keeps it.
    assert_eq!(
        first("circle(0px at 50px 5px); shape-margin: 5px"),
        [55.0, 0.0]
    );
    assert_eq!(first("polygon(0 0, 50px 5px, 0 10px)"), [50.0, 0.0]);
}

#[test]
fn an_image_with_no_natural_size_takes_it_from_the_content_box() {
    let svg = |attrs: &str, content: &str| {
        format!(
            "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' {attrs}%3E{content}%3C/svg%3E"
        )
    };
    let left_half = "%3Crect width='1' height='1'/%3E";
    let first = |url: String| {
        let (boxes, _) = layout_of(&format!(
            "<div style='width: 120px'>\
             <div style=\"float: left; width: 100px; height: 20px; \
             shape-outside: url(&quot;{url}&quot;)\"></div><i id=a></i></div>"
        ));
        at(&boxes, "a")
    };
    // A 2:1 ratio fits the 100x20 content box at 40x20, opaque in its left
    // half.
    assert_eq!(first(svg("viewBox='0 0 2 1'", left_half)), [20.0, 0.0]);
    // A transparent image takes no room.
    assert_eq!(first(svg("viewBox='0 0 2 1'", "")), [0.0, 0.0]);
    // With no viewBox, the lengths of the image stay as they are in the
    // content box.
    assert_eq!(
        first(svg("", "%3Crect width='30' height='10'/%3E")),
        [30.0, 0.0]
    );
    let rect = "%3Crect width='30' height='10'/%3E";
    let (boxes, _) = layout_of(&format!(
        "<div style='width: 120px'>\
         <div style=\"float: left; box-sizing: border-box; width: 110px; height: 30px; \
         padding: 5px; shape-outside: url(&quot;{}&quot;)\"></div><i id=a></i></div>",
        svg("", rect)
    ));
    assert_eq!(at(&boxes, "a"), [35.0, 0.0]);
    let (boxes, _) = layout_of(&format!(
        "<div style='width: 120px'>\
         <div style=\"float: left; width: 50%; height: 20px; \
         shape-outside: url(&quot;{}&quot;)\"></div><i id=a></i></div>",
        svg("", rect)
    ));
    assert_eq!(at(&boxes, "a"), [30.0, 0.0]);
    // One natural dimension gives the other through the ratio.
    assert_eq!(
        first(svg("width='40' viewBox='0 0 2 1'", left_half)),
        [20.0, 0.0]
    );
}

#[test]
fn lines_of_a_vertical_flow_wrap_around_the_shape() {
    // The float area covers a 50x40 corner of a 100x100 float: the
    // block-start side of `vertical-rl` (the right), the block-start side
    // of `vertical-lr` (the left), and the line-left side of `sideways-lr`,
    // which is the bottom, in each case at the physical top of the float.
    let cases = [
        (
            "vertical-rl",
            "inset(0 0 60px 50px)",
            [[90.0, 40.0], [80.0, 40.0]],
        ),
        (
            "sideways-rl",
            "inset(0 0 60px 50px)",
            [[90.0, 40.0], [80.0, 40.0]],
        ),
        (
            "vertical-lr",
            "inset(0 50px 60px 0)",
            [[0.0, 40.0], [10.0, 40.0]],
        ),
        (
            "sideways-lr",
            "inset(0 50px 60px 0)",
            [[0.0, 10.0], [10.0, 10.0]],
        ),
    ];
    for (mode, shape, expected) in cases {
        let float = format!(
            "<div style='float: left; width: 100px; height: 100px; shape-outside: {shape}'></div>"
        );
        // The float placed on a line of the paragraph, and by the block
        // flow before it.
        for body in [
            format!("{float}<i id=a></i><br><i id=b></i>"),
            format!("{float}<p style='margin: 0'><i id=a></i><br><i id=b></i></p>"),
        ] {
            let (boxes, _) = layout_of(&format!(
                "<div style='writing-mode: {mode}; height: 120px'>{body}</div>"
            ));
            assert_eq!(
                [at(&boxes, "a"), at(&boxes, "b")],
                expected,
                "{mode}: {body}"
            );
        }
    }
}

#[test]
fn a_vertical_float_from_a_line_shapes_the_paragraph_after_it() {
    // The float goes on the line after `z` and keeps its float area for
    // the lines of the next paragraph, which start beside it.
    let float = "<div style='float: left; width: 100px; height: 100px; \
                 shape-outside: inset(0 50px 60px 0)'></div>";
    for (mode, expected) in [
        ("vertical-lr", [[10.0, 40.0], [20.0, 40.0]]),
        ("sideways-lr", [[10.0, 10.0], [20.0, 10.0]]),
    ] {
        let (boxes, _) = layout_of(&format!(
            "<div style='writing-mode: {mode}; height: 120px'><div><i id=z></i>{float}</div>\
             <p style='margin: 0'><i id=a></i><br><i id=b></i></p></div>"
        ));
        assert_eq!([at(&boxes, "a"), at(&boxes, "b")], expected, "{mode}");
    }
}

#[test]
fn a_vertical_right_float_and_a_margin_shape_the_lines() {
    // A right float goes to the line-right side, the bottom (the top in
    // `sideways-lr`), and its area covers its 50x40 corner at the physical
    // bottom right. `direction: rtl` starts the lines beside it.
    let right = "<div style='float: right; width: 100px; height: 100px; \
                 shape-outside: inset(60px 0 0 50px)'></div>";
    for (mode, direction, expected) in [
        ("vertical-rl", "ltr", [[90.0, 0.0], [80.0, 0.0]]),
        ("vertical-rl", "rtl", [[90.0, 70.0], [80.0, 70.0]]),
        ("vertical-lr", "ltr", [[0.0, 0.0], [10.0, 0.0]]),
        ("vertical-lr", "rtl", [[0.0, 110.0], [10.0, 110.0]]),
        ("sideways-lr", "ltr", [[0.0, 110.0], [10.0, 110.0]]),
        ("sideways-lr", "rtl", [[0.0, 0.0], [10.0, 0.0]]),
    ] {
        let (boxes, _) = layout_of(&format!(
            "<div style='writing-mode: {mode}; direction: {direction}; height: 120px'>\
             {right}<i id=a></i><br><i id=b></i></div>"
        ));
        assert_eq!(
            [at(&boxes, "a"), at(&boxes, "b")],
            expected,
            "{mode} {direction}"
        );
    }
    // A percentage `shape-margin` takes the container's inline size, its
    // height: 5% of 120px widens the area by 6px.
    let (boxes, _) = layout_of(
        "<div style='writing-mode: vertical-lr; height: 120px'>\
         <div style='float: left; width: 100px; height: 100px; \
         shape-outside: inset(0 50px 60px 0); shape-margin: 5%'></div>\
         <i id=a></i><br><i id=b></i></div>",
    );
    assert_eq!(
        [at(&boxes, "a"), at(&boxes, "b")],
        [[0.0, 46.0], [10.0, 46.0]]
    );
}

/// The left of the first box on each of the ten lines beside a 100px
/// square left float whose shape is the gradient `gradient`.
fn lines_beside_gradient(gradient: &str) -> Vec<f32> {
    let lines: String = (0..10).map(|n| format!("<i id=l{n}></i><br>")).collect();
    let (boxes, _) = layout_of(&format!(
        "<div style='width: 200px'><div style='float: left; width: 100px; height: 100px; \
         shape-outside: {gradient}'></div>{lines}</div>"
    ));
    (0..10).map(|n| at(&boxes, &format!("l{n}"))[0]).collect()
}

#[test]
fn a_linear_gradient_shapes_the_lines_by_its_alpha() {
    // A float too long to sample at one pixel to a CSS pixel still takes
    // its shape.
    let (boxes, _) = layout_of(
        "<div style='width: 200px'><div style='float: left; width: 100px; height: 3000px; \
         shape-outside: linear-gradient(black 50%, transparent 50%)'></div>\
         <i id=a></i></div>",
    );
    assert_eq!(at(&boxes, "a"), [100.0, 0.0]);
    let flat = |x: f32| vec![x; 10];
    let cases: [(&str, Vec<f32>); 11] = [
        (
            "linear-gradient(to right, black 30%, transparent 30%)",
            flat(30.0),
        ),
        (
            "linear-gradient(to left, black 30%, transparent 30%)",
            flat(100.0),
        ),
        (
            "linear-gradient(45deg, black 50%, transparent 50%)",
            vec![9.0, 19.0, 29.0, 39.0, 49.0, 59.0, 69.0, 79.0, 89.0, 99.0],
        ),
        (
            "linear-gradient(to bottom right, black 50%, transparent 50%)",
            vec![99.0, 89.0, 79.0, 69.0, 59.0, 49.0, 39.0, 29.0, 19.0, 9.0],
        ),
        // Stops without a position spread between the ones around them.
        (
            "linear-gradient(to right, black, black, transparent 60%, transparent)",
            flat(60.0),
        ),
        // A transition hint bends the ramp, and a stop or hint before an
        // earlier one moves up to it.
        (
            "linear-gradient(to right, black 20%, 30%, transparent 60%)",
            flat(60.0),
        ),
        (
            "linear-gradient(to right, black 20%, 90%, transparent 60%)",
            flat(90.0),
        ),
        (
            "linear-gradient(to right, black 40%, 0%, transparent 60%)",
            flat(40.0),
        ),
        (
            "linear-gradient(to right, transparent 20px, currentcolor 20px, \
             currentcolor 70px, transparent 70px)",
            flat(70.0),
        ),
        (
            "linear-gradient(to right, lab(50 0 0 / 0.9) 50%, transparent 50%)",
            flat(50.0),
        ),
        (
            "linear-gradient(to right, rgba(0, 0, 0, 0.8), transparent calc(50% + 10px))",
            flat(60.0),
        ),
    ];
    for (gradient, expected) in cases {
        assert_eq!(lines_beside_gradient(gradient), expected, "{gradient}");
    }
}

#[test]
fn a_repeating_gradient_repeats_its_period_or_takes_its_last_stop() {
    let cases = [
        (
            "repeating-linear-gradient(to right, black 10px, transparent 10px)",
            0.0,
        ),
        (
            "repeating-linear-gradient(to right, transparent 10px, black 10px)",
            100.0,
        ),
        (
            "repeating-linear-gradient(to right, transparent 0 10px, black 10px 20px)",
            100.0,
        ),
        (
            "repeating-radial-gradient(black 10px, transparent 10px)",
            0.0,
        ),
        (
            "repeating-radial-gradient(transparent 10px, black 10px)",
            100.0,
        ),
    ];
    for (gradient, x) in cases {
        assert_eq!(lines_beside_gradient(gradient), vec![x; 10], "{gradient}");
    }
}

#[test]
fn a_radial_gradient_shapes_the_lines_by_its_ending_shape() {
    let cases: [(&str, [f32; 10]); 8] = [
        (
            "radial-gradient(30px circle at 0 0, black 99%, transparent 99%)",
            [30.0, 28.0, 21.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        ),
        (
            "radial-gradient(closest-side circle at 20px 50%, black 99%, transparent 99%)",
            [0.0, 0.0, 0.0, 37.0, 40.0, 40.0, 37.0, 0.0, 0.0, 0.0],
        ),
        (
            "radial-gradient(40px 20px at 0 50%, black 99%, transparent 99%)",
            [0.0, 0.0, 0.0, 34.0, 40.0, 40.0, 34.0, 0.0, 0.0, 0.0],
        ),
        (
            "radial-gradient(black 50%, transparent 50%)",
            [0.0, 68.0, 79.0, 84.0, 85.0, 85.0, 84.0, 79.0, 68.0, 0.0],
        ),
        (
            "radial-gradient(closest-side at 30% 50%, black 99%, transparent 99%)",
            [47.0, 53.0, 57.0, 59.0, 60.0, 60.0, 59.0, 57.0, 53.0, 47.0],
        ),
        (
            "radial-gradient(farthest-side at 30% 50%, black 99%, transparent 99%)",
            [70.0, 85.0, 93.0, 98.0, 99.0, 99.0, 98.0, 93.0, 85.0, 70.0],
        ),
        (
            "radial-gradient(closest-corner circle at 20% 20%, black 99%, transparent 99%)",
            [46.0, 48.0, 48.0, 46.0, 39.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        ),
        (
            "radial-gradient(farthest-side circle at 20% 50%, black 50%, transparent 50%)",
            [0.0, 46.0, 54.0, 59.0, 60.0, 60.0, 59.0, 54.0, 46.0, 0.0],
        ),
    ];
    for (gradient, expected) in cases {
        assert_eq!(lines_beside_gradient(gradient), expected, "{gradient}");
    }
}

#[test]
fn a_radial_gradient_with_no_ending_shape_takes_its_last_stop() {
    let cases = [
        ("radial-gradient(0px circle, black, transparent)", 0.0),
        (
            "radial-gradient(0px circle, black 10px, transparent 10px)",
            0.0,
        ),
        ("radial-gradient(0px circle, transparent, black)", 100.0),
        ("radial-gradient(0px 20px, transparent, black)", 100.0),
        ("radial-gradient(20px 0px, black, transparent)", 0.0),
    ];
    for (gradient, x) in cases {
        assert_eq!(lines_beside_gradient(gradient), vec![x; 10], "{gradient}");
    }
}

#[test]
fn a_conic_gradient_shapes_the_lines_by_its_angles() {
    let (top, bottom) = ([100.0; 5], [0.0; 5]);
    let cases = [
        (
            "conic-gradient(black 25%, transparent 25%)",
            [top, bottom].concat(),
        ),
        (
            "conic-gradient(from 90deg, black 0.25turn, transparent 0)",
            [bottom, top].concat(),
        ),
        (
            "conic-gradient(at 0 0, transparent 90deg, black 90deg 135deg, transparent 135deg)",
            vec![100.0; 10],
        ),
    ];
    for (gradient, expected) in cases {
        assert_eq!(lines_beside_gradient(gradient), expected, "{gradient}");
    }
}
