//! Tests for the CSS Motion Path longhand parsers in `parse/motion.rs`.

use super::*;

fn offset_path(source: &str) -> Option<OffsetPath> {
    match parse_entire(source, "offset-path") {
        Some(PropertyValue::OffsetPath(value)) => Some(value),
        Some(other) => panic!("expected PropertyValue::OffsetPath, got {other:?}"),
        None => None,
    }
}

fn ray(source: &str) -> (RayFunction, Option<GeometryBox>) {
    match offset_path(source) {
        Some(OffsetPath::Ray { ray, coord_box }) => (ray, coord_box),
        other => panic!("{source}: expected a ray, got {other:?}"),
    }
}

fn offset_rotate(source: &str) -> Option<OffsetRotate> {
    match parse_entire(source, "offset-rotate") {
        Some(PropertyValue::OffsetRotate(value)) => Some(value),
        Some(other) => panic!("expected PropertyValue::OffsetRotate, got {other:?}"),
        None => None,
    }
}

const CENTER: CssPosition = CssPosition {
    horizontal: CssPositionOffset::Start(Length::Percent(50.0)),
    vertical: CssPositionOffset::Start(Length::Percent(50.0)),
};

#[test]
fn offset_path_accepts_none_and_a_lone_coord_box() {
    assert_eq!(offset_path("none"), Some(OffsetPath::None));
    assert_eq!(
        offset_path("padding-box"),
        Some(OffsetPath::CoordBox(GeometryBox::PaddingBox))
    );
    // `margin-box` is a `<geometry-box>` but not a `<coord-box>`.
    assert_eq!(offset_path("margin-box"), None);
    assert_eq!(offset_path("none border-box"), None);
}

#[test]
fn ray_takes_its_arguments_in_any_order() {
    let (plain, coord_box) = ray("ray(45deg)");
    assert_eq!(coord_box, None);
    assert_eq!(plain.angle, Angle(45.0));
    assert_eq!(plain.size, RaySize::ClosestSide);
    assert!(!plain.contain);
    assert_eq!(plain.position, None);

    let (full, _) = ray("ray(contain sides at center 90deg)");
    assert_eq!(full.angle, Angle(90.0));
    assert_eq!(full.size, RaySize::Sides);
    assert!(full.contain);
    assert_eq!(full.position, Some(CENTER));

    let (sized, coord_box) = ray("content-box ray(farthest-corner 0.5turn)");
    assert_eq!(sized.size, RaySize::FarthestCorner);
    assert_eq!(sized.angle, Angle(180.0));
    assert_eq!(coord_box, Some(GeometryBox::ContentBox));
    let (_, trailing) = ray("ray(0deg closest-corner) padding-box");
    assert_eq!(trailing, Some(GeometryBox::PaddingBox));
}

#[test]
fn ray_rejects_missing_or_repeated_arguments() {
    for source in [
        "ray()",
        "ray(sides)",
        "ray(10deg 20deg)",
        "ray(10deg sides sides)",
        "ray(10deg contain contain)",
        "ray(10deg nowhere)",
        "ray(10deg at)",
        "content-box ray(10deg) padding-box",
    ] {
        assert_eq!(offset_path(source), None, "{source}");
    }
}

#[test]
fn offset_path_takes_shapes_and_urls() {
    match offset_path("path('m 0 0 h 10') fill-box") {
        Some(OffsetPath::Shape { shape, coord_box }) => {
            assert_eq!(shape.path_data(), Some("m 0 0 h 10"));
            assert_eq!(coord_box, Some(GeometryBox::FillBox));
        }
        other => panic!("expected a path, got {other:?}"),
    }
    assert!(matches!(
        offset_path("circle(10px)"),
        Some(OffsetPath::Shape {
            coord_box: None,
            ..
        })
    ));
    match offset_path("url(#track)") {
        Some(OffsetPath::Url { url, coord_box }) => {
            assert_eq!(url, "#track");
            assert_eq!(coord_box, None);
        }
        other => panic!("expected a url, got {other:?}"),
    }
}

#[test]
fn offset_distance_takes_a_length_percentage() {
    assert!(matches!(
        parse_entire("25%", "offset-distance"),
        Some(PropertyValue::OffsetDistance(_))
    ));
    // A math function waits for computed-value time, like other lengths.
    assert!(matches!(
        parse_entire("calc(10px + 5%)", "offset-distance"),
        Some(PropertyValue::Deferred(_))
    ));
    assert_eq!(parse_entire("auto", "offset-distance"), None);
}

#[test]
fn offset_position_and_anchor_take_keywords_or_a_position() {
    assert_eq!(
        parse_entire("normal", "offset-position"),
        Some(PropertyValue::OffsetPosition(OffsetPosition::Normal))
    );
    assert_eq!(
        parse_entire("AUTO", "offset-position"),
        Some(PropertyValue::OffsetPosition(OffsetPosition::Auto))
    );
    assert_eq!(
        parse_entire("center", "offset-position"),
        Some(PropertyValue::OffsetPosition(OffsetPosition::Position(
            CENTER
        )))
    );
    assert_eq!(
        parse_entire("auto", "offset-anchor"),
        Some(PropertyValue::OffsetAnchor(OffsetAnchor::Auto))
    );
    assert_eq!(
        parse_entire("center", "offset-anchor"),
        Some(PropertyValue::OffsetAnchor(OffsetAnchor::Position(CENTER)))
    );
    assert_eq!(parse_entire("normal", "offset-anchor"), None);
    assert_eq!(parse_entire("none", "offset-position"), None);
}

#[test]
fn offset_rotate_takes_a_mode_an_angle_or_both() {
    let rotate = |mode, angle| {
        Some(OffsetRotate {
            mode,
            angle: Angle(angle),
        })
    };
    assert_eq!(offset_rotate("auto"), rotate(OffsetRotateMode::Auto, 0.0));
    assert_eq!(
        offset_rotate("reverse"),
        rotate(OffsetRotateMode::Reverse, 0.0)
    );
    assert_eq!(
        offset_rotate("30deg"),
        rotate(OffsetRotateMode::Fixed, 30.0)
    );
    assert_eq!(
        offset_rotate("auto 30deg"),
        rotate(OffsetRotateMode::Auto, 30.0)
    );
    assert_eq!(
        offset_rotate("30deg reverse"),
        rotate(OffsetRotateMode::Reverse, 30.0)
    );
    for source in ["auto reverse", "30deg 40deg", "none", "auto auto"] {
        assert_eq!(offset_rotate(source), None, "{source}");
    }
}

#[test]
fn every_ray_size_keyword_round_trips() {
    for &size in RaySize::ALL {
        let source = format!("ray(10deg {})", size.as_css_str());
        assert_eq!(ray(&source).0.size, size, "{source}");
    }
}

#[test]
fn offset_path_rejects_what_css_motion_path_leaves_out() {
    for source in [
        "path(\"M 20 30 A 60 70 80\")",
        "path(\"\")",
        "path(\" \")",
        "path(nonzero, \"M 0 0 H 100\")",
        "path(evenodd, \"M 0 0 H 100\")",
        "ray(0 sides)",
    ] {
        assert_eq!(offset_path(source), None, "{source}");
    }
    assert_eq!(offset_rotate("0"), None);
    assert_eq!(offset_rotate(""), None);
}

#[test]
fn an_invalid_path_does_not_leave_a_lone_coord_box() {
    for source in ["path(\"\") border-box", "content-box path(\"bad\")"] {
        assert_eq!(offset_path(source), None, "{source}");
    }
}

#[test]
fn only_a_path_has_path_data() {
    match offset_path("circle(10px)") {
        Some(OffsetPath::Shape { shape, .. }) => assert_eq!(shape.path_data(), None),
        other => panic!("expected a circle, got {other:?}"),
    }
}
