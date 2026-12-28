use super::*;
use raikiri_style::property::{PropertyValue, parse_value};
use raikiri_style::resolve::ComputedLengthPercentageOrCalc;

fn at(distance: ComputedLengthPercentageOrCalc) -> ComputedValues {
    let mut cv = ComputedValues::initial();
    cv.offset_distance = distance;
    cv
}

fn percent(value: f32) -> ComputedValues {
    at(ComputedLengthPercentageOrCalc::Percent(value))
}

fn px(value: f32) -> ComputedValues {
    at(ComputedLengthPercentageOrCalc::Px(value))
}

/// The ray of `offset-path: <source>`.
fn ray(source: &str) -> RayFunction {
    let mut input = cssparser::ParserInput::new(source);
    let mut parser = cssparser::Parser::new(&mut input);
    match parse_value("offset-path", &mut parser) {
        Some(PropertyValue::OffsetPath(OffsetPath::Ray { ray, .. })) => ray,
        other => panic!("{source}: {other:?}"),
    }
}

/// `point` under `matrix`.
fn apply(matrix: Affine, point: Point) -> Point {
    let [a, b, c, d, e, f] = matrix.0;
    Point::new(a * point.x + c * point.y + e, b * point.x + d * point.y + f)
}

fn assert_near(actual: Point, expected: (f64, f64)) {
    assert!(
        actual.distance(expected.into()) < 1e-3,
        "{actual:?} is not {expected:?}"
    );
}

fn assert_angle(actual: f64, expected: f64) {
    let difference = (actual - expected).rem_euclid(360.0);
    assert!(
        difference.min(360.0 - difference) < 1e-3,
        "{actual} is not {expected}"
    );
}

#[test]
fn a_closed_path_wraps_and_an_open_one_stops_at_its_ends() {
    let square = BezPath::from_svg("M0,0 h100 v100 h-100 z").unwrap();
    let (point, direction) = path_point(&square, true, &percent(37.5));
    assert_near(point, (100.0, 50.0));
    assert_angle(direction, 90.0);
    // Past the end of a closed path the distance goes round again, and
    // before its start it counts back from the end.
    assert_near(path_point(&square, true, &percent(125.0)).0, (100.0, 0.0));
    assert_near(path_point(&square, true, &px(-50.0)).0, (0.0, 50.0));

    let open = BezPath::from_svg("M0,0 h100 v100").unwrap();
    assert_near(path_point(&open, false, &px(500.0)).0, (100.0, 100.0));
    assert_angle(path_point(&open, false, &px(500.0)).1, 90.0);
    assert_near(path_point(&open, false, &px(-20.0)).0, (0.0, 0.0));
    // Where two segments meet, the direction is that of the one that starts
    // there.
    let (point, direction) = path_point(&open, false, &px(100.0));
    assert_near(point, (100.0, 0.0));
    assert_angle(direction, 90.0);
}

#[test]
fn a_path_without_length_stays_at_its_first_point() {
    let point = BezPath::from_svg("M30,40").unwrap();
    assert_eq!(
        path_point(&point, false, &percent(50.0)),
        (Point::new(30.0, 40.0), 0.0)
    );
    let empty_segments = BezPath::from_svg("M30,40 h0 v0 z").unwrap();
    assert_near(
        path_point(&empty_segments, true, &percent(50.0)).0,
        (30.0, 40.0),
    );
}

#[test]
fn an_ellipse_starts_at_its_rightmost_point_and_turns_clockwise() {
    let ellipse = ellipse(Point::new(150.0, 100.0), 50.0, 50.0);
    let (point, direction) = path_point(&ellipse, true, &percent(0.0));
    assert_near(point, (200.0, 100.0));
    assert_angle(direction, 90.0);
    let (point, direction) = path_point(&ellipse, true, &percent(25.0));
    assert_near(point, (150.0, 150.0));
    assert_angle(direction, 180.0);
}

#[test]
fn a_rounded_rect_starts_where_its_top_left_corner_ends() {
    let rect = Rect::new(0.0, 0.0, 100.0, 50.0);
    let corners = rounded_rect(rect, [[10.0, 10.0]; 4]);
    assert_near(path_point(&corners, true, &percent(0.0)).0, (10.0, 0.0));
    // A corner with one radius zero is square.
    let half = rounded_rect(rect, [[10.0, 0.0]; 4]);
    assert_near(path_point(&half, true, &percent(0.0)).0, (0.0, 0.0));
    assert_angle(path_point(&half, true, &percent(0.0)).1, 0.0);
    let square = rounded_rect(rect, [[0.0; 2]; 4]);
    // 300px around: the top edge, then down the right edge.
    let (point, direction) = path_point(&square, true, &px(120.0));
    assert_near(point, (100.0, 20.0));
    assert_angle(direction, 90.0);
}

#[test]
fn ray_sizes_measure_to_the_sides_and_corners() {
    let rect = Rect::new(0.0, 0.0, 200.0, 100.0);
    let start = Point::new(50.0, 50.0);
    let right = Vec2::new(1.0, 0.0);
    assert_eq!(ray_length(RaySize::ClosestSide, rect, start, right), 50.0);
    assert_eq!(ray_length(RaySize::FarthestSide, rect, start, right), 150.0);
    assert!(
        (ray_length(RaySize::ClosestCorner, rect, start, right) - 50.0 * 2f64.sqrt()).abs() < 1e-9
    );
    assert!(
        (ray_length(RaySize::FarthestCorner, rect, start, right) - 150f64.hypot(50.0)).abs() < 1e-9
    );
    assert_eq!(ray_length(RaySize::Sides, rect, start, right), 150.0);
    // An axis-aligned direction from trigonometry has a tiny residue on
    // the other axis, which must not reach the near side.
    let (sin, cos) = 90f64.to_radians().sin_cos();
    assert!((ray_length(RaySize::Sides, rect, start, Vec2::new(sin, -cos)) - 150.0).abs() < 1e-9);
    assert_eq!(
        ray_length(RaySize::Sides, rect, Point::new(-10.0, 50.0), right),
        0.0
    );
}

#[test]
fn a_ray_points_up_at_zero_degrees_and_contain_shortens_it() {
    let cv = percent(100.0);
    let lengths = Lengths::new(&cv, None, (800.0, 600.0));
    let rect = Rect::new(0.0, 0.0, 200.0, 200.0);
    let start = rect.center();
    let up = ray("ray(0deg closest-side)");
    let (point, direction) = ray_point(
        &up,
        &cv,
        &lengths,
        rect,
        start,
        kurbo::Size::new(20.0, 40.0),
    );
    assert_near(point, (100.0, 0.0));
    assert_angle(direction, -90.0);
    let right = ray("ray(90deg closest-side contain)");
    let (point, direction) = ray_point(
        &right,
        &cv,
        &lengths,
        rect,
        start,
        kurbo::Size::new(20.0, 40.0),
    );
    assert_near(point, (180.0, 100.0));
    assert_angle(direction, 0.0);
}

#[test]
fn the_offset_matrix_turns_about_the_anchor() {
    let offset = MotionOffset {
        shift: Vec2::new(10.0, 0.0),
        angle: 90.0,
        anchor: Vec2::new(5.0, 5.0),
    };
    // The anchor point (5, 5) from the transform origin moves by the shift
    // and stays put under the rotation.
    let moved = apply(offset.matrix(), Point::new(5.0, 5.0));
    assert_near(moved, (15.0, 5.0));
    // The transform origin turns a quarter clockwise about the anchor.
    assert_near(apply(offset.matrix(), Point::ORIGIN), (20.0, 0.0));
}

#[test]
fn segments_without_length_are_skipped_and_curves_have_tangents() {
    let stutter = BezPath::from_svg("M0,0 h0 h10").unwrap();
    let (point, direction) = path_point(&stutter, false, &percent(50.0));
    assert_near(point, (5.0, 0.0));
    assert_angle(direction, 0.0);
    let curve = BezPath::from_svg("M0,0 Q10,0 10,10").unwrap();
    assert_angle(path_point(&curve, false, &percent(0.0)).1, 0.0);
    assert_angle(path_point(&curve, false, &percent(100.0)).1, 90.0);
}

#[test]
fn a_control_point_on_an_end_gives_the_direction_of_the_next_one() {
    for (source, start, end) in [
        // The first control point on the start, the last on the end.
        ("M0,0 C0,0 0,100 0,100", 90.0, 90.0),
        ("M0,0 C0,0 0,0 100,0", 0.0, 0.0),
        ("M0,0 C100,0 100,0 100,0", 0.0, 0.0),
        ("M0,0 Q0,0 0,10", 90.0, 90.0),
        ("M0,0 Q10,10 10,10", 45.0, 45.0),
    ] {
        let curve = BezPath::from_svg(source).unwrap();
        assert_angle(path_point(&curve, false, &percent(0.0)).1, start);
        assert_angle(path_point(&curve, false, &percent(100.0)).1, end);
    }
}
