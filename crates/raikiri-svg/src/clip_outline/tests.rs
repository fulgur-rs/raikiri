use super::*;

const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="0" height="0">
  <clipPath id="plain"><rect x="10" y="5" width="20" height="30"/></clipPath>
  <clipPath id="box" clipPathUnits="objectBoundingBox">
    <rect x="0.5" width="0.5" height="0.5"/>
  </clipPath>
  <clipPath id="nested"><circle r="2" transform="translate(5 6)"/><rect x="50" width="1" height="1" visibility="hidden"/></clipPath>
  <clipPath id="empty"/>
  <clipPath id="curves"><path d="M0 0 C0 -10 20 -10 20 0 Q10 20 0 0Z"/></clipPath>
  <rect id="shape" width="1" height="1"/>
</svg>"#;

fn bounds(id: &str, width: f32, height: f32) -> Option<kurbo::Rect> {
    clip_path_outline(SVG, id, width, height)
        .unwrap()
        .map(|outline| kurbo::Shape::bounding_box(&outline.path))
}

#[test]
fn the_outline_is_in_the_coordinates_of_the_box() {
    assert_eq!(
        bounds("plain", 100.0, 50.0),
        Some(kurbo::Rect::new(10.0, 5.0, 30.0, 35.0))
    );
    // Bounding box units scale onto the box.
    assert_eq!(
        bounds("box", 100.0, 50.0),
        Some(kurbo::Rect::new(50.0, 0.0, 100.0, 25.0))
    );
    // Transforms move their shapes; hidden shapes clip nothing.
    let nested = bounds("nested", 100.0, 50.0).unwrap();
    assert!(
        (nested.x0 - 3.0).abs() < 0.01
            && (nested.y1 - 8.0).abs() < 0.01
            && (nested.x1 - 7.0).abs() < 0.01,
        "{nested:?}"
    );
    // The parser drops a box clipped by an empty clip path.
    assert_eq!(bounds("empty", 100.0, 50.0), None);
}

#[test]
fn nothing_outlines_a_missing_or_unusable_reference() {
    for (id, width, height) in [
        ("missing", 100.0, 50.0),
        ("shape", 100.0, 50.0),
        ("", 100.0, 50.0),
        ("a\"b", 100.0, 50.0),
        ("a b", 100.0, 50.0),
        ("a)b", 100.0, 50.0),
        ("plain", 0.0, 50.0),
        ("plain", 100.0, f32::NAN),
    ] {
        assert_eq!(bounds(id, width, height), None, "{id:?} {width} {height}");
    }
}

#[test]
fn an_unparsable_document_is_an_error() {
    assert!(clip_path_outline("<svg", "plain", 10.0, 10.0).is_err());
}

#[test]
fn an_empty_clip_path_in_a_sized_svg_outlines_nothing() {
    // The viewport of the sized SVG is a group of its own that comes last
    // once the parser drops the box the empty clip path clips.
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24"><clipPath id="e"/><circle r="5"/></svg>"#;
    assert_eq!(clip_path_outline(svg, "e", 100.0, 100.0).unwrap(), None);
}

#[test]
fn curves_keep_their_kind() {
    let path = clip_path_outline(SVG, "curves", 100.0, 50.0)
        .unwrap()
        .unwrap();
    let kinds: Vec<_> = path
        .path
        .elements()
        .iter()
        .map(std::mem::discriminant)
        .collect();
    let expected = [
        kurbo::PathEl::MoveTo(kurbo::Point::ZERO),
        kurbo::PathEl::CurveTo(kurbo::Point::ZERO, kurbo::Point::ZERO, kurbo::Point::ZERO),
        kurbo::PathEl::QuadTo(kurbo::Point::ZERO, kurbo::Point::ZERO),
        kurbo::PathEl::ClosePath,
    ]
    .iter()
    .map(std::mem::discriminant)
    .collect::<Vec<_>>();
    assert_eq!(kinds, expected, "{path:?}");
}

#[test]
fn overlapping_shapes_wound_either_way_add_up() {
    // The second square runs the other way round over the first.
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg"><clipPath id="c">
        <path d="M0 0 H10 V10 H0 Z"/><path d="M0 0 V10 H10 V0 Z" transform="scale(-1 1) translate(-10 0)"/>
        <path d="M0 0 V10 H10 V0 Z"/></clipPath></svg>"#;
    let path = clip_path_outline(svg, "c", 20.0, 20.0).unwrap().unwrap();
    let winding = kurbo::Shape::winding(&path.path, kurbo::Point::new(5.0, 5.0));
    assert_eq!(winding.abs(), 3, "{path:?}");
}

#[test]
fn the_style_sheets_of_the_document_leave_the_host_box_alone() {
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg"><style>
        rect { fill: none; stroke: none; display: none; visibility: hidden; clip-path: none; opacity: 0 }
        </style><clipPath id="c"><circle cx="5" cy="5" r="5"/></clipPath></svg>"#;
    let bounds = clip_path_outline(svg, "c", 20.0, 20.0)
        .unwrap()
        .map(|outline| kurbo::Shape::bounding_box(&outline.path).round());
    assert_eq!(bounds, Some(kurbo::Rect::new(0.0, 0.0, 10.0, 10.0)));
}

#[test]
fn one_shape_keeps_its_clip_rule() {
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg">
        <clipPath id="odd"><path clip-rule="evenodd" d="M0 0H10V10H0Z M2 2H8V8H2Z"/></clipPath>
        <clipPath id="two"><path clip-rule="evenodd" d="M0 0H10V10H0Z"/><rect x="20" width="5" height="5"/></clipPath>
        <clipPath id="plain"><path d="M0 0H10V10H0Z"/></clipPath></svg>"#;
    let rule = |id| {
        clip_path_outline(svg, id, 50.0, 50.0)
            .unwrap()
            .unwrap()
            .even_odd
    };
    assert!(rule("odd"));
    // Several shapes are filled together with the nonzero rule.
    assert!(!rule("two"));
    assert!(!rule("plain"));
}
