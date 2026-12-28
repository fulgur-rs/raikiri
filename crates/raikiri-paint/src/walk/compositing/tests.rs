use super::*;
use anyrender::Scene;
use anyrender::recording::RenderCommand;
use peniko::{BlendMode, Compose};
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
fn insets_past_the_box_clip_everything_away() {
    // Path data with an error makes the whole `path()` invalid (CSS Shapes 1
    // §3.1), so the declaration is dropped and nothing clips.
    assert!(
        layers(
            "",
            "<div style=\"width:100px;height:50px;clip-path:path('M 10 nonsense')\"></div>"
        )
        .is_empty()
    );
    // Insets past the size scale down in proportion, to an empty box.
    for clip in ["inset(40px 0 60px 0)", "inset(0 80px 0 120px)"] {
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

/// What painting `body` records, and the warnings it gives.
fn painted(body: &str) -> (Scene, Vec<raikiri_traits::RenderWarning>) {
    struct NoImages;
    impl raikiri_traits::ImagePixelSource for NoImages {
        fn get_decoded(
            &self,
            _url: &url::Url,
        ) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
            None
        }
    }
    let markup = format!(
        "<!DOCTYPE html><html><head><style>body {{ margin: 0 }}</style></head><body>{body}</body></html>"
    );
    let mut parsed =
        raikiri_html::parse(markup.as_bytes(), &raikiri_html::ParseOptions::new()).unwrap();
    let cascade = raikiri_html::build_cascaded(&parsed).expect("the cascade succeeds");
    raikiri_dom::layout_single_page(&mut parsed.dom, &cascade, PageBox::A4).unwrap();
    let mut scene = Scene::new();
    let warnings = crate::paint_single_page_with_images_and_warnings(
        &mut scene,
        &parsed.dom,
        &cascade,
        PageBox::A4,
        &NoImages,
    )
    .expect("paint succeeds");
    (scene, warnings)
}

/// The commands of `scene` in short: `[`/`]` for a layer and its end, `D` for
/// a layer that composes destination-in, `c` for a clip, `F` for a fill, `G`
/// for glyphs and `o` for anything else.
fn shape(scene: &Scene) -> String {
    scene
        .commands
        .iter()
        .map(|command| match command {
            RenderCommand::PushLayer(layer) if layer.blend.compose == Compose::DestIn => 'D',
            RenderCommand::PushLayer(_) => '[',
            RenderCommand::PushClipLayer(_) => 'c',
            RenderCommand::PopLayer => ']',
            RenderCommand::Fill(_) => 'F',
            RenderCommand::GlyphRun(_) => 'G',
            _ => 'o',
        })
        .collect()
}

#[test]
fn a_text_clipped_background_is_cut_to_the_glyphs_of_its_content() {
    let (scene, warnings) = painted(
        "<div style=\"background:green;background-clip:text;color:transparent;\
         border:1px solid blue\">a<p style=\"opacity:.5;margin:0\">b</p></div>",
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    let shape = shape(&scene);
    // The paper, then the green background in a group that the glyphs of
    // both lines cut, inside the opacity group of the second, and then the
    // border and the text over it.
    let masked = shape.find("[FD").expect(&shape);
    assert_eq!(&shape[masked..], "[FDG[G]]]FFFFG[G]");
    let RenderCommand::Fill(background) = &scene.commands[masked + 1] else {
        unreachable!()
    };
    assert_eq!(
        background.brush,
        anyrender::Paint::Solid(peniko::Color::from_rgba8(0, 128, 0, 255))
    );
    let RenderCommand::PushLayer(translucent) = &scene.commands[masked + 4] else {
        unreachable!()
    };
    assert_eq!(translucent.alpha, 0.5);
    // The mask draws the transparent text opaque.
    let RenderCommand::GlyphRun(glyphs) = &scene.commands[masked + 3] else {
        unreachable!()
    };
    assert_eq!(glyphs.brush, anyrender::Paint::Solid(peniko::Color::BLACK));
    assert_eq!(glyphs.brush_alpha, 1.0);
}

#[test]
fn only_the_text_clipped_layers_wait_for_the_glyphs() {
    let (scene, warnings) = painted(
        "<div style=\"background-image:linear-gradient(red,red),linear-gradient(blue,blue),none;\
         background-color:yellow;background-clip:text,border-area text,padding-box\">a</div>",
    );
    // The `border-area text` layer is not painted, and warned about once.
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    let shape = shape(&scene);
    // The yellow color under the padding box paints with the box; the red
    // gradient, clipped to the border box, waits for the glyphs.
    assert!(shape.ends_with("[cF]DG]]G"), "{shape}");
    let yellow = scene.commands.iter().position(|command| {
        matches!(command, RenderCommand::Fill(fill)
            if fill.brush == anyrender::Paint::Solid(peniko::Color::from_rgba8(255, 255, 0, 255)))
    });
    assert_eq!(yellow, Some(1), "{shape}");
}

#[test]
fn an_inline_text_clipped_background_is_cut_to_the_glyphs_of_its_lines() {
    // The inline box paints its background before the text of its line,
    // cut to the glyphs of its own text and of the inline elements in it,
    // gathered from the paragraph's lines first.
    let (scene, warnings) = painted(
        "<p>x<span style=\"background:red;background-clip:text;color:transparent\">a\
         <b>b</b></span>y</p>",
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    let shape = shape(&scene);
    let masked = shape.find("[FD").expect(&shape);
    assert_eq!(&shape[masked..masked + 7], "[FDGG]]", "{shape}");
    let RenderCommand::GlyphRun(glyphs) = &scene.commands[masked + 3] else {
        unreachable!()
    };
    assert_eq!(glyphs.brush, anyrender::Paint::Solid(peniko::Color::BLACK));
    // Text outside the element is not in its mask: the four runs of the
    // line paint after the background, and only two are in the mask.
    assert!(shape.ends_with("[FDGG]]GGGG"), "{shape}");
}

#[test]
fn a_translucent_element_inside_an_inline_text_clip_keeps_its_opacity_in_the_mask() {
    // The glyphs of a translucent element inside the clipped one cut the
    // background as they show: an invisible element leaves no hole, and a
    // half-transparent one lets half of the background through. The clipped
    // element's own opacity covers its background as a whole instead.
    let (scene, warnings) = painted(
        "<p><span style=\"background:red;background-clip:text;color:transparent;opacity:0.5\">a\
         <b style=\"opacity:0\">b</b><i style=\"opacity:0.5\"><u style=\"opacity:0.5\">c</u></i></span></p>",
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    let shape = shape(&scene);
    let masked = shape.find("[FD").expect(&shape);
    assert_eq!(&shape[masked..masked + 8], "[FDGGG]]", "{shape}");
    let brushes: Vec<_> = scene.commands[masked + 3..masked + 6]
        .iter()
        .map(|command| {
            let RenderCommand::GlyphRun(glyphs) = command else {
                unreachable!()
            };
            glyphs.brush.clone()
        })
        .collect();
    assert_eq!(
        brushes,
        [1.0, 0.0, 0.25]
            .map(|alpha| anyrender::Paint::Solid(peniko::Color::BLACK.with_alpha(alpha))),
        "{shape}"
    );
}

#[test]
fn an_inline_box_paints_its_other_layers_apart_from_the_text_clipped_ones() {
    let (scene, warnings) = painted(
        "<p><span style=\"background-image:linear-gradient(red,red),linear-gradient(blue,blue),none;\
         background-color:yellow;background-clip:text,border-area text,padding-box\">a</span></p>",
    );
    // The `border-area text` layer is not painted, and warned about once.
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    let shape = shape(&scene);
    let yellow = scene.commands.iter().position(|command| {
        matches!(command, RenderCommand::Fill(fill)
            if fill.brush == anyrender::Paint::Solid(peniko::Color::from_rgba8(255, 255, 0, 255)))
    });
    let masked = shape.find('D').expect(&shape);
    assert!(yellow.is_some_and(|at| at < masked), "{shape}");
    assert!(shape.ends_with("DG]]G"), "{shape}");
}

#[test]
fn the_glyph_mask_keeps_glyphs_clips_and_opacity() {
    use anyrender::PaintScene;
    let mut content = Scene::new();
    let rect = Rect::new(0.0, 0.0, 10.0, 10.0);
    content.push_layer(
        BlendMode::new(Mix::Multiply, Compose::SrcOver),
        0.25,
        kurbo::Affine::IDENTITY,
        &rect,
        None,
        None,
    );
    content.push_clip_layer(kurbo::Affine::IDENTITY, &rect);
    content.fill(
        Fill::NonZero,
        kurbo::Affine::IDENTITY,
        peniko::Color::WHITE,
        None,
        &rect,
    );
    content.stroke(
        &kurbo::Stroke::new(1.0),
        kurbo::Affine::IDENTITY,
        peniko::Color::WHITE,
        None,
        &rect,
    );
    content.draw_box_shadow(
        kurbo::Affine::IDENTITY,
        rect,
        peniko::Color::WHITE,
        0.0,
        1.0,
    );
    let font = peniko::FontData::new(peniko::Blob::new(std::sync::Arc::new(Vec::<u8>::new())), 0);
    content.draw_glyphs(
        &font,
        10.0,
        false,
        &[],
        kurbo::Vec2::ZERO,
        peniko::Fill::NonZero,
        peniko::Color::TRANSPARENT,
        0.5,
        kurbo::Affine::IDENTITY,
        None,
        [anyrender::Glyph {
            id: 1,
            x: 0.0,
            y: 0.0,
        }]
        .into_iter(),
    );
    // A transparent fill, which sets the rule of the next clip, stays.
    content.fill(
        Fill::EvenOdd,
        kurbo::Affine::IDENTITY,
        peniko::Color::TRANSPARENT,
        None,
        &Rect::ZERO,
    );
    content.pop_layer();
    content.pop_layer();
    // The mask of a nested text-clipped box is left out.
    content.push_layer(
        BlendMode::new(Mix::Normal, Compose::DestIn),
        1.0,
        kurbo::Affine::IDENTITY,
        &rect,
        None,
        None,
    );
    content.push_clip_layer(kurbo::Affine::IDENTITY, &rect);
    content.fill(
        Fill::NonZero,
        kurbo::Affine::IDENTITY,
        peniko::Color::BLACK,
        None,
        &rect,
    );
    content.pop_layer();
    content.pop_layer();
    let mask = glyph_mask(&content);
    assert_eq!(shape(&mask), "[cGF]]");
    let RenderCommand::PushLayer(layer) = &mask.commands[0] else {
        unreachable!()
    };
    assert_eq!((layer.blend, layer.alpha), (BlendMode::default(), 0.25));
    let RenderCommand::GlyphRun(glyphs) = &mask.commands[2] else {
        unreachable!()
    };
    assert_eq!(glyphs.brush, anyrender::Paint::Solid(peniko::Color::BLACK));
    assert_eq!(glyphs.brush_alpha, 1.0);
}

#[test]
fn the_glyph_mask_balances_its_layers_in_columns_and_holds_the_marker() {
    // A box placed whole in a column is painted inside the column clip,
    // which closes after the box's own recording.
    let (scene, _) = painted(
        "<div style=\"column-count:2\"><div style=\"background:green;background-clip:text;\
         color:transparent;display:grid\">a</div></div>",
    );
    let shape = shape(&scene);
    let opened = shape.matches(['[', 'c', 'D']).count();
    assert_eq!(opened, shape.matches(']').count(), "{shape}");
    // The glyph of an outside list marker is part of the mask.
    let (scene, _) = painted(
        "<ul><li style=\"background:green;background-clip:text;color:transparent\">a</li></ul>",
    );
    let shape = self::shape(&scene);
    let masked = shape.find('D').expect(&shape);
    let mask_glyphs = shape[masked..]
        .split(']')
        .next()
        .unwrap()
        .matches('G')
        .count();
    assert!(mask_glyphs >= 2, "{shape}");
}

#[test]
fn a_nested_text_clipped_box_adds_its_glyphs_to_the_mask_once() {
    let (scene, _) = painted(
        "<div style=\"background:green;background-clip:text;color:transparent\">\
         <p style=\"background:red;background-clip:text;margin:0\">a</p></div>",
    );
    let shape = shape(&scene);
    // Each background is cut by the glyphs of its own box, which for the
    // outer box are the inner box's text, once; then the text paints.
    assert_eq!(&shape[1..], "[FDG]][FDG]]G", "{shape}");
}

#[test]
fn text_clipped_layers_keep_their_place_among_the_others() {
    // The first image is not clipped to the text and covers the second,
    // which is: it paints over the glyph-shaped blue.
    let (scene, _) = painted(
        "<div style=\"background-image:linear-gradient(red,red),linear-gradient(blue,blue);\
         background-clip:border-box,text;color:transparent\">a</div>",
    );
    let shape = shape(&scene);
    // Each gradient paints inside a clip of its own.
    let masked = shape.find("[cF]D").expect(&shape);
    // The mask keeps the clip the red gradient was recorded in.
    assert_eq!(&shape[masked..], "[cF]Dc]G]]cF]G", "{shape}");
    let RenderCommand::Fill(red) = &scene.commands[scene.commands.len() - 3] else {
        unreachable!()
    };
    assert!(
        matches!(&red.brush, anyrender::Paint::Gradient(_)),
        "{:?}",
        red.brush
    );
}

#[test]
fn a_blurred_text_shadow_is_not_part_of_the_mask() {
    let (scene, _) = painted(
        "<div style=\"background:green;background-clip:text;color:transparent;\
         text-shadow:2px 2px 3px black\">a</div>",
    );
    let shape = shape(&scene);
    // The mask holds the glyphs of the text only; the content then paints
    // the blurred shadow in its filtered layer and the text.
    let masked = shape.find("[FD").expect(&shape);
    assert_eq!(&shape[masked..], "[FDG]][G]G", "{shape}");
}

#[test]
fn an_unblurred_text_shadow_is_not_part_of_the_mask() {
    let (scene, _) = painted(
        "<div style=\"background:green;background-clip:text;color:transparent;\
         text-shadow:2px 2px black, 0 0 red\"><span style=\"text-shadow:3px 0 blue\">a</span>b</div>",
    );
    let shape = shape(&scene);
    // The mask holds the glyphs of the two runs only; the content then
    // paints each run's shadows, drawn as glyphs of their own, and its text.
    let masked = shape.find("[FD").expect(&shape);
    assert_eq!(&shape[masked..], "[FDGG]]GGGGG", "{shape}");
    let RenderCommand::GlyphRun(first_shadow) = &scene.commands[masked + 7] else {
        unreachable!()
    };
    assert_eq!(
        first_shadow.brush,
        anyrender::Paint::Solid(peniko::Color::from_rgba8(0, 0, 255, 255))
    );
}

#[test]
fn a_text_clipped_block_still_defers_its_text() {
    // The text of a plain block paints after the backgrounds of the blocks
    // that follow it, as without the text clip.
    let (scene, _) = painted(
        "<div style=\"height:40px;background:green;background-clip:text\">a</div>\
         <div style=\"height:40px;margin-top:-40px;background:white\"></div>",
    );
    let shape = shape(&scene);
    let masked = shape.find("[FD").expect(&shape);
    assert_eq!(&shape[masked..], "[FDG]]FG", "{shape}");
}

#[test]
fn the_glyphs_of_a_positioned_descendant_are_part_of_the_mask() {
    // A positioned box with a stack level paints with the enclosing stacking
    // context, after the text-clipped block, yet its glyphs still cut the
    // block's background.
    let (scene, _) = painted(
        "<div style=\"background:green;background-clip:text\">\
         <div style=\"position:relative;z-index:1\">a</div></div>",
    );
    let shape = shape(&scene);
    let masked = shape.find("[FD").expect(&shape);
    assert_eq!(&shape[masked..], "[FDG]]G", "{shape}");
}

#[test]
fn a_warning_repeated_by_a_later_background_run_is_given_once() {
    // The two `border-area text` layers fall in two runs, apart from the
    // text-clipped one between them; each run warns about its own.
    let (_, warnings) = painted(
        "<div style=\"background-image:linear-gradient(red,red),\
         linear-gradient(green,green),linear-gradient(blue,blue);\
         background-clip:border-area text,text,border-area text\">a</div>",
    );
    assert_eq!(warnings.len(), 1, "{warnings:?}");
}

/// Paint `body` and return the scene.
fn painted_scene(body: &str) -> Scene {
    let markup = format!(
        "<!DOCTYPE html><html><head><style>body {{ margin: 0 }}</style></head><body>{body}</body></html>"
    );
    let mut parsed =
        raikiri_html::parse(markup.as_bytes(), &raikiri_html::ParseOptions::new()).unwrap();
    let cascade = raikiri_html::build_cascaded(&parsed).expect("the cascade succeeds");
    raikiri_dom::layout_single_page(&mut parsed.dom, &cascade, PageBox::A4).unwrap();
    let mut scene = Scene::new();
    crate::paint_single_page(&mut scene, &parsed.dom, &cascade, PageBox::A4)
        .expect("paint succeeds");
    scene
}

/// The effects of the filters of the layers painting `body` pushes.
fn filters(body: &str) -> Vec<Vec<anyrender::filters::FilterEffect>> {
    painted_scene(body)
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::PushLayer(layer) => layer.filter.as_ref().map(|filter| {
                filter
                    .nodes()
                    .iter()
                    .map(|node| node.effect.clone())
                    .collect()
            }),
            _ => None,
        })
        .collect()
}

#[test]
fn the_filter_functions_become_the_effects_of_the_group() {
    use anyrender::filters::FilterEffect;
    let effects = filters(
        "<div style=\"font-size:10px;color:rgb(0,0,255);\
         filter:blur(1em) brightness(2) contrast(50%) grayscale(150%) hue-rotate(90deg) \
         invert(.5) opacity(2) saturate(3) sepia(1) drop-shadow(1px 2px 3px) \
         drop-shadow(red 1px 1px)\">a</div>",
    );
    let red = peniko::Color::from_rgba8(255, 0, 0, 255);
    assert_eq!(
        effects,
        vec![vec![
            FilterEffect::blur(10.0),
            FilterEffect::brightness(2.0),
            FilterEffect::contrast(0.5),
            FilterEffect::grayscale(1.0),
            FilterEffect::hue_rotate(90f32.to_radians()),
            FilterEffect::invert(0.5),
            FilterEffect::opacity(1.0),
            FilterEffect::saturate(3.0),
            FilterEffect::sepia(1.0),
            FilterEffect::drop_shadow(1.0, 2.0, 3.0, peniko::Color::from_rgba8(0, 0, 255, 255)),
            FilterEffect::drop_shadow(1.0, 1.0, 0.0, red),
        ]]
    );
}

#[test]
fn blurs_one_after_the_other_are_one_blur() {
    use anyrender::filters::FilterEffect;
    let effects =
        filters("<div style=\"filter:blur(3px) blur(4px) invert(1) blur(2px) blur(0px)\">a</div>");
    assert_eq!(
        effects,
        vec![vec![
            FilterEffect::blur(5.0),
            FilterEffect::invert(1.0),
            FilterEffect::blur(2.0),
        ]]
    );
}

#[test]
fn a_filter_referencing_an_svg_filter_is_not_applied() {
    assert!(filters("<div style=\"filter:url(#f) invert(1)\">a</div>").is_empty());
    // The element still paints as a group.
    assert_eq!(layers("", "<div style=\"filter:url(#f)\">a</div>").len(), 1);
}

#[test]
fn the_filter_layer_covers_the_page_in_the_space_of_the_element() {
    let scene = painted_scene(
        "<div style=\"transform:scale(2);transform-origin:0 0;filter:invert(1)\">a</div>",
    );
    let layer = scene
        .commands
        .iter()
        .find_map(|command| match command {
            RenderCommand::PushLayer(layer) if layer.filter.is_some() => Some(layer),
            _ => None,
        })
        .expect("a filtered layer");
    assert_eq!(layer.transform, kurbo::Affine::scale(2.0));
    let page = layer
        .transform
        .transform_rect_bbox(layer.clip.bounding_box());
    assert_rect(
        page,
        (0.0, 0.0, 793.700_805_664_062_5, 1_122.519_653_320_312_5),
        "the page",
    );
    // An element scaled to nothing paints nothing to filter.
    assert!(filters("<div style=\"transform:scale(0);filter:invert(1)\">a</div>").is_empty());
    // With a clip path, the clip path bounds the group instead.
    let clipped = layers(
        "",
        "<div style=\"width:10px;height:10px;clip-path:inset(0);filter:invert(1)\"></div>",
    );
    assert_eq!(clipped.len(), 1);
}

#[test]
fn a_filtered_element_rasterizes_its_text_with_the_filter() {
    let scene = painted_scene("<div style=\"filter:invert(1);color:red\">filtered</div>");
    let mut raster = Scene::new();
    anyrender::PaintScene::append_scene(
        &mut crate::ShadowImageScene::new(&mut raster),
        scene,
        kurbo::Affine::IDENTITY,
    );
    // The text and the box are drawn as one filtered image.
    assert!(
        raster
            .commands
            .iter()
            .all(|command| !matches!(command, RenderCommand::GlyphRun(_)))
    );
    assert!(raster.commands.iter().any(|command| matches!(
        command,
        RenderCommand::Fill(fill) if matches!(fill.brush, anyrender::Paint::Image(_))
    )));
}

#[test]
fn a_mask_image_keeps_the_group_where_the_mask_is_opaque() {
    let (scene, _) = painted(
        "<div style=\"width:100px;height:50px;background:green;\
         mask-image:linear-gradient(black, transparent)\"></div>",
    );
    // The group of the element, its background, then the mask over it,
    // composed destination-in, with its one layer clipped to its tile,
    // before the group closes.
    assert!(shape(&scene).ends_with("[FD[cF]]]]"), "{}", shape(&scene));
    let mask = scene
        .commands
        .iter()
        .skip_while(|command| {
            !matches!(command, RenderCommand::PushLayer(layer) if layer.blend.compose == Compose::DestIn)
        })
        .find_map(|command| match command {
            RenderCommand::Fill(fill) => Some(fill),
            _ => None,
        })
        .expect("the mask is filled");
    // The mask covers the border box, the default `mask-origin` and
    // `mask-clip`.
    assert_rect(
        mask.transform
            .transform_rect_bbox(mask.shape.bounding_box()),
        (0.0, 0.0, 100.0, 50.0),
        "mask",
    );
}

#[test]
fn a_mask_that_does_not_load_or_has_no_area_masks_everything() {
    for body in [
        "<div style=\"width:100px;height:50px;background:green;\
         mask-image:url(missing.png)\"></div>",
        "<div style=\"width:100px;height:0;mask-image:linear-gradient(black, black)\">\
         <div style=\"height:50px;background:green\"></div></div>",
    ] {
        let (scene, _) = painted(body);
        // Nothing is drawn inside the destination-in group.
        let shape = shape(&scene);
        let mask = &shape[shape.rfind('D').expect("a mask") + 1..];
        assert!(!mask.contains('F'), "{body}: {shape}");
    }
}

#[test]
fn a_mask_this_painter_cannot_draw_leaves_the_element_unmasked() {
    // A `<mask>` element of the document.
    let (scene, _) = painted(
        "<div style=\"width:100px;height:50px;background:green;mask-image:url(#m)\"></div>",
    );
    assert!(!shape(&scene).contains('D'), "{}", shape(&scene));
    // An image without an image source to load it from.
    let layers = layers(
        "",
        "<div style=\"width:100px;height:50px;background:green;mask-image:url(a.png)\"></div>",
    );
    assert!(
        layers
            .iter()
            .all(|layer| layer.0.compose != Compose::DestIn),
        "{layers:?}"
    );
    // An inline box forms no group to mask.
    let (scene, _) = painted(
        "<span style=\"background:green;\
         mask-image:linear-gradient(black, transparent)\">text</span>",
    );
    assert!(!shape(&scene).contains('D'), "{}", shape(&scene));
}

#[test]
fn a_mask_covers_the_generated_content_that_sizes_its_box() {
    let (scene, _) = painted(
        "<style>div::before { content: ''; display: block; height: 30px }</style>\
         <div style=\"width:100px;background:green;mask-image:linear-gradient(black, black)\"></div>",
    );
    let mask = scene
        .commands
        .iter()
        .skip_while(|command| {
            !matches!(command, RenderCommand::PushLayer(layer) if layer.blend.compose == Compose::DestIn)
        })
        .find_map(|command| match command {
            RenderCommand::Fill(fill) => Some(fill),
            _ => None,
        })
        .expect("the mask is filled");
    assert_rect(
        mask.transform
            .transform_rect_bbox(mask.shape.bounding_box()),
        (0.0, 0.0, 100.0, 30.0),
        "mask",
    );
}

#[test]
fn a_masked_element_is_filtered_before_its_mask() {
    let (scene, _) = painted(
        "<div style=\"width:100px;height:50px;background:green;filter:invert(1);\
         mask-image:linear-gradient(black, transparent)\"></div>",
    );
    // The group, the filtered layer inside it and its background, then the
    // mask over the filtered paint.
    assert!(shape(&scene).ends_with("[[F]D[cF]]]]"), "{}", shape(&scene));
    let filters: Vec<bool> = scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::PushLayer(layer) => Some(layer.filter.is_some()),
            _ => None,
        })
        .collect();
    // The group, the filter, the mask and its one layer, which has no filter.
    assert!(
        filters.ends_with(&[false, true, false, false]),
        "{filters:?}"
    );
}

#[test]
fn each_piece_of_an_inline_text_clipped_background_is_cut_to_its_own_line() {
    let (scene, warnings) = painted(
        "<p><span style=\"background:red;background-clip:text;color:transparent\">a<br>b</span></p>",
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    let shape = shape(&scene);
    // One masked background per line, each cut to the glyphs of its line.
    assert_eq!(shape.matches("[FDG]]").count(), 2, "{shape}");
}

#[test]
fn generated_text_is_in_the_mask_of_its_text_clipped_element() {
    let (scene, warnings) = painted(
        "<style>span::before{content:'x'}</style>\
         <p><span style=\"background:red;background-clip:text;color:transparent\">a</span></p>",
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    let shape = shape(&scene);
    assert!(shape.contains("[FDGG]]"), "{shape}");
}

#[test]
fn an_inline_text_clipped_background_without_glyphs_paints_nothing_without_warning() {
    let (scene, warnings) = painted(
        "<p>a<span style=\"background:red;background-clip:text;padding:0 4px\"></span></p>",
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    let shape = shape(&scene);
    assert!(shape.contains("[FD]]"), "{shape}");
}

#[test]
fn an_inline_box_with_text_painted_apart_from_its_lines_keeps_skipping_text_clip() {
    // The text of an inline-block inside it paints apart from the lines, so
    // its mask cannot be gathered from them: the layer is skipped and
    // warned about, as before.
    for inner in [
        "<span style=\"display:inline-block\">b</span>",
        "<span style=\"float:left\">b</span>",
    ] {
        let (scene, warnings) = painted(&format!(
            "<p><span style=\"background:red;background-clip:text\">a{inner}\
             <span style=\"position:absolute\">c</span><span style=\"display:none\">d</span></span></p>"
        ));
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(!self::shape(&scene).contains('D'));
    }
    // So does the text of a generated inline-block or float, of the
    // element or of an inline element inside it, which is laid out apart
    // from the element's children.
    for style in [
        ".c::before{content:'b';display:inline-block}",
        ".c b::after{content:'b';float:left}",
    ] {
        let (scene, warnings) = painted(&format!(
            "<style>{style}</style><p><span class=c style=\"background:red;background-clip:text\">a<b>c</b></span></p>"
        ));
        assert_eq!(warnings.len(), 1, "{style}: {warnings:?}");
        assert!(!self::shape(&scene).contains('D'), "{style}");
    }
    // A generated inline clipped to its own text is masked like an element.
    let (scene, warnings) = painted(
        "<style>.c::before{content:'b';background:red;background-clip:text}</style><p><span class=c>a</span></p>",
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(self::shape(&scene).contains('D'));
    // So is a first letter, whose text belongs to the element's text node.
    let (scene, warnings) = painted(
        "<style>p::first-letter{background:red;background-clip:text;color:transparent}</style><p>ab</p>",
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    let shape = self::shape(&scene);
    assert!(shape.contains("[FDG]]"), "{shape}");
    // Out-of-flow and hidden descendants leave the mask to the lines.
    let (scene, warnings) = painted(
        "<p><span style=\"background:red;background-clip:text\">a\
         <span style=\"position:absolute\">c</span><span style=\"display:none\">d</span></span></p>",
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(self::shape(&scene).contains('D'));
}

#[test]
fn a_later_background_run_of_an_inline_box_still_warns() {
    // The bottom layer is clipped to the text and paints first; the
    // unsupported `border-area text` layer is in the next run.
    let (_, warnings) = painted(
        "<p><span style=\"background-image:linear-gradient(red,red),linear-gradient(blue,blue);\
         background-clip:border-area text,text\">a</span></p>",
    );
    assert_eq!(warnings.len(), 1, "{warnings:?}");
}

#[test]
fn a_blending_text_clipped_layer_over_another_run_warns() {
    let blend = |modes: &str| {
        painted(&format!(
            "<div style=\"background:linear-gradient(red,red) text,linear-gradient(yellow,yellow);\
             background-blend-mode:{modes};color:transparent\">a</div>"
        ))
        .1
        .into_iter()
        .filter(|warning| warning.details.contains("background-blend-mode"))
        .count()
    };
    assert_eq!(blend("difference, normal"), 1);
    // The layer under the text-clipped run may blend: nothing is left out.
    assert_eq!(blend("normal, difference"), 0);
}

#[test]
fn a_blending_inline_text_clipped_background_is_isolated() {
    let shape_of = |modes: &str| {
        let (scene, warnings) = painted(&format!(
            "<p><span style=\"background:linear-gradient(red,red),linear-gradient(blue,blue) text;\
             background-blend-mode:{modes};color:transparent\">a</span></p>"
        ));
        assert!(warnings.is_empty(), "{warnings:?}");
        shape(&scene)
    };
    // The blending layer blends with the layers under it, in a group around
    // every run of the piece, not with the page under the element.
    let blending = shape_of("difference, normal");
    assert!(blending.starts_with("F[[cF]DG]][cF]]]"), "{blending}");
    let plain = shape_of("normal, normal");
    assert!(plain.starts_with("F[cF]DG]]cF]"), "{plain}");
}

#[test]
fn a_blending_inline_text_clipped_layer_over_another_run_warns_once() {
    let (_, warnings) = painted(
        "<p><span style=\"background:linear-gradient(red,red) text,linear-gradient(yellow,yellow);\
         background-blend-mode:difference, normal;color:transparent\">a<br>b</span></p>",
    );
    let blending = warnings
        .iter()
        .filter(|warning| warning.details.contains("background-blend-mode"))
        .count();
    assert_eq!(blending, 1, "{warnings:?}");
}

#[test]
fn a_translucent_first_letter_keeps_its_opacity_in_the_mask_around_it() {
    // The first letter's box is not among the ancestors of its text, but
    // its opacity still weighs the glyphs it shows in the enclosing mask.
    let (scene, warnings) = painted(
        "<style>p::first-letter{opacity:0}</style>\
         <p><span style=\"background:red;background-clip:text;color:transparent\">ab</span></p>",
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    let shape = shape(&scene);
    let masked = shape.find("[FD").expect(&shape);
    assert_eq!(&shape[masked..masked + 7], "[FDGG]]", "{shape}");
    let brushes: Vec<_> = scene.commands[masked + 3..masked + 5]
        .iter()
        .map(|command| {
            let RenderCommand::GlyphRun(glyphs) = command else {
                unreachable!()
            };
            glyphs.brush.clone()
        })
        .collect();
    assert_eq!(
        brushes,
        [0.0, 1.0].map(|alpha| anyrender::Paint::Solid(peniko::Color::BLACK.with_alpha(alpha))),
        "{shape}"
    );
}

#[test]
fn translucent_mask_gradients_preserve_source_alpha() {
    let center_alpha = |mode: &str, color: &str| {
        let mut scene = painted_scene(&format!(
            "<div style=\"width:20px;height:20px;background:green;mask-mode:{mode};\
             mask-image:linear-gradient({color}, {color})\"></div>"
        ));
        // Omit the white paper so the masked element's alpha is observable.
        assert!(matches!(
            scene.commands.remove(0),
            RenderCommand::Fill(fill) if fill.brush == Paint::Solid(Color::WHITE)
        ));
        let pixels = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
            |target| {
                anyrender::PaintScene::append_scene(
                    &mut crate::ShadowImageScene::new(target),
                    scene,
                    kurbo::Affine::IDENTITY,
                );
            },
            20,
            20,
        );
        pixels[(10 * 20 + 10) * 4 + 3]
    };
    let white = "rgb(255 255 255 / .5)";
    let gray = "rgb(128 128 128 / .5)";
    let actual = [
        center_alpha("luminance", white),
        center_alpha("luminance", gray),
        center_alpha("alpha", gray),
    ];
    // Allow one byte of rounding in the rasterizer.
    for (alpha, expected) in actual.into_iter().zip([128, 64, 128]) {
        assert!(alpha.abs_diff(expected) <= 1, "mask alphas: {actual:?}");
    }
}

#[test]
fn mask_layers_compose_bottom_first_by_their_operators() {
    let (scene, _) = painted(
        "<div style=\"width:100px;height:50px;background:green;\
         mask-image:linear-gradient(black, black), linear-gradient(black, black),\
         linear-gradient(black, black), linear-gradient(black, transparent);\
         mask-composite:exclude, intersect, subtract, add;\
         mask-mode:alpha, alpha, luminance, alpha;\
         mask-clip:padding-box, content-box, no-clip, fill-box;\
         mask-origin:view-box\"></div>",
    );
    let inside: Vec<(Compose, bool)> = scene
        .commands
        .iter()
        .skip_while(|command| {
            !matches!(command, RenderCommand::PushLayer(layer) if layer.blend.compose == Compose::DestIn)
        })
        .skip(1)
        .filter_map(|command| match command {
            RenderCommand::PushLayer(layer) => Some((layer.blend.compose, layer.filter.is_some())),
            _ => None,
        })
        .collect();
    // The last layer is the bottom one, drawn first over nothing; each layer
    // above composes with what is below it. Only the luminance layer is
    // filtered.
    assert_eq!(
        inside,
        [
            (Compose::SrcOver, false),
            (Compose::SrcOut, true),
            (Compose::SrcIn, false),
            (Compose::Xor, false),
        ]
    );
}

#[test]
fn a_none_mask_layer_still_composes_with_the_layers_below() {
    let (scene, _) = painted(
        "<div style=\"width:100px;height:50px;background:green;\
         mask-image:none, linear-gradient(black, black);mask-composite:intersect\"></div>",
    );
    let shape = shape(&scene);
    // The gradient, then the empty `none` layer, which keeps nothing of it.
    assert!(shape.ends_with("D[cF]][]]]"), "{shape}");
    // A document `<mask>` reference is left out, and the other layers drawn.
    let (scene, _) = painted(
        "<div style=\"width:100px;height:50px;background:green;\
         mask-image:url(#m), linear-gradient(black, black)\"></div>",
    );
    let shape = super::tests::shape(&scene);
    assert!(shape.ends_with("D[cF]]]]"), "{shape}");
}

#[test]
fn only_the_top_mask_layers_are_painted() {
    let images =
        vec!["linear-gradient(black, black)"; raikiri_style::MAX_PAINTED_BACKGROUND_LAYERS + 1];
    let (scene, warnings) = painted(&format!(
        "<div style=\"width:10px;height:10px;background:green;mask-image:{}\"></div>",
        images.join(",")
    ));
    let pushed = scene
        .commands
        .iter()
        .skip_while(|command| {
            !matches!(command, RenderCommand::PushLayer(layer) if layer.blend.compose == Compose::DestIn)
        })
        .filter(|command| matches!(command, RenderCommand::PushLayer(_)))
        .count();
    assert_eq!(pushed, 1 + raikiri_style::MAX_PAINTED_BACKGROUND_LAYERS);
    assert!(
        warnings
            .iter()
            .any(|warning| warning.details.contains("65 mask layers")),
        "{warnings:?}"
    );
}
