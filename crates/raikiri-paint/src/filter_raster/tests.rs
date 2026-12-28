use super::*;
use anyrender::PaintScene;
use anyrender::filters::FilterEffect;
use peniko::color::{AlphaColor, Srgb};

/// A `width` by `height` image, transparent but for an opaque `color` in
/// the rectangle `x0..x1` by `y0..y1`.
fn image_with(width: usize, height: usize, area: (usize, usize, usize, usize)) -> FilterImage {
    let (x0, y0, x1, y1) = area;
    let mut pixels = vec![[0.0; 4]; width * height];
    for y in y0..y1 {
        for x in x0..x1 {
            pixels[y * width + x] = [1.0, 0.0, 0.0, 1.0];
        }
    }
    FilterImage {
        width,
        height,
        pixels,
    }
}

fn filtered(mut image: FilterImage, effects: Vec<FilterEffect>, transform: Affine) -> FilterImage {
    let filter = Filter::linear_list(effects.into_iter());
    assert!(runs_filter(&filter));
    apply_filter(&mut image, &filter, transform);
    image
}

fn close(actual: [f32; 4], expected: [f32; 4]) -> bool {
    actual
        .iter()
        .zip(expected)
        .all(|(a, e)| (a - e).abs() < 1.0 / 255.0)
}

#[test]
fn the_color_functions_change_each_pixel_on_its_own() {
    let red = || image_with(2, 1, (0, 0, 1, 1));
    let at = |image: &FilterImage| image.pixels[0];
    let invert = filtered(red(), vec![FilterEffect::invert(1.0)], Affine::IDENTITY);
    assert!(
        close(at(&invert), [0.0, 1.0, 1.0, 1.0]),
        "{:?}",
        at(&invert)
    );
    // A transparent pixel stays transparent.
    assert_eq!(invert.pixels[1], [0.0; 4]);
    let gray = filtered(red(), vec![FilterEffect::grayscale(1.0)], Affine::IDENTITY);
    assert!(close(at(&gray), [0.2126, 0.2126, 0.2126, 1.0]) || at(&gray)[0] == at(&gray)[1]);
    let half = filtered(red(), vec![FilterEffect::opacity(0.5)], Affine::IDENTITY);
    assert!(close(at(&half), [0.5, 0.0, 0.0, 0.5]), "{:?}", at(&half));
    let dark = filtered(red(), vec![FilterEffect::brightness(0.5)], Affine::IDENTITY);
    assert!(close(at(&dark), [0.5, 0.0, 0.0, 1.0]), "{:?}", at(&dark));
    let flat = filtered(red(), vec![FilterEffect::contrast(0.0)], Affine::IDENTITY);
    assert!(close(at(&flat), [0.5, 0.5, 0.5, 1.0]), "{:?}", at(&flat));
    // Functions apply in order: inverted, then half transparent.
    let both = filtered(
        red(),
        vec![FilterEffect::invert(1.0), FilterEffect::opacity(0.5)],
        Affine::IDENTITY,
    );
    assert!(close(at(&both), [0.0, 0.5, 0.5, 0.5]), "{:?}", at(&both));
}

#[test]
fn the_transfer_functions_follow_their_definitions() {
    use anyrender::filters::component_transfer::{GammaTransferFunction, TransferFunction};
    assert_eq!(transfer_value(&TransferFunction::Identity, 0.3), 0.3);
    let table = TransferFunction::Table([0.0, 1.0, 0.0].into_iter().collect());
    assert!((transfer_value(&table, 0.25) - 0.5).abs() < 1e-6);
    assert!((transfer_value(&table, 1.0) - 0.0).abs() < 1e-6);
    let single = TransferFunction::Table([0.7].into_iter().collect());
    assert_eq!(transfer_value(&single, 0.2), 0.7);
    let empty = TransferFunction::Table(Default::default());
    assert_eq!(transfer_value(&empty, 0.2), 0.2);
    let steps = TransferFunction::Discrete(vec![0.1, 0.9]);
    assert_eq!(transfer_value(&steps, 0.4), 0.1);
    assert_eq!(transfer_value(&steps, 1.0), 0.9);
    assert_eq!(
        transfer_value(&TransferFunction::Discrete(vec![]), 0.4),
        0.4
    );
    let gamma = TransferFunction::Gamma(GammaTransferFunction {
        amplitude: 2.0,
        exponent: 2.0,
        offset: 0.1,
    });
    assert!((transfer_value(&gamma, 0.5) - 0.6).abs() < 1e-6);
}

#[test]
fn a_blur_spreads_the_color_and_keeps_its_total() {
    for deviation in [1.0, 4.0, 5.0] {
        let image = filtered(
            image_with(64, 64, (24, 24, 40, 40)),
            vec![FilterEffect::blur(deviation)],
            Affine::IDENTITY,
        );
        let total: f32 = image.pixels.iter().map(|p| p[3]).sum();
        assert!((total - 256.0).abs() < 1.0, "{deviation}: {total}");
        // The center stays nearly opaque, and the color reaches past the
        // edge of the square.
        assert!(image.pixels[32 * 64 + 32][3] > 0.8, "{deviation}");
        assert!(image.pixels[32 * 64 + 22][3] > 0.0, "{deviation}");
        // The blur is symmetric.
        let (left, right) = (image.pixels[32 * 64 + 20][3], image.pixels[32 * 64 + 43][3]);
        assert!((left - right).abs() < 0.02, "{deviation}: {left} {right}");
    }
}

#[test]
fn the_blur_scales_with_the_transform() {
    let unscaled = filtered(
        image_with(64, 64, (24, 24, 40, 40)),
        vec![FilterEffect::blur(2.0)],
        Affine::IDENTITY,
    );
    let scaled = filtered(
        image_with(64, 64, (24, 24, 40, 40)),
        vec![FilterEffect::blur(1.0)],
        Affine::scale(2.0),
    );
    assert_eq!(unscaled.pixels, scaled.pixels);
}

#[test]
fn a_drop_shadow_paints_the_moved_shape_in_its_color_under_the_image() {
    let green = AlphaColor::<Srgb>::new([0.0, 1.0, 0.0, 1.0]);
    let image = filtered(
        image_with(8, 8, (0, 0, 2, 2)),
        vec![FilterEffect::drop_shadow(3.0, 4.0, 0.0, green)],
        Affine::IDENTITY,
    );
    assert_eq!(image.pixels[0], [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(image.pixels[4 * 8 + 3], [0.0, 1.0, 0.0, 1.0]);
    assert_eq!(image.pixels[4 * 8 + 5], [0.0; 4]);
    // Through a transform, the offset is scaled too.
    let image = filtered(
        image_with(8, 8, (0, 0, 1, 1)),
        vec![FilterEffect::drop_shadow(1.0, 1.0, 0.0, green)],
        Affine::scale(3.0),
    );
    assert_eq!(image.pixels[3 * 8 + 3], [0.0, 1.0, 0.0, 1.0]);
}

#[test]
fn an_offset_and_a_flood_cover_the_image() {
    let moved = filtered(
        image_with(4, 4, (0, 0, 1, 1)),
        vec![FilterEffect::Offset(Vec2::new(2.0, 1.0))],
        Affine::IDENTITY,
    );
    assert_eq!(moved.pixels[4 + 2], [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(moved.pixels[0], [0.0; 4]);
    let flooded = filtered(
        image_with(2, 2, (0, 0, 0, 0)),
        vec![FilterEffect::Flood(AlphaColor::new([0.0, 0.0, 1.0, 0.5]))],
        Affine::IDENTITY,
    );
    assert!(flooded.pixels.iter().all(|&p| p == [0.0, 0.0, 0.5, 0.5]));
}

#[test]
fn only_chains_of_known_effects_run_here() {
    assert!(!runs_filter(&Filter::empty()));
    let mut graph = Filter::empty();
    let first = graph.add(FilterEffect::blur(1.0), FilterInputs::NONE);
    graph.add(
        FilterEffect::blur(1.0),
        FilterInputs::dual(
            FilterInput::Result(first),
            FilterInput::Source(anyrender::filters::FilterSource::SourceAlpha),
        ),
    );
    assert!(!runs_filter(&graph));
    let morphology = FilterEffect::Morphology(anyrender::filters::morphology::MorphologyFilter {
        operator: anyrender::filters::morphology::MorphologyOperator::Dilate,
        radius: 1.0,
    });
    assert!(!runs_filter(&Filter::single(morphology)));
    for mut mirrored in [
        FilterEffect::blur(1.0),
        FilterEffect::drop_shadow(1.0, 1.0, 1.0, AlphaColor::new([0.0, 0.0, 0.0, 1.0])),
    ] {
        match &mut mirrored {
            FilterEffect::GaussianBlur(blur) => blur.edge_mode = EdgeMode::Mirror,
            FilterEffect::DropShadow(shadow) => shadow.edge_mode = EdgeMode::Mirror,
            _ => {}
        }
        assert!(!runs_filter(&Filter::single(mirrored)));
    }
}

#[test]
fn the_image_reaches_as_far_as_the_effects_move_color() {
    let filter = Filter::linear_list(
        [
            FilterEffect::blur(2.0),
            FilterEffect::Offset(Vec2::new(-5.0, 1.0)),
        ]
        .into_iter(),
    );
    let page = Rect::new(0.0, 0.0, 100.0, 100.0);
    // What was drawn, as far as the effects move it: 6 + 5 units, twice.
    let area = device_area(
        page,
        Affine::scale(2.0),
        &filter,
        Rect::new(20.0, 20.0, 40.0, 40.0),
    );
    assert_eq!(area, Rect::new(-2.0, -2.0, 62.0, 62.0));
    // Within the clip and its reach.
    let area = device_area(
        page,
        Affine::scale(2.0),
        &filter,
        Rect::new(-500.0, 20.0, 40.0, 40.0),
    );
    assert_eq!(area.x0, -22.0);
    // A drop shadow reaches by its blur and the larger of its offsets.
    let shadow = Filter::single(FilterEffect::drop_shadow(
        -4.0,
        2.0,
        1.0,
        AlphaColor::new([0.0, 0.0, 0.0, 1.0]),
    ));
    assert_eq!(device_reach(&shadow, Affine::scale(2.0)), 14.0);
    // A flood covers its whole layer.
    let flood = Filter::single(FilterEffect::Flood(AlphaColor::new([0.0, 0.0, 0.0, 1.0])));
    assert_eq!(
        device_area(page, Affine::IDENTITY, &flood, Rect::ZERO),
        page
    );
}

#[test]
fn only_filters_that_lift_transparency_paint_from_nothing() {
    use anyrender::filters::color_transformation::ColorMatrix;
    assert!(!paints_from_nothing(&Filter::linear_list(
        [
            FilterEffect::invert(1.0),
            FilterEffect::opacity(0.5),
            FilterEffect::contrast(2.0),
            FilterEffect::sepia(1.0),
        ]
        .into_iter()
    )));
    let mut lift = [0.0; 20];
    lift[19] = 1.0;
    assert!(paints_from_nothing(&Filter::single(
        FilterEffect::ColorMatrix(ColorMatrix(lift))
    )));
    let mut transfer =
        anyrender::filters::component_transfer::ComponentTransferFilter::opacity(1.0);
    transfer.alpha_function = anyrender::filters::component_transfer::TransferFunction::Table(
        [0.5, 1.0].into_iter().collect(),
    );
    assert!(paints_from_nothing(&Filter::single(
        FilterEffect::ComponentTransfer(transfer)
    )));
}

#[test]
fn the_drawn_bounds_cover_every_command_and_nested_filters() {
    use anyrender::PaintScene;
    let mut scene = anyrender::Scene::new();
    assert_eq!(drawn_bounds(&scene), Rect::ZERO);
    let black = peniko::Color::BLACK;
    scene.fill(
        peniko::Fill::NonZero,
        Affine::translate((10.0, 0.0)),
        black,
        None,
        &Rect::new(0.0, 0.0, 5.0, 5.0),
    );
    assert_eq!(drawn_bounds(&scene), Rect::new(10.0, 0.0, 15.0, 5.0));
    // A fill without area draws nothing, wherever it lies.
    scene.fill(
        peniko::Fill::NonZero,
        Affine::translate((-50.0, -50.0)),
        black,
        None,
        &Rect::ZERO,
    );
    assert_eq!(drawn_bounds(&scene), Rect::new(10.0, 0.0, 15.0, 5.0));
    scene.stroke(
        &kurbo::Stroke::new(2.0),
        Affine::IDENTITY,
        black,
        None,
        &Rect::new(0.0, 0.0, 5.0, 5.0),
    );
    assert!(drawn_bounds(&scene).x0 < 0.0);
    scene.push_layer(
        peniko::BlendMode::default(),
        1.0,
        Affine::IDENTITY,
        &Rect::new(0.0, 0.0, 100.0, 100.0),
        Some(std::sync::Arc::new(Filter::single(FilterEffect::blur(
            10.0,
        )))),
        None,
    );
    scene.push_clip_layer(Affine::IDENTITY, &Rect::new(0.0, 0.0, 100.0, 100.0));
    scene.draw_box_shadow(
        Affine::IDENTITY,
        Rect::new(50.0, 50.0, 60.0, 60.0),
        black,
        0.0,
        2.0,
    );
    scene.pop_layer();
    scene.pop_layer();
    // The shadow's blur and the layer's blur add up.
    assert_eq!(drawn_bounds(&scene).x1, 60.0 + 6.0 + 30.0);
    // A fill with no finite bounds adds nothing.
    scene.fill(
        peniko::Fill::NonZero,
        Affine::IDENTITY,
        black,
        None,
        &Rect::new(0.0, 0.0, f64::INFINITY, 1.0),
    );
    assert_eq!(drawn_bounds(&scene).x1, 96.0);
    // A nested flood covers its clip with nothing drawn in it.
    scene.push_layer(
        peniko::BlendMode::default(),
        1.0,
        Affine::translate((100.0, 0.0)),
        &Rect::new(0.0, 0.0, 50.0, 20.0),
        Some(std::sync::Arc::new(Filter::single(FilterEffect::Flood(
            AlphaColor::new([0.0, 0.0, 0.0, 1.0]),
        )))),
        None,
    );
    scene.pop_layer();
    assert_eq!(drawn_bounds(&scene).x1, 150.0);
}

#[test]
fn a_backdrop_filter_layer_covers_its_clip() {
    let mut scene = anyrender::Scene::new();
    scene.fill(
        peniko::Fill::NonZero,
        Affine::IDENTITY,
        AlphaColor::new([1.0, 0.0, 0.0, 1.0]),
        None,
        &Rect::new(0.0, 0.0, 5.0, 5.0),
    );
    // The filtered backdrop is drawn within the clip of the empty layer.
    scene.push_layer(
        peniko::BlendMode::default(),
        1.0,
        Affine::translate((10.0, 0.0)),
        &Rect::new(0.0, 0.0, 50.0, 20.0),
        None,
        Some(std::sync::Arc::new(Filter::single(FilterEffect::Flood(
            AlphaColor::new([0.0, 0.0, 0.0, 1.0]),
        )))),
    );
    scene.pop_layer();
    assert_eq!(drawn_bounds(&scene), Rect::new(0.0, 0.0, 60.0, 20.0));
}

#[test]
fn a_fraction_of_a_pixel_spreads_the_shift() {
    let moved = filtered(
        image_with(4, 1, (0, 0, 1, 1)),
        vec![FilterEffect::Offset(Vec2::new(1.25, 0.0))],
        Affine::IDENTITY,
    );
    assert!(
        close(moved.pixels[1], [0.75, 0.0, 0.0, 0.75]),
        "{:?}",
        moved.pixels
    );
    assert!(
        close(moved.pixels[2], [0.25, 0.0, 0.0, 0.25]),
        "{:?}",
        moved.pixels
    );
}

#[test]
fn a_rotated_blur_spreads_along_the_device_axes() {
    // A quarter turn that stretches the element's x axis twice: on the
    // device, the stretched axis is vertical.
    let transform = Affine::new([0.0, 2.0, -1.0, 0.0, 0.0, 0.0]);
    let blurred = filtered(
        image_with(41, 41, (20, 20, 21, 21)),
        vec![FilterEffect::blur(3.0)],
        transform,
    );
    let along = |dx: usize, dy: usize| blurred.pixels[(20 + dy) * 41 + 20 + dx][3];
    assert!(along(0, 6) > along(6, 0), "{} {}", along(0, 6), along(6, 0));
}

#[test]
fn the_image_round_trips_through_premultiplied_bytes() {
    let bytes = [255, 0, 0, 255, 64, 32, 0, 128, 0, 0, 0, 0];
    let image = FilterImage::from_premultiplied(&bytes, 3, 1);
    assert_eq!(image.to_premultiplied(), bytes);
}

#[test]
fn a_layer_that_turns_its_axes_is_filtered_in_its_own_space() {
    let mirrored = Affine::scale_non_uniform(-2.0, 3.0);
    assert_eq!(filter_space(mirrored), mirrored);
    let turned = Affine::translate((5.0, 5.0))
        * Affine::rotate(std::f64::consts::FRAC_PI_2)
        * Affine::scale_non_uniform(4.0, 2.0);
    let space = filter_space(turned).as_coeffs();
    for (value, expected) in space.iter().zip([4.0, 0.0, 0.0, 2.0, 0.0, 0.0]) {
        assert!((value - expected).abs() < 1e-9, "{space:?}");
    }
}

#[test]
fn a_turned_offset_reaches_along_the_device_axes() {
    let shadow = Filter::single(FilterEffect::drop_shadow(
        20.0,
        20.0,
        0.0,
        AlphaColor::new([0.0, 0.0, 0.0, 1.0]),
    ));
    let turned = Affine::rotate(std::f64::consts::FRAC_PI_4);
    assert!((device_reach(&shadow, turned) - 800f64.sqrt()).abs() < 1e-9);
    let offset = Filter::single(FilterEffect::Offset(Vec2::new(0.0, 3.0)));
    assert!(
        (device_reach(&offset, Affine::rotate(std::f64::consts::FRAC_PI_2)) - 3.0).abs() < 1e-9
    );
}
