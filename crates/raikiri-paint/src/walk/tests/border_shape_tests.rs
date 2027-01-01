//! Paint of boxes with a `border-shape` (CSS Borders 4 §7).

use super::*;

/// Paint `body` into a 100px canvas, with the box under test at its top left
/// corner, and check the color at each of `points`.
fn border_shape_pixel(body: &str, points: &[((usize, usize), [u8; 4])]) {
    corner_shape_pixel(&format!("<body style='margin:0'>{body}</body>"), points);
}

/// A 100px box, 10px borders included, at the top left corner.
const BOX: &str = "position:absolute;left:0;top:0;width:80px;height:80px";

#[test]
fn a_single_shape_strokes_the_half_border_box_shape() {
    // The circle of the 90px half border box has a radius of 45px; the
    // 10px stroke along it covers distances 40 to 50 from the center.
    border_shape_pixel(
        &format!(
            "<div style='{BOX};border:10px solid black;background:green;border-radius:20px;border-shape:circle()'></div>"
        ),
        &[
            ((50, 2), BLACK),
            ((95, 50), BLACK),
            ((50, 12), GREEN),
            ((2, 2), WHITE),
            ((12, 12), WHITE),
        ],
    );
}

#[test]
fn the_stroke_takes_the_first_side_with_a_style_in_logical_order() {
    let green_stroke = [((50, 2), GREEN), ((50, 12), WHITE), ((2, 2), WHITE)];
    // The block-start side has no style, so the inline-start side strokes.
    border_shape_pixel(
        &format!(
            "<div style='{BOX};border:10px solid black;border-top:none;border-left-color:green;border-shape:circle(45px at 50px 50px) border-box'></div>"
        ),
        &green_stroke,
    );
    // From right to left, the inline-start side is the right one.
    border_shape_pixel(
        &format!(
            "<div style='{BOX};direction:rtl;border:10px solid black;border-top:none;border-right-color:green;border-shape:circle(45px at 50px 50px) border-box'></div>"
        ),
        &green_stroke,
    );
    // In vertical-rl the block-start side is the right one.
    border_shape_pixel(
        &format!(
            "<div style='{BOX};writing-mode:vertical-rl;border:10px solid black;border-right-color:green;border-shape:circle(45px at 50px 50px) border-box'></div>"
        ),
        &green_stroke,
    );
    // In vertical-lr the block-start side is the left one, and in
    // sideways-lr the inline-start side is the bottom one.
    border_shape_pixel(
        &format!(
            "<div style='{BOX};writing-mode:vertical-lr;border:10px solid black;border-left-color:green;border-shape:circle(45px at 50px 50px) border-box'></div>"
        ),
        &green_stroke,
    );
    border_shape_pixel(
        &format!(
            "<div style='{BOX};writing-mode:sideways-lr;border:10px solid black;border-left:none;border-bottom-color:green;border-shape:circle(45px at 50px 50px) border-box'></div>"
        ),
        &green_stroke,
    );
    // A border color left at currentcolor takes the color of the text.
    border_shape_pixel(
        &format!(
            "<div style='{BOX};color:green;border-width:10px;border-style:solid;border-shape:circle(45px at 50px 50px) border-box'></div>"
        ),
        &green_stroke,
    );
    // With no side styled, the block-start side's color is used for a
    // stroke as wide as its width, which is zero.
    border_shape_pixel(
        &format!("<div style='{BOX};border-color:green;border-shape:circle()'></div>"),
        &[((50, 2), WHITE), ((50, 0), WHITE)],
    );
}

#[test]
fn two_shapes_fill_the_area_between_them() {
    // The background shows only inside the inner shape; the border radius
    // is ignored, so the inner square keeps its corners.
    border_shape_pixel(
        &format!(
            "<div style='{BOX};border:10px solid black;background:green;border-radius:50px;border-shape:inset(0) inset(10px)'></div>"
        ),
        &[
            ((1, 1), BLACK),
            ((50, 15), BLACK),
            ((21, 21), GREEN),
            ((50, 50), GREEN),
        ],
    );
    // A transparent border paints nothing over the background.
    border_shape_pixel(
        &format!(
            "<div style='{BOX};border:10px solid transparent;background:green;border-shape:inset(0) circle(30px)'></div>"
        ),
        &[((1, 1), WHITE), ((50, 50), GREEN)],
    );
}

#[test]
fn the_overflow_is_clipped_inside_the_stroke() {
    // The inside edge of the stroke lies 40px from the center.
    let points = [((50, 12), GREEN), ((50, 7), BLACK), ((12, 12), WHITE)];
    border_shape_pixel(
        &format!(
            "<div style='{BOX};border:10px solid black;overflow:hidden;border-shape:circle()'><div style='width:100px;height:100px;margin:-10px;background:green'></div></div>"
        ),
        &points,
    );
    // A positioned child paints later, inside the clip reopened for it.
    border_shape_pixel(
        &format!(
            "<div style='{BOX};border:10px solid black;overflow:hidden;border-shape:circle()'><div style='position:relative;width:100px;height:100px;margin:-10px;background:green'></div></div>"
        ),
        &points,
    );
}

#[test]
fn the_overflow_clip_moves_each_shape_inward() {
    // The rounded rectangle 5px inside the box, with 20px radii, moves to
    // 10px inside it with 15px radii.
    border_shape_pixel(
        &format!(
            "<div style='{BOX};border:10px solid black;overflow:hidden;border-shape:inset(0 round 20px)'><div style='width:100px;height:100px;margin:-10px;background:green'></div></div>"
        ),
        &[((12, 50), GREEN), ((8, 50), BLACK), ((15, 15), GREEN)],
    );
    // The ellipse's radii shrink by half the stroke width.
    border_shape_pixel(
        &format!(
            "<div style='{BOX};border:10px solid black;overflow:hidden;border-shape:ellipse(40px 20px)'><div style='width:100px;height:100px;margin:-10px;background:green'></div></div>"
        ),
        &[
            ((50, 36), GREEN),
            ((50, 33), BLACK),
            ((83, 50), GREEN),
            ((88, 50), BLACK),
        ],
    );
    // So do the polygon's edges: the inside edge of the diamond's stroke
    // runs 5px inside it.
    border_shape_pixel(
        &format!(
            "<div style='{BOX};border:10px solid black;overflow:hidden;border-shape:polygon(50% 0, 100% 50%, 50% 100%, 0 50%)'><div style='width:100px;height:100px;margin:-10px;background:green'></div></div>"
        ),
        &[((50, 16), GREEN), ((50, 8), BLACK), ((50, 50), GREEN)],
    );
    // A path moves inward too, curves and all. Its coordinates start at the
    // half border box, 5px inside the box.
    border_shape_pixel(
        &format!(
            "<div style='{BOX};border:10px solid black;overflow:hidden;border-shape:path(\"M10 10 H90 V90 H10 Z\")'><div style='width:100px;height:100px;margin:-10px;background:green'></div></div>"
        ),
        &[((17, 50), BLACK), ((22, 50), GREEN), ((50, 50), GREEN)],
    );
    border_shape_pixel(
        &format!(
            "<div style='{BOX};border:10px solid black;overflow:hidden;border-shape:path(\"M50 10 A40 40 0 1 1 50 90 A40 40 0 1 1 50 10 Z\")'><div style='width:100px;height:100px;margin:-10px;background:green'></div></div>"
        ),
        &[((55, 17), BLACK), ((55, 22), GREEN), ((55, 55), GREEN)],
    );
    // A strip thinner than the stroke has no inside left.
    border_shape_pixel(
        &format!(
            "<div style='{BOX};border:10px solid black;overflow:hidden;border-shape:polygon(0 0, 100% 0, 100% 8px, 0 8px)'><div style='width:100px;height:100px;margin:-10px;background:green'></div></div>"
        ),
        &[((50, 9), BLACK), ((50, 30), WHITE)],
    );
}

#[test]
fn replaced_content_is_clipped_inside_the_stroke() {
    border_shape_pixel(
        "<svg style='display:block;width:80px;height:80px;border:10px solid black;border-shape:circle()'><rect width='100%' height='100%' fill='green'/></svg>",
        &[((50, 50), GREEN), ((50, 7), BLACK), ((12, 12), WHITE)],
    );
}

#[test]
fn a_polygon_moves_inward_on_either_winding() {
    let square = |points: &[(f64, f64)]| {
        super::compositing::shrink_polygon(
            points.iter().map(|&(x, y)| Point::new(x, y)).collect(),
            1.0,
        )
    };
    let expected: Vec<Point> = [(1.0, 1.0), (9.0, 1.0), (9.0, 9.0), (1.0, 9.0)]
        .map(|(x, y)| Point::new(x, y))
        .to_vec();
    assert_eq!(
        square(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]),
        expected
    );
    // The other winding gives the same corners, the region on their left.
    let mut reversed = square(&[
        (0.0, 0.0),
        (0.0, 10.0),
        (10.0, 10.0),
        (10.0, 0.0),
        (0.0, 0.0),
    ]);
    reversed.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    let mut sorted = expected.clone();
    sorted.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    assert_eq!(reversed, sorted);
    // A repeated point and one on a straight edge add no corner of their own.
    assert_eq!(
        square(&[
            (0.0, 0.0),
            (5.0, 0.0),
            (5.0, 0.0),
            (10.0, 0.0),
            (10.0, 10.0),
            (0.0, 10.0)
        ]),
        [(1.0, 1.0), (5.0, 1.0), (9.0, 1.0), (9.0, 9.0), (1.0, 9.0)]
            .map(|(x, y)| Point::new(x, y))
            .to_vec()
    );
    // Edges that pass over each other leave no inside.
    assert_eq!(
        super::compositing::shrink_polygon(
            [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]
                .map(|(x, y)| Point::new(x, y))
                .to_vec(),
            10.0,
        ),
        Vec::new()
    );
    // A corner cut off by the moved edges beside it goes, and the rest
    // stays: the sharp tip of this arrow is past the inside of its stem.
    let arrow = super::compositing::shrink_polygon(
        [
            (0.0, 0.0),
            (100.0, 0.0),
            (100.0, 40.0),
            (102.0, 41.0),
            (100.0, 42.0),
            (100.0, 82.0),
            (0.0, 82.0),
        ]
        .map(|(x, y)| Point::new(x, y))
        .to_vec(),
        4.0,
    );
    assert!(
        arrow.len() >= 4 && arrow.iter().all(|point| point.x <= 96.0 + 1e-9),
        "{arrow:?}"
    );
    // Too few corners to have an inside stay as they are.
    assert_eq!(square(&[(0.0, 0.0), (10.0, 0.0)]).len(), 2);
}

#[test]
fn a_border_area_background_fills_the_shaped_border() {
    // The stroke of a single shape, out past the border box: the circle of
    // the margin box 10px outside it, whose stroke covers distances 45 to
    // 55 from the center.
    border_shape_pixel(
        "<div style='position:absolute;left:0;top:0;margin:10px;width:60px;height:60px;border:10px solid transparent;background-image:linear-gradient(green,green);background-clip:border-area;border-shape:circle() margin-box'></div>",
        &[((50, 2), GREEN), ((50, 8), WHITE), ((2, 2), WHITE)],
    );
    // A layer that blends paints out there too.
    border_shape_pixel(
        "<div style='position:absolute;left:0;top:0;margin:10px;width:60px;height:60px;border:10px solid transparent;background-image:linear-gradient(green,green);background-clip:border-area;background-blend-mode:multiply;border-shape:circle() margin-box'></div>",
        &[((50, 2), GREEN), ((50, 8), WHITE)],
    );
    // The area between two shapes, with a layer under it clipped to the
    // inner shape.
    border_shape_pixel(
        &format!(
            "<div style='{BOX};border:10px solid transparent;background-image:linear-gradient(green,green),linear-gradient(black,black);background-clip:border-area,border-box;border-shape:inset(0) inset(20px)'></div>"
        ),
        &[((5, 5), GREEN), ((15, 50), GREEN), ((50, 50), BLACK)],
    );
    // Beside a text-clipped layer, a border-area layer still fills the
    // shaped border.
    border_shape_pixel(
        &format!(
            "<div style='{BOX};border:10px solid transparent;background-image:linear-gradient(green,green),linear-gradient(black,black);background-clip:text,border-area;border-shape:inset(0) inset(20px)'></div>"
        ),
        &[((5, 5), BLACK), ((50, 50), WHITE)],
    );
}

#[test]
fn background_runs_clipped_apart_warn_of_a_blend_across_them() {
    // The runs of layers paint in one group, so the stroke of a margin-box
    // shape past the border box still shows; a layer of an upper run blends
    // only within its run, with a warning.
    let markup = "<body style='margin:0'><div style='position:absolute;left:0;top:0;margin:10px;width:60px;height:60px;border:10px solid transparent;background-image:linear-gradient(yellow,yellow),linear-gradient(cyan,cyan);background-clip:border-box,border-area;background-blend-mode:multiply,normal;border-shape:circle() margin-box'></div></body>";
    corner_shape_pixel(markup, &[((50, 2), [0, 255, 255, 255])]);
    assert_eq!(
        image_warning_details(markup, &SizedPixels { at_size: None }),
        [
            "background-blend-mode on a box with border-shape blends a layer only with the layers clipped alike next to it; the layers clipped otherwise under it were left out"
        ]
    );
}

/// Whether every pixel from `x0`, `y0` up to `x1`, `y1` of the paint of
/// `body` is white.
fn region_is_white(body: &str, (x0, y0, x1, y1): (usize, usize, usize, usize)) -> bool {
    let scene = transform_markup_scene(&format!("<body style='margin:0'>{body}</body>"));
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        100,
        100,
    );
    (y0..y1).all(|y| (x0..x1).all(|x| rgba[(y * 100 + x) * 4..][..4] == WHITE))
}

#[test]
fn column_rules_and_markers_are_clipped_inside_the_stroke() {
    // The stroke of a 20px circle covers distances 15 to 25 from the
    // center: the rule between the columns shows only inside it.
    let rules = |shape: &str| {
        format!(
            "<div style='{BOX};border:10px solid black;overflow:hidden;columns:2;column-gap:10px;column-rule:10px solid green;{shape}'><div style='height:160px'></div></div>"
        )
    };
    border_shape_pixel(
        &rules("border-shape:circle(20px)"),
        &[((50, 12), WHITE), ((50, 40), GREEN)],
    );
    border_shape_pixel(&rules(""), &[((50, 12), GREEN)]);
    // The marker at the top left corner of the content lies outside it.
    let marker = |shape: &str| {
        format!(
            "<ul style='{BOX};margin:0;padding:0;border:10px solid black;overflow:hidden;list-style-position:inside;font-size:16px;{shape}'><li></li></ul>"
        )
    };
    assert!(region_is_white(
        &marker("border-shape:circle(20px)"),
        (10, 10, 28, 28)
    ));
    assert!(!region_is_white(&marker(""), (10, 10, 28, 28)));
}

#[test]
fn a_shaped_border_crossing_the_page_end_is_cut_there() {
    let pages = super::page_area_line_cut_tests::page_buffers(
        "<!DOCTYPE html><style>@page{margin:20px 0}body{margin:0;background:white}</style>\
         <div style='position:absolute;left:0;top:30px;width:80px;height:100px;\
         border:10px solid green;border-shape:inset(0) inset(10px)'></div>",
    );
    let pixel = |page: usize, x: usize, y: usize| &pages[page][(y * 100 + x) * 4..][..4];
    // The border goes on below the page area, and the cut keeps it out of
    // the bottom margin.
    assert_eq!(pixel(0, 5, 70), &GREEN);
    assert_eq!(pixel(0, 5, 90), &WHITE);
}

#[test]
fn each_part_of_a_path_moves_toward_its_own_inside() {
    use peniko::Fill;
    let shrunk = |d: &str, rule: Fill| {
        let path = kurbo::BezPath::from_svg(d).unwrap();
        let shrunk = super::compositing::shrink_path(&path, 1.0, rule);
        let mut parts = Vec::new();
        for element in shrunk.elements() {
            if let kurbo::PathEl::MoveTo(_) = element {
                parts.push(Vec::new());
            }
            if let Some(point) = element.end_point()
                && let Some(part) = parts.last_mut()
                && !matches!(element, kurbo::PathEl::ClosePath)
            {
                part.push((point.x, point.y));
            }
        }
        parts
            .into_iter()
            .map(|part: Vec<(f64, f64)>| {
                let xs = part.iter().map(|p| p.0);
                let ys = part.iter().map(|p| p.1);
                [
                    xs.clone().fold(f64::MAX, f64::min),
                    ys.clone().fold(f64::MAX, f64::min),
                    xs.fold(f64::MIN, f64::max),
                    ys.fold(f64::MIN, f64::max),
                ]
            })
            .collect::<Vec<_>>()
    };
    // Two squares side by side that wind opposite ways both fill, so both
    // move inward.
    assert_eq!(
        shrunk("M0 0H30V30H0Z M50 0V30H80V0Z", Fill::NonZero),
        vec![[1.0, 1.0, 29.0, 29.0], [51.0, 1.0, 79.0, 29.0]]
    );
    // A hole grows.
    assert_eq!(
        shrunk("M0 0H30V30H0Z M10 10V20H20V10Z", Fill::NonZero),
        vec![[1.0, 1.0, 29.0, 29.0], [9.0, 9.0, 21.0, 21.0]]
    );
    // A part inside another that winds the same way bounds nothing under
    // nonzero and a hole under even-odd.
    assert_eq!(
        shrunk("M0 0H30V30H0Z M10 10H20V20H10Z", Fill::NonZero),
        vec![[1.0, 1.0, 29.0, 29.0]]
    );
    assert_eq!(
        shrunk("M0 0H30V30H0Z M10 10H20V20H10Z", Fill::EvenOdd),
        vec![[1.0, 1.0, 29.0, 29.0], [9.0, 9.0, 21.0, 21.0]]
    );
    // A part too short to hold any inside is left out.
    assert_eq!(
        shrunk("M0 0H30V30H0Z M40 40H50", Fill::NonZero),
        vec![[1.0, 1.0, 29.0, 29.0]]
    );
    // Parts that overlap bound their union, whose outline moves inward
    // whole.
    assert_eq!(
        shrunk("M0 20H60V80H0Z M20 0H80V60H20Z", Fill::NonZero),
        vec![[1.0, 1.0, 79.0, 79.0]]
    );
    // A part that crosses itself is two regions, each of which moves inward
    // though the two wind opposite ways.
    let bowtie = shrunk("M0 0L60 60H0L60 0Z", Fill::NonZero);
    assert_eq!(bowtie.len(), 2, "{bowtie:?}");
    for [x0, y0, x1, y1] in bowtie {
        assert!(
            x0 > 2.0 && x1 < 58.0 && (y0 > 0.5 || y1 < 59.5),
            "{x0} {y0} {x1} {y1}"
        );
    }
}

#[test]
fn content_stays_inside_both_regions_of_a_crossed_polygon() {
    border_shape_pixel(
        &format!(
            "<div style='{BOX};border:2px solid black;overflow:hidden;border-shape:polygon(0 0, 100% 100%, 0 100%, 100% 0)'><div style='height:100%;background:green'></div></div>"
        ),
        &[((42, 20), GREEN), ((42, 64), GREEN), ((10, 42), WHITE)],
    );
}

#[test]
fn an_ellipse_moves_inward_along_its_normals() {
    let ellipse = kurbo::Shape::to_path(
        &kurbo::Ellipse::new((100.0, 20.0), (100.0, 20.0), 0.0),
        0.01,
    );
    let mut outline = Vec::new();
    kurbo::flatten(&ellipse, 0.01, |element| {
        if let Some(point) = element.end_point() {
            outline.push(point);
        }
    });
    let shrunk = super::compositing::shrink_path(&ellipse, 10.0, peniko::Fill::NonZero);
    let nearest = |point: Point| {
        outline
            .windows(2)
            .map(|pair| {
                kurbo::ParamCurveNearest::nearest(&kurbo::Line::new(pair[0], pair[1]), point, 1e-6)
                    .distance_sq
                    .sqrt()
            })
            .fold(f64::MAX, f64::min)
    };
    let corners: Vec<Point> = shrunk
        .elements()
        .iter()
        .filter_map(|e| e.end_point())
        .collect();
    assert!(!corners.is_empty());
    for corner in corners {
        assert!(
            nearest(corner) > 9.8,
            "{corner:?} is {} from the outline",
            nearest(corner)
        );
    }
}

#[test]
fn an_outline_of_many_edges_still_moves_inward() {
    // Past the edges it cuts where they cross, a simple outline moves as
    // one with fewer.
    let mut path = kurbo::BezPath::new();
    for step in 0..3000 {
        let angle = f64::from(step) / 3000.0 * std::f64::consts::TAU;
        let point = Point::new(50.0 + 40.0 * angle.cos(), 50.0 + 40.0 * angle.sin());
        if step == 0 {
            path.move_to(point);
        } else {
            path.line_to(point);
        }
    }
    path.close_path();
    let bounds = kurbo::Shape::bounding_box(&super::compositing::shrink_path(
        &path,
        10.0,
        peniko::Fill::NonZero,
    ));
    assert!(
        (bounds.x0 - 20.0).abs() < 0.1 && (bounds.x1 - 80.0).abs() < 0.1,
        "{bounds:?}"
    );
}

#[test]
fn elliptical_corners_move_inward_along_their_normals() {
    border_shape_pixel(
        &format!(
            "<div style='{BOX};border:10px solid black;overflow:hidden;border-shape:inset(0 round 50px / 20px)'><div style='height:200px;margin:-50px;background:green'></div></div>"
        ),
        &[((50, 50), GREEN), ((50, 4), BLACK)],
    );
}

#[test]
fn holes_that_grow_into_each_other_leave_no_inside_between_them() {
    let path =
        kurbo::BezPath::from_svg("M0 0H100V100H0Z M20 20V80H48V20Z M52 20V80H80V20Z").unwrap();
    let shrunk = super::compositing::shrink_path(&path, 3.0, peniko::Fill::NonZero);
    let inside = |x: f64, y: f64| kurbo::Shape::winding(&shrunk, Point::new(x, y)) != 0;
    // The stroke between the holes is 4px wide, so 3px off either side of
    // it covers it.
    assert!(!inside(50.0, 50.0));
    assert!(!inside(30.0, 50.0));
    assert!(inside(10.0, 50.0));
    assert!(inside(50.0, 90.0));
    assert!(!inside(1.0, 50.0));
}

#[test]
fn an_arm_too_narrow_for_the_stroke_leaves_no_inside() {
    let path = kurbo::BezPath::from_svg("M0 0H1000V300H900V200H100V300H0Z").unwrap();
    let shrunk = super::compositing::shrink_path(&path, 60.0, peniko::Fill::NonZero);
    let inside = |x: f64, y: f64| kurbo::Shape::winding(&shrunk, Point::new(x, y)) != 0;
    // Each arm is 100px wide, less than the stroke covers from both sides.
    assert!(!inside(945.0, 130.0));
    assert!(!inside(950.0, 250.0));
    assert!(!inside(50.0, 250.0));
    assert!(inside(500.0, 100.0));
    assert!(!inside(500.0, 30.0));
    assert!(!inside(500.0, 150.0));
}

const BLUE: [u8; 4] = [0, 0, 255, 255];

/// The color at `(x, y)` of `body` painted into a 100px canvas.
fn border_shape_color(body: &str, (x, y): (usize, usize)) -> [u8; 4] {
    let scene = transform_markup_scene(&format!("<body style='margin:0'>{body}</body>"));
    // Filter layers are drawn as the page renderer draws them.
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| crate::ShadowImageScene::new(out).append_scene(scene, Affine::IDENTITY),
        100,
        100,
    );
    let offset = (y * 100 + x) * 4;
    rgba[offset..offset + 4].try_into().unwrap()
}

/// A 40px box with its top left corner at (20, 20).
const SMALL: &str = "position:absolute;left:20px;top:20px;width:40px;height:40px";

#[test]
fn an_outer_shadow_follows_the_shape_outside_it() {
    // The circle has a radius of 20px around (40, 40); its shadow is the
    // same circle around (60, 60), painted wherever the box's circle is not,
    // the corner of the box included.
    border_shape_pixel(
        &format!(
            "<div style='{SMALL};color:blue;background:green;border-shape:circle();box-shadow:20px 20px'></div>"
        ),
        &[
            ((70, 70), BLUE),
            ((58, 58), BLUE),
            ((78, 42), WHITE),
            ((40, 40), GREEN),
            ((22, 22), WHITE),
        ],
    );
}

#[test]
fn the_spread_moves_the_outside_edge_of_the_stroke_outward() {
    // The 48px border box has a 44px half border box, whose circle of
    // radius 22px around (44, 44) the 4px stroke covers from 20px to 24px;
    // the 6px spread moves its outside edge to 30px.
    border_shape_pixel(
        &format!(
            "<div style='{SMALL};border:4px solid black;border-shape:circle();box-shadow:0 0 0 6px blue, 0 0 0 1px transparent'></div>"
        ),
        &[
            ((44, 16), BLUE),
            ((44, 12), WHITE),
            ((44, 21), BLACK),
            ((16, 16), WHITE),
        ],
    );
    // A spread that closes the shape up leaves no shadow.
    border_shape_pixel(
        &format!(
            "<div style='{SMALL};border-shape:circle();box-shadow:30px 0 0 -25px blue'></div>"
        ),
        &[((70, 40), WHITE)],
    );
}

#[test]
fn two_shapes_cast_the_shadow_of_the_outer_one() {
    border_shape_pixel(
        &format!(
            "<div style='{SMALL};border-color:black;border-shape:circle(20px) border-box circle(10px) border-box;box-shadow:0 0 0 5px blue'></div>"
        ),
        &[((40, 17), BLUE), ((40, 22), BLACK), ((40, 40), WHITE)],
    );
}

#[test]
fn a_blurred_shadow_fades_across_the_edge_of_its_shape() {
    let body = format!(
        "<div style='{SMALL};border-shape:circle();box-shadow:0 0 0 10px blue, 0 0 10px 10px blue'></div>"
    );
    let [red, green, blue, alpha] = border_shape_color(
        &format!("<div style='{SMALL};border-shape:circle();box-shadow:0 0 10px 10px blue'></div>"),
        (40, 10),
    );
    assert!(blue == 255 && red == green && red > 0 && red < 255 && alpha == 255);
    assert_eq!(border_shape_color(&body, (40, 12)), BLUE);
}

#[test]
fn an_inset_shadow_follows_the_inside_edge() {
    // A 60px box: a circle of radius 30px around (50, 50).
    let shaped = "position:absolute;left:20px;top:20px;width:60px;height:60px;background:green;border-shape:circle()";
    border_shape_pixel(
        &format!("<div style='{shaped};box-shadow:inset 0 0 0 10px blue'></div>"),
        &[((50, 25), BLUE), ((50, 50), GREEN), ((22, 22), WHITE)],
    );
    // The offset moves the hole: the shadow shows on the side it leaves.
    border_shape_pixel(
        &format!("<div style='{shaped};box-shadow:inset 10px 0 blue'></div>"),
        &[((25, 50), BLUE), ((75, 50), GREEN)],
    );
    // A negative spread grows the hole past the inside edge.
    border_shape_pixel(
        &format!(
            "<div style='{shaped};box-shadow:inset 0 0 0 -5px blue, inset 0 0 0 5px transparent'></div>"
        ),
        &[((50, 22), GREEN)],
    );
    // Of two shapes, the inner one is the inside edge.
    border_shape_pixel(
        &format!(
            "<div style='{shaped} border-box circle(20px) border-box;border-color:black;box-shadow:inset 0 0 0 5px blue'></div>"
        ),
        &[((50, 32), BLUE), ((50, 25), BLACK), ((50, 50), GREEN)],
    );
    let [red, green, blue, _] = border_shape_color(
        &format!("<div style='{shaped};box-shadow:inset 0 0 10px blue'></div>"),
        (50, 22),
    );
    assert!(blue > 0 && green < 128 && red == 0, "{red} {green} {blue}");
}

#[test]
fn an_outline_follows_the_outside_edge_of_the_border() {
    // The circle of radius 20px around (40, 40) has its outline from 22px
    // to 26px.
    let shaped = format!("{SMALL};border-shape:circle();outline-offset:2px");
    border_shape_pixel(
        &format!("<div style='{shaped};color:blue;outline:4px solid'></div>"),
        &[
            ((40, 16), BLUE),
            ((40, 13), WHITE),
            ((40, 19), WHITE),
            ((16, 16), WHITE),
        ],
    );
    // A double outline paints a stripe on each side of a gap.
    border_shape_pixel(
        &format!("<div style='{shaped};outline:9px double blue'></div>"),
        &[((40, 10), BLUE), ((40, 14), WHITE), ((40, 17), BLUE)],
    );
    // One too thin for a gap paints as solid.
    let [red, _, blue, _] = border_shape_color(
        &format!("<div style='{shaped};outline:1px double blue'></div>"),
        (40, 17),
    );
    assert!(blue == 255 && red < 64, "{red} {blue}");
    // An outline style the rectangular outline does not paint, and a
    // transparent outline, paint nothing.
    for outline in ["4px dashed blue", "4px solid transparent", "0 solid blue"] {
        border_shape_pixel(
            &format!("<div style='{shaped};outline:{outline}'></div>"),
            &[((40, 16), WHITE)],
        );
    }
    // A single shape's outline lies outside its stroke.
    border_shape_pixel(
        &format!(
            "<div style='{SMALL};border:4px solid black;border-shape:circle();outline:4px solid blue'></div>"
        ),
        &[((44, 18), BLUE), ((44, 21), BLACK)],
    );
}

#[test]
fn the_outline_of_a_rounded_box_follows_its_corners() {
    // Corners of radius 20px: 4px outside them, the outline runs from
    // radius 20px to 24px around (40, 40), and leaves the corner of the
    // square outline empty.
    border_shape_pixel(
        &format!("<div style='{SMALL};border-radius:20px;outline:4px solid blue'></div>"),
        &[
            ((40, 17), BLUE),
            ((20, 20), WHITE),
            ((17, 40), BLUE),
            ((18, 18), WHITE),
        ],
    );
    // A square corner stays square.
    border_shape_pixel(
        &format!("<div style='{SMALL};border-radius:20px 0 0 0;outline:4px solid blue'></div>"),
        &[((62, 18), BLUE), ((18, 18), WHITE)],
    );
}

#[test]
fn a_shadow_keeps_the_fill_rule_of_its_shape() {
    // An even-odd square with a square hole: the hole casts no shadow.
    border_shape_pixel(
        &format!(
            "<div style='{SMALL};border-shape:polygon(evenodd, 0 0, 40px 0, 40px 40px, 0 40px, 0 0, 10px 10px, 30px 10px, 30px 30px, 10px 30px, 10px 10px);box-shadow:50px 0 blue, inset 0 0 0 2px black'></div>"
        ),
        &[
            ((75, 40), BLUE),
            ((90, 40), WHITE),
            ((21, 40), BLACK),
            ((40, 40), WHITE),
        ],
    );
}

#[test]
fn the_outline_of_a_shaped_box_a_page_cuts_runs_around_its_rectangle() {
    let pages = super::page_area_line_cut_tests::page_buffers(
        "<!DOCTYPE html><style>@page{margin:20px 0}body{margin:0;background:white}</style>\
         <div style='position:absolute;left:10px;top:30px;width:60px;height:100px;\
         border-shape:circle();outline:4px solid blue'></div>",
    );
    let pixel = |page: usize, x: usize, y: usize| &pages[page][(y * 100 + x) * 4..][..4];
    assert_eq!(pixel(0, 8, 60), &BLUE);
    assert_eq!(pixel(0, 8, 90), &WHITE);
}

#[test]
fn the_outline_of_a_shaped_box_inside_the_page_area_follows_its_shape() {
    let pages = super::page_area_line_cut_tests::page_buffers(
        "<!DOCTYPE html><style>@page{margin:20px 0}body{margin:0;background:white}</style>\
         <div style='position:absolute;left:30px;top:10px;width:40px;height:40px;\
         border-shape:circle();outline:4px solid blue'></div>",
    );
    let pixel = |x: usize, y: usize| &pages[0][(y * 100 + x) * 4..][..4];
    // The circle's outline passes above the middle of the box, and the
    // corner of the box's rectangle stays clear.
    assert_eq!(pixel(50, 27), &BLUE);
    assert_eq!(pixel(27, 27), &WHITE);
}

#[test]
fn the_page_area_clips_the_outline_of_a_shaped_box_at_its_side() {
    let pages = super::page_area_line_cut_tests::page_buffers(
        "<!DOCTYPE html><style>@page{margin:20px 0}body{margin:0;background:white}</style>\
         <div style='position:absolute;left:2px;top:10px;width:40px;height:40px;\
         border-shape:circle();outline:4px solid blue'></div>",
    );
    let pixel = |x: usize, y: usize| &pages[0][(y * 100 + x) * 4..][..4];
    assert_eq!(pixel(0, 50), &BLUE);
    assert_eq!(pixel(1, 27), &WHITE);
}

#[test]
fn the_outline_of_a_rounded_inline_box_follows_its_corners() {
    let body = "<div style='position:absolute;left:20px;top:20px;font-size:40px;line-height:1'><span style='border-radius:20px;outline:4px solid blue;padding:0 20px;background:green'></span></div>";
    // The top of the outline over the middle of the box is past the
    // rounded corner at its side.
    let top = (0..80)
        .find(|&y| border_shape_color(body, (40, y)) == BLUE)
        .unwrap();
    assert_eq!(border_shape_color(body, (17, top)), WHITE);
}
