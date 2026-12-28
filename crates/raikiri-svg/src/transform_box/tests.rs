use super::*;

const VIEWPORT: SvgViewport = SvgViewport {
    width: 200.0,
    height: 100.0,
};

fn declared(entries: &[(usize, &str, &str)]) -> DeclaredTransforms {
    let mut declared = DeclaredTransforms::new();
    for &(index, name, value) in entries {
        assert!(record(
            &mut declared,
            index,
            name,
            &format!("{name}:{value}!important")
        ));
    }
    declared
}

fn resolved(source: &str, entries: &[(usize, &str, &str)]) -> String {
    resolve(
        source.to_owned(),
        &declared(entries),
        VIEWPORT,
        &mut SelectorFreezeBudget::new(),
    )
    .unwrap()
}

/// The `matrix()` the resolved `source` gives the element with `id`, as six
/// numbers rounded to thousandths.
fn matrix_of(source: &str, id: &str) -> Option<[f32; 6]> {
    let xml = roxmltree::Document::parse(source).unwrap();
    let node = xml
        .descendants()
        .find(|node| node.attribute("id") == Some(id))?;
    let text = node.attribute("transform")?;
    let numbers: Vec<f32> = text
        .strip_prefix("matrix(")?
        .strip_suffix(')')?
        .split(' ')
        .map(|number| (number.parse::<f32>().unwrap() * 1000.0).round() / 1000.0 + 0.0)
        .collect();
    numbers.try_into().ok()
}

const SVG: &str = "http://www.w3.org/2000/svg";

#[test]
fn only_the_transform_properties_are_recorded() {
    let mut declared = DeclaredTransforms::new();
    assert!(record(&mut declared, 1, "TRANSFORM", "TRANSFORM: none"));
    assert!(record(
        &mut declared,
        1,
        "transform-origin",
        "transform-origin:1px 2px ! IMPORTANT"
    ));
    assert!(record(
        &mut declared,
        1,
        "transform-box",
        "transform-box:fill-box"
    ));
    assert!(!record(&mut declared, 1, "fill", "fill:red"));
    assert_eq!(
        declared[&1],
        DeclaredTransform {
            transform: Some("none".into()),
            origin: Some("1px 2px".into()),
            reference: Some("fill-box".into()),
        }
    );
    assert_eq!(declaration_value("no-colon"), "no-colon");
    assert_eq!(declaration_value("a: b !notimportant"), "b !notimportant");
}

#[test]
fn nothing_declared_leaves_the_source_alone() {
    let source = format!("<svg xmlns='{SVG}'><rect transform='rotate(9)'/></svg>");
    assert_eq!(resolved(&source, &[]), source);
}

#[test]
fn a_fill_box_origin_and_percentages_resolve_against_the_bounding_box() {
    let source =
        format!("<svg xmlns='{SVG}'><rect id='a' x='10' y='20' width='40' height='60'/></svg>");
    let out = resolved(
        &source,
        &[
            (1, "transform-box", "fill-box"),
            (1, "transform-origin", "50% calc(0% + 10px)"),
            (
                1,
                "transform",
                "translate(50%,calc(10% + 1px)) rotate(90deg)",
            ),
        ],
    );
    // The origin is (30, 30); the translation is (20, 7).
    assert_eq!(matrix_of(&out, "a"), Some([0.0, 1.0, -1.0, 0.0, 80.0, 7.0]));
}

#[test]
fn a_stroke_box_takes_the_stroke_in() {
    let source = format!(
        "<svg xmlns='{SVG}'><rect x='10' y='10' width='20' height='20' stroke='black' stroke-width='10'/></svg>"
    );
    let out = resolved(
        &source,
        &[
            (1, "transform-box", "border-box"),
            (1, "transform", "translate(100%,0px)"),
        ],
    );
    let xml = roxmltree::Document::parse(&out).unwrap();
    let rect = xml.descendants().find(|n| n.has_tag_name("rect")).unwrap();
    assert_eq!(rect.attribute("transform"), Some("matrix(1 0 0 1 30 0)"));
    assert_eq!(rect.attribute("id"), None, "the measuring name stays out");
}

#[test]
fn an_attribute_transform_and_origin_take_the_declared_reference_box() {
    let source = format!(
        "<svg xmlns='{SVG}'><rect id='a' x='100' y='0' width='20' height='40' transform='scale(2)' transform-origin='center'/><rect id='b' width='10' height='10' transform-origin='right bottom'/></svg>"
    );
    let out = resolved(
        &source,
        &[
            (1, "transform-box", "content-box"),
            (2, "transform-box", "fill-box"),
        ],
    );
    assert_eq!(
        matrix_of(&out, "a"),
        Some([2.0, 0.0, 0.0, 2.0, -110.0, -20.0])
    );
    assert!(!out.contains("transform-origin='center'"));
    // Without a transform there is nothing to write.
    assert_eq!(matrix_of(&out, "b"), None);
    assert!(out.contains("transform-origin='right bottom'"));
}

#[test]
fn a_declared_none_replaces_the_attribute() {
    let source = format!("<svg xmlns='{SVG}'><rect id='a' transform='scale(3)'/></svg>");
    let out = resolved(&source, &[(1, "transform", "none")]);
    assert_eq!(matrix_of(&out, "a"), Some([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]));
}

#[test]
fn a_view_box_resolves_against_the_nearest_viewport() {
    let source = format!(
        "<svg xmlns='{SVG}'><rect id='a'/><svg viewBox='10 20 30 40'><rect id='b'/></svg><svg width='50%' height='30'><rect id='c'/></svg><svg><rect id='d'/></svg></svg>"
    );
    let shift = "translate(100%,100%)";
    let out = resolved(
        &source,
        &[
            (1, "transform", shift),
            (1, "transform-origin", "100% 0%"),
            (3, "transform", shift),
            (3, "transform-origin", "100% 0%"),
            (5, "transform", shift),
            (7, "transform", shift),
        ],
    );
    assert_eq!(
        matrix_of(&out, "a"),
        Some([1.0, 0.0, 0.0, 1.0, 200.0, 100.0])
    );
    assert_eq!(matrix_of(&out, "b"), Some([1.0, 0.0, 0.0, 1.0, 30.0, 40.0]));
    assert_eq!(
        matrix_of(&out, "c"),
        Some([1.0, 0.0, 0.0, 1.0, 100.0, 30.0])
    );
    assert_eq!(
        matrix_of(&out, "d"),
        Some([1.0, 0.0, 0.0, 1.0, 200.0, 100.0])
    );
}

#[test]
fn an_element_the_reader_draws_nothing_for_keeps_the_declarations_inline() {
    let source = format!(
        "<svg xmlns='{SVG}'><defs><rect id='a' x='5' width='10' height='10'/></defs><text id='b' transform='scale(2)'>Hi</text></svg>"
    );
    let out = resolved(
        &source,
        &[
            (2, "transform-box", "fill-box"),
            (2, "transform", "translate(50%,0px)"),
            (3, "transform-box", "fill-box"),
        ],
    );
    assert_eq!(
        out,
        format!(
            "<svg xmlns='{SVG}'><defs><rect id='a' x='5' width='10' height='10' style=\"transform:translate(50%,0px);transform-box:fill-box;\"/></defs><text id='b' transform='scale(2)' style=\"transform-box:fill-box;\">Hi</text></svg>"
        )
    );
}

#[test]
fn use_images_and_nested_viewports_measure_where_they_are_drawn() {
    let source = format!(
        "<svg xmlns='{SVG}' xmlns:xlink='http://www.w3.org/1999/xlink'><defs><rect id='r' width='10' height='20'/></defs><use id='a' href='#r' x='100' y='50'/><image id='b' x='4' y='6' width='8' height='2'/><svg id='c' x='30' y='40' width='10' height='10'><rect width='5' height='5'/></svg></svg>"
    );
    let centered = |index| {
        [
            (index, "transform-box", "fill-box"),
            (index, "transform-origin", "50% 50%"),
            (index, "transform", "rotate(180deg)"),
        ]
    };
    let entries: Vec<_> = [3, 4, 5].into_iter().flat_map(centered).collect();
    let out = resolved(&source, &entries);
    // A half turn about the center (x, y) moves by twice the center.
    assert_eq!(
        matrix_of(&out, "a"),
        Some([-1.0, 0.0, 0.0, -1.0, 210.0, 120.0])
    );
    assert_eq!(
        matrix_of(&out, "b"),
        Some([-1.0, 0.0, 0.0, -1.0, 16.0, 14.0])
    );
    assert_eq!(
        matrix_of(&out, "c"),
        Some([-1.0, 0.0, 0.0, -1.0, 65.0, 85.0])
    );
}

#[test]
fn a_shared_id_does_not_lend_another_element_its_box() {
    let source = format!(
        "<svg xmlns='{SVG}'><rect id='x' width='10' height='10'/><rect id='x' x='200' width='100' height='100'/></svg>"
    );
    let out = resolved(
        &source,
        &[
            (2, "transform-box", "fill-box"),
            (2, "transform-origin", "50% 50%"),
            (2, "transform", "rotate(180deg)"),
        ],
    );
    let xml = roxmltree::Document::parse(&out).unwrap();
    let second = xml
        .descendants()
        .filter(|n| n.has_tag_name("rect"))
        .nth(1)
        .unwrap();
    assert_eq!(second.attribute("id"), Some("x"));
    // A half turn about (250, 50).
    let transform = second.attribute("transform").unwrap();
    assert!(transform.contains(" -1 500 100"), "{transform}");
}

#[test]
fn the_style_attribute_gives_up_the_resolved_properties() {
    let source = format!(
        "<svg xmlns='{SVG}'><rect id='a' style='fill:red;transform-origin:center;transform:scale(2)' transform='rotate(9)'/></svg>"
    );
    let out = resolved(&source, &[(1, "transform", "none")]);
    let xml = roxmltree::Document::parse(&out).unwrap();
    let rect = xml.descendants().find(|n| n.has_tag_name("rect")).unwrap();
    assert_eq!(rect.attribute("style"), Some("fill:red"));
    assert_eq!(matrix_of(&out, "a"), Some([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]));
}

#[test]
fn a_font_relative_origin_attribute_is_left_to_the_reader() {
    let source = format!(
        "<svg xmlns='{SVG}'><rect transform='rotate(90)' transform-origin='1em 1em'/></svg>"
    );
    assert_eq!(
        resolved(&source, &[(1, "transform-box", "fill-box")]),
        format!(
            "<svg xmlns='{SVG}'><rect transform='rotate(90)' transform-origin='1em 1em' style=\"transform-box:fill-box;\"/></svg>"
        )
    );
}

#[test]
fn a_view_box_sits_at_the_user_space_origin() {
    let source = format!(
        "<svg xmlns='{SVG}'><svg viewBox='-12 -12 24 24'><rect id='a'/></svg><svg width='50' height='50'><svg><rect id='b'/></svg></svg><symbol viewBox='0 0 10 10'><rect id='c'/></symbol><symbol><rect id='d'/></symbol></svg>"
    );
    let out = resolved(
        &source,
        &[
            (2, "transform", "rotate(180deg)"),
            (2, "transform-origin", "50% 50%"),
            (5, "transform", "translate(100%,0px)"),
            (7, "transform", "translate(100%,0px)"),
            (9, "transform", "translate(100%,0px)"),
        ],
    );
    // A half turn about (12, 12), the center of a box at the origin.
    assert_eq!(
        matrix_of(&out, "a"),
        Some([-1.0, 0.0, 0.0, -1.0, 24.0, 24.0])
    );
    assert_eq!(matrix_of(&out, "b"), Some([1.0, 0.0, 0.0, 1.0, 50.0, 0.0]));
    assert_eq!(matrix_of(&out, "c"), Some([1.0, 0.0, 0.0, 1.0, 10.0, 0.0]));
    assert_eq!(matrix_of(&out, "d"), Some([1.0, 0.0, 0.0, 1.0, 200.0, 0.0]));
}

#[test]
fn elements_without_a_resolvable_transform_keep_the_declarations_inline() {
    let source = format!(
        "<svg xmlns='{SVG}'><rect id='a'/><foreignObject><div xmlns='http://www.w3.org/1999/xhtml'/></foreignObject><rect id='b' transform='bogus('/></svg>"
    );
    let out = resolved(
        &source,
        &[
            (1, "transform", "perspective(1px)"),
            (3, "transform", "scale(2,2)"),
            (4, "transform-box", "fill-box"),
            (9, "transform", "scale(2,2)"),
        ],
    );
    assert_eq!(
        out,
        format!(
            "<svg xmlns='{SVG}'><rect id='a' style=\"transform:perspective(1px);\"/><foreignObject><div xmlns='http://www.w3.org/1999/xhtml' style=\"transform:scale(2,2);\"/></foreignObject><rect id='b' transform='bogus(' style=\"transform-box:fill-box;\"/></svg>"
        )
    );
}

#[test]
fn self_closing_and_paired_tags_take_the_attribute() {
    let source = format!("<svg xmlns='{SVG}'><rect id='a'/><g id='b'></g></svg>");
    let out = resolved(
        &source,
        &[
            (1, "transform", "scale(2,3)"),
            (2, "transform", "skew(45deg,0deg)"),
        ],
    );
    assert_eq!(matrix_of(&out, "a"), Some([2.0, 0.0, 0.0, 3.0, 0.0, 0.0]));
    assert_eq!(matrix_of(&out, "b"), Some([1.0, 0.0, 1.0, 1.0, 0.0, 0.0]));
}

#[test]
fn the_budget_bounds_the_rewrite() {
    let source = format!("<svg xmlns='{SVG}'><rect width='9' height='9'/></svg>");
    let entries = declared(&[
        (1, "transform-box", "fill-box"),
        (1, "transform", "scale(2,2)"),
    ]);
    for bytes in [0, source.len() + 8, source.len() * 3] {
        let mut budget = SelectorFreezeBudget::new();
        budget.bytes = bytes;
        assert!(resolve(source.clone(), &entries, VIEWPORT, &mut budget).is_err());
    }
}

#[test]
fn a_malformed_source_is_an_error() {
    let entries = declared(&[(1, "transform", "none")]);
    assert!(
        resolve(
            "<svg".into(),
            &entries,
            VIEWPORT,
            &mut SelectorFreezeBudget::new()
        )
        .is_err()
    );
}

#[test]
fn transform_lists_read_the_host_subset() {
    let read = |text: &str| parse_transform_list(text);
    assert_eq!(read("none"), Some(Vec::new()));
    assert_eq!(read("none none"), None);
    assert_eq!(
        read("matrix(1,2,3,4,5,6)"),
        Some(vec![Function::Matrix(usvg::Transform::from_row(
            1.0, 2.0, 3.0, 4.0, 5.0, 6.0
        ))])
    );
    assert_eq!(read("matrix(1,2,3,4,5)"), None);
    assert_eq!(read("rotate(1rad)"), None);
    assert_eq!(read("translate(1px)"), None);
    assert_eq!(read("translate(1px,2em)"), None);
    assert_eq!(read("translate(calc(1% + 2em),0px)"), None);
    assert_eq!(read("translate(calc(1% + 2px 3px),0px)"), None);
    assert_eq!(read("scale(1,2,3)"), None);
    assert_eq!(read("1px"), None);
}

#[test]
fn origins_read_two_offsets() {
    let px = |px| Offset { percent: 0.0, px };
    assert_eq!(parse_origin("1px 2px"), Some((px(1.0), px(2.0))));
    assert_eq!(parse_origin("1px 2px 3px"), None);
    assert_eq!(parse_origin("1px"), None);
}

#[test]
fn origin_attributes_follow_the_css_grammar() {
    let percent = |percent| Offset { percent, px: 0.0 };
    let px = |px| Offset { percent: 0.0, px };
    let read = |text| parse_origin_attribute(text).flatten();
    assert_eq!(read("left"), Some((percent(0.0), percent(50.0))));
    assert_eq!(read("bottom"), Some((percent(50.0), percent(100.0))));
    assert_eq!(read("1in"), Some((px(96.0), percent(50.0))));
    assert_eq!(read("top center"), Some((percent(50.0), percent(0.0))));
    assert_eq!(read("right 1pt 0"), Some((percent(100.0), px(4.0 / 3.0))));
    assert_eq!(read("2.54cm 25.4mm"), Some((px(96.0), px(96.0))));
    assert_eq!(read("1pc 2%"), Some((px(16.0), percent(2.0))));
    for invalid in [
        "",
        "top 1px",
        "top top",
        "left left",
        "1px 2px 3%",
        "1px 2px 3px 4px",
        "middle",
    ] {
        assert_eq!(read(invalid), None, "{invalid}");
    }
    assert_eq!(parse_origin_attribute("1em"), None);
    assert_eq!(parse_origin_attribute("0 1ex"), None);
    assert_eq!(parse_origin_attribute("top 1px"), Some(None));
}

#[test]
fn an_ancestor_box_holds_the_resolved_transforms_of_its_descendants() {
    let source = format!(
        "<svg xmlns='{SVG}'><g id='g'><rect id='r' width='20' height='20' \
         transform='translate(100 0)'/></g></svg>"
    );
    let out = resolved(
        &source,
        &[
            (1, "transform-box", "fill-box"),
            (1, "transform", "scale(2,2)"),
            (1, "transform-origin", "50% 50%"),
            (2, "transform-box", "fill-box"),
        ],
    );
    assert_eq!(matrix_of(&out, "r"), Some([1.0, 0.0, 0.0, 1.0, 100.0, 0.0]));
    assert_eq!(
        matrix_of(&out, "g"),
        Some([2.0, 0.0, 0.0, 2.0, -110.0, -10.0])
    );
}

#[test]
fn a_use_of_a_measured_element_still_draws_in_the_copy() {
    let source = format!(
        "<svg xmlns='{SVG}' xmlns:xlink='http://www.w3.org/1999/xlink'>\
         <rect id='r' width='10' height='10'/>\
         <use id='u' href='#r' x='50'/><use id='v' xlink:href='#r' y='20'/></svg>"
    );
    let entries: Vec<_> = (1..=3)
        .flat_map(|index| {
            [
                (index, "transform-box", "fill-box"),
                (index, "transform", "scale(2,2)"),
                (index, "transform-origin", "50% 50%"),
            ]
        })
        .collect();
    let out = resolved(&source, &entries);
    assert_eq!(matrix_of(&out, "r"), Some([2.0, 0.0, 0.0, 2.0, -5.0, -5.0]));
    assert_eq!(
        matrix_of(&out, "u"),
        Some([2.0, 0.0, 0.0, 2.0, -55.0, -5.0])
    );
    assert_eq!(
        matrix_of(&out, "v"),
        Some([2.0, 0.0, 0.0, 2.0, -5.0, -25.0])
    );
}

#[test]
fn a_use_waits_for_the_element_it_draws() {
    let source = format!(
        "<svg xmlns='{SVG}'><rect id='r' width='10' height='10'/>\
         <use id='u' href=' #r'/></svg>"
    );
    let out = resolved(
        &source,
        &[
            (1, "transform-box", "fill-box"),
            (1, "transform", "translate(100px,0px)"),
            (2, "transform-box", "fill-box"),
            (2, "transform", "scale(2,2)"),
            (2, "transform-origin", "50% 0%"),
        ],
    );
    assert_eq!(matrix_of(&out, "r"), Some([1.0, 0.0, 0.0, 1.0, 100.0, 0.0]));
    // The copy of r sits at 100..110, so the origin is (105, 0).
    assert_eq!(
        matrix_of(&out, "u"),
        Some([2.0, 0.0, 0.0, 2.0, -105.0, 0.0])
    );
}

#[test]
fn uses_of_each_other_do_not_wait_for_ever() {
    let source = format!("<svg xmlns='{SVG}'><use id='u' href='#v'/><use id='v' href='#u'/></svg>");
    let out = resolved(
        &source,
        &[
            (1, "transform-box", "fill-box"),
            (1, "transform", "none"),
            (2, "transform-box", "fill-box"),
            (2, "transform", "none"),
        ],
    );
    assert!(
        matrix_of(&out, "u").is_some() && matrix_of(&out, "v").is_some(),
        "{out}"
    );
}

#[test]
fn an_element_left_to_the_reader_takes_the_declarations_inline() {
    let source = format!(
        "<svg xmlns='{SVG}'><text id='t' style='fill:red'>Hi</text><text id='s'>Hi</text></svg>"
    );
    let out = resolved(
        &source,
        &[
            (1, "transform-box", "fill-box"),
            (1, "transform", "rotate(45deg)"),
            (2, "transform-origin", "1em 0px"),
        ],
    );
    let xml = roxmltree::Document::parse(&out).unwrap();
    let style = |id: &str| {
        xml.descendants()
            .find(|node| node.attribute("id") == Some(id))
            .and_then(|node| node.attribute("style"))
            .map(str::to_owned)
    };
    assert_eq!(
        style("t").as_deref(),
        Some("fill:red;transform:rotate(45deg);transform-box:fill-box;")
    );
    assert_eq!(style("s").as_deref(), Some("transform-origin:1em 0px;"));
}

#[test]
fn percentages_of_a_use_and_an_image_take_the_viewport() {
    let source = format!(
        "<svg xmlns='{SVG}' viewBox='0 0 200 100'><defs><rect id='r' width='10' height='10'/></defs>\
         <use id='u' href='#r' x='50%' y='10%'/>\
         <image id='i' href='p.png' x='25%' y='50%' width='5%' height='10%'/></svg>"
    );
    let entries: Vec<_> = [3, 4]
        .into_iter()
        .flat_map(|index| {
            [
                (index, "transform-box", "fill-box"),
                (index, "transform", "scale(2,2)"),
                (index, "transform-origin", "50% 50%"),
            ]
        })
        .collect();
    let out = resolved(&source, &entries);
    assert_eq!(
        matrix_of(&out, "u"),
        Some([2.0, 0.0, 0.0, 2.0, -105.0, -15.0])
    );
    assert_eq!(
        matrix_of(&out, "i"),
        Some([2.0, 0.0, 0.0, 2.0, -55.0, -55.0])
    );
}

#[test]
fn the_box_of_a_group_holds_its_pictures() {
    let source = format!(
        "<svg xmlns='{SVG}'><g id='g'>\
         <rect width='20' height='20'/>\
         <image href='data:image/png;base64,AAAA' x='100' width='20' height='20' \
         preserveAspectRatio='xMinYMin slice'/></g></svg>"
    );
    let out = resolved(
        &source,
        &[
            (1, "transform-box", "fill-box"),
            (1, "transform", "scale(2,2)"),
            (1, "transform-origin", "50% 50%"),
        ],
    );
    assert_eq!(
        matrix_of(&out, "g"),
        Some([2.0, 0.0, 0.0, 2.0, -60.0, -10.0])
    );
}

#[test]
fn an_image_without_a_picture_takes_the_box_of_its_attributes() {
    let source = format!("<svg xmlns='{SVG}'><image id='i' width='20' height='10'/></svg>");
    let out = resolved(
        &source,
        &[
            (1, "transform-box", "fill-box"),
            (1, "transform", "scale(2,2)"),
            (1, "transform-origin", "50% 50%"),
        ],
    );
    assert_eq!(
        matrix_of(&out, "i"),
        Some([2.0, 0.0, 0.0, 2.0, -10.0, -5.0])
    );
}

#[test]
fn a_box_with_text_inside_is_left_to_the_reader() {
    let source = format!(
        "<svg xmlns='{SVG}'><defs><text id='t'>a</text></defs>\
         <g id='g'><rect width='20' height='20'/><text x='100'>a</text></g>\
         <g id='h'><rect width='20' height='20'/><use href='#t'/></g></svg>"
    );
    let entries: Vec<_> = [3, 6]
        .into_iter()
        .flat_map(|index| {
            [
                (index, "transform-box", "fill-box"),
                (index, "transform", "scale(2,2)"),
                (index, "transform-origin", "50% 50%"),
            ]
        })
        .collect();
    let out = resolved(&source, &entries);
    assert_eq!(matrix_of(&out, "g"), None);
    assert_eq!(matrix_of(&out, "h"), None);
    assert!(out.contains("transform-box:fill-box"), "{out}");
}

#[test]
fn a_use_measures_where_its_style_and_symbol_place_it() {
    let source = format!(
        "<svg xmlns='{SVG}'><defs><rect id='r' width='10' height='10'/>\
         <symbol id='s'><rect width='10' height='10'/></symbol></defs>\
         <use id='u' href='#r' style='x:100px'/>\
         <use id='v' href='#s' x='50' width='10' height='10'/></svg>"
    );
    let entries: Vec<_> = [5, 6]
        .into_iter()
        .flat_map(|index| {
            [
                (index, "transform-box", "fill-box"),
                (index, "transform", "scale(2,2)"),
                (index, "transform-origin", "50% 50%"),
            ]
        })
        .collect();
    let out = resolved(&source, &entries);
    assert_eq!(
        matrix_of(&out, "u"),
        Some([2.0, 0.0, 0.0, 2.0, -105.0, -5.0])
    );
    assert_eq!(
        matrix_of(&out, "v"),
        Some([2.0, 0.0, 0.0, 2.0, -55.0, -5.0])
    );
}

#[test]
fn a_group_box_leaves_out_the_groups_own_inline_transform() {
    let source = format!(
        "<svg xmlns='{SVG}'><g id='g' style='transform:scale(2);fill:red'>\
         <rect width='20' height='20'/></g></svg>"
    );
    let out = resolved(
        &source,
        &[
            (1, "transform-box", "fill-box"),
            (1, "transform", "scale(2,2)"),
            (1, "transform-origin", "50% 50%"),
        ],
    );
    assert_eq!(
        matrix_of(&out, "g"),
        Some([2.0, 0.0, 0.0, 2.0, -10.0, -10.0])
    );
}

#[test]
fn a_group_waits_for_what_a_use_inside_it_references() {
    let source = format!(
        "<svg xmlns='{SVG}'><g id='g'><use href='#r'/></g>\
         <rect id='r' width='20' height='20' transform='translate(100 0)'/></svg>"
    );
    let out = resolved(
        &source,
        &[
            (1, "transform-box", "fill-box"),
            (1, "transform", "scale(2,2)"),
            (1, "transform-origin", "50% 50%"),
            (3, "transform-box", "fill-box"),
        ],
    );
    assert_eq!(matrix_of(&out, "r"), Some([1.0, 0.0, 0.0, 1.0, 100.0, 0.0]));
    assert_eq!(
        matrix_of(&out, "g"),
        Some([2.0, 0.0, 0.0, 2.0, -110.0, -10.0])
    );
}

fn centered_scale(source: &str, index: usize, reference: &str) -> String {
    resolved(
        source,
        &[
            (index, "transform-box", reference),
            (index, "transform-origin", "50% 50%"),
            (index, "transform", "scale(2,2)"),
        ],
    )
}

fn marked_group(reference: &str) -> String {
    let source = format!(
        "<svg xmlns='{SVG}' width='200' height='200'>
           <marker id='end' markerUnits='userSpaceOnUse' markerWidth='100' markerHeight='100'>
             <rect width='100' height='100'/>
           </marker>
           <g id='a' style='marker-end:url(#end)'>
             <path d='M0 0H20V20H0Z' stroke='black' stroke-width='4'/>
           </g>
         </svg>"
    );
    let out = centered_scale(&source, 3, reference);
    let tree = super::super::parse_tree_with_stand_in_images(&out).unwrap();
    assert_eq!(tree.node_by_id("a").unwrap().bounding_box().width(), 100.0);
    out
}

#[test]
fn group_fill_box_excludes_markers() {
    assert_eq!(
        matrix_of(&marked_group("fill-box"), "a"),
        Some([2.0, 0.0, 0.0, 2.0, -10.0, -10.0])
    );
}

#[test]
fn group_stroke_box_excludes_markers() {
    assert_eq!(
        matrix_of(&marked_group("stroke-box"), "a"),
        Some([2.0, 0.0, 0.0, 2.0, -10.0, -10.0])
    );
}

#[test]
fn nested_viewport_em_uses_its_own_font_size() {
    let source = format!(
        "<svg xmlns='{SVG}'><svg width='10em' height='5em' font-size='20'><rect id='a' font-size='8'/></svg></svg>"
    );
    assert_eq!(
        matrix_of(&centered_scale(&source, 2, "view-box"), "a"),
        Some([2.0, 0.0, 0.0, 2.0, -100.0, -50.0])
    );
}

#[test]
fn nested_viewport_ex_uses_inherited_style() {
    let source = format!(
        "<svg xmlns='{SVG}' style='font-size:16px'><g style='font-size:125%'><svg width='10ex' height='5ex'><rect id='a'/></svg></g></svg>"
    );
    assert_eq!(
        matrix_of(&centered_scale(&source, 3, "view-box"), "a"),
        Some([2.0, 0.0, 0.0, 2.0, -50.0, -25.0])
    );
}

#[test]
fn named_font_sizes_follow_the_svg_reader() {
    for (name, steps) in [
        ("xx-small", -3),
        ("x-small", -2),
        ("smaller", -1),
        ("medium", 0),
        ("larger", 1),
        ("x-large", 2),
        ("xx-large", 3),
    ] {
        let source = format!(
            "<svg xmlns='{SVG}' font-size='10'><svg font-size='30' style='font-size:{name}!important;font-size:40px' width='1em' height='1ex'><rect/></svg></svg>"
        );
        let xml = roxmltree::Document::parse(&source).unwrap();
        let rect = xml
            .descendants()
            .find(|node| node.has_tag_name("rect"))
            .unwrap();
        let size = 10.0 * 1.2_f32.powi(steps);
        assert_eq!(viewport_size(rect, VIEWPORT), (size, size / 2.0));
    }
}
