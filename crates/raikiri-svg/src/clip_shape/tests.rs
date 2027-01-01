use super::*;

const VIEWPORT: SvgViewport = SvgViewport {
    width: 200.0,
    height: 100.0,
};

fn resolved(body: &str) -> String {
    resolve(
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100">{body}</svg>"#),
        VIEWPORT,
        &mut SelectorFreezeBudget::new(),
    )
    .unwrap()
}

/// The bounds of the generated clip that the element with `id` references,
/// rounded to tenths, and its clip rule when that is not `nonzero`. The
/// reference is read from the `style` attribute, else the attribute.
fn clip_of(source: &str, id: &str) -> Option<([f64; 4], Option<String>)> {
    let xml = roxmltree::Document::parse(source).unwrap();
    let node = xml
        .descendants()
        .find(|node| node.attribute("id") == Some(id))?;
    let inline = node
        .attribute("style")
        .and_then(|style| style.split("clip-path:").nth(1))
        .filter(|value| value.starts_with("url("));
    let reference = inline
        .or_else(|| node.attribute("clip-path"))?
        .strip_prefix("url(#")?
        .split(')')
        .next()?;
    let clip = xml
        .descendants()
        .find(|node| node.has_tag_name("clipPath") && node.attribute("id") == Some(reference))?;
    assert_eq!(clip.attribute("clipPathUnits"), Some("userSpaceOnUse"));
    let path = clip.first_element_child()?;
    let bounds = BezPath::from_svg(path.attribute("d")?).ok()?.bounding_box();
    let round = |value: f64| (value * 10.0).round() / 10.0;
    Some((
        [
            round(bounds.x0),
            round(bounds.y0),
            round(bounds.x1),
            round(bounds.y1),
        ],
        path.attribute("style")
            .filter(|style| style.contains("clip-rule:evenodd"))
            .map(|_| "evenodd".to_owned()),
    ))
}

fn bounds_of(body: &str) -> Option<[f64; 4]> {
    clip_of(&resolved(body), "a").map(|(bounds, _)| bounds)
}

fn rect_with(clip: &str) -> String {
    format!(r#"<rect id="a" x="20" y="10" width="100" height="50" clip-path="{clip}"/>"#)
}

#[test]
fn a_circle_takes_its_radius_from_the_fill_box() {
    assert_eq!(
        bounds_of(&rect_with("circle(25px)")),
        Some([45.0, 10.0, 95.0, 60.0])
    );
    // A percentage is of the diagonal over the square root of two.
    let r = (100.0_f64.hypot(50.0) / std::f64::consts::SQRT_2 * 0.1 * 10.0).round() / 10.0;
    assert_eq!(
        bounds_of(&rect_with("circle(10%) border-box")),
        Some([70.0 - r, 35.0 - r, 70.0 + r, 35.0 + r])
    );
    assert_eq!(
        bounds_of(&rect_with("circle()")),
        Some([45.0, 10.0, 95.0, 60.0])
    );
    assert_eq!(
        bounds_of(&rect_with("circle(farthest-side at left top)")),
        Some([-80.0, -90.0, 120.0, 110.0])
    );
    assert_eq!(
        bounds_of(&rect_with("circle(closest-corner at 10px 10px)")),
        Some([30.0 - 14.1, 20.0 - 14.1, 30.0 + 14.1, 20.0 + 14.1])
    );
    let far = (90.0_f64.hypot(40.0) * 10.0).round() / 10.0;
    assert_eq!(
        bounds_of(&rect_with("circle(farthest-corner at 10px 10px)")),
        Some([30.0 - far, 20.0 - far, 30.0 + far, 20.0 + far])
    );
}

#[test]
fn an_ellipse_takes_each_radius_on_its_own_axis() {
    assert_eq!(
        bounds_of(&rect_with("ellipse(50% 20%)")),
        Some([20.0, 25.0, 120.0, 45.0])
    );
    assert_eq!(
        bounds_of(&rect_with(
            "ellipse(closest-side farthest-side at 30px 20px)"
        )),
        Some([20.0, 0.0, 80.0, 60.0])
    );
    assert_eq!(
        bounds_of(&rect_with("ellipse()")),
        Some([20.0, 10.0, 120.0, 60.0])
    );
    // A lone radius is invalid, so the clip is left to the reader.
    assert_eq!(bounds_of(&rect_with("ellipse(10px)")), None);
}

#[test]
fn an_inset_takes_one_to_four_sides_and_round_corners() {
    assert_eq!(
        bounds_of(&rect_with("inset(5px)")),
        Some([25.0, 15.0, 115.0, 55.0])
    );
    assert_eq!(
        bounds_of(&rect_with("inset(5px 10%)")),
        Some([30.0, 15.0, 110.0, 55.0])
    );
    assert_eq!(
        bounds_of(&rect_with("inset(1px 2px 3px)")),
        Some([22.0, 11.0, 118.0, 57.0])
    );
    assert_eq!(
        bounds_of(&rect_with(
            "inset(1px 2px 3px 4px round 5px 10% / 2px 3px 4px)"
        )),
        Some([24.0, 11.0, 118.0, 57.0])
    );
    // Insets that overlap meet in proportion; radii that overlap shrink.
    assert_eq!(
        bounds_of(&rect_with("inset(0 300px 0 100px round 100px)")),
        Some([45.0, 10.0, 45.0, 60.0])
    );
    assert_eq!(
        bounds_of(&rect_with("inset(10px round 100px)")),
        Some([30.0, 20.0, 110.0, 50.0])
    );
    assert_eq!(
        bounds_of(&rect_with("inset(-5px)")),
        Some([15.0, 5.0, 125.0, 65.0])
    );
    assert_eq!(
        bounds_of(&rect_with("inset(40px 0 20px 0)")),
        Some([20.0, 43.3, 120.0, 43.3])
    );
    assert_eq!(bounds_of(&rect_with("inset(10px round -1px)")), None);
    assert_eq!(bounds_of(&rect_with("inset(10px round)")), None);
    assert_eq!(bounds_of(&rect_with("inset(1px 2px 3px 4px 5px)")), None);
}

#[test]
fn rect_and_xywh_compute_to_insets() {
    assert_eq!(
        bounds_of(&rect_with("rect(5px 90% auto 10px round 2px)")),
        Some([30.0, 15.0, 110.0, 60.0])
    );
    assert_eq!(
        bounds_of(&rect_with("rect(auto auto 50% auto)")),
        Some([20.0, 10.0, 120.0, 35.0])
    );
    assert_eq!(
        bounds_of(&rect_with("xywh(10px 5px 50% 20px)")),
        Some([30.0, 15.0, 80.0, 35.0])
    );
    assert_eq!(bounds_of(&rect_with("xywh(10px 5px -1px 20px)")), None);
    // A rect() past the box reaches outside it.
    assert_eq!(
        bounds_of(&rect_with("xywh(-10px 0 120% 100%)")),
        Some([10.0, 10.0, 130.0, 60.0])
    );
    assert_eq!(
        bounds_of(&rect_with("xywh(0 0 calc(100% - 4px) calc(10px - 1%))")),
        Some([20.0, 10.0, 116.0, 19.5])
    );
    assert_eq!(bounds_of(&rect_with("rect(1px 2px 3px none)")), None);
}

#[test]
fn a_polygon_keeps_its_fill_rule() {
    let source = resolved(&rect_with("polygon(evenodd, 0 0, 100% 0, 50% 100%)"));
    assert_eq!(
        clip_of(&source, "a"),
        Some(([20.0, 10.0, 120.0, 60.0], Some("evenodd".to_owned())))
    );
    let source = resolved(&rect_with("polygon(nonzero, 0 0, 10px 0, 0 10px)"));
    assert_eq!(
        clip_of(&source, "a"),
        Some(([20.0, 10.0, 30.0, 20.0], None))
    );
    let source = resolved(&rect_with("polygon(0 0, 10px 0, 0 10px)"));
    assert_eq!(
        clip_of(&source, "a"),
        Some(([20.0, 10.0, 30.0, 20.0], None))
    );
    assert_eq!(bounds_of(&rect_with("polygon(0 0, 10px)")), None);
    assert_eq!(bounds_of(&rect_with("polygon(evenodd 0 0)")), None);
}

#[test]
fn positions_read_keywords_in_either_order() {
    let at = |position: &str| bounds_of(&rect_with(&format!("circle(1px at {position})")));
    let around = |x: f64, y: f64| Some([x - 1.0, y - 1.0, x + 1.0, y + 1.0]);
    assert_eq!(at("right"), around(120.0, 35.0));
    assert_eq!(at("bottom"), around(70.0, 60.0));
    assert_eq!(at("top right"), around(120.0, 10.0));
    assert_eq!(at("bottom center"), around(70.0, 60.0));
    assert_eq!(at("center left"), around(20.0, 35.0));
    assert_eq!(at("center center"), around(70.0, 35.0));
    assert_eq!(at("10px bottom"), around(30.0, 60.0));
    assert_eq!(at("top 10px"), None);
    assert_eq!(at("left right"), None);
    assert_eq!(at("middle"), None);
}

#[test]
fn lengths_take_absolute_units_and_calc() {
    let side = |length: &str| {
        bounds_of(&rect_with(&format!("inset(0 0 0 {length})"))).map(|bounds| bounds[0] - 20.0)
    };
    assert_eq!(side("1in"), Some(96.0));
    assert_eq!(side("2.54cm"), Some(96.0));
    assert_eq!(side("25.4mm"), Some(96.0));
    assert_eq!(side("101.6q"), Some(96.0));
    assert_eq!(side("72pt"), Some(96.0));
    assert_eq!(side("6pc"), Some(96.0));
    assert_eq!(side("calc(50% - 10px + 5px)"), Some(45.0));
    // Font-relative units are left to the reader.
    assert_eq!(side("1em"), None);
    assert_eq!(side("calc(50% * 2)"), None);
    assert_eq!(side("calc(1px +)"), None);
    assert_eq!(side("min(1px, 2px)"), None);
}

#[test]
fn the_geometry_box_picks_the_reference_box() {
    let stroked = |clip: &str| {
        clip_of(
            &resolved(&format!(
                r#"<rect id="a" x="20" y="10" width="100" height="50" stroke="black" stroke-width="10" clip-path="{clip}"/>"#
            )),
            "a",
        )
        .map(|(bounds, _)| bounds)
    };
    assert_eq!(
        stroked("inset(0) stroke-box"),
        Some([15.0, 5.0, 125.0, 65.0])
    );
    for fill in ["fill-box", "content-box", "padding-box"] {
        assert_eq!(
            stroked(&format!("{fill} inset(0)")),
            Some([20.0, 10.0, 120.0, 60.0])
        );
    }
    // An SVG element has no border or margin: those boxes are its stroke box,
    // as is the box of a shape without one.
    for stroke in ["border-box", "margin-box", ""] {
        assert_eq!(
            stroked(&format!("inset(0) {stroke}")),
            Some([15.0, 5.0, 125.0, 65.0])
        );
    }
    // The view box is the nearest viewport at the origin of the user space.
    assert_eq!(stroked("inset(0) view-box"), Some([0.0, 0.0, 200.0, 100.0]));
    // A box alone clips to that box.
    assert_eq!(stroked("stroke-box"), Some([15.0, 5.0, 125.0, 65.0]));
    assert_eq!(stroked("inset(0) fill-box stroke-box"), None);
    assert_eq!(stroked("inset(0) inset(1px)"), None);
    assert_eq!(stroked("frame-box"), None);
    assert_eq!(stroked(" "), None);
    assert_eq!(stroked("square(1px)"), None);
    assert_eq!(stroked("url(#c)"), None);
}

#[test]
fn the_inline_style_wins_over_the_attribute() {
    let source = resolved(
        r#"<rect id="a" width="100" height="50" clip-path="inset(1px)" style="fill:red;clip-path:inset(2px)"/><rect id="b" width="100" height="50" style="clip-path:inset(3px)!important;clip-path:inset(4px)"/>"#,
    );
    assert_eq!(
        clip_of(&source, "a").map(|(bounds, _)| bounds),
        Some([2.0, 2.0, 98.0, 48.0])
    );
    assert_eq!(
        clip_of(&source, "b").map(|(bounds, _)| bounds),
        Some([3.0, 3.0, 97.0, 47.0])
    );
    let xml = roxmltree::Document::parse(&source).unwrap();
    let style = |id: &str| {
        xml.descendants()
            .find(|node| node.attribute("id") == Some(id))
            .and_then(|node| node.attribute("style"))
            .map(str::to_owned)
    };
    assert!(!style("a").unwrap().contains("inset"));
    assert!(style("a").unwrap().contains("fill"));
    assert!(!style("b").unwrap().contains("inset"));
}

#[test]
fn a_box_measured_in_the_transformed_group_space() {
    let source = resolved(
        r#"<g id="a" clip-path="inset(0)" transform="translate(5 5)"><rect x="10" y="10" width="20" height="20" transform="translate(30 0)"/></g>"#,
    );
    assert_eq!(
        clip_of(&source, "a").map(|(bounds, _)| bounds),
        Some([40.0, 10.0, 60.0, 30.0])
    );
}

#[test]
fn what_cannot_be_measured_or_clipped_is_left_alone() {
    let unchanged = |source: &str| {
        let source = source.to_owned();
        resolve(source.clone(), VIEWPORT, &mut SelectorFreezeBudget::new()).unwrap() == source
    };
    // No clip-path at all, a root that holds nothing, the root's own clip,
    // text without fonts and a `url()`.
    assert!(unchanged(
        r#"<svg xmlns="http://www.w3.org/2000/svg"><rect/></svg>"#
    ));
    assert!(unchanged(
        r#"<svg xmlns="http://www.w3.org/2000/svg" clip-path="inset(1px)"/>"#
    ));
    assert!(unchanged(
        r#"<svg xmlns="http://www.w3.org/2000/svg" clip-path="inset(1px)"><rect/></svg>"#
    ));
    assert!(unchanged(
        r#"<svg xmlns="http://www.w3.org/2000/svg"><text clip-path="inset(1px)">a</text></svg>"#
    ));
    assert!(unchanged(
        r#"<svg xmlns="http://www.w3.org/2000/svg"><rect clip-path="url(#c)"/></svg>"#
    ));
    // An element outside the SVG namespace is no SVG element.
    assert!(unchanged(
        r#"<svg xmlns="http://www.w3.org/2000/svg"><x:rect xmlns:x="urn:x" clip-path="inset(1px)"/></svg>"#
    ));
}

#[test]
fn an_unreadable_document_is_an_error() {
    assert!(matches!(
        resolve(
            "<svg clip-path='x'".to_owned(),
            VIEWPORT,
            &mut SelectorFreezeBudget::new()
        ),
        Err(SvgError::InvalidDocument(_))
    ));
}

#[test]
fn a_corner_flat_on_one_axis_is_square() {
    let source = resolved(&rect_with("inset(0 round 10px / 0)"));
    let xml = roxmltree::Document::parse(&source).unwrap();
    let d = xml
        .descendants()
        .find(|node| node.has_tag_name("path"))
        .and_then(|node| node.attribute("d"))
        .unwrap();
    let path = BezPath::from_svg(d).unwrap();
    // Each corner of the box is on the outline.
    for corner in [(20.0, 10.0), (120.0, 10.0), (120.0, 60.0), (20.0, 60.0)] {
        assert!(
            path.elements()
                .iter()
                .any(|element| element.end_point() == Some(kurbo::Point::from(corner))),
            "{corner:?} not reached in {d}"
        );
    }
}

#[test]
fn the_reference_keeps_the_place_of_its_declaration() {
    let source = resolved(
        r#"<rect id="a" width="100" height="50" style="clip-path:inset(1px)!important"/><rect id="b" width="10" height="10"/>"#,
    );
    let xml = roxmltree::Document::parse(&source).unwrap();
    let node = |id: &str| {
        xml.descendants()
            .find(|node| node.attribute("id") == Some(id))
            .unwrap()
    };
    let style = node("a").attribute("style").unwrap();
    assert!(
        style.starts_with("clip-path:url(#raikiri-clip-shape-1)"),
        "{style}"
    );
    assert!(style.ends_with("!important"), "{style}");
    assert_eq!(node("a").attribute("clip-path"), None);
    // The definitions follow what the author drew, in the SVG namespace.
    let clip = xml
        .descendants()
        .find(|node| node.has_tag_name((SVG_NAMESPACE, "clipPath")))
        .unwrap();
    assert!(clip.prev_sibling_element() == Some(node("b")));
    let path = clip.first_element_child().unwrap();
    assert!(
        path.attribute("style")
            .unwrap()
            .contains("clip-rule:nonzero")
    );
}

#[test]
fn a_style_declaration_this_module_cannot_read_leaves_the_attribute() {
    // A unitless number is no CSS length, so the inline declaration is
    // invalid and the attribute applies.
    let source = resolved(
        r#"<rect id="a" width="100" height="50" clip-path="inset(4)" style="clip-path:inset(1)"/>"#,
    );
    assert_eq!(
        clip_of(&source, "a").map(|(bounds, _)| bounds),
        Some([4.0, 4.0, 96.0, 46.0])
    );
    assert!(
        resolved(r#"<rect width="100" height="50" style="clip-path:inset(1)"/>"#)
            .contains("clip-path:inset(1)")
    );
}

#[test]
fn a_clipped_group_is_measured_with_the_transforms_inside_it() {
    let source = resolved(
        r#"<g id="g" clip-path="inset(0)"><rect id="a" width="10" height="10" transform="translate(50 0)" clip-path="inset(0)"/></g>"#,
    );
    assert_eq!(
        clip_of(&source, "g").map(|(bounds, _)| bounds),
        Some([50.0, 0.0, 60.0, 10.0])
    );
    assert_eq!(
        clip_of(&source, "a").map(|(bounds, _)| bounds),
        Some([0.0, 0.0, 10.0, 10.0])
    );
}

#[test]
fn inset_radii_are_percentages_of_the_reference_box() {
    assert_eq!(
        resolved(&rect_with("inset(10px round 10%)")),
        resolved(&rect_with("inset(10px round 10px / 5px)"))
    );
}

#[test]
fn a_clipped_use_is_measured_with_the_transform_of_what_it_draws() {
    let source = resolved(
        r##"<rect id="r" width="10" height="10" transform="translate(50 0)" clip-path="inset(0)"/><use id="a" href="#r" y="10" clip-path="inset(0)"/>"##,
    );
    assert_eq!(
        clip_of(&source, "a").map(|(bounds, _)| bounds),
        Some([50.0, 0.0, 60.0, 10.0])
    );
    assert_eq!(
        clip_of(&source, "r").map(|(bounds, _)| bounds),
        Some([0.0, 0.0, 10.0, 10.0])
    );
}

#[test]
fn a_picture_is_clipped_in_the_box_its_attributes_set() {
    assert_eq!(
        bounds_of(
            r#"<image id="a" href="picture.png" x="40" y="10" width="20" height="10" clip-path="inset(0)"/>"#
        ),
        Some([40.0, 10.0, 60.0, 20.0])
    );
}

#[test]
fn an_invalid_inline_clip_leaves_the_valid_one_before_it() {
    assert_eq!(
        bounds_of(
            r#"<rect id="a" x="20" y="10" width="100" height="50" style="clip-path:inset(4px);clip-path:garbage"/>"#
        ),
        Some([24.0, 14.0, 116.0, 56.0])
    );
    // A valid value this reader leaves alone still wins over the attribute.
    assert_eq!(
        bounds_of(
            r#"<rect id="a" x="20" y="10" width="100" height="50" style="clip-path:none" clip-path="inset(4px)"/>"#
        ),
        None
    );
    // An invalid one alone leaves the attribute.
    assert_eq!(
        bounds_of(
            r#"<rect id="a" x="20" y="10" width="100" height="50" style="clip-path:garbage" clip-path="inset(4px)"/>"#
        ),
        Some([24.0, 14.0, 116.0, 56.0])
    );
    // An important declaration wins over a later one that is not.
    assert_eq!(
        bounds_of(
            r#"<rect id="a" x="20" y="10" width="100" height="50" style="clip-path:inset(4px)!important;clip-path:none"/>"#
        ),
        Some([24.0, 14.0, 116.0, 56.0])
    );
}

#[test]
fn a_path_counts_from_the_corner_of_its_box() {
    let source = resolved(&rect_with("path(evenodd, 'M0 0H10V20Z')"));
    assert_eq!(
        clip_of(&source, "a"),
        Some(([20.0, 10.0, 30.0, 30.0], Some("evenodd".to_owned())))
    );
    assert_eq!(
        bounds_of(&rect_with("path('M5 5h10v10h-10z') view-box")),
        Some([5.0, 5.0, 15.0, 15.0])
    );
    assert_eq!(bounds_of(&rect_with("path('M0 0 X')")), None);
    // A repeated command may start with a sign, and curves count.
    assert_eq!(
        bounds_of(&rect_with("path('M0 0L10 0+10 10Q0 10 0 5C0 4 0 2 0 0z')")),
        Some([20.0, 10.0, 30.0, 20.0])
    );
    assert_eq!(bounds_of(&rect_with("path(evenodd 'M0 0H10V20Z')")), None);
    // Data with no command is invalid.
    assert_eq!(bounds_of(&rect_with("path('')")), None);
    assert_eq!(bounds_of(&rect_with("path(' ')")), None);
}
