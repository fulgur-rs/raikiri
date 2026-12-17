use super::*;
use anyrender::Scene;
use anyrender::recording::RenderCommand;
use peniko::BlendMode;
use raikiri_traits::PageBox;

/// The layers painting `body` pushes, as their blend mode, alpha and the
/// bounding box of their clip, in the order they are pushed.
fn layers(head: &str, body: &str) -> Vec<(BlendMode, f32, Rect)> {
    let markup = format!(
        "<!DOCTYPE html><html><head><style>body {{ margin: 0 }} {head}</style></head><body>{body}</body></html>"
    );
    let mut parsed =
        raikiri_html::parse(markup.as_bytes(), &raikiri_html::ParseOptions::new()).unwrap();
    let cascade = raikiri_html::build_cascaded(&parsed).expect("the cascade succeeds");
    raikiri_dom::layout_single_page(&mut parsed.dom, &cascade, PageBox::A4).unwrap();
    let mut scene = Scene::new();
    crate::paint_single_page(&mut scene, &parsed.dom, &cascade, PageBox::A4)
        .expect("paint succeeds");
    scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::PushLayer(layer) => Some((
                layer.blend,
                layer.alpha,
                layer
                    .transform
                    .transform_rect_bbox(layer.clip.bounding_box()),
            )),
            _ => None,
        })
        .collect()
}

/// The bounding box of the clip of the one layer that painting a `div` with
/// the style `style` pushes.
fn clip_of(style: &str) -> Rect {
    clip_with(
        "",
        &format!("<div style=\"width:100px;height:50px;{style}\"></div>"),
    )
}

fn clip_with(head: &str, body: &str) -> Rect {
    let layers = layers(head, body);
    assert_eq!(layers.len(), 1, "{body}: {layers:?}");
    layers[0].2
}

fn assert_rect(actual: Rect, expected: (f64, f64, f64, f64), what: &str) {
    let expected = Rect::new(expected.0, expected.1, expected.2, expected.3);
    assert!(
        (actual.x0 - expected.x0).abs() < 0.01
            && (actual.y0 - expected.y0).abs() < 0.01
            && (actual.x1 - expected.x1).abs() < 0.01
            && (actual.y1 - expected.y1).abs() < 0.01,
        "{what}: {actual:?} != {expected:?}"
    );
}

#[test]
fn every_blend_mode_keyword_names_its_mix() {
    for (mode, mix) in [
        (MixBlendMode::Normal, Mix::Normal),
        (MixBlendMode::Multiply, Mix::Multiply),
        (MixBlendMode::Screen, Mix::Screen),
        (MixBlendMode::Overlay, Mix::Overlay),
        (MixBlendMode::Darken, Mix::Darken),
        (MixBlendMode::Lighten, Mix::Lighten),
        (MixBlendMode::ColorDodge, Mix::ColorDodge),
        (MixBlendMode::ColorBurn, Mix::ColorBurn),
        (MixBlendMode::HardLight, Mix::HardLight),
        (MixBlendMode::SoftLight, Mix::SoftLight),
        (MixBlendMode::Difference, Mix::Difference),
        (MixBlendMode::Exclusion, Mix::Exclusion),
        (MixBlendMode::Hue, Mix::Hue),
        (MixBlendMode::Saturation, Mix::Saturation),
        (MixBlendMode::Color, Mix::Color),
        (MixBlendMode::Luminosity, Mix::Luminosity),
    ] {
        assert_eq!(blend_mix(mode), mix, "{mode:?}");
    }
}

#[test]
fn basic_shapes_clip_within_the_reference_box() {
    for (clip, expected) in [
        // Insets of the 100x50 border box: top/bottom of the height,
        // left/right of the width.
        ("inset(10% 20px 5px 0)", (0.0, 5.0, 80.0, 45.0)),
        // Insets past the size scale down in proportion.
        ("inset(0 round 10px 20% / 5px)", (0.0, 0.0, 100.0, 50.0)),
        // The radius of a circle is a percentage of the box's normalized
        // diagonal, here sqrt(100^2 + 50^2) / sqrt(2) = 79.06.
        ("circle(10%)", (42.09, 17.09, 57.91, 32.91)),
        ("circle()", (25.0, 0.0, 75.0, 50.0)),
        ("circle(closest-side at 20px 10px)", (10.0, 0.0, 30.0, 20.0)),
        (
            "circle(farthest-side at 20px 10px)",
            (-60.0, -70.0, 100.0, 90.0),
        ),
        ("circle(5px at right bottom)", (95.0, 45.0, 105.0, 55.0)),
        ("ellipse()", (0.0, 0.0, 100.0, 50.0)),
        ("ellipse(10% 20% at 10px 10px)", (0.0, 0.0, 20.0, 20.0)),
        (
            "ellipse(farthest-side closest-side at 30px 20px)",
            (-40.0, 0.0, 100.0, 40.0),
        ),
        ("polygon(0 0, 50% 0, 50% 20px)", (0.0, 0.0, 50.0, 20.0)),
        (
            "polygon(evenodd, 10px 10px, 2em 10px, 10px 40px)",
            (10.0, 10.0, 32.0, 40.0),
        ),
        ("path('M10 5 h30 v20 z')", (10.0, 5.0, 40.0, 25.0)),
        ("polygon(0 0, 10vw 0, 0 1vh)", (0.0, 0.0, 79.37, 11.23)),
    ] {
        assert_rect(clip_of(&format!("clip-path:{clip}")), expected, clip);
    }
}

#[test]
fn an_invalid_path_or_insets_past_the_box_clip_everything_away() {
    // Insets past the size scale down in proportion, to an empty box.
    for clip in [
        "path('M 10 nonsense')",
        "inset(40px 0 60px 0)",
        "inset(0 80px 0 120px)",
    ] {
        let rect = clip_of(&format!("clip-path:{clip}"));
        assert!(rect.is_zero_area(), "{clip}: {rect:?}");
    }
}

#[test]
fn geometry_boxes_choose_the_reference_box() {
    let style = "margin:20px;border:5px solid;padding:10px;";
    // The border box is 130x80 at (20, 20).
    for (clip, expected) in [
        ("border-box", (20.0, 20.0, 150.0, 100.0)),
        ("padding-box", (25.0, 25.0, 145.0, 95.0)),
        ("content-box", (35.0, 35.0, 135.0, 85.0)),
        ("fill-box", (35.0, 35.0, 135.0, 85.0)),
        ("stroke-box", (20.0, 20.0, 150.0, 100.0)),
        ("view-box", (20.0, 20.0, 150.0, 100.0)),
        ("margin-box", (0.0, 0.0, 170.0, 120.0)),
        ("inset(10px) content-box", (45.0, 45.0, 125.0, 75.0)),
        ("margin-box circle(10px at 0 0)", (-10.0, -10.0, 10.0, 10.0)),
    ] {
        assert_rect(clip_of(&format!("{style}clip-path:{clip}")), expected, clip);
    }
}

#[test]
fn a_rounded_reference_box_follows_the_border_radius() {
    let style = "margin:20px;border:5px solid;padding:10px;border-radius:30px 0 0 0;";
    // Every box keeps the corner shape, grown or shrunk with its edges.
    for (clip, expected) in [
        ("padding-box", (25.0, 25.0, 145.0, 95.0)),
        ("content-box", (35.0, 35.0, 135.0, 85.0)),
        ("margin-box", (0.0, 0.0, 170.0, 120.0)),
    ] {
        assert_rect(clip_of(&format!("{style}clip-path:{clip}")), expected, clip);
    }
    // A corner the insets of the box swallow is square.
    let clip = clip_of("border:40px solid;border-radius:30px;clip-path:content-box");
    assert_rect(clip, (40.0, 40.0, 140.0, 90.0), "square corners");
}

#[test]
fn a_url_takes_the_outline_of_an_svg_clip_path() {
    let svg = "<svg width=0 height=0 style=\"position:absolute\"><clipPath id=c><rect x=10 y=5 width=20 height=30 /></clipPath>\
               <clipPath id=b clipPathUnits=objectBoundingBox><rect width=0.5 height=0.5 /></clipPath>\
               <clipPath id=e></clipPath><rect id=r width=1 height=1 /></svg>";
    let div = |clip: &str| {
        format!(
            "{svg}<div style=\"margin-left:40px;width:100px;height:50px;clip-path:{clip}\"></div>"
        )
    };
    assert_rect(
        clip_with("", &div("url(#c)")),
        (50.0, 5.0, 70.0, 35.0),
        "user space",
    );
    assert_rect(
        clip_with("", &div("url(#b)")),
        (40.0, 0.0, 90.0, 25.0),
        "bounding box units",
    );
    let empty = clip_with("", &div("url(#e)"));
    assert!(empty.is_zero_area(), "{empty:?}");
    // A reference to nothing, to an element that is no clip path or to
    // another document clips nothing; the element is still a group.
    for clip in ["url(#missing)", "url(#r)", "url(other.svg#c)"] {
        let clip_box = clip_with("", &div(clip));
        assert!(clip_box.width() > 700.0, "{clip}: {clip_box:?}");
    }
}

#[test]
fn a_blend_mode_and_opacity_share_one_group() {
    let layers = layers(
        "",
        "<div style=\"width:10px;height:10px;opacity:.5;mix-blend-mode:multiply;clip-path:inset(1px)\"></div>",
    );
    // The root element group isolates what blends in it, then the element's
    // own group blends.
    assert_eq!(layers.len(), 2, "{layers:?}");
    assert_eq!(layers[0].0, BlendMode::default());
    assert_eq!(layers[0].1, 1.0);
    assert_eq!(
        layers[1].0,
        BlendMode::new(Mix::Multiply, peniko::Compose::SrcOver)
    );
    assert_eq!(layers[1].1, 0.5);
    assert_rect(layers[1].2, (1.0, 1.0, 9.0, 9.0), "blended clip");
}

#[test]
fn the_stacking_context_of_a_blending_element_isolates_it() {
    let layers = layers(
        "",
        "<div style=\"position:relative;z-index:1;width:20px;height:20px\">\
         <div style=\"width:10px;height:10px;mix-blend-mode:screen\"></div></div>",
    );
    assert_eq!(layers.len(), 2, "{layers:?}");
    assert_eq!(layers[0].0, BlendMode::default());
    assert_eq!(
        layers[1].0,
        BlendMode::new(Mix::Screen, peniko::Compose::SrcOver)
    );
}

#[test]
fn isolation_forms_a_group_and_inline_boxes_do_not() {
    assert_eq!(
        layers("", "<div style=\"isolation:isolate;height:5px\"></div>").len(),
        1
    );
    for body in [
        "<p>a <span style=\"clip-path:inset(1px)\">b</span></p>",
        "<p>a <span style=\"mix-blend-mode:multiply\">b</span></p>",
        "<div style=\"display:contents;clip-path:inset(1px)\"><p>a</p></div>",
    ] {
        let layers = layers("", body);
        assert!(layers.is_empty(), "{body}: {layers:?}");
    }
}

#[test]
fn the_clip_follows_the_transform_of_the_element() {
    let clip = clip_of("transform:translateX(200px);clip-path:inset(10px)");
    assert_rect(clip, (210.0, 10.0, 290.0, 40.0), "translated clip");
}

#[test]
fn an_empty_box_clips_with_user_space_units_only() {
    let svg = "<svg width=0 height=0 style=\"position:absolute\">\
               <clipPath id=u><rect width=30 height=40 /></clipPath>\
               <clipPath id=o clipPathUnits=objectBoundingBox><rect width=1 height=1 /></clipPath></svg>";
    let user = clip_with(
        "",
        &format!("{svg}<div style=\"height:0;clip-path:url(#u)\"></div>"),
    );
    assert_rect(user, (0.0, 0.0, 30.0, 40.0), "user space");
    let object = clip_with(
        "",
        &format!("{svg}<div style=\"height:0;clip-path:url(#o)\"></div>"),
    );
    assert!(object.is_zero_area(), "{object:?}");
}

#[test]
fn an_inline_stacking_context_leaves_the_isolation_to_the_root() {
    // The span paints with the lines of its paragraph, not as a group, so
    // the root element group isolates the blending image in it.
    let layers = layers(
        "",
        "<p><span style=\"position:relative;z-index:1\">\
         <span style=\"display:inline-block;width:5px;height:5px;mix-blend-mode:difference\"></span></span></p>",
    );
    assert_eq!(layers.len(), 2, "{layers:?}");
    assert!(layers[0].2.width() > 700.0, "{layers:?}");
    assert_eq!(
        layers[1].0,
        BlendMode::new(Mix::Difference, peniko::Compose::SrcOver)
    );
}

#[test]
fn the_root_group_holds_the_canvas_background() {
    let markup = "<!DOCTYPE html><body style=\"background:yellow\">\
                  <div style=\"width:5px;height:5px;mix-blend-mode:multiply\"></div></body>";
    let mut parsed =
        raikiri_html::parse(markup.as_bytes(), &raikiri_html::ParseOptions::new()).unwrap();
    let cascade = raikiri_html::build_cascaded(&parsed).expect("the cascade succeeds");
    raikiri_dom::layout_single_page(&mut parsed.dom, &cascade, PageBox::A4).unwrap();
    let mut scene = Scene::new();
    crate::paint_single_page(&mut scene, &parsed.dom, &cascade, PageBox::A4)
        .expect("paint succeeds");
    let yellow = peniko::Color::from_rgb8(255, 255, 0);
    let first_layer = scene
        .commands
        .iter()
        .position(|command| matches!(command, RenderCommand::PushLayer(_)))
        .unwrap();
    let canvas = scene
        .commands
        .iter()
        .position(|command| {
            matches!(command, RenderCommand::Fill(fill)
                if matches!(fill.brush, anyrender::Paint::Solid(color) if color == yellow))
        })
        .unwrap();
    assert!(first_layer < canvas, "{:?}", scene.commands);
    assert!(matches!(
        scene.commands.last(),
        Some(RenderCommand::PopLayer)
    ));
}

#[test]
fn line_height_lengths_resolve_against_the_element_and_the_root() {
    assert_rect(
        clip_of("line-height:20px;clip-path:circle(1lh)"),
        (30.0, 5.0, 70.0, 45.0),
        "lh",
    );
    assert_rect(
        clip_with(
            "html { line-height: 30px }",
            "<div style=\"width:100px;height:50px;clip-path:circle(1rlh at 1lh 0)\"></div>",
        ),
        (0.0, -30.0, 60.0, 30.0),
        "rlh",
    );
}

/// The rule of the empty fill that sets the fill rule of the clip of the one
/// layer that painting a `div` with the style `style` pushes.
fn clip_rule_of(style: &str) -> Option<peniko::Fill> {
    clip_rule_after(style, "")
}

/// [`clip_rule_of`], with `after` following the `div`.
fn clip_rule_after(style: &str, after: &str) -> Option<peniko::Fill> {
    let markup = format!(
        "<!DOCTYPE html><html><head><style>body {{ margin: 0 }}</style></head><body>\
         <div style=\"width:100px;height:50px;{style}\"></div>{after}</body></html>"
    );
    let mut parsed =
        raikiri_html::parse(markup.as_bytes(), &raikiri_html::ParseOptions::new()).unwrap();
    let cascade = raikiri_html::build_cascaded(&parsed).expect("the cascade succeeds");
    raikiri_dom::layout_single_page(&mut parsed.dom, &cascade, PageBox::A4).unwrap();
    let mut scene = Scene::new();
    crate::paint_single_page(&mut scene, &parsed.dom, &cascade, PageBox::A4)
        .expect("paint succeeds");
    let layer = scene
        .commands
        .iter()
        .position(|command| matches!(command, RenderCommand::PushLayer(_)))?;
    match &scene.commands[layer.checked_sub(1)?] {
        RenderCommand::Fill(fill) => Some(fill.fill),
        _ => None,
    }
}

#[test]
fn a_clip_is_filled_with_the_rule_of_its_shape() {
    use peniko::Fill;
    for (shape, rule) in [
        ("circle(10px)", Fill::NonZero),
        ("polygon(evenodd, 0 0, 10px 0, 0 10px)", Fill::EvenOdd),
        ("polygon(0 0, 10px 0, 0 10px)", Fill::NonZero),
        ("path(evenodd, 'M0 0H10V10Z')", Fill::EvenOdd),
        ("path('M0 0H10V10Z')", Fill::NonZero),
    ] {
        assert_eq!(
            clip_rule_of(&format!("clip-path:{shape}")),
            Some(rule),
            "{shape}"
        );
    }
}

#[test]
fn a_clip_path_element_with_one_shape_keeps_its_clip_rule() {
    let svg = |rule: &str| {
        format!(
            "<svg width=\"0\" height=\"0\"><clipPath id=\"c\"><path clip-rule=\"{rule}\" \
             d=\"M0 0H50V50H0Z M10 10H40V40H10Z\" /></clipPath></svg>"
        )
    };
    assert_eq!(
        clip_rule_after("clip-path:url(#c)", &svg("evenodd")),
        Some(peniko::Fill::EvenOdd)
    );
    assert_eq!(
        clip_rule_after("clip-path:url(#c)", &svg("nonzero")),
        Some(peniko::Fill::NonZero)
    );
}
