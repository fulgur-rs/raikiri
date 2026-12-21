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

#[test]
fn every_box_size_takes_its_outline_from_the_probes() {
    let document = document(CLIPS);
    let mut outlines = SvgClipOutlines::default();
    for (width, height) in [(100.0, 50.0), (37.0, 913.0), (1.5, 2.5)] {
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
    // None of them was parsed for its own size.
    assert_eq!(outlines.per_size_parses, 0);
    assert!(outlines.per_size.is_empty());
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
fn an_empty_box_clips_with_user_space_units_only() {
    let document = document(CLIPS);
    let mut outlines = SvgClipOutlines::default();
    let user = outlines.outline(&document, "#u", 0.0, 10.0).unwrap();
    assert_bounds(&user, (10.0, 5.0, 30.0, 35.0));
    let object = outlines.outline(&document, "#o", 10.0, 0.0).unwrap();
    assert!(object.0.elements().is_empty(), "{object:?}");
}

#[test]
fn an_outline_that_does_not_follow_the_box_linearly_is_parsed_per_size_up_to_a_limit() {
    let document = document(CLIPS);
    let mut outlines = SvgClipOutlines::default();
    // The radius is a percentage of the box diagonal.
    let radius = |width: f64, height: f64| 0.25 * ((width * width + height * height) / 2.0).sqrt();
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
    assert_eq!(outlines.per_size_parses, 1);
    for size in 1..=PER_SIZE_PARSES {
        outlines
            .outline(&document, "#c", size as f64, 10.0)
            .unwrap();
    }
    assert_eq!(outlines.per_size_parses, PER_SIZE_PARSES);
    // Past the limit the fit of the probes stands in.
    let fitted = outlines.outline(&document, "#c", 999.0, 10.0).unwrap();
    assert!(!fitted.0.elements().is_empty());
    assert_eq!(outlines.per_size_parses, PER_SIZE_PARSES);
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
