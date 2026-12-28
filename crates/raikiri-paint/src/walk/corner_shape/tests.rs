use super::*;
use kurbo::Shape;

fn contains(path: &BezPath, x: f64, y: f64) -> bool {
    path.contains(Point::new(x, y))
}

#[test]
fn round_corners_stay_unshaped() {
    let radii = Radii::from([[10.0; 2]; 4]);
    assert!(!radii.shaped());
    assert_eq!(*radii, [[10.0; 2]; 4]);
}

#[test]
fn a_bevel_cuts_the_corner_with_a_line() {
    let radii = Radii::new([[50.0; 2]; 4], [0.0; 4]);
    let path = shaped_rect_path(0.0, 0.0, 100.0, 100.0, &radii);
    // A diamond: the middles of the sides are in, the corners and the points
    // just outside the cut lines are out.
    assert!(contains(&path, 50.0, 1.0));
    assert!(contains(&path, 50.0, 50.0));
    assert!(!contains(&path, 2.0, 2.0));
    assert!(!contains(&path, 24.0, 24.0));
    assert!(contains(&path, 26.0, 26.0));
}

#[test]
fn a_notch_leaves_a_square_cut_out() {
    let radii = Radii::new([[25.0; 2]; 4], [f64::NEG_INFINITY; 4]);
    let path = shaped_rect_path(0.0, 0.0, 100.0, 100.0, &radii);
    assert!(!contains(&path, 10.0, 10.0));
    assert!(!contains(&path, 24.0, 24.0));
    assert!(contains(&path, 26.0, 26.0));
    assert!(contains(&path, 30.0, 5.0));
    assert!(contains(&path, 5.0, 30.0));
}

#[test]
fn a_scoop_curves_into_the_box() {
    let radii = Radii::new([[40.0; 2]; 4], [-1.0; 4]);
    let path = shaped_rect_path(0.0, 0.0, 100.0, 100.0, &radii);
    // A quarter circle around the corner is cut out.
    assert!(!contains(&path, 20.0, 20.0));
    assert!(contains(&path, 32.0, 32.0));
}

#[test]
fn a_square_corner_keeps_the_corner_and_round_ones_still_round() {
    let mut shapes = [1.0; 4];
    shapes[0] = f64::INFINITY;
    let radii = Radii::new([[30.0; 2]; 4], shapes);
    assert!(radii.shaped());
    let path = shaped_rect_path(0.0, 0.0, 100.0, 100.0, &radii);
    assert!(contains(&path, 1.0, 1.0));
    assert!(!contains(&path, 99.0, 1.0));
    assert!(contains(&path, 92.0, 8.0) == ((92.0f64 - 70.0).hypot(8.0 - 30.0) <= 30.0));
}

#[test]
fn an_inset_edge_follows_the_shape_inside_the_borders() {
    let radii = Radii::new([[50.0; 2]; 4], [0.0; 4]);
    let inner = radii.inset([[40.0; 2]; 4], (10.0, 10.0, 10.0, 10.0));
    assert_eq!(*inner, [[40.0; 2]; 4]);
    let path = shaped_rect_path(10.0, 10.0, 90.0, 90.0, &inner);
    // The inner bevel lies about 10px inside the outer one, along its
    // normal: the point on the outer line is out, a point 15px inside it in.
    let along = std::f64::consts::FRAC_1_SQRT_2;
    assert!(!contains(&path, 25.0 + 5.0 * along, 25.0 + 5.0 * along));
    assert!(contains(&path, 25.0 + 15.0 * along, 25.0 + 15.0 * along));
    // Where the two cuts meet at the middle of the top side, their union is
    // cut out once: the inner diamond's top lies 10 * sqrt(2) below the
    // inner edge of the top border.
    assert!(!contains(&path, 50.0, 9.0));
    assert!(!contains(&path, 50.0, 13.0));
    assert!(contains(&path, 50.0, 16.0));
}

#[test]
fn a_round_cut_reaching_past_the_edge_is_clipped_to_it() {
    // A 100x100 border box with an 80px top left radius and an 80px right
    // border: the padding edge ends at x = 20, inside the round corner's
    // ellipse, so its arc cannot be cut out as a curve.
    let mut shapes = [1.0; 4];
    shapes[2] = f64::INFINITY;
    let mut outer = [[0.0; 2]; 4];
    outer[0] = [80.0, 80.0];
    let radii = Radii::new(outer, shapes).inset([[0.0; 2]; 4], (0.0, 0.0, 80.0, 0.0));
    let path = shaped_rect_path(0.0, 0.0, 20.0, 100.0, &radii);
    assert!(!contains(&path, 40.0, 5.0));
    assert!(!contains(&path, 5.0, 5.0));
    assert!(contains(&path, 10.0, 95.0));
}

#[test]
fn an_outset_edge_moves_the_shape_outwards() {
    let radii = Radii::new([[50.0; 2]; 4], [0.0; 4]);
    let outer = radii.inset([[60.0; 2]; 4], (-10.0, -10.0, -10.0, -10.0));
    let path = shaped_rect_path(-10.0, -10.0, 110.0, 110.0, &outer);
    // The bevel x + y = 50 moves 10px outwards along its normal.
    let along = std::f64::consts::FRAC_1_SQRT_2;
    assert!(contains(&path, 25.0 - 5.0 * along, 25.0 - 5.0 * along));
    assert!(!contains(&path, 25.0 - 15.0 * along, 25.0 - 15.0 * along));
    assert!(contains(&path, 50.0, -9.0));
}

#[test]
fn an_empty_edge_has_no_outline() {
    let radii = Radii::new([[10.0; 2]; 4], [0.0; 4]);
    assert!(
        shaped_rect_path(10.0, 0.0, 10.0, 50.0, &radii)
            .elements()
            .is_empty()
    );
}

#[test]
fn a_round_corner_inside_wide_borders_turns_square() {
    let radii = Radii::new([[10.0; 2]; 4], [1.0, 0.0, 0.0, 0.0]);
    let inner = radii.inset([[0.0; 2]; 4], (20.0, 20.0, 20.0, 20.0));
    let path = shaped_rect_path(20.0, 20.0, 80.0, 80.0, &inner);
    assert!(contains(&path, 21.0, 21.0));
}

#[test]
fn parallel_lines_have_no_intersection() {
    let p = |x, y| Point::new(x, y);
    assert_eq!(
        intersection(p(0.0, 0.0), p(1.0, 0.0), p(0.0, 1.0), p(1.0, 1.0)),
        None
    );
    assert_eq!(
        intersection(p(0.0, 0.0), p(2.0, 0.0), p(1.0, -1.0), p(1.0, 1.0)),
        Some(p(1.0, 0.0))
    );
}

#[test]
fn a_curve_with_a_right_angle_rounding_below_zero_stays_finite() {
    // The last sample of this corner falls at an angle whose cosine rounds
    // to a tiny negative number.
    let radius = 82.8125;
    let points = corner_points(
        Point::new(283.0, 25.0),
        Vec2::new(-radius, 0.0),
        Vec2::new(0.0, radius),
        2.0,
        0.0,
        0.0,
    );
    assert!(points.iter().all(|point| point.is_finite()));
}

#[test]
fn a_curve_leaving_the_inner_edges_is_cut_off_at_them() {
    // Inside 20px borders, the offset bevel line meets the inner edges, and
    // the samples of the curve past them leave no fold in the outline.
    let square = f64::INFINITY;
    let radii = Radii::new([[100.0; 2]; 4], [0.0, square, square, square])
        .inset([[80.0; 2]; 4], (20.0, 20.0, 20.0, 20.0));
    let path = shaped_rect_path(20.0, 20.0, 180.0, 180.0, &radii);
    assert!(contains(&path, 21.0, 150.0));
    assert!(contains(&path, 150.0, 21.0));
    assert!(!contains(&path, 21.0, 105.0));
    assert!(contains(&path, 21.0, 110.0));
    assert!(!contains(&path, 19.0, 150.0));
}

#[test]
fn clipping_to_a_rectangle_keeps_what_lies_inside() {
    let rect = Rect::new(0.0, 0.0, 10.0, 10.0);
    let p = |x, y| Point::new(x, y);
    let clipped = clip_to_rect(
        vec![p(-5.0, 5.0), p(5.0, -5.0), p(15.0, 5.0), p(5.0, 15.0)],
        rect,
    );
    // The diamond covers the whole square.
    assert_eq!(signed_area(&clipped).abs(), 2.0 * 100.0);
    assert!(clip_to_rect(vec![p(20.0, 20.0), p(30.0, 20.0), p(30.0, 30.0)], rect).is_empty());
}

#[test]
fn an_outline_to_stroke_is_one_contour_through_the_curves() {
    let square = f64::INFINITY;
    let radii = Radii::new([[50.0; 2]; 4], [0.0, square, 1.0, -1.0]);
    let path = shaped_outline_path(0.0, 0.0, 100.0, 100.0, &radii);
    let moves = path
        .elements()
        .iter()
        .filter(|element| matches!(element, kurbo::PathEl::MoveTo(_)))
        .count();
    assert_eq!(moves, 1);
    // It starts where the top left bevel ends, passes the square corner and
    // follows the bevel's line.
    assert_eq!(
        path.elements()[0],
        kurbo::PathEl::MoveTo(Point::new(50.0, 0.0))
    );
    assert!(
        path.elements()
            .contains(&kurbo::PathEl::LineTo(Point::new(100.0, 0.0)))
    );
    // The bevel, the two sides of the square corner and the two quarter
    // circles.
    let expected = 50.0 * std::f64::consts::SQRT_2 + 100.0 + 50.0 * std::f64::consts::PI;
    assert!((path.perimeter(0.1) - expected).abs() < 1.0);
    assert!(
        shaped_outline_path(0.0, 0.0, 0.0, 10.0, &radii)
            .elements()
            .is_empty()
    );
}

#[test]
fn overlapping_cuts_are_cut_out_once() {
    // Scoops of 80px around opposite corners of a 100px box overlap around
    // its middle, which stays cut out.
    let radii = Radii::new([[80.0; 2], [0.0; 2], [80.0; 2], [0.0; 2]], [-1.0; 4]);
    let path = shaped_rect_path(0.0, 0.0, 100.0, 100.0, &radii);
    assert!(!contains(&path, 50.0, 50.0));
    assert!(!contains(&path, 10.0, 10.0));
    assert!(!contains(&path, 90.0, 90.0));
    assert!(contains(&path, 90.0, 10.0));
    assert!(contains(&path, 10.0, 90.0));
}

#[test]
fn every_cut_winds_against_the_rectangle() {
    let rectangle = [
        Point::new(0.0, 0.0),
        Point::new(100.0, 0.0),
        Point::new(100.0, 100.0),
        Point::new(0.0, 100.0),
    ];
    let clockwise = signed_area(&rectangle) > 0.0;
    let radii = Radii::new([[30.0; 2]; 4], [0.0; 4]);
    for (index, (corner, to_start, to_end, start_inset, end_inset)) in
        corners(0.0, 0.0, 100.0, 100.0, &radii)
            .into_iter()
            .enumerate()
    {
        for shape in [1.0, 0.0, -1.0, 2.0, -9.0] {
            for inset in [0.0, 5.0, -5.0] {
                let region = corner_region(
                    corner,
                    to_start,
                    to_end,
                    shape,
                    start_inset + inset,
                    end_inset + inset,
                )
                .unwrap();
                assert_ne!(
                    signed_area(&region) > 0.0,
                    clockwise,
                    "corner {index}, shape {shape}, inset {inset}"
                );
            }
        }
    }
}

#[test]
fn corner_extents_reach_past_the_border_widths_for_offset_curves() {
    // A 20px bevel inside 20px borders cuts along x + y = 20 + 20 * sqrt(2),
    // which meets the inner edges 20 * sqrt(2) from the corner; a round
    // corner smaller than the borders cuts nothing.
    let mut shapes = [0.0; 4];
    shapes[1] = 1.0;
    let mut outer = [[20.0; 2]; 4];
    outer[1] = [10.0, 10.0];
    let radii = Radii::new(outer, shapes).inset([[0.0; 2]; 4], (20.0, 20.0, 20.0, 20.0));
    let extents = corner_extents(20.0, 20.0, 80.0, 80.0, &radii);
    let reach = 20.0 * std::f64::consts::SQRT_2;
    for corner in [0, 2, 3] {
        for extent in extents[corner] {
            assert!((extent - reach).abs() < 1e-9, "{extents:?}");
        }
    }
    assert_eq!(extents[1], [0.0; 2]);
}

#[test]
fn an_inset_outline_runs_from_edge_to_edge_without_doubling_back() {
    // The centerline of 40px borders around a 400px box with 100px bevels:
    // each corner is the line x + y = 100 + 20 * sqrt(2), cut where it
    // meets the centerline edge, with no stretch past the crossings.
    let radii =
        Radii::new([[100.0; 2]; 4], [0.0; 4]).inset([[80.0; 2]; 4], (20.0, 20.0, 20.0, 20.0));
    let path = shaped_outline_path(20.0, 20.0, 380.0, 380.0, &radii);
    let cut = 100.0 + 20.0 * std::f64::consts::SQRT_2 - 20.0;
    let bevel = (cut - 20.0) * std::f64::consts::SQRT_2;
    let side = 400.0 - 2.0 * cut;
    assert!(
        (path.perimeter(1e-6) - 4.0 * (bevel + side)).abs() < 1e-6,
        "{}",
        path.perimeter(1e-6)
    );
}

#[test]
fn trimming_keeps_only_the_parts_inside() {
    let rect = Rect::new(0.0, 0.0, 10.0, 10.0);
    // A line that dips outside and back in keeps both inside stretches.
    let points = [
        Point::new(-5.0, 5.0),
        Point::new(5.0, 5.0),
        Point::new(5.0, 15.0),
        Point::new(8.0, 15.0),
        Point::new(8.0, 5.0),
    ];
    assert_eq!(
        trim_to_rect(&points, rect),
        [
            Point::new(0.0, 5.0),
            Point::new(5.0, 5.0),
            Point::new(5.0, 10.0),
            Point::new(8.0, 10.0),
            Point::new(8.0, 5.0),
        ]
    );
    // A line along an outside parallel misses the rectangle.
    assert!(trim_to_rect(&[Point::new(-1.0, 0.0), Point::new(-1.0, 5.0)], rect).is_empty());
}
