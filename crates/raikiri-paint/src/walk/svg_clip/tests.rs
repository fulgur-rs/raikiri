use super::*;
use kurbo::Shape;

/// The document of `body`.
fn document(body: &str) -> raikiri_dom::Document {
    let markup = format!("<!DOCTYPE html><html><body>{body}</body></html>");
    raikiri_html::parse(markup.as_bytes(), &raikiri_html::ParseOptions::new())
        .unwrap()
        .dom
}

fn bounds(shape: &ClipShape) -> (f64, f64, f64, f64) {
    let rect = shape.0.bounding_box();
    (rect.x0, rect.y0, rect.x1, rect.y1)
}

fn assert_bounds(shape: &ClipShape, expected: (f64, f64, f64, f64)) {
    let actual = bounds(shape);
    assert!(
        (actual.0 - expected.0).abs() < 0.01
            && (actual.1 - expected.1).abs() < 0.01
            && (actual.2 - expected.2).abs() < 0.01
            && (actual.3 - expected.3).abs() < 0.01,
        "{actual:?} != {expected:?}"
    );
}

const CLIPS: &str = "<svg width=0 height=0>\
    <clipPath id=u><rect x=10 y=5 width=20 height=30 /></clipPath>\
    <clipPath id=o clipPathUnits=objectBoundingBox><rect x=0.25 width=0.5 height=0.5 /></clipPath>\
    <clipPath id=p><rect x=10% width=50% height=20 /></clipPath>\
    <clipPath id=c><circle cx=50 cy=50 r=25% /></clipPath>\
    <clipPath id=e></clipPath><rect id=r width=1 height=1 /></svg>";

/// The reference `url` once it was asked for.
fn reference<'a>(outlines: &'a SvgClipOutlines, url: &str) -> &'a Reference {
    outlines.references[url].as_ref().unwrap()
}

#[test]
fn every_box_size_takes_its_outline_from_the_probes() {
    let document = document(CLIPS);
    let mut outlines = SvgClipOutlines::default();
    for (width, height) in [(100.0, 50.0), (37.0, 913.0), (12.5, 1280.0)] {
        let user = outlines.outline(&document, "#u", width, height).unwrap();
        assert_bounds(&user, (10.0, 5.0, 30.0, 35.0));
        let object = outlines.outline(&document, "#o", width, height).unwrap();
        assert_bounds(&object, (width * 0.25, 0.0, width * 0.75, height * 0.5));
        // Percentages of the box move the points linearly.
        let percent = outlines.outline(&document, "#p", width, height).unwrap();
        assert_bounds(&percent, (width * 0.1, 0.0, width * 0.6, 20.0));
        let empty = outlines.outline(&document, "#e", width, height).unwrap();
        assert!(empty.0.elements().is_empty(), "{empty:?}");
    }
    for url in ["#u", "#o", "#p", "#e"] {
        let reference = reference(&outlines, url);
        // Only the first size was parsed as it is; the others took the fit.
        assert_eq!(reference.sizes.len(), 1, "{url}");
        assert_eq!(reference.per_size_parses, 0, "{url}");
        assert!(
            reference.fitted.as_ref().unwrap().as_ref().unwrap().linear,
            "{url}"
        );
    }
    // The clip paths of the one `<svg>` share its serialization.
    assert_eq!(outlines.sources.len(), 1);
}

#[test]
fn a_reference_to_no_clip_path_clips_nothing() {
    let document = document(CLIPS);
    let mut outlines = SvgClipOutlines::default();
    for url in ["#missing", "#r", "other.svg#u"] {
        assert!(
            outlines.outline(&document, url, 10.0, 10.0).is_none(),
            "{url}"
        );
    }
}

#[test]
fn an_empty_or_unbounded_box_clips_with_user_space_units_only() {
    let document = document(CLIPS);
    let mut outlines = SvgClipOutlines::default();
    for (width, height) in [(0.0, 10.0), (f64::INFINITY, 10.0), (10.0, f64::NAN)] {
        let user = outlines.outline(&document, "#u", width, height).unwrap();
        assert_bounds(&user, (10.0, 5.0, 30.0, 35.0));
        let object = outlines.outline(&document, "#o", width, height).unwrap();
        assert!(object.0.elements().is_empty(), "{object:?}");
    }
}

#[test]
fn a_clamp_of_small_boxes_is_not_fitted() {
    // The corner radius is capped at half the rectangle in small boxes only.
    let document = document(
        "<svg width=0 height=0><clipPath id=k><rect width=50% height=50% rx=20 /></clipPath></svg>",
    );
    let mut outlines = SvgClipOutlines::default();
    outlines.outline(&document, "#k", 300.0, 300.0).unwrap();
    let small = outlines.outline(&document, "#k", 30.0, 30.0).unwrap();
    assert_bounds(&small, (0.0, 0.0, 15.0, 15.0));
    let reference = reference(&outlines, "#k");
    assert!(!reference.fitted.as_ref().unwrap().as_ref().unwrap().linear);
    assert_eq!(reference.per_size_parses, 1);
}

#[test]
fn a_clamp_of_boxes_much_taller_than_wide_is_not_fitted() {
    // The vertical radius copies the horizontal one, the width, before each
    // is capped at half its side: a quarter of the box at every size checked
    // along the diagonal, but not in boxes much taller than wide.
    let document = document(
        "<svg width=0 height=0><clipPath id=k><rect width=50% height=50% rx=100% /></clipPath></svg>",
    );
    let mut outlines = SvgClipOutlines::default();
    outlines.outline(&document, "#k", 300.0, 300.0).unwrap();
    let tall = outlines.outline(&document, "#k", 12.0, 1280.0).unwrap();
    let reference = reference(&outlines, "#k");
    assert!(!reference.fitted.as_ref().unwrap().as_ref().unwrap().linear);
    // The corners of the 6 by 640 rectangle are 3 wide and 12 tall (the fit
    // of the probes would make them 320 tall): the left edge ends 12 below
    // the top.
    let left_edge_top = tall
        .0
        .elements()
        .iter()
        .filter_map(|element| match element {
            PathEl::LineTo(point) if point.x.abs() < 1e-9 => Some(point.y),
            _ => None,
        })
        .fold(f64::INFINITY, f64::min);
    assert!((left_edge_top - 12.0).abs() < 1e-6, "{left_edge_top}");
}

#[test]
fn a_box_beyond_the_fitted_sizes_is_parsed_for_its_size() {
    // The corner radius is capped at a quarter of the box at every size the
    // fit was checked at, and no longer in a larger box.
    let document = document(
        "<svg width=0 height=0><clipPath id=k><rect width=50% height=50% rx=1000 /></clipPath></svg>",
    );
    let mut outlines = SvgClipOutlines::default();
    outlines.outline(&document, "#k", 300.0, 300.0).unwrap();
    outlines.outline(&document, "#k", 400.0, 400.0).unwrap();
    let reference_fit = reference(&outlines, "#k");
    assert!(
        reference_fit
            .fitted
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap()
            .linear
    );
    assert_eq!(reference_fit.per_size_parses, 0);
    let large = outlines.outline(&document, "#k", 10000.0, 10000.0).unwrap();
    assert_eq!(reference(&outlines, "#k").per_size_parses, 1);
    // The top edge is straight between the corners, 1000 in from each side.
    let top_edge_starts = large
        .0
        .elements()
        .iter()
        .filter_map(|element| match element {
            PathEl::LineTo(point) | PathEl::MoveTo(point) => Some(*point),
            _ => None,
        })
        .any(|point| point.y.abs() < 0.01 && (point.x - 1000.0).abs() < 0.5);
    assert!(top_edge_starts, "{large:?}");
}

#[test]
fn an_outline_that_does_not_follow_the_box_linearly_is_parsed_per_size_up_to_a_limit() {
    let document = document(CLIPS);
    let mut outlines = SvgClipOutlines::default();
    // The radius is a percentage of the box diagonal.
    let radius = |width: f64, height: f64| 0.25 * ((width * width + height * height) / 2.0).sqrt();
    outlines.outline(&document, "#c", 7.0, 7.0).unwrap();
    let circle = outlines.outline(&document, "#c", 100.0, 300.0).unwrap();
    let r = radius(100.0, 300.0);
    let (x0, y0, x1, y1) = bounds(&circle);
    assert!(
        (x0 - (50.0 - r)).abs() < 0.5
            && (y1 - (50.0 + r)).abs() < 0.5
            && (x1 - x0 - 2.0 * r).abs() < 0.5,
        "{:?}",
        (x0, y0, x1, y1)
    );
    // The same size again is cached.
    outlines.outline(&document, "#c", 100.0, 300.0).unwrap();
    assert_eq!(reference(&outlines, "#c").per_size_parses, 1);
    for size in 2..=PER_SIZE_PARSES {
        outlines
            .outline(&document, "#c", size as f64, 10.0)
            .unwrap();
    }
    assert_eq!(reference(&outlines, "#c").per_size_parses, PER_SIZE_PARSES);
    // Past the limit the fit of the probes stands in, but a size parsed
    // before keeps its outline.
    let fitted = outlines.outline(&document, "#c", 999.0, 10.0).unwrap();
    assert!(!fitted.0.elements().is_empty());
    assert_eq!(
        outlines.outline(&document, "#c", 100.0, 300.0),
        Some(circle)
    );
    assert_eq!(reference(&outlines, "#c").per_size_parses, PER_SIZE_PARSES);
    // The limit is per reference.
    outlines.outline(&document, "#u", 1.0, 1.0).unwrap();
    assert_eq!(reference(&outlines, "#u").sizes.len(), 1);
}

#[test]
fn parsing_stops_at_the_budget_and_warns_once() {
    let document = document(CLIPS);
    let mut outlines = SvgClipOutlines::default();
    assert!(outlines.take_warning().is_none());
    outlines.outline(&document, "#u", 10.0, 10.0).unwrap();
    // The first parse used up the budget: the probes cannot be parsed.
    outlines.budget.limit = outlines.budget.parsed;
    assert!(outlines.outline(&document, "#u", 20.0, 20.0).is_none());
    assert!(
        reference(&outlines, "#u")
            .fitted
            .as_ref()
            .unwrap()
            .is_none()
    );
    for size in 2..=PER_SIZE_PARSES {
        assert!(
            outlines
                .outline(&document, "#u", size as f64, 1.0)
                .is_none()
        );
    }
    assert!(outlines.outline(&document, "#u", 999.0, 1.0).is_none());
    assert_eq!(reference(&outlines, "#u").per_size_parses, PER_SIZE_PARSES);
    let warning = outlines.take_warning().expect("a warning");
    assert!(
        matches!(
            warning.kind,
            WarningKind::ResourceLimitExceeded { kind: ResourceKind::Svg, limit, actual } if actual > limit
        ),
        "{warning:?}"
    );
    assert!(outlines.take_warning().is_none());
    // The first size still keeps its outline.
    assert_bounds(
        &outlines.outline(&document, "#u", 10.0, 10.0).unwrap(),
        (10.0, 5.0, 30.0, 35.0),
    );
}

#[test]
fn probes_of_different_shapes_leave_the_first_outline() {
    let square = (
        kurbo::Rect::new(0.0, 0.0, 1.0, 1.0).to_path(0.1),
        Fill::NonZero,
    );
    let circle = (
        kurbo::Circle::new((0.0, 0.0), 1.0).to_path(0.1),
        Fill::NonZero,
    );
    assert!(fit_probes(Some(&square), Some(&circle), Some(&square)).is_none());
    assert!(fit_probes(Some(&square), None, Some(&square)).is_none());
    let empty = fit_probes(None, None, None).unwrap();
    assert!(empty.at(5.0, 5.0).0.elements().is_empty());
    // An outline the fit does not give fails the check.
    let fit = fit_probes(Some(&square), Some(&square), Some(&square)).unwrap();
    assert!(matches_outline(&fit.at(9.0, 9.0), Some(&square)));
    assert!(!matches_outline(&fit.at(9.0, 9.0), Some(&circle)));
    assert!(!matches_outline(&fit.at(9.0, 9.0), None));
    assert!(matches_outline(&empty.at(1.0, 1.0), None));
}

#[test]
fn quadratic_curves_keep_their_points() {
    let mut path = BezPath::new();
    path.move_to((0.0, 0.0));
    path.quad_to((5.0, 10.0), (10.0, 0.0));
    path.close_path();
    assert_eq!(points(&path).len(), 3);
    let fit = fit_probes(
        Some(&(path.clone(), Fill::EvenOdd)),
        Some(&(path.clone(), Fill::EvenOdd)),
        Some(&(path.clone(), Fill::EvenOdd)),
    )
    .unwrap();
    assert_eq!(fit.at(3.0, 4.0), (path, Fill::EvenOdd));
}
