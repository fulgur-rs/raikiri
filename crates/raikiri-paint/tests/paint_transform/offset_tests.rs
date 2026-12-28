//! The offset transform of CSS Motion Path 1 for each kind of path.

use super::*;
use raikiri_dom::paint_rules::offset_transform;

/// The offset matrix of `#m`: an absolutely positioned 20px × 10px box at
/// the top left corner of the page area, which is its containing block
/// (260px × 160px). With the transform origin at the box's corner and no
/// rotation, the translation is the point on the path.
fn offset(style: &str, extra: &str) -> [f64; 6] {
    let body = format!(
        "<div id=\"m\" style=\"position: absolute; left: 0; top: 0; width: 20px; \
         height: 10px; transform-origin: 0 0; offset-rotate: 0deg; {style}\"></div>{extra}"
    );
    let result = lay_out(&body, "");
    let page = result.pages().next().unwrap();
    let (document, cascade, _, _) = page.paint_inputs();
    let id = (0..cascade.computed.len())
        .find(|&id| document.element_attribute(id, "id") == Some("m"))
        .expect("#m");
    offset_transform(document, cascade, id)
}

const SVG: &str = "<svg width=\"0\" height=\"0\">\
    <rect id=\"r\" x=\"10\" y=\"20\" width=\"100\" height=\"50\"/>\
    <rect id=\"rr\" width=\"100\" height=\"50\" rx=\"10\"/>\
    <rect id=\"rc\" width=\"100\" height=\"50\" rx=\"80\" ry=\"8\"/>\
    <rect id=\"rb\" width=\"100\" height=\"50\" rx=\"-1\" ry=\"oops\"/>\
    <line id=\"l\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"40\"/>\
    <polyline id=\"pl\" points=\"0,0 30,0 30,40\"/>\
    <polygon id=\"pg\" points=\"0,0 40,0 40,30\"/>\
    <ellipse id=\"e\" cx=\"50\" cy=\"50\" rx=\"20\" ry=\"10\"/>\
    <circle id=\"c\" cx=\"50px\" cy=\"50\" r=\"5\"/>\
    <path id=\"p\" d=\"M5,5 h10\"/></svg><div id=\"d\"></div>\
    <svg width=\"0\" height=\"0\"><path id=\"bad\" d=\"M5,5 A\"/><path id=\"pts\"/><g id=\"g\"/></svg>";

fn assert_offset(cases: &[(&str, [f64; 6])]) {
    for (style, expected) in cases {
        let actual = offset(style, SVG);
        assert!(
            actual
                .iter()
                .zip(expected)
                .all(|(actual, expected)| (actual - expected).abs() < 1e-3),
            "{style}: {actual:?} is not {expected:?}"
        );
    }
}

/// A pure translation to `(x, y)`.
const fn to(x: f64, y: f64) -> [f64; 6] {
    [1.0, 0.0, 0.0, 1.0, x, y]
}

#[test]
fn svg_shape_elements_lay_their_paths_in_the_reference_box() {
    assert_offset(&[
        // The rect runs clockwise from its top left corner.
        (
            "offset-path: url(#r); offset-distance: 110px",
            to(110.0, 30.0),
        ),
        // A missing radius takes the other's value; a radius stops at half
        // its side; an invalid one is missing.
        ("offset-path: url(#rr)", to(10.0, 0.0)),
        ("offset-path: url(#rc)", to(50.0, 0.0)),
        ("offset-path: url(#rb)", to(0.0, 0.0)),
        ("offset-path: url(#l); offset-distance: 50%", to(0.0, 20.0)),
        (
            "offset-path: url(#pl); offset-distance: 50px",
            to(30.0, 20.0),
        ),
        // A polygon is closed: 10px back from the start is on the edge
        // that closes it.
        (
            "offset-path: url(#pg); offset-distance: -10px",
            to(8.0, 6.0),
        ),
        ("offset-path: url(#e)", to(70.0, 50.0)),
        ("offset-path: url(#c)", to(55.0, 50.0)),
        ("offset-path: url(#p); offset-distance: 100%", to(15.0, 5.0)),
        // Anything else stays where the box is.
        ("offset-path: url(#d)", to(0.0, 0.0)),
        ("offset-path: url(#missing)", to(0.0, 0.0)),
        ("offset-path: url(other.svg#p)", to(0.0, 0.0)),
        ("offset-path: url(#bad)", to(0.0, 0.0)),
        ("offset-path: url(#pts)", to(0.0, 0.0)),
        ("offset-path: url(#g)", to(0.0, 0.0)),
    ]);
}

#[test]
fn basic_shapes_and_coord_boxes_lay_their_paths_in_the_reference_box() {
    assert_offset(&[
        ("offset-path: inset(10px 20px round 5px)", to(25.0, 10.0)),
        // Insets past the box scale down in proportion: 75% on both sides
        // of the 260px box meet in its middle.
        ("offset-path: inset(0 75%)", to(130.0, 0.0)),
        // Half of 260 + 160 + the 305.3px diagonal.
        (
            "offset-path: polygon(0 0, 100% 0, 100% 100%); offset-distance: 50%",
            to(260.0, 102.643),
        ),
        (
            "offset-path: ellipse(farthest-side closest-side at 50px 40px)",
            to(260.0, 40.0),
        ),
        (
            "offset-path: ellipse(closest-side closest-side at 50px 40px)",
            to(100.0, 40.0),
        ),
        // A single radius is invalid, which leaves the element in place.
        (
            "offset-path: ellipse(closest-side at 50px 40px)",
            to(0.0, 0.0),
        ),
        (
            "offset-path: ellipse(10px 20px at 50px 40px)",
            to(60.0, 40.0),
        ),
        ("offset-path: circle(10px at 30px 30px)", to(40.0, 30.0)),
        (
            "offset-path: circle(farthest-side at 30px 30px)",
            to(260.0, 30.0),
        ),
        ("offset-path: circle(at 30px 30px)", to(60.0, 30.0)),
        // A corner radius reaches the closest or farthest corner of the
        // reference box, for both radii of an ellipse.
        (
            "offset-path: circle(closest-corner at 30px 30px)",
            to(30.0 + 30.0_f64.hypot(30.0), 30.0),
        ),
        (
            "offset-path: ellipse(farthest-corner farthest-corner at 50px 40px)",
            to(50.0 + 210.0_f64.hypot(120.0), 40.0),
        ),
        // `rect()` and `xywh()` are rectangles too, which start at their top
        // left corner.
        ("offset-path: rect(10px 90% auto 20px)", to(20.0, 10.0)),
        ("offset-path: xywh(30px 40px 50% 50%)", to(30.0, 40.0)),
        // Viewport units resolve against the page area; the circle sits at
        // the center of the reference box.
        ("offset-path: circle(10vw)", to(156.0, 80.0)),
        ("offset-path: content-box", to(0.0, 0.0)),
        ("offset-path: none", to(0.0, 0.0)),
    ]);
}

#[test]
fn rays_start_at_the_offset_position() {
    assert_offset(&[
        // `normal`: the center of the reference box.
        (
            "offset-path: ray(90deg); offset-distance: 10px",
            to(140.0, 80.0),
        ),
        // `auto`: where layout put the box.
        (
            "offset-path: ray(90deg); offset-distance: 10px; offset-position: auto",
            to(10.0, 0.0),
        ),
        (
            "offset-path: ray(90deg); offset-distance: 10px; offset-position: 10px 20px",
            to(20.0, 20.0),
        ),
        (
            "offset-path: ray(90deg at 0 0); offset-distance: 10px",
            to(10.0, 0.0),
        ),
        // A start on the right edge is inside the box: the ray runs back
        // across all of it.
        (
            "offset-path: ray(270deg sides at right center); offset-distance: 100%",
            to(0.0, 80.0),
        ),
    ]);
}

#[test]
fn the_box_turns_about_its_anchor_point() {
    assert_offset(&[
        (
            "offset-path: path('m 0 0'); offset-anchor: 10px 5px",
            to(-10.0, -5.0),
        ),
        (
            "offset-path: path('m 0 0 v 10'); offset-rotate: auto",
            [0.0, 1.0, -1.0, 0.0, 0.0, 0.0],
        ),
        (
            "offset-path: path('m 0 0 v 10'); offset-rotate: reverse",
            [0.0, -1.0, 1.0, 0.0, 0.0, 0.0],
        ),
        // The anchor point defaults to the transform origin, the box's
        // center here, which moves onto the path's start.
        (
            "offset-path: path('m 0 0 v 10'); offset-rotate: auto; transform-origin: 50% 50%",
            [0.0, 1.0, -1.0, 0.0, -10.0, -5.0],
        ),
    ]);
}

/// The offset matrix of `#m` in `body`.
fn offset_in(body: &str) -> [f64; 6] {
    let result = lay_out(body, "");
    let page = result.pages().next().unwrap();
    let (document, cascade, _, _) = page.paint_inputs();
    let id = (0..cascade.computed.len())
        .find(|&id| document.element_attribute(id, "id") == Some("m"))
        .expect("#m");
    offset_transform(document, cascade, id)
}

#[test]
fn an_in_flow_box_lays_its_path_in_its_parent_box() {
    // The parent's padding box starts 2px inside its border box, and its
    // corners keep what is left of the 10px radius. The box itself sits at
    // the parent's content box, 5px further in, so the path's start is
    // 5px up and to the left of it: 8px from the padding box's left edge,
    // where the top left corner ends.
    let body = "<div style=\"border: 2px solid; padding: 5px; border-radius: 10px; \
                width: 100px; height: 50px\">\
                <div style=\"display: contents\"><div id=\"m\" style=\"height: 10px; \
                transform-origin: 0 0; offset-rotate: 0deg; offset-path: padding-box\">\
                </div></div></div>";
    let [.., x, y] = offset_in(body);
    assert!((x - 3.0).abs() < 1e-3 && (y + 5.0).abs() < 1e-3, "{x}, {y}");
}

#[test]
fn an_element_without_computed_values_does_not_move() {
    let result = lay_out("<p>text</p>", "");
    let page = result.pages().next().unwrap();
    let (document, cascade, _, _) = page.paint_inputs();
    assert_eq!(
        offset_transform(document, cascade, usize::MAX),
        to(0.0, 0.0)
    );
}
