use super::*;
use anyrender::AntiAliasing;

/// The computed values of a `div` with `style`.
pub(super) fn computed_for(style: &str) -> ComputedValues {
    let mut document = Document::new();
    let id = document.append_element(Some(document.root_index()), "div", Some(style));
    let rules = build_rule_tree(&document);
    let cascade = cascade(&document, &rules).expect("cascade Ok");
    cascade.computed[id].clone()
}

fn gradient_of(cv: &ComputedValues) -> Gradient {
    match &cv.background_layers()[0].image {
        BackgroundImage::Gradient(gradient) => (**gradient).clone(),
        other => panic!("expected a gradient, got {other:?}"),
    }
}

/// Rasterize a gradient layer over a `width` by `height` box at the origin.
fn raster_layer(style: &str, width: u32, height: u32) -> Vec<u8> {
    let cv = computed_for(style);
    let gradient = gradient_of(&cv);
    let area = Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
    let mut scene = Scene::new();
    assert!(gradient::paint_gradient_layer(
        &mut scene,
        &gradient,
        area,
        area,
        &cv.background_layers()[0].size,
        &cv.background_layers()[0].position,
        &cv.background_layers()[0].repeat,
        cv.color,
    ));
    anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        width,
        height,
    )
}

fn pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * width + x) * 4) as usize;
    [rgba[at], rgba[at + 1], rgba[at + 2], rgba[at + 3]]
}

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

#[test]
fn linear_gradient_hard_stops_split_the_box() {
    let rgba = raster_layer(
        "background-image: linear-gradient(to right, red 50%, blue 50%)",
        40,
        10,
    );
    assert_eq!(pixel(&rgba, 40, 5, 5), RED);
    assert_eq!(pixel(&rgba, 40, 35, 5), BLUE);
}

#[test]
fn linear_gradient_angle_and_corner_follow_the_gradient_line() {
    let rgba = raster_layer(
        "background-image: linear-gradient(180deg, red 50%, blue 50%)",
        10,
        40,
    );
    assert_eq!(pixel(&rgba, 10, 5, 5), RED);
    assert_eq!(pixel(&rgba, 10, 5, 35), BLUE);
    // The 50% line of a corner gradient runs through the other two corners.
    let rgba = raster_layer(
        "background-image: linear-gradient(to bottom right, red 50%, blue 50%)",
        40,
        20,
    );
    assert_eq!(pixel(&rgba, 40, 2, 2), RED);
    assert_eq!(pixel(&rgba, 40, 37, 17), BLUE);
    assert_eq!(pixel(&rgba, 40, 30, 2), RED);
    assert_eq!(pixel(&rgba, 40, 34, 4), BLUE);
}

#[test]
fn linear_gradient_pads_before_and_after_its_stops() {
    let rgba = raster_layer(
        "background-image: linear-gradient(to right, red 25%, blue 75%)",
        40,
        10,
    );
    assert_eq!(pixel(&rgba, 40, 2, 5), RED);
    assert_eq!(pixel(&rgba, 40, 38, 5), BLUE);
    let middle = pixel(&rgba, 40, 20, 5);
    assert!(middle[0] > 0 && middle[2] > 0, "{middle:?}");
}

#[test]
fn repeating_linear_gradient_repeats_its_stops() {
    let rgba = raster_layer(
        "background-image: repeating-linear-gradient(to right, red 0, red 10px, blue 10px, blue 20px)",
        40,
        10,
    );
    assert_eq!(pixel(&rgba, 40, 5, 5), RED);
    assert_eq!(pixel(&rgba, 40, 15, 5), BLUE);
    assert_eq!(pixel(&rgba, 40, 25, 5), RED);
    assert_eq!(pixel(&rgba, 40, 35, 5), BLUE);
}

#[test]
fn gradient_tiles_follow_background_size() {
    let rgba = raster_layer(
        "background-image: linear-gradient(to right, red 50%, blue 50%); background-size: 20px 20px",
        40,
        20,
    );
    assert_eq!(pixel(&rgba, 40, 5, 10), RED);
    assert_eq!(pixel(&rgba, 40, 15, 10), BLUE);
    assert_eq!(pixel(&rgba, 40, 25, 10), RED);
    assert_eq!(pixel(&rgba, 40, 35, 10), BLUE);
}

#[test]
fn radial_gradient_sizes_circles_and_ellipses() {
    let rgba = raster_layer(
        "background-image: radial-gradient(circle 10px, red 50%, blue 50%)",
        40,
        40,
    );
    assert_eq!(pixel(&rgba, 40, 20, 20), RED);
    assert_eq!(pixel(&rgba, 40, 28, 20), BLUE);
    // A closest-side ellipse in a wide box is wider than it is tall.
    let rgba = raster_layer(
        "background-image: radial-gradient(closest-side, red 80%, blue 80%)",
        80,
        20,
    );
    assert_eq!(pixel(&rgba, 80, 40, 10), RED);
    assert_eq!(pixel(&rgba, 80, 70, 10), RED);
    assert_eq!(pixel(&rgba, 80, 40, 1), BLUE);
}

#[test]
fn radial_extents_measure_sides_and_corners() {
    let tile = Rect::new(0.0, 0.0, 40.0, 20.0);
    let center = Point::new(10.0, 10.0);
    let radii = |style: &str| match gradient_of(&computed_for(style)) {
        Gradient::Radial(radial) => gradient::radial_radii(&radial, center, tile),
        other => panic!("expected radial, got {other:?}"),
    };
    assert_eq!(
        radii("background-image: radial-gradient(circle closest-side, red, blue)"),
        (10.0, 10.0)
    );
    assert_eq!(
        radii("background-image: radial-gradient(circle farthest-side, red, blue)"),
        (30.0, 30.0)
    );
    let (r, _) = radii("background-image: radial-gradient(circle farthest-corner, red, blue)");
    assert!((r - 30.0f64.hypot(10.0)).abs() < 1e-9);
    let (r, _) = radii("background-image: radial-gradient(circle closest-corner, red, blue)");
    assert!((r - 10.0f64.hypot(10.0)).abs() < 1e-9);
    assert_eq!(
        radii("background-image: radial-gradient(ellipse farthest-side, red, blue)"),
        (30.0, 10.0)
    );
    // A corner ellipse keeps the side extent's aspect ratio.
    let (rx, ry) = radii("background-image: radial-gradient(ellipse closest-corner, red, blue)");
    assert!((rx - 10.0 * 2f64.sqrt()).abs() < 1e-9);
    assert!((ry - 10.0 * 2f64.sqrt()).abs() < 1e-9);
    let (rx, ry) = radii("background-image: radial-gradient(red, blue)");
    assert!((rx / ry - 3.0).abs() < 1e-9);
    assert!((rx - 30.0 * 2f64.sqrt()).abs() < 1e-9);
    assert_eq!(
        radii("background-image: radial-gradient(ellipse 50% 5px, red, blue)"),
        (20.0, 5.0)
    );
}

#[test]
fn degenerate_gradients_paint_a_switch_or_an_average() {
    // A repeating gradient with no period paints the average stop color.
    let rgba = raster_layer(
        "background-image: repeating-linear-gradient(to right, red 10px, blue 10px)",
        40,
        10,
    );
    let average = pixel(&rgba, 40, 5, 5);
    assert!((127..=128).contains(&average[0]) && (127..=128).contains(&average[2]));
    // Stops sharing one position switch colors there.
    let rgba = raster_layer(
        "background-image: linear-gradient(to right, red 20px, blue 20px)",
        40,
        10,
    );
    assert_eq!(pixel(&rgba, 40, 10, 5), RED);
    assert_eq!(pixel(&rgba, 40, 30, 5), BLUE);
    // The average weighs each pair of neighboring stops equally.
    let rgba = raster_layer(
        "background-image: repeating-linear-gradient(red 0, white 0, blue 0)",
        10,
        10,
    );
    assert_eq!(pixel(&rgba, 10, 5, 5), [191, 128, 191, 255]);
}

#[test]
fn degenerate_radial_gradients_follow_their_thin_ending_shape() {
    // A zero-radius circle shows its last color outside the center.
    let rgba = raster_layer(
        "background-image: radial-gradient(circle 0px, red, blue)",
        40,
        40,
    );
    assert_eq!(pixel(&rgba, 40, 30, 30), BLUE);
    assert_eq!(pixel(&rgba, 40, 21, 20), BLUE);
    // Lengths keep their size, so the circle still grows to them.
    let rgba = raster_layer(
        "background-image: radial-gradient(circle 0px, red 10px, blue 10px)",
        40,
        40,
    );
    assert_eq!(pixel(&rgba, 40, 22, 22), RED);
    assert_eq!(pixel(&rgba, 40, 35, 20), BLUE);
    // A zero-width ellipse is a horizontal gradient mirrored at the center.
    let rgba = raster_layer(
        "background-image: radial-gradient(0px 20px, red 10px, blue 10px)",
        40,
        40,
    );
    for y in [2, 20, 37] {
        assert_eq!(pixel(&rgba, 40, 15, y), RED);
        assert_eq!(pixel(&rgba, 40, 25, y), RED);
        assert_eq!(pixel(&rgba, 40, 5, y), BLUE);
        assert_eq!(pixel(&rgba, 40, 35, y), BLUE);
    }
    // A zero-height ellipse shows its last color, or the average of a
    // repeating one.
    let rgba = raster_layer(
        "background-image: radial-gradient(20px 0px, red 10px, blue 10px)",
        40,
        40,
    );
    assert_eq!(pixel(&rgba, 40, 20, 20), BLUE);
    let rgba = raster_layer(
        "background-image: repeating-radial-gradient(20px 0px, red 0px, blue 10px)",
        40,
        40,
    );
    let average = pixel(&rgba, 40, 20, 20);
    assert!((127..=128).contains(&average[0]) && (127..=128).contains(&average[2]));
    // The average of a period weighs each pair by the distance it spans.
    let rgba = raster_layer(
        "background-image: repeating-radial-gradient(20px 0px, red 0px, white 1px, blue 10px)",
        40,
        40,
    );
    let [r, g, b, a] = pixel(&rgba, 40, 20, 20);
    assert!(r.abs_diff(140) <= 1 && g.abs_diff(128) <= 1 && b.abs_diff(242) <= 1 && a == 255);
}

#[test]
fn single_tiles_keep_a_subpixel_size() {
    let rgba = raster_layer(
        "background-image: linear-gradient(red, red); background-size: 0.5px 10px; \
         background-repeat: no-repeat",
        10,
        10,
    );
    let edge = pixel(&rgba, 10, 0, 5);
    assert!((100..=160).contains(&edge[3]), "{edge:?}");
    assert_eq!(pixel(&rgba, 10, 1, 5)[3], 0);
}

#[test]
fn radial_stops_before_the_center_are_cut_at_zero() {
    let rgba = raster_layer(
        "background-image: radial-gradient(circle 20px in oklab, red -20px, blue 20px)",
        40,
        40,
    );
    // Halfway between the stops the center is the mix of both colors.
    let center = pixel(&rgba, 40, 20, 20);
    assert!(center[0] > 64 && center[2] > 64, "{center:?}");
    // The mix follows the gradient's Oklab interpolation, so the colors
    // next to the center continue it without a jump.
    assert!(center[1] > 30, "{center:?}");
    let next = pixel(&rgba, 40, 21, 20);
    assert!(
        (0..3).all(|channel| center[channel].abs_diff(next[channel]) <= 12),
        "{center:?} {next:?}"
    );
    // The mix at the center is premultiplied, so a transparent stop does
    // not darken it.
    let rgba = raster_layer(
        "background-image: radial-gradient(circle 20px, transparent -20px, blue 20px)",
        40,
        40,
    );
    let center = pixel(&rgba, 40, 20, 20);
    assert!(center[0] == 0 && center[1] == 0, "{center:?}");
    assert!((120..=136).contains(&center[3]), "{center:?}");
    assert!(center[2] > 245 || center[2] >= center[3] - 2, "{center:?}");
    let rgba = raster_layer(
        "background-image: radial-gradient(circle 20px, red -20px, blue -10px)",
        40,
        40,
    );
    assert_eq!(pixel(&rgba, 40, 20, 20), BLUE);
    let rgba = raster_layer(
        "background-image: repeating-radial-gradient(circle 20px, red -10px, red 0px, blue 0px, blue 10px)",
        40,
        40,
    );
    assert_eq!(pixel(&rgba, 40, 25, 20), BLUE);
    assert_eq!(pixel(&rgba, 40, 35, 20), RED);
}

#[test]
fn conic_gradients_are_left_to_their_own_painter() {
    let cv = computed_for("background-image: conic-gradient(red, blue)");
    let area = Rect::new(0.0, 0.0, 10.0, 10.0);
    let mut scene = Scene::new();
    assert!(!gradient::paint_gradient_layer(
        &mut scene,
        &gradient_of(&cv),
        area,
        area,
        &cv.background_layers()[0].size,
        &cv.background_layers()[0].position,
        &cv.background_layers()[0].repeat,
        cv.color,
    ));
    assert!(scene.commands.is_empty());
    assert!(gradient::gradient_fill(&gradient_of(&cv), area, cv.color).is_none());
}

#[test]
fn gradient_size_ignores_natural_dimensions() {
    let area = Rect::new(0.0, 0.0, 80.0, 40.0);
    let size = |style: &str| {
        gradient::gradient_image_size(&computed_for(style).background_layers()[0].size, area)
    };
    assert_eq!(size("background-size: auto"), Some((80.0, 40.0)));
    assert_eq!(size("background-size: contain"), Some((80.0, 40.0)));
    assert_eq!(size("background-size: 25% auto"), Some((20.0, 40.0)));
    assert_eq!(size("background-size: auto 10px"), Some((80.0, 10.0)));
    assert_eq!(size("background-size: 20px 0px"), None);
}

#[test]
fn element_background_paints_the_gradient_over_its_color() {
    let cv = computed_for(
        "background: rgb(0, 255, 0) linear-gradient(to right, transparent 50%, blue 50%)",
    );
    let mut scene = Scene::new();
    let mut warnings = Vec::new();
    paint_element_background(
        &ImageBrushCache::default(),
        &mut scene,
        40.0,
        10.0,
        0.0,
        0.0,
        cv.background_color,
        cv.background_layers(),
        cv.color,
        &cv.border_radius,
        &cv.border,
        &Edges {
            left: 0.0,
            right: 0.0,
            top: 0.0,
            bottom: 0.0,
        },
        BackgroundEnv::default(),
        None,
        &mut warnings,
    );
    assert!(warnings.is_empty());
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        40,
        10,
    );
    assert_eq!(pixel(&rgba, 40, 5, 5), [0, 255, 0, 255]);
    assert_eq!(pixel(&rgba, 40, 35, 5), BLUE);
}

#[test]
fn rounded_box_color_and_gradient_are_clipped_to_the_curve_together() {
    let render = |image: &str, color: &str| {
        let cv = computed_for(&format!(
            "background-color: {color}; background-image: {image}; border-radius: 8px"
        ));
        let mut scene = Scene::new();
        scene.fill(
            peniko::Fill::NonZero,
            Affine::IDENTITY,
            peniko::Color::from_rgba8(255, 255, 255, 255),
            None,
            &Rect::new(0.0, 0.0, 20.0, 20.0),
            AntiAliasing::Enabled,
        );
        paint_element_background(
            &ImageBrushCache::default(),
            &mut scene,
            20.0,
            20.0,
            0.0,
            0.0,
            cv.background_color,
            cv.background_layers(),
            cv.color,
            &cv.border_radius,
            &cv.border,
            &Edges {
                left: 0.0,
                right: 0.0,
                top: 0.0,
                bottom: 0.0,
            },
            BackgroundEnv::default(),
            None,
            &mut Vec::new(),
        );
        anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
            |out| out.append_scene(scene, Affine::IDENTITY),
            20,
            20,
        )
    };
    // An opaque gradient covers the red color under it, so the box looks the
    // same with or without the color. Each clipped on its own, the
    // antialiased edge would take the color and then the gradient over it,
    // and show a red rim.
    for image in [
        "linear-gradient(blue, blue)",
        "radial-gradient(blue, blue)",
        "conic-gradient(blue, blue)",
    ] {
        let gradient_only = render(image, "transparent");
        let with_color = render(image, "red");
        assert!(
            gradient_only
                .chunks_exact(4)
                .any(|pixel| pixel[0] > 0 && pixel[0] < 255),
            "{image}: the curve antialiases some pixel"
        );
        for (index, (plain, colored)) in gradient_only.iter().zip(&with_color).enumerate() {
            assert!(
                plain.abs_diff(*colored) <= 1,
                "{image}, byte {index}: {plain} vs {colored}"
            );
        }
    }
}

#[test]
fn gradient_keeps_its_clip_inside_a_matching_border() {
    let cv = computed_for(
        "background: transparent linear-gradient(red, red); background-clip: content-box; \
         border: 10px solid red",
    );
    let mut scene = Scene::new();
    let mut warnings = Vec::new();
    paint_element_background(
        &ImageBrushCache::default(),
        &mut scene,
        40.0,
        40.0,
        0.0,
        0.0,
        cv.background_color,
        cv.background_layers(),
        cv.color,
        &cv.border_radius,
        &cv.border,
        &Edges {
            left: 0.0,
            right: 0.0,
            top: 0.0,
            bottom: 0.0,
        },
        BackgroundEnv::default(),
        None,
        &mut warnings,
    );
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        40,
        40,
    );
    assert_eq!(pixel(&rgba, 40, 20, 20), RED);
    assert_eq!(pixel(&rgba, 40, 5, 20)[3], 0);
}

/// Paint `cv`'s element background over a `width` by `height` box at the
/// origin and rasterize it.
fn raster_element_background(cv: &ComputedValues, width: u32, height: u32) -> Vec<u8> {
    let mut scene = Scene::new();
    let mut warnings = Vec::new();
    paint_element_background(
        &ImageBrushCache::default(),
        &mut scene,
        width as f32,
        height as f32,
        0.0,
        0.0,
        cv.background_color,
        cv.background_layers(),
        cv.color,
        &cv.border_radius,
        &cv.border,
        &Edges {
            left: 0.0,
            right: 0.0,
            top: 0.0,
            bottom: 0.0,
        },
        BackgroundEnv::default(),
        None,
        &mut warnings,
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        width,
        height,
    )
}

#[test]
fn background_layers_stack_first_on_top_over_the_color() {
    // CSS Backgrounds 3 §2.1: the first layer is closest to the user and the
    // background color is painted below every layer.
    let cv = computed_for(
        "background: linear-gradient(red, red) 0 0 / 10px 10px no-repeat, \
         linear-gradient(blue, blue) 0 0 / 20px 10px no-repeat rgb(0, 255, 0)",
    );
    assert_eq!(cv.background_layers().len(), 2);
    let rgba = raster_element_background(&cv, 40, 10);
    assert_eq!(pixel(&rgba, 40, 5, 5), RED);
    assert_eq!(pixel(&rgba, 40, 15, 5), BLUE);
    assert_eq!(pixel(&rgba, 40, 35, 5), [0, 255, 0, 255]);
}

#[test]
fn background_color_takes_the_final_layer_clip() {
    // CSS Backgrounds 3 §2.10: the color is clipped like the final layer,
    // whatever the clips of the layers above it.
    let cv = computed_for(
        "background: linear-gradient(transparent, transparent) border-box, \
         linear-gradient(transparent, transparent) content-box rgb(0, 255, 0); \
         border: 10px solid red",
    );
    let rgba = raster_element_background(&cv, 40, 40);
    assert_eq!(pixel(&rgba, 40, 20, 20), [0, 255, 0, 255]);
    assert_eq!(pixel(&rgba, 40, 5, 20)[3], 0);
}

#[test]
fn canvas_background_paints_a_propagated_body_gradient() {
    let (document, cascade) = canvas_fixture(
        Some("@page { size: 100px 40px; margin: 0 }"),
        Some("background: linear-gradient(90deg, rgb(211, 211, 211) 50%, white 50%)"),
    );
    let mut page_box = PageBox::A4;
    page_box.width = 100.0;
    page_box.height = 40.0;
    let mut scene = Scene::new();
    let mut warnings = Vec::new();
    paint_page_and_canvas_background(&mut scene, &document, &cascade, page_box, &mut warnings);
    assert!(warnings.is_empty());
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        100,
        40,
    );
    assert_eq!(pixel(&rgba, 100, 10, 20), [211, 211, 211, 255]);
    assert_eq!(pixel(&rgba, 100, 90, 20), [255, 255, 255, 255]);
}

#[test]
fn canvas_gradient_ignores_background_clip() {
    for clip in ["text", "content-box"] {
        let (document, cascade) = canvas_fixture(
            Some("@page { size: 100px 40px; margin: 0 }"),
            Some(&format!(
                "background: linear-gradient(red, red); background-clip: {clip}; \
                 padding: 10px; border: 5px solid transparent"
            )),
        );
        let mut page_box = PageBox::A4;
        page_box.width = 100.0;
        page_box.height = 40.0;
        let mut scene = Scene::new();
        let mut warnings = Vec::new();
        paint_page_and_canvas_background(&mut scene, &document, &cascade, page_box, &mut warnings);
        assert!(warnings.is_empty(), "{clip}: {warnings:?}");
        let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
            |out| out.append_scene(scene, Affine::IDENTITY),
            100,
            40,
        );
        assert_eq!(pixel(&rgba, 100, 1, 1), RED, "{clip}");
    }
}

#[test]
fn longer_hue_turns_between_equal_stops() {
    let rgba = raster_layer(
        "background-image: linear-gradient(to right in lch longer hue, red, red)",
        100,
        4,
    );
    let [r, g, b, _] = pixel(&rgba, 100, 50, 2);
    assert!(
        r < 100 && g.max(b) > 100,
        "the middle of the turn is not red: {r} {g} {b}"
    );
}

#[test]
fn longer_hue_padding_stays_solid() {
    let rgba = raster_layer(
        "background-image: linear-gradient(to right in lch longer hue, red 0px, blue 0px)",
        100,
        4,
    );
    for x in [10, 50, 90] {
        let [r, g, b, _] = pixel(&rgba, 100, x, 2);
        assert!(r < 8 && g < 8 && b > 240, "x={x} must stay blue");
    }
    let rgba = raster_layer(
        "background-image: linear-gradient(to right in lch longer hue, red 0px, blue 100px)",
        100,
        4,
    );
    let [_, g, _, _] = pixel(&rgba, 100, 50, 2);
    assert!(
        g > 60,
        "the longer hue arc passes through green at the middle"
    );
}

#[test]
fn page_box_paints_its_gradient_over_its_color() {
    let (document, cascade) = canvas_fixture(
        Some(
            "@page { size: 100px 40px; margin: 0; background-color: white; \
             background-image: linear-gradient(90deg, red 50%, blue 50%) }",
        ),
        None,
    );
    let mut page_box = PageBox::A4;
    page_box.width = 100.0;
    page_box.height = 40.0;
    let mut scene = Scene::new();
    let mut warnings = Vec::new();
    paint_page_and_canvas_background(&mut scene, &document, &cascade, page_box, &mut warnings);
    assert!(warnings.is_empty(), "{warnings:?}");
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        100,
        40,
    );
    assert_eq!(pixel(&rgba, 100, 10, 20), RED);
    assert_eq!(pixel(&rgba, 100, 90, 20), BLUE);
}

#[test]
fn short_segments_keep_their_interpolation_space() {
    // A segment 0.02% of a 10,000px line still spans 2px, so it follows
    // Oklab rather than sRGB.
    let rgba = raster_layer(
        "background-image: linear-gradient(to right in oklab, red 49.99%, blue 50.01%)",
        10_000,
        1,
    );
    let middle = pixel(&rgba, 10_000, 4_999, 0);
    let srgb = raster_layer(
        "background-image: linear-gradient(to right in srgb, red 49.99%, blue 50.01%)",
        10_000,
        1,
    );
    let srgb_middle = pixel(&srgb, 10_000, 4_999, 0);
    assert!(
        middle[1] > srgb_middle[1] + 20,
        "{middle:?} vs {srgb_middle:?}"
    );
}

#[test]
fn many_tiny_tiles_paint_their_average_color() {
    let cv = computed_for(
        "background-image: linear-gradient(to right, red 50%, blue 50%); \
         background-size: 1px 1px",
    );
    let area = Rect::new(0.0, 0.0, 1000.0, 1000.0);
    let mut scene = Scene::new();
    assert!(gradient::paint_gradient_layer(
        &mut scene,
        &gradient_of(&cv),
        area,
        area,
        &cv.background_layers()[0].size,
        &cv.background_layers()[0].position,
        &cv.background_layers()[0].repeat,
        cv.color,
    ));
    assert!(
        scene.commands.len() < 10,
        "{} commands",
        scene.commands.len()
    );
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        10,
        10,
    );
    let [r, g, b, a] = pixel(&rgba, 10, 5, 5);
    assert!(r.abs_diff(128) <= 1 && g == 0 && b.abs_diff(128) <= 1 && a == 255);
}

#[test]
fn a_long_row_of_tiny_tiles_still_paints() {
    let cv = computed_for(
        "background-image: linear-gradient(to right, red 50%, blue 50%); \
         background-size: 1px 10px; background-repeat: repeat-x",
    );
    let area = Rect::new(0.0, 0.0, 20_000.0, 10.0);
    let mut scene = Scene::new();
    assert!(gradient::paint_gradient_layer(
        &mut scene,
        &gradient_of(&cv),
        area,
        area,
        &cv.background_layers()[0].size,
        &cv.background_layers()[0].position,
        &cv.background_layers()[0].repeat,
        cv.color,
    ));
    assert!(!scene.commands.is_empty());
    assert!(
        scene.commands.len() < 10,
        "{} commands",
        scene.commands.len()
    );

    // The axis that does not repeat keeps its single tile.
    let area = Rect::new(0.0, 0.0, 20_000.0, 100.0);
    let mut scene = Scene::new();
    gradient::paint_gradient_layer(
        &mut scene,
        &gradient_of(&cv),
        area,
        area,
        &cv.background_layers()[0].size,
        &cv.background_layers()[0].position,
        &cv.background_layers()[0].repeat,
        cv.color,
    );
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        20,
        100,
    );
    assert_eq!(pixel(&rgba, 20, 5, 5)[3], 255);
    assert_eq!(pixel(&rgba, 20, 5, 50)[3], 0);
}

#[test]
fn single_tiles_keep_fractional_edges() {
    let rgba = raster_layer(
        "background-image: linear-gradient(red, red); background-size: 10px 10px; \
         background-position: 0.5px 0; background-repeat: no-repeat",
        20,
        10,
    );
    let [.., left] = pixel(&rgba, 20, 0, 5);
    let [.., right] = pixel(&rgba, 20, 10, 5);
    assert!((100..=160).contains(&left), "{left}");
    assert_eq!(pixel(&rgba, 20, 5, 5), RED);
    assert!((100..=160).contains(&right), "{right}");
}

#[test]
fn positioned_stops_clamp_before_the_others_are_spread() {
    // Blue clamps to 80%, so yellow sits halfway to black at 90%.
    let rgba = raster_layer(
        "background-image: linear-gradient(to right, red 80%, green, blue 40%, yellow, black 100%)",
        100,
        4,
    );
    let [r, g, b, _] = pixel(&rgba, 100, 89, 2);
    assert!(r > 200 && g > 200 && b < 100, "{r} {g} {b}");
}

#[test]
fn border_area_gradients_paint_the_ring() {
    let cv = computed_for(
        "background: linear-gradient(to right, red 50%, blue 50%); \
         background-clip: border-area; background-origin: border-box; \
         border: 10px solid transparent",
    );
    let mut scene = Scene::new();
    let mut warnings = Vec::new();
    paint_element_background(
        &ImageBrushCache::default(),
        &mut scene,
        40.0,
        40.0,
        0.0,
        0.0,
        cv.background_color,
        cv.background_layers(),
        cv.color,
        &cv.border_radius,
        &cv.border,
        &Edges {
            left: 0.0,
            right: 0.0,
            top: 0.0,
            bottom: 0.0,
        },
        BackgroundEnv::default(),
        None,
        &mut warnings,
    );
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        40,
        40,
    );
    assert_eq!(pixel(&rgba, 40, 5, 20), RED);
    assert_eq!(pixel(&rgba, 40, 35, 20), BLUE);
    assert_eq!(pixel(&rgba, 40, 20, 20)[3], 0);
}

#[test]
fn the_tile_fallback_keeps_single_space_tiles_and_padding() {
    let cv = computed_for(
        "background-image: linear-gradient(red, red); background-size: 1px 60px; \
         background-position: center; background-repeat: repeat space",
    );
    let area = Rect::new(0.0, 0.0, 20_000.0, 100.0);
    let mut scene = Scene::new();
    gradient::paint_gradient_layer(
        &mut scene,
        &gradient_of(&cv),
        area,
        area,
        &cv.background_layers()[0].size,
        &cv.background_layers()[0].position,
        &cv.background_layers()[0].repeat,
        cv.color,
    );
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        10,
        100,
    );
    assert_eq!(pixel(&rgba, 10, 5, 10)[3], 0);
    assert_eq!(pixel(&rgba, 10, 5, 50), RED);

    // The padded red before the first stop counts toward the average.
    let cv = computed_for(
        "background-image: linear-gradient(to right in srgb, red 80%, blue 100%); \
         background-size: 1px 1px",
    );
    let area = Rect::new(0.0, 0.0, 1000.0, 1000.0);
    let mut scene = Scene::new();
    gradient::paint_gradient_layer(
        &mut scene,
        &gradient_of(&cv),
        area,
        area,
        &cv.background_layers()[0].size,
        &cv.background_layers()[0].position,
        &cv.background_layers()[0].repeat,
        cv.color,
    );
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        10,
        10,
    );
    let [r, _, b, _] = pixel(&rgba, 10, 5, 5);
    assert!(r > 215 && b < 45, "{r} {b}");
}

#[test]
fn page_gradients_resolve_font_lengths_with_the_page_font() {
    let (document, cascade) = canvas_fixture(
        Some(
            "@page { size: 100px 40px; margin: 0; font-size: 32px; \
             background-image: linear-gradient(to right, red 1em, blue 1em) }",
        ),
        None,
    );
    let mut page_box = PageBox::A4;
    page_box.width = 100.0;
    page_box.height = 40.0;
    let mut scene = Scene::new();
    let mut warnings = Vec::new();
    paint_page_and_canvas_background(&mut scene, &document, &cascade, page_box, &mut warnings);
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        100,
        40,
    );
    assert_eq!(pixel(&rgba, 100, 24, 20), RED);
    assert_eq!(pixel(&rgba, 100, 40, 20), BLUE);
}

#[test]
fn page_gradients_inherit_current_color_from_the_root() {
    let (document, cascade) = canvas_fixture(
        Some(
            "html { color: blue } @page { size: 20px 20px; margin: 0; \
             background-image: linear-gradient(currentColor, currentColor) }",
        ),
        None,
    );
    let mut page_box = PageBox::A4;
    page_box.width = 20.0;
    page_box.height = 20.0;
    let mut scene = Scene::new();
    let mut warnings = Vec::new();
    paint_page_and_canvas_background(&mut scene, &document, &cascade, page_box, &mut warnings);
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        20,
        20,
    );
    assert_eq!(pixel(&rgba, 20, 10, 10), BLUE);
}

#[test]
fn short_periods_in_long_gradients_still_repeat() {
    let cv = computed_for(
        "background-image: repeating-linear-gradient(to right in srgb, red 0, blue 5px); \
         background-size: 10000000px 10px",
    );
    let area = Rect::new(0.0, 0.0, 100.0, 10.0);
    let mut scene = Scene::new();
    gradient::paint_gradient_layer(
        &mut scene,
        &gradient_of(&cv),
        area,
        area,
        &cv.background_layers()[0].size,
        &cv.background_layers()[0].position,
        &cv.background_layers()[0].repeat,
        cv.color,
    );
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        100,
        10,
    );
    let [r0, _, b0, _] = pixel(&rgba, 100, 0, 5);
    let [r4, _, b4, _] = pixel(&rgba, 100, 4, 5);
    let [r5, _, b5, _] = pixel(&rgba, 100, 5, 5);
    assert!(r0 > 200 && b0 < 60, "start of a period: {r0} {b0}");
    assert!(b4 > 150 && r4 < 100, "end of a period: {r4} {b4}");
    assert!(r5 > 200 && b5 < 60, "next period: {r5} {b5}");
}

#[test]
fn many_coincident_stops_make_one_hard_edge() {
    let stops: String = (0..101)
        .map(|index| {
            if index % 2 == 0 {
                "red 50%"
            } else {
                "blue 50%"
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    let cv = computed_for(&format!(
        "background-image: linear-gradient(to right, {stops})"
    ));
    let area = Rect::new(0.0, 0.0, 10_000.0, 10.0);
    let mut scene = Scene::new();
    gradient::paint_gradient_layer(
        &mut scene,
        &gradient_of(&cv),
        area,
        area,
        &cv.background_layers()[0].size,
        &cv.background_layers()[0].position,
        &cv.background_layers()[0].repeat,
        cv.color,
    );
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| {
            out.append_scene(
                scene,
                Affine::IDENTITY.then_translate((-4_990.0, 0.0).into()),
            )
        },
        20,
        10,
    );
    // The last color, red, starts right at 50%: no band of mixed colors.
    assert_eq!(pixel(&rgba, 20, 5, 5), RED);
    assert_eq!(pixel(&rgba, 20, 11, 5), RED);
}

#[test]
fn a_space_axis_too_short_for_two_enlarged_tiles_places_one() {
    let cv = computed_for(
        "background-image: linear-gradient(red, red); background-size: 0.4px 0.4px; \
         background-position: center; background-repeat: space",
    );
    let area = Rect::new(0.0, 0.0, 1.5, 1.5);
    let mut scene = Scene::new();
    gradient::paint_gradient_layer(
        &mut scene,
        &gradient_of(&cv),
        area,
        area,
        &cv.background_layers()[0].size,
        &cv.background_layers()[0].position,
        &cv.background_layers()[0].repeat,
        cv.color,
    );
    // One centered one-pixel tile, with its fractional edges kept.
    let shapes: Vec<Rect> = scene
        .commands
        .iter()
        .filter_map(|command| match command {
            anyrender::recording::RenderCommand::Fill(fill) => {
                Some(kurbo::Shape::bounding_box(&fill.shape))
            }
            _ => None,
        })
        .collect();
    assert_eq!(shapes, [Rect::new(0.25, 0.25, 1.25, 1.25)]);
}

#[test]
fn a_narrow_ellipse_keeps_its_tall_period() {
    let cv = computed_for(
        "background-image: repeating-radial-gradient(ellipse 0.01px 100px, red 0%, blue 100%)",
    );
    let area = Rect::new(0.0, 0.0, 100.0, 100.0);
    assert!(matches!(
        gradient::gradient_fill(&gradient_of(&cv), area, cv.color),
        Some(gradient::GradientFill::Brush(..))
    ));
}

#[test]
fn a_lone_round_tile_keeps_its_fractional_edge() {
    let cv = computed_for(
        "background-image: linear-gradient(red, red); background-size: 20px 20px; \
         background-repeat: round",
    );
    let area = Rect::new(0.0, 0.0, 10.4, 10.4);
    let mut scene = Scene::new();
    gradient::paint_gradient_layer(
        &mut scene,
        &gradient_of(&cv),
        area,
        area,
        &cv.background_layers()[0].size,
        &cv.background_layers()[0].position,
        &cv.background_layers()[0].repeat,
        cv.color,
    );
    let shapes: Vec<Rect> = scene
        .commands
        .iter()
        .filter_map(|command| match command {
            anyrender::recording::RenderCommand::Fill(fill) => {
                Some(kurbo::Shape::bounding_box(&fill.shape))
            }
            _ => None,
        })
        .collect();
    assert_eq!(shapes, [area]);
}

/// Paint a layer of `style` over `area`, painted inside `painting`.
fn layer_scene(style: &str, area: Rect, painting: Rect) -> Scene {
    let cv = computed_for(style);
    let mut scene = Scene::new();
    assert!(gradient::paint_gradient_layer(
        &mut scene,
        &gradient_of(&cv),
        area,
        painting,
        &cv.background_layers()[0].size,
        &cv.background_layers()[0].position,
        &cv.background_layers()[0].repeat,
        cv.color,
    ));
    scene
}

#[test]
fn snapped_tiles_stretch_the_brush_over_the_whole_tile() {
    // 2.5px tiles: the tile at x = 2.5 snaps to 3..5, and its brush starts
    // at 3 so the tile still begins with red.
    let rgba = raster_layer(
        "background-image: linear-gradient(to right in srgb, red, blue); \
         background-size: 2.5px 10px; background-repeat: repeat-x",
        10,
        10,
    );
    let [r, _, b, _] = pixel(&rgba, 10, 3, 5);
    assert!(r > b, "the tile starts red: {r} {b}");
}

#[test]
fn calc_sizes_and_empty_layers() {
    let area = Rect::new(0.0, 0.0, 100.0, 100.0);
    let size = raikiri_style::ComputedBackgroundSize::Explicit {
        width: raikiri_style::ComputedLengthPercentageOrAuto::Calc(
            raikiri_style::property::CalcLengthPercentage {
                percent: 50.0,
                px: 10.0,
            },
        ),
        height: raikiri_style::ComputedLengthPercentageOrAuto::Px(20.0),
    };
    assert_eq!(
        gradient::gradient_image_size(&size, area),
        Some((60.0, 20.0))
    );
    // A zero-size tile or an empty painting area paints nothing.
    let empty = layer_scene(
        "background-image: linear-gradient(red, blue); background-size: 0px 10px",
        area,
        area,
    );
    assert!(empty.commands.is_empty());
    let empty = layer_scene(
        "background-image: linear-gradient(red, blue)",
        area,
        Rect::new(0.0, 0.0, 0.0, 100.0),
    );
    assert!(empty.commands.is_empty());
}

#[test]
fn the_tile_fallback_fills_solid_tiles() {
    let area = Rect::new(0.0, 0.0, 1000.0, 1000.0);
    let scene = layer_scene(
        "background-image: repeating-linear-gradient(red 10px, blue 10px); \
         background-size: 1px 1px",
        area,
        area,
    );
    assert!(
        scene.commands.len() < 10,
        "{} commands",
        scene.commands.len()
    );
}

#[test]
fn the_tile_fallback_covers_round_tiles_that_shrink_past_the_estimate() {
    // Two and a half tiles of 2px round up to three tiles of 1.67px on each
    // axis, so the 220px painting area needs more tiles than the estimate from
    // the 2px size allows for.
    let scene = layer_scene(
        "background-image: linear-gradient(red, blue); \
         background-size: 2px 2px; background-repeat: round",
        Rect::new(0.0, 0.0, 5.0, 5.0),
        Rect::new(0.0, 0.0, 220.0, 220.0),
    );
    assert!(
        (1..10).contains(&scene.commands.len()),
        "{} commands",
        scene.commands.len()
    );
}

#[test]
fn the_tile_fallback_pads_after_the_last_stop() {
    // Blue from 50% to 100% weighs three times the red-to-blue half.
    let rgba = raster_layer(
        "background-image: linear-gradient(to right in srgb, red 0%, blue 50%); \
         background-size: 1px 1px",
        1000,
        10,
    );
    let [r, _, b, _] = pixel(&rgba, 1000, 5, 5);
    assert!(b > r, "{r} {b}");
}

#[test]
fn side_directions_point_left_and_up() {
    let rgba = raster_layer(
        "background-image: linear-gradient(to left, red 50%, blue 50%)",
        40,
        40,
    );
    assert_eq!(pixel(&rgba, 40, 5, 20), BLUE);
    let rgba = raster_layer(
        "background-image: linear-gradient(to top, red 50%, blue 50%)",
        40,
        40,
    );
    assert_eq!(pixel(&rgba, 40, 20, 5), BLUE);
}

#[test]
fn degenerate_shapes_and_lengths_still_resolve() {
    let area = Rect::new(0.0, 0.0, 100.0, 100.0);
    let fill = |style: &str, area: Rect| {
        let cv = computed_for(style);
        gradient::gradient_fill(&gradient_of(&cv), area, cv.color)
    };
    // A corner-sized ellipse centered on an edge has no side extent.
    assert!(
        fill(
            "background-image: radial-gradient(ellipse closest-corner at 0 50%, red, blue)",
            area
        )
        .is_some()
    );
    // A repeating radial gradient with one stop position is its average.
    assert!(matches!(
        fill(
            "background-image: repeating-radial-gradient(red 10px, blue 10px)",
            area
        ),
        Some(gradient::GradientFill::Solid(_))
    ));
    // Font-relative stops resolve; a gradient line of no length collapses.
    assert!(
        fill(
            "background-image: linear-gradient(to right, red 1em, blue 2em)",
            area
        )
        .is_some()
    );
    assert!(matches!(
        fill(
            "background-image: repeating-linear-gradient(to right, red 0%, blue 10px)",
            Rect::new(0.0, 0.0, 0.0, 100.0)
        ),
        Some(gradient::GradientFill::Solid(_))
    ));
}

#[test]
fn average_colors_of_few_or_transparent_stops() {
    let red = css_color_to_dynamic(CssColor::from_hex("ff0000").unwrap());
    let clear = css_color_to_dynamic(CssColor::from_hex("00000000").unwrap());
    assert_eq!(gradient::average_color(&[]), Color::TRANSPARENT);
    assert_eq!(
        gradient::average_color(&[(0.0, red)]),
        Color::from_rgba8(255, 0, 0, 255)
    );
    assert_eq!(
        gradient::average_color(&[(0.0, clear), (1.0, clear)]),
        Color::from_rgba8(0, 0, 0, 0)
    );
}

#[test]
fn mixed_calc_stops_and_radii_resolve_against_the_gradient_box() {
    let rgba = raster_layer(
        "font-size: 10px; background-image: linear-gradient(to right, red calc(50% - 1em), blue calc(50% - 1em))",
        40,
        10,
    );
    assert_eq!(pixel(&rgba, 40, 5, 5), RED);
    assert_eq!(pixel(&rgba, 40, 15, 5), BLUE);
    let tile = Rect::new(0.0, 0.0, 40.0, 20.0);
    let center = Point::new(20.0, 10.0);
    let radii = |style: &str| match gradient_of(&computed_for(style)) {
        Gradient::Radial(radial) => gradient::radial_radii(&radial, center, tile),
        other => panic!("expected radial, got {other:?}"), // cov:ignore: every style below is radial
    };
    // A calc radius that resolves below zero clamps to zero.
    assert_eq!(
        radii(
            "font-size: 10px; background-image: radial-gradient(calc(25% + 1em) calc(100% - 25px), red, blue)"
        ),
        (20.0, 0.0)
    );
    // On a gradient line of no length only the percentages of calc stops
    // count, so these two stops share one position.
    let cv = computed_for(
        "background-image: repeating-linear-gradient(to right, red calc(10% + 1px), blue calc(10% + 2px))",
    );
    assert!(matches!(
        gradient::gradient_fill(&gradient_of(&cv), Rect::new(0.0, 0.0, 0.0, 100.0), cv.color),
        Some(gradient::GradientFill::Solid(_))
    ));
}

#[test]
fn out_of_gamut_stops_interpolate_before_clipping() {
    // Two stops 270 degrees apart draw the same colors as the same turn
    // split into four stops, which both stay outside the sRGB gamut.
    let two = raster_layer(
        "background-image: linear-gradient(to right in lch increasing hue, \
         lch(50% 100% 0deg), lch(50% 100% 270deg))",
        200,
        4,
    );
    let four = raster_layer(
        "background-image: linear-gradient(to right in lch increasing hue, \
         lch(50% 100% 0deg), lch(50% 100% 90deg), lch(50% 100% 180deg), \
         lch(50% 100% 270deg))",
        200,
        4,
    );
    let largest = two
        .iter()
        .zip(&four)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .expect("pixels");
    // Where blue enters the gamut it climbs about 20 levels per pixel, so a
    // fraction of a pixel in where the renderer samples its ramp shows up as
    // a few levels there.
    assert!(largest <= 8, "largest channel difference {largest}");
    // Halfway the hue is 135 degrees, a green outside the gamut: red clips
    // to zero instead of the value 8-bit stops would interpolate.
    assert_eq!(pixel(&two, 200, 100, 2)[0], 0);
}

/// The number of channel values that differ between two rasters, and the
/// largest difference.
fn raster_difference(a: &[u8], b: &[u8]) -> (usize, u8) {
    let differing = a.iter().zip(b).filter(|(a, b)| a != b).count();
    let largest = a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max();
    (differing, largest.unwrap_or(0))
}

#[test]
fn a_stop_on_the_ramp_leaves_the_drawn_colors_alone() {
    // The middle stop lies on the ramp between red and blue, outside the
    // sRGB gamut, so splitting the segment there changes nothing drawn.
    let whole = raster_layer(
        "background-image: linear-gradient(to right in lch longer hue, red, blue)",
        100,
        4,
    );
    let split = raster_layer(
        "background-image: linear-gradient(to right in lch, red, \
         color-mix(in lch longer hue, red, blue), blue)",
        100,
        4,
    );
    assert_eq!(raster_difference(&whole, &split), (0, 0));
}

#[test]
fn a_stop_on_the_ramp_off_the_sampling_grid_changes_one_cell_at_most() {
    // A split at 3% falls inside a cell of the sampling grid. Only that cell
    // may be sampled differently, by less than a level, so the rest of the
    // ramp draws the same colors.
    let whole = raster_layer(
        "background-image: linear-gradient(to right in lch increasing hue, red, blue)",
        1000,
        1,
    );
    let split = raster_layer(
        "background-image: linear-gradient(to right in lch increasing hue, red, \
         color-mix(in lch increasing hue, red 97%, blue 3%) 3%, blue)",
        1000,
        1,
    );
    let (differing, largest) = raster_difference(&whole, &split);
    assert!(largest <= 1, "largest channel difference {largest}");
    // One cell of the 64-step grid spans about 16 of the 1000 pixels.
    assert!(differing <= 16 * 3, "{differing} differing channel values");
}

#[test]
fn unbounded_stop_colors_keep_their_space() {
    for (css, expected) in [
        // Hand-checked against the CSS Color 4 conversions; 100% lch
        // chroma is 150.
        ("lch(50% 100% 0deg)", [1.232, -0.548, 0.503]),
        ("lab(50% 120 0)", [1.094, -0.412, 0.494]),
        ("oklch(60% 0.4 30deg)", [1.156, -0.458, -0.290]),
        ("oklab(60% 0.4 0)", [1.102, -0.439, 0.465]),
        ("color(srgb 1.2 0 0)", [1.2, 0.0, 0.0]),
        ("color(srgb-linear 1.5 0 0)", [1.194, 0.0, 0.0]),
    ] {
        let cv = computed_for(&format!("background-image: linear-gradient({css}, red)"));
        let Gradient::Linear(linear) = gradient_of(&cv) else {
            panic!("expected a linear gradient");
        };
        let color = gradient_stop_dynamic(linear.stops[0].color, cv.color)
            .to_alpha_color::<Srgb>()
            .components;
        for channel in 0..3 {
            assert!(
                (color[channel] - expected[channel]).abs() < 0.002,
                "{css}: {color:?}"
            );
        }
        // An 8-bit consumer gets the clipped color.
        assert_eq!(
            resolve_gradient_stop_color(linear.stops[0].color, cv.color).a,
            255
        );
    }
}

/// Assert that `rgba` (`width` pixels per row) has, at each `(x, y)`, a color
/// within `slack` of `expected` in every channel.
fn assert_pixels_near(rgba: &[u8], width: u32, expected: &[((u32, u32), [u8; 3])], slack: u8) {
    for &((x, y), want) in expected {
        let got = pixel(rgba, width, x, y);
        for channel in 0..3 {
            assert!(
                got[channel].abs_diff(want[channel]) <= slack,
                "({x}, {y}): {got:?}, expected {want:?} +- {slack}"
            );
        }
    }
}

/// Expected colors at a few x positions of a one-row ramp.
type Ramp = [(u32, [u8; 3]); 5];

#[test]
fn stops_at_a_lightness_boundary_mix_from_their_own_coordinates() {
    // `linear-gradient(to right, ...)` over 200px as Chromium draws it: the
    // stop at a lightness boundary is not plain black or white to the color
    // next to it, so `lab(0% 125 125)` runs through dark red, not gray.
    let ramps: [(&str, Ramp); 7] = [
        (
            "to right in lab, lab(0% 125 125), white",
            [
                (0, [126, 0, 0]),
                (50, [174, 0, 0]),
                (100, [219, 56, 3]),
                (150, [250, 162, 130]),
                (198, [255, 252, 251]),
            ],
        ),
        (
            "to right in lab, lab(100% 100 -100), black",
            [
                (0, [255, 165, 255]),
                (50, [255, 122, 255]),
                (100, [165, 82, 204]),
                (150, [80, 44, 96]),
                (198, [4, 2, 4]),
            ],
        ),
        (
            "to right in lch, lch(0% 100 40), lch(95% 20 100)",
            [
                (0, [85, 0, 0]),
                (50, [120, 0, 0]),
                (100, [158, 98, 0]),
                (150, [198, 171, 101]),
                (198, [244, 240, 199]),
            ],
        ),
        (
            "to right in lch, lch(100% 100 40), lch(5% 20 260)",
            [
                (0, [255, 182, 134]),
                (50, [255, 109, 180]),
                (100, [188, 84, 178]),
                (150, [66, 60, 124]),
                (198, [0, 21, 45]),
            ],
        ),
        (
            "to right in oklab, oklab(0% 0.3 0.3), white",
            [
                (0, [26, 33, 0]),
                (50, [126, 0, 0]),
                (100, [187, 23, 0]),
                (150, [230, 153, 118]),
                (198, [254, 252, 251]),
            ],
        ),
        (
            "to right in oklab, oklab(100% 0.3 0.3), black",
            [
                (0, [255, 68, 0]),
                (50, [255, 43, 0]),
                (100, [185, 20, 0]),
                (150, [69, 3, 0]),
                (198, [0, 0, 0]),
            ],
        ),
        // Without `in`, a modern color syntax makes the default Oklab.
        (
            "to right, lab(0% 125 125), white",
            [
                (0, [126, 0, 0]),
                (50, [203, 0, 0]),
                (100, [255, 0, 0]),
                (150, [255, 81, 132]),
                (198, [255, 250, 251]),
            ],
        ),
    ];
    for (stops, expected) in ramps {
        let rgba = raster_layer(
            &format!("background-image: linear-gradient({stops})"),
            200,
            1,
        );
        let expected: Vec<_> = expected.iter().map(|&(x, rgb)| ((x, 0), rgb)).collect();
        assert_pixels_near(&rgba, 200, &expected, 4);
    }
}

#[test]
fn radial_and_conic_stops_at_a_lightness_boundary_mix_from_their_own_coordinates() {
    // As Chromium draws them over 200px by 200px, centered at (100, 100).
    let rgba = raster_layer(
        "background-image: radial-gradient(circle farthest-side at 100px 100px in lab, \
         lab(0% 125 125), white)",
        200,
        200,
    );
    assert_pixels_near(
        &rgba,
        200,
        &[
            ((150, 100), [219, 57, 5]),
            ((101, 100), [129, 0, 0]),
            ((190, 100), [255, 219, 205]),
        ],
        4,
    );
    for (stops, expected) in [
        (
            "in lab, lab(0% 125 125), white",
            [((100, 150), [218, 54, 0]), ((100, 50), [126, 0, 0])],
        ),
        (
            "in oklab, oklab(100% 0.3 0.3), black",
            [((100, 150), [187, 21, 0]), ((100, 50), [255, 69, 0])],
        ),
    ] {
        let rgba = raster_conic(
            &format!("background-image: conic-gradient(from 0deg at 100px 100px {stops})"),
            200,
            200,
        );
        assert_pixels_near(&rgba, 200, &expected, 4);
    }
}

#[test]
fn out_of_gamut_srgb_stops_clip_after_interpolation() {
    // Red falls from 2 to 0, so it stays clipped at 1 for the first half.
    let rgba = raster_layer(
        "background-image: linear-gradient(to right in srgb, color(srgb 2 0 0), black)",
        200,
        1,
    );
    assert_eq!(pixel(&rgba, 200, 50, 0)[0], 255);
    assert!(pixel(&rgba, 200, 150, 0)[0].abs_diff(128) <= 2);
}

#[test]
fn average_colors_follow_the_clipped_ramp() {
    // The clipped ramp averages to three quarters red; averaging the
    // clipped stops would give half.
    let short_period = raster_layer(
        "background-image: repeating-linear-gradient(to right in srgb, \
         color(srgb 2 0 0) 0, black 0.001px)",
        10,
        1,
    );
    assert!(pixel(&short_period, 10, 5, 0)[0].abs_diff(191) <= 2);
    // Stops sharing one position are spread evenly before averaging.
    let no_period = raster_layer(
        "background-image: repeating-linear-gradient(to right in srgb, \
         color(srgb 2 0 0) 5px, black 5px)",
        10,
        1,
    );
    assert!(pixel(&no_period, 10, 5, 0)[0].abs_diff(191) <= 2);

    let cv = computed_for(
        "background-image: linear-gradient(to right in srgb, color(srgb 2 0 0), black); \
         background-size: 1px 1px",
    );
    let area = Rect::new(0.0, 0.0, 1000.0, 1000.0);
    let mut scene = Scene::new();
    assert!(gradient::paint_gradient_layer(
        &mut scene,
        &gradient_of(&cv),
        area,
        area,
        &cv.background_layers()[0].size,
        &cv.background_layers()[0].position,
        &cv.background_layers()[0].repeat,
        cv.color,
    ));
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        10,
        10,
    );
    assert!(pixel(&rgba, 10, 5, 5)[0].abs_diff(191) <= 2);
}

#[test]
fn out_of_gamut_conic_stops_clip_after_interpolation() {
    // Red falls from 2 to 0 over the turn: still clipped at a quarter turn,
    // half way down at three quarters.
    let cv = computed_for("background-image: conic-gradient(in srgb, color(srgb 2 0 0), black)");
    let Gradient::Conic(conic) = gradient_of(&cv) else {
        panic!("expected a conic gradient");
    };
    let area = Rect::new(0.0, 0.0, 200.0, 200.0);
    let mut scene = Scene::new();
    paint_conic_gradient(
        &ImageBrushCache::default(),
        &mut scene,
        &conic,
        area,
        area,
        cv.color,
    );
    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        200,
        200,
    );
    assert_eq!(pixel(&rgba, 200, 180, 100)[0], 255);
    assert!(pixel(&rgba, 200, 20, 100)[0].abs_diff(128) <= 3);
}

#[test]
fn far_out_of_gamut_stops_find_where_they_enter_the_gamut() {
    // Red falls from 1000 to 0 and only drops below 1 in the last
    // thousandth, so nearly the whole line stays fully red.
    let rgba = raster_layer(
        "background-image: linear-gradient(to right in srgb, color(srgb 1000 0 0), black)",
        400,
        1,
    );
    assert_eq!(pixel(&rgba, 400, 300, 0)[0], 255);
    assert_eq!(pixel(&rgba, 400, 395, 0)[0], 255);
}

#[test]
fn extreme_stop_coordinates_still_paint() {
    // Opposite channels near the limits of f32 would overflow interpolation,
    // and channels far outside the gamut in a polar space defeat an error
    // bound measured before clipping.
    for css in [
        "linear-gradient(to right in srgb, color(srgb 3e38 0 0), color(srgb -3e38 0 0))",
        "linear-gradient(to right in lch, color(srgb 1000 -1000 0), color(srgb -1000 1000 1000))",
        "linear-gradient(to right in oklch longer hue, color(srgb 100 0 -100), lab(50% 0 0))",
        "linear-gradient(to right in lab, color(srgb 1e6 -1e6 0), color(srgb -1e6 1e6 1e6))",
        "linear-gradient(to right in oklch longer hue, color(srgb 1e6 0 -1e6), black)",
    ] {
        let rgba = raster_layer(&format!("background-image: {css}"), 100, 1);
        assert_eq!(pixel(&rgba, 100, 50, 0)[3], 255, "{css}");
    }
}

#[test]
fn large_out_of_gamut_stops_stay_clipped_until_they_enter_the_gamut() {
    // Red falls from 2000 to 0 and stays clipped until the last 0.05%.
    let rgba = raster_layer(
        "background-image: linear-gradient(to right in srgb, color(srgb 2000 0 0), black)",
        400,
        1,
    );
    assert_eq!(pixel(&rgba, 400, 398, 0)[0], 255);
}

/// Paint the `@page` border of a 100px square page into pixels.
fn raster_page_border(page_css: &str) -> Vec<u8> {
    let (document, cascade) = canvas_fixture(Some(page_css), None);
    let mut page_box = PageBox::A4;
    page_box.width = 100.0;
    page_box.height = 100.0;
    let mut scene = Scene::new();
    let mut warnings = Vec::new();
    paint_page_border(
        &ImageBrushCache::default(),
        &mut scene,
        &document,
        &cascade,
        page_box,
        None,
        &mut warnings,
    );
    anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        100,
        100,
    )
}

#[test]
fn page_border_image_replaces_the_page_border() {
    let rgba = raster_page_border(
        "@page { size: 100px; margin: 10px; border: 10px solid blue; \
         border-image: linear-gradient(red, red) 1 }",
    );
    // The border box spans 10..90; its border band is 10px wide.
    assert_eq!(pixel(&rgba, 100, 15, 50), RED);
    assert_eq!(pixel(&rgba, 100, 50, 85), RED);
    // The image's middle part is not drawn without `fill`.
    assert_eq!(pixel(&rgba, 100, 50, 50)[3], 0);
}

#[test]
fn page_border_image_takes_its_width_and_outset() {
    let rgba = raster_page_border(
        "@page { size: 100px; margin: 20px; border: 10px solid blue; \
         border-image: linear-gradient(red, red) 1 / 5px / 4px stretch }",
    );
    // The image area is the border box (20..80) grown by the 4px outset, and
    // its edges are 5px wide: 16..21 on the left.
    assert_eq!(pixel(&rgba, 100, 18, 50), RED);
    assert_eq!(pixel(&rgba, 100, 14, 50)[3], 0);
    assert_eq!(pixel(&rgba, 100, 23, 50)[3], 0);
}

#[test]
fn page_border_without_a_drawable_image_keeps_its_style() {
    // A URL image with no pixel source cannot be drawn.
    let rgba = raster_page_border(
        "@page { size: 100px; margin: 10px; border: 10px solid blue; \
         border-image: url('https://images.test/border.png') 1 }",
    );
    assert_eq!(pixel(&rgba, 100, 15, 50), BLUE);
    let none = raster_page_border(
        "@page { size: 100px; margin: 10px; border: 10px solid blue; border-image: none }",
    );
    assert_eq!(pixel(&none, 100, 15, 50), BLUE);
}

#[test]
fn page_border_image_inherits_current_color_from_the_root() {
    // The page context without a `color` of its own takes the root's.
    let rgba = raster_page_border(
        "html { color: blue } @page { size: 100px; margin: 10px; border: 10px solid; \
         border-image: linear-gradient(currentColor, currentColor) 1 }",
    );
    assert_eq!(pixel(&rgba, 100, 15, 50), BLUE);
}

fn raster_page_gradient(css: &str) -> Vec<u8> {
    let (document, cascade) = canvas_fixture(Some(css), None);
    let mut scene = Scene::new();
    let mut warnings = Vec::new();
    let area = Rect::new(0.0, 0.0, 100.0, 100.0);
    paint_page_background_image(
        &ImageBrushCache::default(),
        &mut scene,
        &document,
        &cascade,
        PageBackgroundAreas {
            paper: area,
            border_box: area,
        },
        None,
        &mut warnings,
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        100,
        100,
    )
}

#[test]
fn page_background_currentcolor_uses_its_color_syntax() {
    for (color, expected_space, other_space) in [
        ("red", " in srgb", " in oklab"),
        ("color(srgb 1 0 0)", " in oklab", " in srgb"),
    ] {
        // Page conic gradients are not painted by this path yet.
        for shape in 0..2 {
            let css = |space: &str| {
                let images = gradient_values("currentcolor, blue", space);
                format!(
                    "html{{color:{color}}}@page{{color:currentcolor;{}}}",
                    images[shape]
                )
            };
            let default = raster_page_gradient(&css(""));
            assert!(
                default == raster_page_gradient(&css(expected_space)),
                "{color}, shape {shape}"
            );
            assert!(
                default != raster_page_gradient(&css(other_space)),
                "{color}, shape {shape}"
            );
        }
    }
}

#[test]
fn page_currentcolor_image_set_keeps_the_selected_gradients_syntax() {
    let css = |space: &str| {
        format!(
            "@page{{color:color(srgb 1 0 0);background-image:image-set(linear-gradient(to right{space},currentcolor,blue) 1x)}}"
        )
    };
    let implicit = raster_page_gradient(&css(""));
    assert!(implicit == raster_page_gradient(&css(" in oklab")));
    assert!(implicit != raster_page_gradient(&css(" in srgb")));
}

/// Paint a border image with `style` over a 10px by 20px box at x = 0.3 and
/// rasterize it at `scale` device pixels per CSS pixel.
fn raster_scaled_border_image(style: &str, device_scale: Option<f32>, scale: f64) -> Vec<u8> {
    let cv = computed_for(style);
    let mut scene = Scene::new();
    let mut warnings = Vec::new();
    assert!(paint_element_border_image(
        &ImageBrushCache::default().with_device_scale(device_scale),
        &mut scene,
        10.0,
        20.0,
        0.3,
        0.0,
        &cv,
        &cv.border_image,
        &cv.border,
        None,
        &mut warnings,
        Affine::IDENTITY,
    ));
    anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::scale(scale)),
        40,
        40,
    )
}

#[test]
fn scaled_down_border_image_edges_meet_on_device_pixels() {
    // 7px edges on a 10px wide box scale down to 5px, so the left and right
    // edges meet at x = 5.3: device pixel 10.6 at 2x.
    let style = "border: 7px solid blue; border-image: linear-gradient(red, red) 1 / 7px";
    let snapped = raster_scaled_border_image(style, Some(2.0), 2.0);
    // The edges meet on a device pixel boundary, so no background shows
    // through the seam.
    assert_eq!(pixel(&snapped, 40, 10, 20), RED);
    assert_eq!(pixel(&snapped, 40, 11, 20), RED);
    // Without an output scale the edges keep their fractional positions.
    let exact = raster_scaled_border_image(style, None, 2.0);
    assert!(pixel(&exact, 40, 10, 20)[3] < 255);
}

/// Rasterize a conic gradient layer over a `width` by `height` box.
fn raster_conic(style: &str, width: u32, height: u32) -> Vec<u8> {
    let cv = computed_for(style);
    let Gradient::Conic(conic) = gradient_of(&cv) else {
        panic!("expected a conic gradient");
    };
    let area = Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
    let mut scene = Scene::new();
    paint_conic_gradient(
        &ImageBrushCache::default(),
        &mut scene,
        &conic,
        area,
        area,
        cv.color,
    );
    anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |out| out.append_scene(scene, Affine::IDENTITY),
        width,
        height,
    )
}

/// Assert that the red channel of a red-to-blue ramp at `x` is within `slack`
/// of `expected`.
fn assert_red_near(rgba: &[u8], width: u32, x: u32, expected: f64, slack: f64) {
    let red = f64::from(pixel(rgba, width, x, 0)[0]);
    assert!(
        (red - expected).abs() <= slack,
        "red at x={x} is {red}, expected {expected} +- {slack}"
    );
}

/// The red of the ramp `red -> blue` that a hint at the fraction `hint` bends
/// (CSS Images 3 §3.4.2) at the fraction `t` of the line.
fn hinted_red(hint: f64, t: f64) -> f64 {
    255.0 * (1.0 - t.powf(0.5f64.ln() / hint.ln()))
}

#[test]
fn a_transition_hint_bends_the_ramp_so_the_hint_gets_the_middle_color() {
    // The pixel at x holds the color of (x + 0.5) / 100 of the line.
    for hint in [0.25, 0.75, 0.05, 0.95] {
        let rgba = raster_layer(
            &format!(
                "background-image: linear-gradient(to right in srgb, red, {}%, blue)",
                hint * 100.0
            ),
            100,
            1,
        );
        for x in (0..100).step_by(7) {
            let t = (f64::from(x) + 0.5) / 100.0;
            assert_red_near(&rgba, 100, x, hinted_red(hint, t), 4.0);
        }
    }
}

#[test]
fn a_transition_hint_in_the_middle_draws_the_plain_ramp() {
    let hinted = raster_layer(
        "background-image: linear-gradient(to right in srgb, red, 50%, blue)",
        100,
        1,
    );
    let plain = raster_layer(
        "background-image: linear-gradient(to right in srgb, red, blue)",
        100,
        1,
    );
    assert_eq!(hinted, plain);
}

/// Rasterize a linear, radial or conic gradient layer over a 100 by 20 box.
fn raster_gradient(style: &str) -> Vec<u8> {
    if style.contains("conic-gradient") {
        raster_conic(style, 100, 20)
    } else {
        raster_layer(style, 100, 20)
    }
}

/// A linear, a radial and a conic gradient over `stops`, each with the
/// interpolation `clause` (empty for none).
fn gradient_values(stops: &str, clause: &str) -> [String; 3] {
    [
        format!("background-image: linear-gradient(to right{clause}, {stops})"),
        format!(
            "background-image: radial-gradient(circle farthest-side at 0 50%{clause}, {stops} 100px)"
        ),
        format!("background-image: conic-gradient(from 90deg at 50% 100%{clause}, {stops})"),
    ]
}

#[test]
fn a_gradient_of_legacy_colors_is_drawn_in_srgb_without_a_given_space() {
    let stops = "#e53935, #1e88e5";
    let default = gradient_values(stops, "");
    let srgb = gradient_values(stops, " in srgb");
    let oklab = gradient_values(stops, " in oklab");
    for ((default, srgb), oklab) in default.iter().zip(&srgb).zip(&oklab) {
        let drawn = raster_gradient(default);
        assert_eq!(drawn, raster_gradient(srgb), "{default}");
        assert_ne!(drawn, raster_gradient(oklab), "{default}");
    }
}

#[test]
fn a_gradient_with_a_modern_color_is_drawn_in_oklab_without_a_given_space() {
    let stops = "#e53935, oklch(0.6 0.15 250)";
    let default = gradient_values(stops, "");
    let oklab = gradient_values(stops, " in oklab");
    for (default, oklab) in default.iter().zip(&oklab) {
        assert_eq!(
            raster_gradient(default),
            raster_gradient(oklab),
            "{default}"
        );
    }
}

/// A linear, a radial and a conic gradient from `currentcolor` to `#1e88e5`
/// over an element whose `color` is `color`, each with the interpolation
/// `clause` (empty for none).
fn current_color_gradients(color: &str, clause: &str) -> [String; 3] {
    gradient_values("currentcolor, #1e88e5", clause).map(|value| format!("color: {color}; {value}"))
}

#[test]
fn a_currentcolor_stop_is_drawn_in_the_space_its_color_syntax_gives() {
    // A `color` in a legacy syntax keeps sRGB, one in a modern syntax makes the
    // default Oklab, as in Chromium.
    for (color, space, other) in [
        ("#e53935", " in srgb", " in oklab"),
        ("rgb(229 57 53)", " in srgb", " in oklab"),
        ("oklch(0.6 0.2 25)", " in oklab", " in srgb"),
        (
            "color-mix(in srgb, #e53935, #e53935)",
            " in oklab",
            " in srgb",
        ),
    ] {
        let default = current_color_gradients(color, "");
        let given = current_color_gradients(color, space);
        let other = current_color_gradients(color, other);
        for ((default, given), other) in default.iter().zip(&given).zip(&other) {
            let drawn = raster_gradient(default);
            assert_eq!(drawn, raster_gradient(given), "{default}");
            assert_ne!(drawn, raster_gradient(other), "{default}");
        }
    }
}

#[test]
fn a_currentcolor_gradient_matches_the_colors_chromium_draws() {
    // The middle of `linear-gradient(to right, currentcolor, #1e88e5)` over
    // 100px, as Chromium draws it for each `color`.
    for (color, expected) in [
        ("#e53935", [126u8, 98, 144]),
        ("rgb(229 57 53)", [126, 98, 144]),
        ("oklch(0.6 0.2 25)", [154, 116, 155]),
        ("color(srgb 0.9 0.22 0.2)", [157, 117, 152]),
    ] {
        let [linear, ..] = current_color_gradients(color, "");
        let drawn = pixel(&raster_gradient(&linear), 100, 50, 10);
        for (channel, (got, want)) in drawn.iter().zip(expected).enumerate() {
            assert!(
                got.abs_diff(want) <= 3,
                "{color}: channel {channel} is {got}, expected {want} +- 3"
            );
        }
    }
}

#[test]
fn a_transition_hint_gets_the_middle_color_in_the_default_interpolation_space() {
    // sRGB, as red and blue are legacy colors: the hint position holds the same
    // color as the plain ramp's middle.
    let hinted = raster_layer(
        "background-image: linear-gradient(to right, red, 25%, blue)",
        100,
        1,
    );
    let plain = raster_layer(
        "background-image: linear-gradient(to right, red, blue)",
        100,
        1,
    );
    let at_hint = pixel(&hinted, 100, 25, 0);
    let at_middle = pixel(&plain, 100, 50, 0);
    for channel in 0..3 {
        assert!(
            at_hint[channel].abs_diff(at_middle[channel]) <= 4,
            "{at_hint:?} vs {at_middle:?}"
        );
    }
}

#[test]
fn a_transition_hint_at_a_stop_makes_a_hard_transition() {
    // At the first stop the second color starts at once.
    let rgba = raster_layer(
        "background-image: linear-gradient(to right in srgb, red 20%, 20%, blue 80%)",
        100,
        1,
    );
    assert_eq!(pixel(&rgba, 100, 10, 0), RED);
    assert_eq!(pixel(&rgba, 100, 22, 0), BLUE);
    // At the second stop the first color lasts up to it.
    let rgba = raster_layer(
        "background-image: linear-gradient(to right in srgb, red 20%, 80%, blue 80%)",
        100,
        1,
    );
    assert_eq!(pixel(&rgba, 100, 78, 0), RED);
    assert_eq!(pixel(&rgba, 100, 82, 0), BLUE);
}

#[test]
fn a_transition_hint_between_stops_at_one_position_draws_nothing() {
    let rgba = raster_layer(
        "background-image: linear-gradient(to right in srgb, red 50%, 20%, blue 50%)",
        100,
        1,
    );
    assert_eq!(pixel(&rgba, 100, 40, 0), RED);
    assert_eq!(pixel(&rgba, 100, 60, 0), BLUE);
}

#[test]
fn transition_hints_anchor_the_stops_without_a_position_next_to_them() {
    // Browsers space the middle stop between the first stop and the hint,
    // which puts blue at 15% of the line rather than at 50%.
    let rgba = raster_layer(
        "background-image: linear-gradient(to right in srgb, red, blue, 30%, lime)",
        100,
        1,
    );
    let just_before_blue = pixel(&rgba, 100, 14, 0);
    assert!(
        just_before_blue[2] >= 240 && just_before_blue[0] <= 12,
        "{just_before_blue:?}"
    );
}

#[test]
fn a_hint_lifts_the_stops_after_it_up_to_its_position() {
    // Blue sits at 50% but follows a hint at 80%, so it moves to 80%.
    let rgba = raster_layer(
        "background-image: linear-gradient(to right in srgb, red 0%, 80%, blue 50%, lime 100%)",
        100,
        1,
    );
    assert_eq!(pixel(&rgba, 100, 40, 0), RED);
    assert_eq!(pixel(&rgba, 100, 79, 0), RED);
    // Lime follows blue at 100%: 7.5% of the way from blue at x = 81.
    assert!(pixel(&rgba, 100, 81, 0)[2].abs_diff(236) <= 3);
}

#[test]
fn a_hint_given_as_a_length_or_calc_resolves_against_the_line() {
    let by_length = raster_layer(
        "background-image: linear-gradient(to right in srgb, red 0px, 25px, blue 100px)",
        100,
        1,
    );
    let by_calc = raster_layer(
        "background-image: linear-gradient(to right in srgb, red, calc(10px + 15%), blue)",
        100,
        1,
    );
    let by_percent = raster_layer(
        "background-image: linear-gradient(to right in srgb, red, 25%, blue)",
        100,
        1,
    );
    assert_eq!(by_length, by_percent);
    assert_eq!(by_calc, by_percent);
}

#[test]
fn a_transition_hint_mixes_translucent_stops_with_premultiplied_alpha() {
    let rgba = raster_layer(
        "background-image: linear-gradient(to right in srgb, transparent, 25%, blue)",
        100,
        1,
    );
    // Half of the blue is there at the hint, where the mix is even.
    let at_hint = pixel(&rgba, 100, 25, 0);
    assert!(at_hint[3].abs_diff(128) <= 4, "{at_hint:?}");
    assert!(pixel(&rgba, 100, 99, 0)[3] >= 253);
}

#[test]
fn a_transition_hint_bends_each_period_of_a_repeating_gradient() {
    let rgba = raster_layer(
        "background-image: repeating-linear-gradient(to right in srgb, red 0px, 5px, blue 20px)",
        40,
        1,
    );
    for x in [0, 3, 10, 19, 20, 23, 30, 39] {
        let t = (f64::from(x % 20) + 0.5) / 20.0;
        assert_red_near(&rgba, 40, x, hinted_red(0.25, t), 6.0);
    }
}

#[test]
fn a_transition_hint_bends_a_radial_gradient() {
    let rgba = raster_layer(
        "background-image: radial-gradient(circle farthest-side in srgb, red, 25%, blue)",
        100,
        100,
    );
    // The ray is 50px long and the pixel at distance d holds the color of d / 50.
    for dx in [2.0f64, 6.0, 12.5, 25.0, 40.0] {
        let x = (50.0 + dx) as u32;
        let t = (f64::from(x) + 0.5 - 50.0) / 50.0;
        let red = f64::from(pixel(&rgba, 100, x, 50)[0]);
        assert!(
            (red - hinted_red(0.25, t)).abs() <= 6.0,
            "red at {x} is {red}, expected {}",
            hinted_red(0.25, t)
        );
    }
}

#[test]
fn a_transition_hint_bends_a_conic_gradient() {
    // A quarter turn clockwise from the top is the right edge.
    let rgba = raster_conic(
        "background-image: conic-gradient(in srgb, red, 25%, blue)",
        100,
        100,
    );
    let right = f64::from(pixel(&rgba, 100, 98, 50)[0]);
    assert!((right - 127.5).abs() <= 6.0, "{right}");
    let angled = raster_conic(
        "background-image: conic-gradient(in srgb, red, 90deg, blue)",
        100,
        100,
    );
    assert_eq!(rgba, angled);
    // Half a turn in, the curve is at 0.5 ^ 0.5 of the way to blue.
    let bottom = f64::from(pixel(&rgba, 100, 50, 98)[0]);
    assert!((bottom - hinted_red(0.25, 0.5)).abs() <= 6.0, "{bottom}");
}

#[test]
fn a_transition_hint_of_a_conic_gradient_stays_with_the_first_of_two_positions() {
    let rgba = raster_conic(
        "background-image: conic-gradient(in srgb, red, 10%, blue 25% 50%, lime)",
        100,
        100,
    );
    // The band from 25% to 50% is solid blue on the right and bottom edges.
    assert_eq!(pixel(&rgba, 100, 98, 60)[..3], BLUE[..3]);
}

#[test]
fn a_transition_hint_very_far_from_its_stops_is_drawn_without_hanging() {
    let rgba = raster_layer(
        "background-image: radial-gradient(green -1540359700%, 0px, darkgrey 2%)",
        100,
        100,
    );
    // Past the 2% ray the last color is solid.
    assert_eq!(pixel(&rgba, 100, 99, 99), [169, 169, 169, 255]);
}

#[test]
fn a_transition_hint_next_to_a_stop_squeezes_the_curve_against_it() {
    // A hint a hair from the end holds the first color almost to the end,
    // and a hint a hair from the start leaves the second color almost at once.
    let late = raster_layer(
        "background-image: linear-gradient(to right in srgb, red, 99.99%, blue)",
        200,
        1,
    );
    assert_red_near(&late, 200, 150, hinted_red(0.9999, 0.7525), 4.0);
    let early = raster_layer(
        "background-image: linear-gradient(to right in srgb, red, 0.01%, blue)",
        200,
        1,
    );
    assert_red_near(&early, 200, 100, hinted_red(0.0001, 0.5025), 4.0);
}

#[test]
fn a_transition_hint_follows_the_hue_arc_of_an_increasing_hue_method() {
    let hinted = raster_layer(
        "background-image: linear-gradient(to right in oklch increasing hue, #43a047, 25%, #fdd835)",
        200,
        1,
    );
    let plain = raster_layer(
        "background-image: linear-gradient(to right in oklch increasing hue, #43a047, #fdd835)",
        200,
        1,
    );
    // The hint position, a quarter of the way along, holds the plain ramp's middle.
    let at_hint = pixel(&hinted, 200, 50, 0);
    let at_middle = pixel(&plain, 200, 100, 0);
    for channel in 0..3 {
        assert!(
            at_hint[channel].abs_diff(at_middle[channel]) <= 4,
            "{at_hint:?} vs {at_middle:?}"
        );
    }
}

#[test]
fn a_conic_hint_far_outside_the_turn_paints_without_sampling_the_whole_range() {
    // The hint samples of an increasing-hue ramp leave the sRGB gamut, which
    // sends the sweep through the sampled-stops path with offsets of millions
    // of turns.
    let rgba = raster_conic(
        "background-image: conic-gradient(in oklch increasing hue, red -1000000000%, -750000000%, blue 100%)",
        20,
        20,
    );
    assert_eq!(pixel(&rgba, 20, 10, 1)[3], 255);
    let rgba = raster_conic(
        "background-image: conic-gradient(in oklch increasing hue, red, 25%, blue 1000000000%)",
        20,
        20,
    );
    assert_eq!(pixel(&rgba, 20, 10, 1)[3], 255);
}

#[test]
fn a_transition_hint_between_equal_colors_adds_no_stops() {
    // The curve between two equal colors is one solid color, so only the
    // hint between red and blue is sampled.
    let cv = computed_for("background-image: conic-gradient(red, 25%, red, blue)");
    let Gradient::Conic(conic) = gradient_of(&cv) else {
        panic!("expected a conic gradient");
    };
    let raw: Vec<gradient::RawStop> = conic
        .stops
        .iter()
        .map(|stop| gradient::RawStop {
            position: angular_stop_offset(stop.position),
            hint: angular_stop_offset(stop.hint),
            color: gradient_stop_dynamic(stop.color, cv.color),
        })
        .collect();
    assert_eq!(
        gradient::fixed_up_stops(&raw, &conic.interpolation).0.len(),
        3
    );
}

/// The pixels at `x` of two one-row 200 px layers are within `slack` levels.
fn assert_same_pixel(a: &[u8], ax: u32, b: &[u8], bx: u32, slack: u8) {
    let (left, right) = (pixel(a, 200, ax, 0), pixel(b, 200, bx, 0));
    for channel in 0..3 {
        assert!(
            left[channel].abs_diff(right[channel]) <= slack,
            "{left:?} at {ax} vs {right:?} at {bx}"
        );
    }
}

#[test]
fn a_transition_hint_follows_the_long_hue_arc() {
    let hinted = raster_layer(
        "background-image: linear-gradient(to right in oklch longer hue, #e53935, 25%, #1e88e5)",
        200,
        1,
    );
    let plain = raster_layer(
        "background-image: linear-gradient(to right in oklch longer hue, #e53935, #1e88e5)",
        200,
        1,
    );
    // The hint position, a quarter of the way along, holds the plain ramp's
    // middle, which lies on the long arc, and the curve moves on from there.
    assert_same_pixel(&hinted, 50, &plain, 100, 4);
    assert_ne!(pixel(&hinted, 200, 150, 0), pixel(&plain, 200, 150, 0));
    // Each sample of the curve stays near its neighbor: no ramp between two
    // of them goes round the hue wheel the other way.
    for x in 1..200 {
        let (left, right) = (pixel(&hinted, 200, x - 1, 0), pixel(&hinted, 200, x, 0));
        for channel in 0..3 {
            assert!(
                left[channel].abs_diff(right[channel]) <= 24,
                "{left:?} next to {right:?} at {x}"
            );
        }
    }
}

#[test]
fn a_transition_hint_keeps_the_long_arc_of_the_other_segments() {
    // The segment without a hint keeps its long arc, and two equal colors
    // still turn once round, beside a hinted segment.
    let hinted = raster_layer(
        "background-image: linear-gradient(to right in lch longer hue, red, blue 50%, 90%, lime)",
        200,
        1,
    );
    let plain = raster_layer(
        "background-image: linear-gradient(to right in lch longer hue, red, blue 50%, lime)",
        200,
        1,
    );
    for x in [10, 30, 50, 70, 90] {
        assert_same_pixel(&hinted, x, &plain, x, 4);
    }
    let hinted = raster_layer(
        "background-image: linear-gradient(to right in lch longer hue, red, red 50%, 75%, blue)",
        200,
        1,
    );
    let turn = raster_layer(
        "background-image: linear-gradient(to right in lch longer hue, red, red)",
        200,
        1,
    );
    for x in [20, 40, 60, 80] {
        assert_same_pixel(&hinted, x, &turn, 2 * x, 4);
    }
}

#[test]
fn a_transition_hint_keeps_the_long_arc_to_an_achromatic_stop() {
    // White takes the hue Chromium gives it before the long arc to it is
    // cut, so a hint elsewhere leaves that arc as it is.
    let hinted = raster_layer(
        "background-image: linear-gradient(to right in lch longer hue, lch(50% 100 40), white 50%, 75%, blue)",
        200,
        1,
    );
    let plain = raster_layer(
        "background-image: linear-gradient(to right in lch longer hue, lch(50% 100 40), white 50%, blue)",
        200,
        1,
    );
    for x in [10, 30, 50, 70, 90] {
        assert_same_pixel(&hinted, x, &plain, x, 4);
    }
}

#[test]
fn a_transition_hint_bends_the_turn_between_equal_colors() {
    // Under `longer hue` the ramp between two equal colors turns once round,
    // and the hint takes the middle of that turn.
    let hinted = raster_layer(
        "background-image: linear-gradient(to right in oklch longer hue, red, 25%, red)",
        200,
        1,
    );
    let turn = raster_layer(
        "background-image: linear-gradient(to right in oklch longer hue, red, red)",
        200,
        1,
    );
    assert_same_pixel(&hinted, 50, &turn, 100, 4);
}

#[test]
fn a_transition_hint_under_longer_hue_keeps_hard_transitions() {
    // Coincident stops stay a hard transition, and a hint at a stop holds
    // one color up to the other.
    let rgba = raster_layer(
        "background-image: linear-gradient(to right in oklch longer hue, red 50%, blue 50%, 75%, lime)",
        200,
        1,
    );
    assert_red_near(&rgba, 200, 98, 255.0, 2.0);
    assert!(
        pixel(&rgba, 200, 102, 0)[2] > 200,
        "{:?}",
        pixel(&rgba, 200, 102, 0)
    );
    let step = raster_layer(
        "background-image: linear-gradient(to right in oklch longer hue, red, 0%, blue)",
        200,
        1,
    );
    assert_eq!(pixel(&step, 200, 10, 0), pixel(&step, 200, 190, 0));
}

#[test]
fn conic_and_radial_hints_follow_the_long_hue_arc() {
    let hinted = raster_conic(
        "background-image: conic-gradient(in oklch longer hue, #e53935, 25%, #1e88e5)",
        200,
        200,
    );
    let plain = raster_conic(
        "background-image: conic-gradient(in oklch longer hue, #e53935, #1e88e5)",
        200,
        200,
    );
    // A quarter turn on the hinted sweep shows the plain sweep's half turn.
    let (at_hint, at_middle) = (pixel(&hinted, 200, 180, 100), pixel(&plain, 200, 100, 180));
    for channel in 0..3 {
        assert!(
            at_hint[channel].abs_diff(at_middle[channel]) <= 6,
            "{at_hint:?} vs {at_middle:?}"
        );
    }
    let hinted = raster_layer(
        "background-image: radial-gradient(circle 200px at left in oklch longer hue, #e53935, 25%, #1e88e5)",
        200,
        1,
    );
    let plain = raster_layer(
        "background-image: radial-gradient(circle 200px at left in oklch longer hue, #e53935, #1e88e5)",
        200,
        1,
    );
    assert_same_pixel(&hinted, 50, &plain, 100, 4);
}

/// Pixels of a 200x200 conic gradient a little way in from the middle of each
/// edge, clockwise from the top, then the one just before the top: the end
/// of the turn.
fn turn_probes(style: &str) -> [[u8; 3]; 5] {
    let rgba = raster_conic(style, 200, 200);
    [(100, 20), (180, 100), (100, 180), (20, 100), (99, 20)].map(|(x, y)| {
        let [red, green, blue, _] = pixel(&rgba, 200, x, y);
        [red, green, blue]
    })
}

/// Assert that [`turn_probes`] of `style` are within `slack` levels of
/// `expected`, the colors Chromium draws.
fn assert_turn_probes(style: &str, expected: [[u8; 3]; 5], slack: u8) {
    let probes = turn_probes(style);
    for (index, (got, want)) in probes.iter().zip(expected).enumerate() {
        for channel in 0..3 {
            assert!(
                got[channel].abs_diff(want[channel]) <= slack,
                "{style}: probe {index} is {got:?}, expected {want:?}"
            );
        }
    }
}

#[test]
fn a_conic_ramp_running_past_the_end_of_the_turn_is_cut_there() {
    // The ramp takes 150% of a turn, so the turn ends two thirds along it.
    assert_turn_probes(
        "background-image: conic-gradient(in srgb, red, blue 150%)",
        [
            [254, 0, 0],
            [212, 0, 42],
            [170, 0, 84],
            [127, 0, 127],
            [86, 0, 170],
        ],
        2,
    );
    // A stop in the middle of the turn and the last one beyond it.
    assert_turn_probes(
        "background-image: conic-gradient(in srgb, red, blue 50%, lime 150%)",
        [
            [254, 0, 0],
            [127, 0, 128],
            [0, 0, 254],
            [0, 63, 191],
            [0, 128, 128],
        ],
        2,
    );
}

#[test]
fn a_conic_ramp_starting_before_the_turn_is_cut_there() {
    assert_turn_probes(
        "background-image: conic-gradient(in srgb, red -50%, blue)",
        [
            [169, 0, 85],
            [127, 0, 127],
            [85, 0, 169],
            [42, 0, 212],
            [1, 0, 255],
        ],
        2,
    );
    // Angles count the same as percentages: -90deg is -25% of a turn.
    assert_turn_probes(
        "background-image: conic-gradient(in srgb, red -90deg, blue 450deg)",
        [
            [212, 0, 42],
            [169, 0, 85],
            [127, 0, 127],
            [85, 0, 169],
            [43, 0, 213],
        ],
        2,
    );
}

#[test]
fn a_conic_ramp_covering_the_turn_on_both_sides_shows_its_middle() {
    assert_turn_probes(
        "background-image: conic-gradient(in srgb, red -50%, blue 150%)",
        [
            [191, 0, 63],
            [159, 0, 95],
            [127, 0, 127],
            [95, 0, 159],
            [64, 0, 192],
        ],
        2,
    );
    assert_turn_probes(
        "background-image: conic-gradient(in srgb, red -50%, lime 50%, blue 150%)",
        [
            [127, 127, 0],
            [63, 191, 0],
            [0, 254, 0],
            [0, 191, 63],
            [0, 128, 128],
        ],
        2,
    );
}

#[test]
fn conic_stops_all_on_one_side_of_the_turn_fill_it_with_one_color() {
    // After the turn only the first color shows, before it only the last.
    for style in [
        "background-image: conic-gradient(in srgb, red 120%, blue 150%)",
        "background-image: conic-gradient(in srgb, red 99.9999%, blue 100.0001%)",
    ] {
        assert_turn_probes(style, [[255, 0, 0]; 5], 0);
    }
    assert_turn_probes(
        "background-image: conic-gradient(in srgb, red -50%, blue -20%)",
        [[0, 0, 255]; 5],
        0,
    );
}

#[test]
fn a_conic_segment_of_one_color_crossing_an_end_of_the_turn_holds_its_color_there() {
    // Nothing of the segment is sampled, so the cut list would be empty.
    assert_turn_probes(
        "background-image: conic-gradient(in srgb, red -90deg, red 450deg)",
        [[255, 0, 0]; 5],
        0,
    );
    assert_turn_probes(
        "background-image: conic-gradient(in oklch, blue -10deg, blue 400deg)",
        [
            [0, 0, 254],
            [0, 0, 254],
            [0, 0, 254],
            [0, 0, 254],
            [0, 1, 255],
        ],
        2,
    );
    // The segment crosses the start of the turn and a ramp follows it, or a
    // ramp precedes it and it crosses the end.
    assert_turn_probes(
        "background-image: conic-gradient(in srgb, red -50%, red 50%, blue)",
        [
            [255, 0, 0],
            [255, 0, 0],
            [255, 0, 0],
            [128, 0, 127],
            [1, 0, 255],
        ],
        2,
    );
    assert_turn_probes(
        "background-image: conic-gradient(in srgb, red, blue 50%, blue 150%)",
        [
            [254, 0, 0],
            [127, 0, 128],
            [0, 0, 254],
            [0, 0, 255],
            [0, 0, 255],
        ],
        2,
    );
}

#[test]
fn a_cut_conic_ramp_keeps_the_color_space_and_hue_path_of_the_whole_ramp() {
    // Cutting after sampling keeps the arc round the hue wheel of the whole
    // ramp: joining the cut ends again with `longer hue` would draw another.
    assert_turn_probes(
        "background-image: conic-gradient(in oklch longer hue, red -50%, blue 150%)",
        [
            [188, 99, 0],
            [110, 130, 0],
            [0, 146, 0],
            [0, 147, 97],
            [0, 131, 178],
        ],
        5,
    );
    assert_turn_probes(
        "background-image: conic-gradient(in oklch, red -50%, blue 150%)",
        [
            [232, 0, 123],
            [211, 0, 160],
            [186, 0, 193],
            [156, 0, 222],
            [123, 0, 244],
        ],
        3,
    );
    assert_turn_probes(
        "background-image: conic-gradient(in oklab, red -50%, blue 150%)",
        [
            [197, 73, 109],
            [169, 81, 137],
            [140, 83, 162],
            [111, 79, 186],
            [81, 72, 210],
        ],
        3,
    );
}

#[test]
fn a_cut_conic_ramp_keeps_its_hint_and_its_gamut_clipping() {
    // A hint inside the turn, and one out of it, bend the part that shows.
    assert_turn_probes(
        "background-image: conic-gradient(in srgb, red -50%, 20%, blue 150%)",
        [
            [153, 0, 101],
            [121, 0, 133],
            [93, 0, 161],
            [68, 0, 186],
            [46, 0, 210],
        ],
        4,
    );
    assert_turn_probes(
        "background-image: conic-gradient(in srgb, red -50%, -20%, blue 150%)",
        [
            [101, 0, 153],
            [76, 0, 178],
            [57, 0, 197],
            [41, 0, 213],
            [28, 0, 228],
        ],
        4,
    );
    // A stop outside the sRGB gamut and outside the turn.
    assert_turn_probes(
        "background-image: conic-gradient(in srgb, color(srgb 2 0 0) -50%, blue 50%)",
        [
            [254, 0, 127],
            [127, 0, 191],
            [0, 0, 254],
            [0, 0, 255],
            [0, 0, 255],
        ],
        2,
    );
}

#[test]
fn conic_stops_millions_of_turns_away_are_cut_without_walking_the_range() {
    assert_turn_probes(
        "background-image: conic-gradient(in srgb, red -1000000000%, blue 1000000000%)",
        [[127, 0, 127]; 5],
        2,
    );
    assert_turn_probes(
        "background-image: conic-gradient(in oklch longer hue, red -1000000000%, blue 1000000000%)",
        [[0, 146, 0]; 5],
        2,
    );
}

/// The pixels that [`ring_probes`] reads: on a circle of radius 80 around the
/// middle of a 200x200 box, at 5, 50, 95, 140, 185, 230, 275 and 320 degrees
/// clockwise from the top.
const RING_POINTS: [(u32, u32); 8] = [
    (107, 20),
    (161, 49),
    (180, 107),
    (151, 161),
    (93, 180),
    (39, 151),
    (20, 93),
    (49, 39),
];

/// Pixels of a 200x200 conic gradient at [`RING_POINTS`].
fn ring_probes(style: &str) -> [[u8; 3]; 8] {
    let rgba = raster_conic(style, 200, 200);
    RING_POINTS.map(|(x, y)| {
        let [red, green, blue, _] = pixel(&rgba, 200, x, y);
        [red, green, blue]
    })
}

/// Assert that [`ring_probes`] of `style` are within `slack` levels of
/// `expected`, the colors Chromium draws.
fn assert_ring_probes(style: &str, expected: [[u8; 3]; 8], slack: u8) {
    let probes = ring_probes(style);
    for (index, (got, want)) in probes.iter().zip(expected).enumerate() {
        for channel in 0..3 {
            assert!(
                got[channel].abs_diff(want[channel]) <= slack,
                "{style}: probe {index} is {got:?}, expected {want:?}"
            );
        }
    }
}

#[test]
fn a_repeating_conic_gradient_repeats_a_period_that_divides_the_turn() {
    const RED: [u8; 3] = [255, 0, 0];
    const BLUE: [u8; 3] = [0, 0, 255];
    assert_ring_probes(
        "background-image: repeating-conic-gradient(red 0 25%, blue 25% 50%)",
        [RED, RED, BLUE, BLUE, RED, RED, BLUE, BLUE],
        0,
    );
    assert_ring_probes(
        "background-image: repeating-conic-gradient(in srgb, red 0 10deg, blue 10deg 20deg)",
        [RED, BLUE, BLUE, RED, RED, RED, BLUE, RED],
        0,
    );
}

#[test]
fn a_repeating_conic_gradient_repeats_a_period_that_does_not_divide_the_turn() {
    assert_ring_probes(
        "background-image: repeating-conic-gradient(in srgb, red, blue 20%)",
        [
            [236, 0, 20],
            [76, 0, 179],
            [173, 0, 83],
            [14, 0, 241],
            [111, 0, 144],
            [207, 0, 48],
            [47, 0, 208],
            [141, 0, 114],
        ],
        2,
    );
    // The stops start and end inside the turn, so the first period begins
    // before the turn does.
    assert_ring_probes(
        "background-image: repeating-conic-gradient(in srgb, red 10%, blue 30%)",
        [
            [109, 0, 147],
            [203, 0, 51],
            [45, 0, 210],
            [141, 0, 114],
            [239, 0, 17],
            [79, 0, 175],
            [175, 0, 80],
            [14, 0, 241],
        ],
        2,
    );
    assert_ring_probes(
        "background-image: repeating-conic-gradient(in srgb, red -10%, blue 15%)",
        [
            [138, 0, 118],
            [9, 0, 245],
            [138, 0, 117],
            [11, 0, 244],
            [140, 0, 115],
            [12, 0, 242],
            [140, 0, 115],
            [11, 0, 244],
        ],
        2,
    );
}

#[test]
fn a_repeating_conic_gradient_starts_its_periods_at_the_from_angle() {
    assert_ring_probes(
        "background-image: repeating-conic-gradient(from 45deg in srgb, red, blue 30%)",
        [
            [9, 0, 247],
            [242, 0, 13],
            [136, 0, 119],
            [31, 0, 224],
            [181, 0, 75],
            [74, 0, 181],
            [223, 0, 32],
            [115, 0, 140],
        ],
        2,
    );
}

#[test]
fn a_repeating_conic_gradient_with_a_period_beyond_the_turn_shows_the_start_of_its_ramp() {
    assert_ring_probes(
        "background-image: repeating-conic-gradient(in srgb, red 0%, blue 150%)",
        [
            [253, 0, 3],
            [231, 0, 24],
            [210, 0, 45],
            [189, 0, 66],
            [168, 0, 87],
            [146, 0, 108],
            [125, 0, 130],
            [104, 0, 151],
        ],
        2,
    );
}

#[test]
fn a_repeating_conic_gradient_repeats_its_transition_hints_and_hue_turns() {
    // The hint sits three quarters of the way along each period of 40%, so
    // the mix at a fraction `t` of it is `t` raised to ln(1/2) / ln(3/4)
    // (CSS Images 3 §3.4.2). Chromium approximates that curve with a few
    // stops and is several levels off it, so the exact curve is the reference.
    let probes =
        ring_probes("background-image: repeating-conic-gradient(in srgb, red, 30%, blue 40%)");
    let exponent = 0.5f64.ln() / 0.75f64.ln();
    for ((x, y), got) in RING_POINTS.into_iter().zip(probes) {
        let turns = (f64::from(x) + 0.5 - 100.0).atan2(100.0 - (f64::from(y) + 0.5))
            / std::f64::consts::TAU;
        let fraction = (turns.rem_euclid(1.0) % 0.4) / 0.4;
        let mix = fraction.powf(exponent);
        let want = [(255.0 * (1.0 - mix)).round(), 0.0, (255.0 * mix).round()];
        for channel in 0..3 {
            assert!(
                (f64::from(got[channel]) - want[channel]).abs() <= 2.0,
                "hint probe at {x},{y} is {got:?}, expected {want:?}"
            );
        }
    }
    assert_ring_probes(
        "background-image: repeating-conic-gradient(in oklch longer hue, red 0, blue 25%)",
        [
            [249, 29, 0],
            [0, 149, 39],
            [249, 28, 0],
            [0, 149, 30],
            [250, 24, 0],
            [0, 149, 19],
            [250, 24, 0],
            [0, 149, 32],
        ],
        12,
    );
}

#[test]
fn a_repeating_conic_gradient_of_one_position_shows_its_last_color() {
    // Nothing repeats, so the gradient is the color after its last stop.
    assert_ring_probes(
        "background-image: repeating-conic-gradient(in srgb, red 10%, blue 10%)",
        [[0, 0, 255]; 8],
        0,
    );
}

#[test]
fn a_repeating_conic_gradient_of_periods_too_short_to_tell_apart_shows_their_average() {
    // 18000 periods around the turn.
    let probes = ring_probes(
        "background-image: repeating-conic-gradient(in srgb, red 0 0.01deg, blue 0.01deg 0.02deg)",
    );
    for probe in probes {
        assert!(probe[0].abs_diff(128) <= 1 && probe[1] == 0 && probe[2].abs_diff(128) <= 1);
    }
}

#[test]
fn the_average_of_a_period_below_a_millionth_of_a_turn_keeps_the_widths_of_its_bands() {
    // The period is 0.0001deg, under the width at which the average weighs
    // the pairs of stops by their distance; red takes nine tenths of it.
    let probes = ring_probes(
        "background-image: repeating-conic-gradient(in srgb, red 0 0.00009deg, blue 0.00009deg 0.0001deg)",
    );
    for probe in probes {
        assert!(
            probe[0].abs_diff(230) <= 1 && probe[1] == 0 && probe[2].abs_diff(26) <= 1,
            "{probe:?}"
        );
    }
}

#[test]
fn a_repeating_conic_gradient_of_many_periods_is_drawn_period_by_period() {
    // 1800 periods around the turn, one for each fifth of a degree: the ring
    // probes land in them one after the other, red then blue.
    let probes = ring_probes(
        "background-image: repeating-conic-gradient(in srgb, red 0 0.1deg, blue 0.1deg 0.2deg)",
    );
    for probe in probes {
        assert!(probe == [255, 0, 0] || probe == [0, 0, 255], "{probe:?}");
    }
    assert!(probes.contains(&[255, 0, 0]) && probes.contains(&[0, 0, 255]));
}

#[test]
fn programmatic_gradient_comparison_sizes_use_the_positioning_area() {
    let values = computed_for("width:min(30px, calc(10px + 5%))");
    let size = raikiri_style::ComputedBackgroundSize::Explicit {
        width: values.width,
        height: raikiri_style::ComputedLengthPercentageOrAuto::Px(10.0),
    };
    assert_eq!(
        gradient::gradient_image_size(&size, Rect::new(0.0, 0.0, 200.0, 100.0)),
        Some((20.0, 10.0))
    );
    assert_eq!(
        gradient::gradient_image_size(&size, Rect::new(0.0, 0.0, 1000.0, 100.0)),
        Some((30.0, 10.0))
    );
}

/// Assert each `linear-gradient(...)` drawn over 200px matches the Chromium
/// pixels at the given x positions, within 4 per channel.
fn assert_ramps(ramps: &[(&str, Ramp)]) {
    for (stops, expected) in ramps {
        let rgba = raster_layer(
            &format!("background-image: linear-gradient({stops})"),
            200,
            1,
        );
        let expected: Vec<_> = expected.iter().map(|&(x, rgb)| ((x, 0), rgb)).collect();
        assert_pixels_near(&rgba, 200, &expected, 4);
    }
}

#[test]
fn achromatic_stops_take_the_hue_chromium_interpolates() {
    // Chromium measures white with two Lab white points, so white keeps a
    // little chroma with a hue near 100 degrees, and a ramp to it runs
    // through yellow. Gray and black lose their hue and carry the neighbor's.
    assert_ramps(&[
        (
            "to right in lch, lch(50% 100 40), white",
            [
                (0, [235, 0, 5]),
                (50, [235, 116, 39]),
                (100, [234, 171, 99]),
                (150, [239, 216, 173]),
                (198, [254, 254, 252]),
            ],
        ),
        (
            "to right in lch, white, lch(50% 100 40)",
            [
                (0, [254, 254, 254]),
                (50, [239, 215, 171]),
                (100, [235, 170, 98]),
                (150, [235, 114, 38]),
                (198, [235, 7, 5]),
            ],
        ),
        (
            "to right in lch, lch(0% 100 40), white",
            [
                (0, [85, 0, 0]),
                (50, [122, 12, 0]),
                (100, [162, 106, 37]),
                (150, [204, 182, 140]),
                (198, [253, 252, 251]),
            ],
        ),
        (
            "to right in lch, lch(50% 100 40), gray",
            [
                (0, [235, 0, 5]),
                (50, [214, 67, 42]),
                (100, [190, 94, 71]),
                (150, [163, 113, 99]),
                (198, [129, 127, 127]),
            ],
        ),
        (
            "to right in lch, lch(50% 100 40), black",
            [
                (0, [234, 0, 5]),
                (50, [171, 21, 10]),
                (100, [112, 25, 11]),
                (150, [58, 19, 7]),
                (198, [3, 0, 0]),
            ],
        ),
        (
            "to right in oklch, oklch(60% 0.25 40), white",
            [
                (0, [239, 26, 0]),
                (50, [238, 124, 0]),
                (100, [229, 182, 88]),
                (150, [229, 224, 177]),
                (198, [253, 254, 252]),
            ],
        ),
        (
            "to right in oklch, oklch(60% 0.25 40), gray",
            [
                (0, [238, 25, 0]),
                (50, [203, 92, 0]),
                (100, [164, 119, 0]),
                (150, [134, 130, 86]),
                (198, [127, 128, 127]),
            ],
        ),
        (
            "to right in oklch longer hue, oklch(60% 0.25 40), white",
            [
                (0, [239, 23, 0]),
                (50, [221, 108, 212]),
                (100, [144, 190, 255]),
                (150, [174, 236, 232]),
                (198, [253, 254, 253]),
            ],
        ),
    ]);
}

#[test]
fn a_transition_hint_next_to_an_achromatic_stop_keeps_the_neighbor_hue() {
    // Blink draws a transition hint with stops it mixes itself, where white
    // carries the neighbor's hue, so the ramp stays red. Blink places fewer
    // stops along the hint's curve, so the pixels between them are left out.
    let rgba = raster_layer(
        "background-image: linear-gradient(to right in lch, lch(50% 100 40), 30%, white)",
        200,
        1,
    );
    assert_pixels_near(
        &rgba,
        200,
        &[
            ((50, 0), [255, 145, 116]),
            ((100, 0), [255, 190, 170]),
            ((198, 0), [254, 254, 253]),
        ],
        4,
    );
}

#[test]
fn an_achromatic_stop_between_two_hues_takes_each_side_from_its_neighbor() {
    assert_ramps(&[(
        "to right in lch, lch(50% 100 40), white, lch(50% 100 200)",
        [
            (0, [235, 2, 5]),
            (50, [234, 171, 100]),
            (100, [253, 254, 254]),
            (150, [0, 208, 206]),
            (198, [0, 153, 176]),
        ],
    )]);
}

#[test]
fn stops_written_in_lab_like_spaces_take_the_hue_chromium_interpolates() {
    // A stop written in the interpolation space keeps its hue whatever its
    // chroma. One written in another Lab-like space is measured through
    // Blink's white point or Oklab matrices, not as an 8-bit sRGB color.
    assert_ramps(&[
        (
            "to right in oklch, oklch(60% 0.25 40), oklch(90% 0.015 250)",
            [
                (0, [239, 24, 0]),
                (50, [240, 88, 141]),
                (100, [215, 144, 220]),
                (150, [194, 191, 243]),
                (198, [213, 222, 232]),
            ],
        ),
        (
            "to right in lch, lch(50% 100 40), lch(90% 0.015 250)",
            [
                (0, [235, 0, 3]),
                (50, [179, 138, 0]),
                (100, [133, 185, 95]),
                (150, [148, 211, 189]),
                (198, [223, 226, 226]),
            ],
        ),
        (
            "to right in lch, lch(50% 100 40), lch(100% 0 none)",
            [
                (0, [235, 0, 4]),
                (50, [200, 138, 0]),
                (100, [172, 193, 95]),
                (150, [185, 231, 193]),
                (198, [252, 254, 254]),
            ],
        ),
        (
            "to right in lch, lch(50% 100 40), lab(100% 0 0)",
            [
                (0, [235, 0, 4]),
                (50, [200, 138, 0]),
                (100, [172, 193, 95]),
                (150, [185, 231, 193]),
                (198, [252, 254, 254]),
            ],
        ),
        (
            "to right in lch, lch(50% 100 40), oklch(100% 0 0)",
            [
                (0, [235, 0, 4]),
                (50, [216, 129, 0]),
                (100, [202, 185, 89]),
                (150, [208, 225, 177]),
                (198, [253, 254, 253]),
            ],
        ),
        (
            "to right in lch, lch(50% 100 40), oklab(1 0 0)",
            [
                (0, [235, 0, 4]),
                (50, [216, 129, 0]),
                (100, [202, 185, 89]),
                (150, [208, 225, 177]),
                (198, [253, 254, 253]),
            ],
        ),
        (
            "to right in oklch, oklch(60% 0.25 40), oklab(1 0 0)",
            [
                (0, [239, 26, 0]),
                (50, [216, 141, 0]),
                (100, [177, 202, 108]),
                (150, [186, 235, 210]),
                (198, [252, 254, 254]),
            ],
        ),
        (
            "to right in oklch, oklch(60% 0.25 40), lch(100% 0 0)",
            [
                (0, [239, 26, 0]),
                (50, [222, 137, 0]),
                (100, [191, 198, 98]),
                (150, [195, 234, 200]),
                (198, [252, 254, 254]),
            ],
        ),
        (
            "to right in oklch, oklch(60% 0.25 40), lab(50% 0 0)",
            [
                (0, [238, 25, 0]),
                (50, [185, 103, 0]),
                (100, [124, 130, 20]),
                (150, [95, 132, 101]),
                (198, [117, 119, 119]),
            ],
        ),
    ]);
}

#[test]
fn a_missing_component_of_a_polar_stop_comes_from_the_neighbor_on_each_side() {
    // Blink takes a missing component, alpha too, from the stop next to it,
    // so a stop between two others draws two colors at its offset.
    let cv = computed_for("background-image: linear-gradient(in lch, red, blue)");
    let Gradient::Linear(linear) = gradient_of(&cv) else {
        panic!("expected a linear gradient");
    };
    let lch = |components: [f32; 4], missing: &[usize]| {
        let mut flags = peniko::color::Missing::default();
        for &index in missing {
            flags.insert(index);
        }
        DynamicColor {
            cs: ColorSpaceTag::Lch,
            flags: peniko::color::Flags::from_missing(flags),
            components,
        }
    };
    let raw = [
        lch([50.0, 100.0, 40.0, 1.0], &[]),
        lch([0.0, 30.0, 200.0, 0.0], &[0, 3]),
        lch([80.0, 50.0, 300.0, 0.5], &[]),
    ]
    .map(|color| gradient::RawStop {
        position: None,
        hint: None,
        color,
    });
    let stops = gradient::try_polar_resolved_stops(
        gradient::fixed_up_stops(&raw, &linear.interpolation).0,
        &linear.interpolation,
        None,
    )
    .expect("no budget");
    assert_eq!(stops.len(), 4);
    let (before, after) = (stops[1].1.components, stops[2].1.components);
    assert_eq!((stops[1].0, stops[2].0), (0.5, 0.5));
    assert!(
        (before[0] - 50.0).abs() < 0.1 && before[3] == 1.0,
        "{before:?}"
    );
    assert!(
        (after[0] - 80.0).abs() < 0.1 && after[3] == 0.5,
        "{after:?}"
    );
    assert!((before[2] - 200.0).abs() < 1.0 && (after[2] - 200.0).abs() < 1.0);
}
#[test]
fn zz_probe() {
    for stops in [
        "to right in lch, lch(50% 100 40), 30%, white",
        "to right in lch, lch(50% 100 40), 30%, lch(100% 0.5 40)",
        "to right in srgb, red, 30%, white",
    ] {
        let rgba = raster_layer(
            &format!("background-image: linear-gradient({stops})"),
            200,
            1,
        );
        let px: Vec<_> = [0usize, 5, 50, 100, 150, 198]
            .iter()
            .map(|&x| (rgba[x * 4], rgba[x * 4 + 1], rgba[x * 4 + 2]))
            .collect();
        eprintln!("{stops} {px:?}");
    }
}

#[test]
fn a_too_short_polar_period_averages_the_authored_stops() {
    // A stop split in two for its two neighbors' hues would count as one
    // more pair of the average. With every stop inside the gamut the
    // average does not depend on the interpolation space.
    let raster = |space: &str| {
        raster_layer(
            &format!(
                "background-image: repeating-linear-gradient(to right in {space}, \
                 red 0px, black 0px, blue 0px)"
            ),
            20,
            20,
        )
    };
    let (got, want) = (raster("lch"), raster("lab"));
    assert_eq!(pixel(&got, 20, 10, 10), pixel(&want, 20, 10, 10));
}

#[test]
fn a_radial_gradient_too_large_for_the_renderer_takes_the_color_at_the_tile_center() {
    // The tile sits just past the closest corner, where a repeating ramp
    // starts over and a padded one has reached its last color.
    let repeating = raster_layer(
        "background-image: repeating-radial-gradient(closest-corner circle at 1e10% 1e10%, red, blue)",
        20,
        20,
    );
    assert_eq!(pixel(&repeating, 20, 1, 1), RED);
    assert_eq!(pixel(&repeating, 20, 18, 18), RED);
    let padded = raster_layer(
        "background-image: radial-gradient(closest-corner circle at 1e10% 50%, red, blue)",
        20,
        20,
    );
    assert_eq!(pixel(&padded, 20, 1, 1), BLUE);
    assert_eq!(pixel(&padded, 20, 18, 18), BLUE);
    // The ellipse through the corner is sqrt(2) times as wide as the tile is
    // far from its center, so the tile shows the color 1/sqrt(2) of the way.
    let ellipse = raster_layer(
        "background-image: radial-gradient(closest-corner ellipse at 1e10% 50%, red, blue)",
        20,
        20,
    );
    assert_eq!(pixel(&ellipse, 20, 1, 1), pixel(&ellipse, 20, 18, 18));
    assert_eq!(pixel(&ellipse, 20, 1, 1), [75, 0, 180, 255]);
}

#[test]
fn a_radial_gradient_with_a_huge_ring_keeps_the_stops_inside_the_tile() {
    // The ray ends 2e7px out, past what the renderer holds, but the first
    // two stops still make a small disc around the near center.
    let layer = raster_layer(
        "background-image: radial-gradient(circle 2e7px at 10px 10px, red 5px, blue 6px, blue)",
        20,
        20,
    );
    assert_eq!(pixel(&layer, 20, 10, 10), RED);
    assert_eq!(pixel(&layer, 20, 1, 1), BLUE);
    assert_eq!(pixel(&layer, 20, 18, 18), BLUE);
}

#[test]
fn a_radial_gradient_too_thin_for_the_renderer_takes_one_color() {
    // Even the distances inside the tile overflow so flat an ellipse, so
    // the tile takes the color half way through what it shows.
    let layer = raster_layer(
        "background-image: radial-gradient(1e9px 1px at 10px 10px, red, blue)",
        20,
        20,
    );
    assert_eq!(pixel(&layer, 20, 1, 1), pixel(&layer, 20, 18, 18));
    assert_eq!(pixel(&layer, 20, 1, 1), pixel(&layer, 20, 10, 10));
    let repeating = raster_layer(
        "background-image: repeating-radial-gradient(1e9px 1px at 10px 10px, red, blue)",
        20,
        20,
    );
    assert_eq!(pixel(&repeating, 20, 1, 1), pixel(&repeating, 20, 18, 18));
}

#[test]
fn a_repeating_radial_gradient_centered_far_away_keeps_its_stripes() {
    // The center is 2e9px to the right, a whole number of 10px periods from
    // the tile's left edge, so the rings run as vertical stripes: blue in
    // the 5px just left of each period boundary, red in the 5px before.
    let layer = raster_layer(
        "background-image: repeating-radial-gradient(circle at 1e10% 50%, red 0, red 5px, blue 5px, blue 10px)",
        20,
        20,
    );
    assert_eq!(pixel(&layer, 20, 2, 10), BLUE);
    assert_eq!(pixel(&layer, 20, 7, 10), RED);
    assert_eq!(pixel(&layer, 20, 12, 10), BLUE);
    assert_eq!(pixel(&layer, 20, 17, 1), RED);
}

#[test]
fn a_repeating_radial_gradient_finer_than_a_pixel_far_away_takes_its_average() {
    // Twenty 0.05px rings per pixel blend into their average color.
    let layer = raster_layer(
        "background-image: repeating-radial-gradient(circle at 1e10% 50%, red 0, red 0.025px, blue 0.025px, blue 0.05px)",
        20,
        20,
    );
    assert_eq!(pixel(&layer, 20, 1, 1), pixel(&layer, 20, 18, 18));
    let [r, g, b, a] = pixel(&layer, 20, 9, 9);
    assert!(
        r.abs_diff(b) <= 2 && g == 0 && a == 255,
        "{:?}",
        [r, g, b, a]
    );
}
