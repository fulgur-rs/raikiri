use super::*;
use raikiri_style::property::{PropertyValue, parse_value};

/// A style with `shape-outside: <value>` and `shape-margin: <margin>`.
fn style(value: &str, margin: &str) -> ComputedValues {
    let mut cv = ComputedValues::initial();
    let mut input = cssparser::ParserInput::new(value);
    let Some(PropertyValue::ShapeOutside(shape)) =
        parse_value("shape-outside", &mut cssparser::Parser::new(&mut input))
    else {
        panic!("shape-outside: {value} does not parse");
    };
    cv.shape_outside = shape;
    let mut input = cssparser::ParserInput::new(margin);
    let Some(PropertyValue::ShapeMargin(margin)) =
        parse_value("shape-margin", &mut cssparser::Parser::new(&mut input))
    else {
        panic!("shape-margin: {margin} does not parse");
    };
    cv.shape_margin = margin;
    cv
}

/// A 100px square float with no margins.
const SQUARE: FloatBoxes = FloatBoxes {
    size: (100.0, 100.0),
    margin: Edges {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    },
    containing_width: 400.0,
};

fn shape(value: &str, margin: &str, boxes: &FloatBoxes) -> FloatShape {
    let cv = style(value, margin);
    FloatShape::of(&cv, &cv, boxes, None).expect("a shape")
}

fn close(actual: Option<f32>, expected: f32) {
    let actual = actual.expect("an edge");
    assert!(
        (actual - expected).abs() < 0.05,
        "edge {actual}, expected {expected}"
    );
}

#[test]
fn none_and_unresolved_images_leave_the_margin_box() {
    let cv = ComputedValues::initial();
    assert_eq!(FloatShape::of(&cv, &cv, &SQUARE, None), None);
    let cv = style("url(a.png)", "0");
    assert_eq!(FloatShape::of(&cv, &cv, &SQUARE, None), None);
}

#[test]
fn a_circle_takes_its_widest_point_over_the_band() {
    let circle = shape("circle(50%)", "0", &SQUARE);
    // The band through the center reaches the right of the circle.
    close(circle.inline_edge(40.0, 60.0, FloatDirection::Left), 100.0);
    close(circle.inline_edge(40.0, 60.0, FloatDirection::Right), 0.0);
    // Near the top the circle is narrow: x = 50 + sqrt(50² - 40²) = 80.
    close(circle.inline_edge(0.0, 10.0, FloatDirection::Left), 80.0);
    close(circle.inline_edge(0.0, 10.0, FloatDirection::Right), 20.0);
    // Below the margin box nothing is left.
    assert_eq!(circle.inline_edge(120.0, 140.0, FloatDirection::Left), None);
}

#[test]
fn shape_margin_grows_the_area_and_the_margin_box_clips_it() {
    let inset = shape("inset(20px)", "10px", &SQUARE);
    close(inset.inline_edge(40.0, 60.0, FloatDirection::Left), 90.0);
    close(inset.inline_edge(40.0, 60.0, FloatDirection::Right), 10.0);
    // The margin rounds the corner: 10px above the inset, nothing reaches.
    assert_eq!(inset.inline_edge(0.0, 9.0, FloatDirection::Left), None);
    // A margin wider than the room left is clipped by the margin box.
    let wide = shape("inset(20px)", "50px", &SQUARE);
    close(wide.inline_edge(40.0, 60.0, FloatDirection::Left), 100.0);
}

#[test]
fn boxes_and_polygons_follow_the_float_boxes() {
    let boxes = FloatBoxes {
        margin: Edges {
            top: 10.0,
            right: 10.0,
            bottom: 10.0,
            left: 10.0,
        },
        ..SQUARE
    };
    let border = shape("border-box", "0", &boxes);
    close(border.inline_edge(40.0, 60.0, FloatDirection::Left), 90.0);
    assert_eq!(border.inline_edge(0.0, 5.0, FloatDirection::Left), None);
    let margin = shape("margin-box", "0", &boxes);
    close(margin.inline_edge(0.0, 5.0, FloatDirection::Left), 100.0);
    // A triangle widens downwards.
    let triangle = shape("polygon(0 0, 100% 100%, 0 100%)", "0", &SQUARE);
    close(triangle.inline_edge(20.0, 30.0, FloatDirection::Left), 30.0);
    close(triangle.inline_edge(70.0, 80.0, FloatDirection::Left), 80.0);
}

#[test]
fn an_image_takes_the_rows_above_the_threshold_over_the_content_box() {
    // A 4x2 image: the top row is opaque in its left half, the bottom row
    // only half transparent across its width.
    let mut rgba = vec![0u8; 4 * 2 * 4];
    for x in 0..2 {
        rgba[x * 4 + 3] = 255;
    }
    for x in 0..4 {
        rgba[(4 + x) * 4 + 3] = 128;
    }
    let image = raikiri_traits::DecodedImage::new(4, 2, rgba);
    let mut cv = style("url(a.png)", "0");
    let stretched = ShapeImage {
        pixels: &image,
        natural: None,
    };
    let area = FloatShape::of(&cv, &cv, &SQUARE, Some(stretched)).expect("a shape");
    close(area.inline_edge(10.0, 20.0, FloatDirection::Left), 50.0);
    close(area.inline_edge(60.0, 70.0, FloatDirection::Left), 100.0);
    cv.shape_image_threshold = 0.6;
    let area = FloatShape::of(&cv, &cv, &SQUARE, Some(stretched)).expect("a shape");
    close(area.inline_edge(10.0, 20.0, FloatDirection::Left), 50.0);
    assert_eq!(area.inline_edge(60.0, 70.0, FloatDirection::Left), None);
    // At its natural size the image covers the top-left 4x2 pixels.
    let natural = ShapeImage {
        natural: Some(raikiri_traits::ImageIntrinsicSize::new(
            Some(4.0),
            Some(2.0),
            None,
        )),
        ..stretched
    };
    let area = FloatShape::of(&cv, &cv, &SQUARE, Some(natural)).expect("a shape");
    close(area.inline_edge(0.0, 1.0, FloatDirection::Left), 2.0);
    assert_eq!(area.inline_edge(10.0, 20.0, FloatDirection::Left), None);
}

#[test]
fn paths_and_shapes_follow_their_curves() {
    let boxes = FloatBoxes {
        size: (200.0, 200.0),
        ..SQUARE
    };
    // circle(45px at 45px 100px) drawn with cubic Béziers.
    let path = shape(
        "path('M 45 55 C 69.8528 55 90 75.1472 90 100 C 90 124.8528 69.8528 145 45 145 \
         C 20.1472 145 0 124.8528 0 100 C 0 75.1472 20.1472 55 45 55 Z')",
        "0",
        &boxes,
    );
    let circle = shape("circle(45px at 45px 100px)", "0", &boxes);
    for (top, bottom) in [(40.0, 60.0), (60.0, 80.0), (80.0, 100.0), (140.0, 160.0)] {
        let edge = circle.inline_edge(top, bottom, FloatDirection::Left);
        close(
            path.inline_edge(top, bottom, FloatDirection::Left),
            edge.unwrap(),
        );
    }
    // The band below the curves is clear.
    assert_eq!(path.inline_edge(150.0, 170.0, FloatDirection::Left), None);
}
