use super::*;

/// `source`, a `clip-path` value, resolved in the box `rect`.
fn resolved(source: &str, rect: Rect) -> ResolvedShape {
    let Some(raikiri_style::PropertyValue::ClipPath(raikiri_style::ClipPath::BasicShape {
        shape,
        ..
    })) = raikiri_style::property::parse_value(
        "clip-path",
        &mut cssparser::Parser::new(&mut cssparser::ParserInput::new(source)),
    )
    else {
        panic!("{source} parses");
    };
    let context = ResolveContext::initial();
    let lengths = ShapeLengths {
        font_size: ComputedLength(16.0),
        line_height: None,
        context: &context,
    };
    resolve_basic_shape(&shape, rect, &lengths).expect("the shape resolves")
}

fn inset_rect(shape: ResolvedShape) -> Rect {
    let ResolvedShape::Inset { rect, .. } = shape else {
        panic!("{shape:?} is an inset");
    };
    rect
}

#[test]
fn rect_and_xywh_resolve_to_the_inset_with_their_edges() {
    let rect = Rect::new(10.0, 20.0, 110.0, 220.0);
    assert_eq!(
        inset_rect(resolved("rect(10px 50% auto 1em)", rect)),
        Rect::new(26.0, 30.0, 60.0, 220.0)
    );
    assert_eq!(
        inset_rect(resolved("xywh(10% 5px 20px 50%)", rect)),
        Rect::new(20.0, 25.0, 40.0, 125.0)
    );
    // A right edge left of the left edge scales both insets down, as an
    // `inset()` past the width does.
    let squeezed = inset_rect(resolved("rect(auto 20px auto 60px)", rect));
    let left = 10.0 + 100.0 * 60.0 / 140.0;
    assert!((squeezed.x0 - left).abs() < 1e-9 && (squeezed.x1 - left).abs() < 1e-9);
    let ResolvedShape::Inset { radii, .. } = resolved("xywh(0 0 100% 100% round 5px)", rect) else {
        panic!("xywh() is an inset");
    };
    assert_eq!(radii, [[5.0; 2]; 4]);
}

#[test]
fn corner_radii_reach_the_closest_or_farthest_corner() {
    let rect = Rect::new(0.0, 0.0, 250.0, 275.0);
    let ResolvedShape::Circle { radius, .. } =
        resolved("circle(closest-corner at 175px 100px)", rect)
    else {
        panic!("a circle");
    };
    assert_eq!(radius, 125.0);
    let ResolvedShape::Circle { radius, .. } =
        resolved("circle(farthest-corner at 175px 100px)", rect)
    else {
        panic!("a circle");
    };
    assert_eq!(radius, 175.0_f64.hypot(175.0));
    let ResolvedShape::Ellipse { radii, .. } = resolved(
        "ellipse(farthest-corner closest-corner at 175px 100px)",
        rect,
    ) else {
        panic!("an ellipse");
    };
    assert_eq!(radii, (175.0_f64.hypot(175.0), 125.0));
}
