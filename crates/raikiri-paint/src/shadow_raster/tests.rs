use super::*;
use anyrender::Scene;
use anyrender::recording::RenderCommand;
use anyrender_vello_cpu::VelloCpuImageRenderer;

const GREY: Color = Color::from_rgba8(20, 30, 40, 200);

/// Rasterize a 200x160 scene drawn by `draw`, as premultiplied RGBA.
fn raster(draw: impl FnOnce(&mut anyrender_vello_cpu::VelloCpuScenePainter)) -> Vec<u8> {
    anyrender::render_to_buffer::<VelloCpuImageRenderer, _>(draw, 200, 160)
}

fn largest_difference(a: &[u8], b: &[u8]) -> u8 {
    a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap()
}

fn shadow_commands(draw: impl FnOnce(&mut ShadowImageScene<'_, Scene>)) -> Vec<RenderCommand> {
    let mut scene = Scene::new();
    draw(&mut ShadowImageScene::new(&mut scene));
    scene.commands
}

#[test]
fn image_shadow_matches_the_analytic_shadow() {
    for (rect, radius, std_dev) in [
        (Rect::new(40.0, 30.0, 150.0, 110.0), 0.0, 10.0),
        (Rect::new(40.0, 30.0, 150.0, 110.0), 16.0, 6.0),
        // A square smaller than its blur.
        (Rect::new(80.0, 60.0, 100.0, 80.0), 4.0, 12.0),
        // Half-pixel edges give a grid that is not symmetric about the
        // rectangle's center lines.
        (Rect::new(40.5, 30.0, 150.0, 110.5), 8.0, 5.0),
        // A box hundreds of blurs wide, whose erf inputs reach far past the
        // range where the approximation stays finite.
        (Rect::new(-1900.0, 60.0, 2100.0, 100.0), 0.0, 2.0),
    ] {
        let analytic = raster(|scene| {
            scene.draw_box_shadow(Affine::IDENTITY, rect, GREY, radius, std_dev);
        });
        let image = raster(|scene| {
            ShadowImageScene::new(scene).draw_box_shadow(
                Affine::IDENTITY,
                rect,
                GREY,
                radius,
                std_dev,
            );
        });
        assert!(
            image.iter().any(|channel| *channel != 0),
            "the image shadow paints {rect:?}"
        );
        let difference = largest_difference(&analytic, &image);
        assert!(
            difference <= 3,
            "{rect:?} radius {radius} std_dev {std_dev}: channels differ by {difference}"
        );
    }
}

#[test]
fn image_shadow_matches_through_a_rotation_and_scale() {
    let rect = Rect::new(-40.0, -25.0, 40.0, 25.0);
    let transform = Affine::translate((100.0, 80.0)) * Affine::rotate(0.3) * Affine::scale(1.3);
    let analytic = raster(|scene| {
        scene.draw_box_shadow(transform, rect, GREY, 10.0, 8.0);
    });
    let image = raster(|scene| {
        ShadowImageScene::new(scene).draw_box_shadow(transform, rect, GREY, 10.0, 8.0);
    });
    let difference = largest_difference(&analytic, &image);
    assert!(difference <= 6, "channels differ by {difference}");
}

/// The image pixels and the image-to-device transform of the first image
/// fill among `commands`.
fn first_image(commands: &[RenderCommand]) -> (&peniko::ImageBrush, Affine) {
    commands
        .iter()
        .find_map(|command| match command {
            RenderCommand::Fill(fill) => match &fill.brush {
                anyrender::Paint::Image(image) => Some((
                    image,
                    fill.transform * fill.brush_transform.unwrap_or_default(),
                )),
                _ => None,
            },
            _ => None,
        })
        .expect("an image fill")
}

#[test]
fn blurred_shadow_is_drawn_from_image_corners_and_edge_gradients() {
    let rect = Rect::new(10.0, 20.0, 110.0, 70.0);
    let commands = shadow_commands(|scene| {
        scene.draw_box_shadow(Affine::IDENTITY, rect, GREY, 4.0, 8.0);
    });
    let place =
        Affine::translate((10.0, 20.0)) * Affine::scale(2.0) * Affine::translate((-11.0, -11.0));
    let mut images = 0;
    let mut gradients = 0;
    let mut covered = 0.0;
    for command in &commands {
        let RenderCommand::Fill(fill) = command else {
            panic!("only fills, got {command:?}");
        };
        // Each piece is a device rectangle painted through the image's
        // placement.
        assert_eq!(fill.transform, Affine::IDENTITY);
        assert_eq!(fill.brush_transform, Some(place));
        match &fill.brush {
            anyrender::Paint::Image(_) => images += 1,
            anyrender::Paint::Gradient(_) => gradients += 1,
            brush => panic!("an image or gradient brush, got {brush:?}"),
        }
        covered += kurbo::Shape::area(&fill.shape).abs();
    }
    // The four corners in one image fill; the middle band in two gradient
    // fills, one per edge, and the bands above and below it in one each.
    assert_eq!((images, gradients), (1, 4));
    let (image, _) = first_image(&commands);
    // Four samples per standard deviation halve the resolution: 50x25
    // pixels, 2.5 standard deviations and one transparent pixel past each
    // side.
    assert_eq!((image.image.width, image.image.height), (72, 47));
    // The pieces tile the image's placement without overlapping.
    assert!((covered - 144.0 * 94.0).abs() < 1e-6, "{covered}");
    // The pixel outside the painted extent is transparent.
    let pixels = image.image.data.data();
    assert_eq!(pixels[3], 0);
    let center = (23 * 72 + 36) * 4;
    assert_eq!(&pixels[center..center + 3], &[20, 30, 40]);
    assert!(pixels[center + 3] > 190, "the center is nearly opaque");
}

/// Rasterize the shadow image of `rect` placed by `transform` as one image
/// fill, the way it is drawn when it cannot be cut into pieces.
fn whole_image_raster(transform: Affine, rect: Rect, radius: f64, std_dev: f64) -> Vec<u8> {
    let resolution = image_resolution(transform).min(SAMPLES_PER_STD_DEV / std_dev);
    let shape = ShadowShape {
        width: (rect.width() * resolution) as f32,
        height: (rect.height() * resolution) as f32,
        radius: (radius * resolution) as f32,
        std_dev: (std_dev * resolution) as f32,
    };
    let shadow = shadow_brush(shape, GREY.to_rgba8().to_u8_array()).expect("an image");
    let (width, height) = shape.image_size();
    let place = transform
        * Affine::translate((rect.x0, rect.y0))
        * Affine::scale(resolution.recip())
        * Affine::translate((-shape.margin(), -shape.margin()));
    raster(|scene| {
        scene.fill(
            Fill::NonZero,
            place,
            shadow.brush.as_ref(),
            None,
            &Rect::new(0.0, 0.0, f64::from(width), f64::from(height)),
        );
    })
}

#[test]
fn pieces_draw_what_the_whole_image_draws() {
    for (transform, rect, radius, std_dev) in [
        (
            Affine::IDENTITY,
            Rect::new(30.0, 25.0, 170.0, 125.0),
            12.0,
            8.0,
        ),
        // Fractional placement and a scale between the image's steps.
        (
            Affine::translate((3.3, 1.7)) * Affine::scale(1.3),
            Rect::new(20.0, 15.0, 120.0, 90.0),
            8.0,
            6.0,
        ),
        // A mirrored placement.
        (
            Affine::translate((200.0, 0.0)) * Affine::scale_non_uniform(-1.0, 1.0),
            Rect::new(30.0, 25.0, 170.0, 125.0),
            0.0,
            10.0,
        ),
        // A box hundreds of image pixels long with a sharp blur: its edges'
        // gradients must stay as fine as the image.
        (
            Affine::IDENTITY,
            Rect::new(-800.0, 60.0, 180.0, 100.0),
            0.0,
            2.5,
        ),
        (
            Affine::IDENTITY,
            Rect::new(20.0, 60.0, 1000.0, 100.0),
            0.0,
            2.5,
        ),
        (
            Affine::IDENTITY,
            Rect::new(60.0, -700.0, 110.0, 140.0),
            3.0,
            2.5,
        ),
    ] {
        let commands = shadow_commands(|scene| {
            scene.draw_box_shadow(transform, rect, GREY, radius, std_dev);
        });
        assert_eq!(commands.len(), 5, "{rect:?} is drawn in pieces");
        let whole = whole_image_raster(transform, rect, radius, std_dev);
        let pieces = raster(|scene| {
            ShadowImageScene::new(scene).draw_box_shadow(transform, rect, GREY, radius, std_dev);
        });
        // The gradients interpolate between the same samples the image's
        // filter does, at their own precision: the pieces stay within the
        // bound the whole image keeps to the blur model.
        let analytic = raster(|scene| {
            scene.draw_box_shadow(transform, rect, GREY, radius, std_dev);
        });
        let from_whole = largest_difference(&analytic, &whole);
        let from_pieces = largest_difference(&analytic, &pieces);
        assert!(
            from_whole <= 3 && from_pieces <= 3 && largest_difference(&whole, &pieces) <= 3,
            "{rect:?} {transform:?}: {from_pieces} from the model, the whole image {from_whole}"
        );
    }
}

#[test]
fn rotated_or_thin_shadows_are_drawn_as_one_image_fill() {
    for (transform, rect) in [
        // A rotation would leave the pieces' seams between device pixels.
        (
            Affine::translate((100.0, 80.0)) * Affine::rotate(0.3),
            Rect::new(-40.0, -25.0, 40.0, 25.0),
        ),
        // Scaled down, the repeated rows cover no whole device pixel.
        (Affine::scale(0.3), Rect::new(0.0, 0.0, 40.0, 40.0)),
    ] {
        let commands = shadow_commands(|scene| {
            scene.draw_box_shadow(transform, rect, GREY, 0.0, 8.0);
        });
        let [RenderCommand::Fill(fill)] = commands.as_slice() else {
            panic!("{rect:?}: one fill, got {commands:?}");
        };
        assert!(matches!(fill.brush, anyrender::Paint::Image(_)));
        assert_eq!(fill.brush_transform, None);
    }
    // The scaled-down shadow's image does repeat rows: drawn larger, it is
    // cut into pieces.
    let shape = ShadowShape {
        width: 20.0,
        height: 20.0,
        radius: 0.0,
        std_dev: 4.0,
    };
    let shadow = shadow_brush(shape, GREY.to_rgba8().to_u8_array()).expect("an image");
    assert!(shadow.slices.is_some());
}

#[test]
fn faint_or_invalid_shadows_stay_analytic() {
    let rect = Rect::new(10.0, 20.0, 110.0, 70.0);
    for (rect, radius, std_dev, transform) in [
        // Too sharp to be worth an image.
        (rect, 0.0, 1.0, Affine::IDENTITY),
        // Sharp once scaled down.
        (rect, 0.0, 3.0, Affine::scale(0.5)),
        (
            Rect::new(10.0, 20.0, 10.0, 70.0),
            0.0,
            8.0,
            Affine::IDENTITY,
        ),
        (rect, f64::NAN, 8.0, Affine::IDENTITY),
        (
            Rect::new(0.0, 0.0, f64::INFINITY, 10.0),
            0.0,
            8.0,
            Affine::IDENTITY,
        ),
        // Larger than an image is kept for.
        (
            Rect::new(0.0, 0.0, 9000.0, 9000.0),
            0.0,
            8.0,
            Affine::IDENTITY,
        ),
        // Longer than an image side may be.
        (
            Rect::new(0.0, 0.0, 80000.0, 20.0),
            0.0,
            4.0,
            Affine::IDENTITY,
        ),
    ] {
        let commands = shadow_commands(|scene| {
            scene.draw_box_shadow(transform, rect, GREY, radius, std_dev);
        });
        assert!(
            matches!(commands.as_slice(), [RenderCommand::BoxShadow(_)]),
            "{rect:?} {std_dev} keeps the analytic command: {commands:?}"
        );
    }
}

#[test]
fn magnified_shadow_is_rasterized_at_the_device_resolution() {
    let rect = Rect::new(0.0, 0.0, 40.0, 20.0);
    let commands = shadow_commands(|scene| {
        scene.draw_box_shadow(Affine::scale(1.8), rect, GREY, 0.0, 1.5);
    });
    let (image, placed) = first_image(&commands);
    // The scale rounds up to 2: 80x40 pixels, an 8 pixel extent and one
    // transparent pixel past each side.
    assert_eq!((image.image.width, image.image.height), (98, 58));
    let expected = Affine::scale(1.8) * Affine::scale(0.5) * Affine::translate((-9.0, -9.0));
    assert!(
        placed
            .as_coeffs()
            .iter()
            .zip(expected.as_coeffs())
            .all(|(a, b)| (a - b).abs() < 1e-9),
        "{placed:?}"
    );
}

#[test]
fn the_same_shadow_reuses_its_image() {
    let image_id = |rect: Rect, color: Color| {
        let commands = shadow_commands(|scene| {
            scene.draw_box_shadow(Affine::IDENTITY, rect, color, 3.0, 7.0);
        });
        let [RenderCommand::Fill(fill)] = commands.as_slice() else {
            panic!("one fill");
        };
        let anyrender::Paint::Image(image) = &fill.brush else {
            panic!("an image brush");
        };
        image.image.data.id()
    };
    let first = image_id(Rect::new(0.0, 0.0, 30.0, 30.0), GREY);
    // Moving the shadow keeps its image; a new color makes another.
    assert_eq!(image_id(Rect::new(50.0, 7.0, 80.0, 37.0), GREY), first);
    assert_ne!(
        image_id(
            Rect::new(0.0, 0.0, 30.0, 30.0),
            Color::from_rgba8(1, 2, 3, 255)
        ),
        first
    );
}

#[test]
fn the_cache_starts_over_once_it_is_full() {
    // About 3.5 MiB of pixels each: 18 of them pass the bound.
    let shape = |index: u32| ShadowShape {
        width: 900.0 + index as f32,
        height: 900.0,
        radius: 0.0,
        std_dev: 3.0,
    };
    for index in 0..20 {
        shadow_brush(shape(index), [0, 0, 0, 255]).expect("the shadow fits an image");
        let bytes = SHADOW_CACHE.with_borrow(|cache| cache.bytes);
        assert!(bytes <= CACHE_BYTES, "{bytes} bytes kept");
    }
    let kept = SHADOW_CACHE.with_borrow(|cache| cache.images.len());
    assert!(kept < 20, "{kept} images kept");
}

#[test]
fn other_commands_pass_through_unchanged() {
    let mut source = Scene::new();
    let clip = Rect::new(0.0, 0.0, 50.0, 40.0);
    source.push_layer(
        BlendMode::default(),
        0.5,
        Affine::translate((1.0, 2.0)),
        &clip,
        None,
        None,
    );
    source.push_clip_layer(Affine::scale(2.0), &clip);
    source.stroke(
        &Stroke::new(2.0),
        Affine::IDENTITY,
        GREY,
        Some(Affine::translate((3.0, 0.0))),
        &clip,
    );
    source.fill(Fill::EvenOdd, Affine::IDENTITY, GREY, None, &clip);
    let font = FontData::new(peniko::Blob::from(vec![0_u8; 4]), 0);
    source.draw_glyphs(
        &font,
        12.0,
        false,
        &[],
        Vec2::ZERO,
        Fill::NonZero,
        GREY,
        1.0,
        Affine::translate((4.0, 5.0)),
        None,
        [Glyph {
            id: 7,
            x: 1.0,
            y: 2.0,
        }]
        .into_iter(),
    );
    source.draw_box_shadow(Affine::IDENTITY, clip, GREY, 0.0, 0.5);
    source.pop_layer();
    source.pop_layer();

    let mut target = Scene::new();
    ShadowImageScene::new(&mut target).append_scene(source.clone(), Affine::IDENTITY);
    assert_eq!(target.commands, source.commands);

    ShadowImageScene::new(&mut target).reset();
    assert!(target.commands.is_empty());
}

#[test]
fn resource_calls_reach_the_wrapped_scene() {
    let mut inner = Scene::new();
    let mut wrapped = ShadowImageScene::new(&mut inner);
    assert!(
        wrapped
            .try_register_custom_resource(Box::new(7_u32))
            .is_err()
    );
    wrapped.unregister_resource(anyrender::ResourceId::new());
    assert!(wrapped.renderer_specific_context().is_none());
    assert!(inner.commands.is_empty());
}

/// The premultiplied color at `(x, y)` of a 200x160 raster.
fn pixel(raster: &[u8], x: usize, y: usize) -> [u8; 4] {
    let i = (y * 200 + x) * 4;
    [raster[i], raster[i + 1], raster[i + 2], raster[i + 3]]
}

fn filter_of(effects: Vec<anyrender::filters::FilterEffect>) -> Option<Arc<Filter>> {
    Some(Arc::new(Filter::linear_list(effects.into_iter())))
}

#[test]
fn a_filtered_layer_is_drawn_from_its_filtered_image() {
    use anyrender::filters::FilterEffect;
    let red = Color::from_rgba8(255, 0, 0, 255);
    let page = Rect::new(0.0, 0.0, 200.0, 160.0);
    let image = raster(|scene| {
        let mut scene = ShadowImageScene::new(scene);
        scene.push_layer(
            BlendMode::default(),
            1.0,
            Affine::IDENTITY,
            &page,
            filter_of(vec![FilterEffect::invert(1.0)]),
            None,
        );
        // Clips, strokes, glyph-free fills and shadows inside the layer are
        // recorded with it.
        scene.push_clip_layer(Affine::IDENTITY, &Rect::new(0.0, 0.0, 100.0, 100.0));
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            red,
            None,
            &Rect::new(10.0, 10.0, 150.0, 50.0),
        );
        scene.pop_layer();
        scene.stroke(
            &Stroke::new(2.0),
            Affine::IDENTITY,
            red,
            None,
            &Rect::new(20.0, 100.0, 60.0, 140.0),
        );
        scene.draw_box_shadow(
            Affine::IDENTITY,
            Rect::new(120.0, 100.0, 140.0, 120.0),
            red,
            0.0,
            0.0,
        );
        scene.pop_layer();
        // Drawing goes to the scene again once the layer is closed.
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            red,
            None,
            &Rect::new(180.0, 0.0, 200.0, 20.0),
        );
    });
    assert_eq!(pixel(&image, 50, 30), [0, 255, 255, 255]);
    // The clip in the layer kept the fill short of x = 150.
    assert_eq!(pixel(&image, 120, 30), [0, 0, 0, 0]);
    assert_eq!(pixel(&image, 130, 110), [0, 255, 255, 255]);
    assert_eq!(pixel(&image, 20, 120), [0, 255, 255, 255]);
    assert_eq!(pixel(&image, 190, 10), [255, 0, 0, 255]);
}

#[test]
fn a_blur_reaches_in_from_past_the_clip_of_its_layer() {
    use anyrender::filters::FilterEffect;
    let green = Color::from_rgba8(0, 128, 0, 255);
    let image = raster(|scene| {
        let mut scene = ShadowImageScene::new(scene);
        scene.push_layer(
            BlendMode::default(),
            1.0,
            Affine::IDENTITY,
            &Rect::new(0.0, 0.0, 200.0, 160.0),
            filter_of(vec![FilterEffect::blur(4.0)]),
            None,
        );
        // Nested filtered layers are filtered as well.
        scene.push_layer(
            BlendMode::default(),
            1.0,
            Affine::IDENTITY,
            &Rect::new(-100.0, -100.0, 300.0, 300.0),
            filter_of(vec![FilterEffect::opacity(1.0)]),
            None,
        );
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            green,
            None,
            &Rect::new(-50.0, -50.0, 60.0, 60.0),
        );
        scene.pop_layer();
        scene.pop_layer();
    });
    // Far from the box's edges the blur leaves the color whole.
    assert_eq!(pixel(&image, 5, 5), [0, 128, 0, 255]);
    let edge = pixel(&image, 60, 30);
    assert!(edge[3] > 64 && edge[3] < 192, "{edge:?}");
}

#[test]
fn filters_this_scene_does_not_run_reach_the_backend() {
    use anyrender::filters::FilterEffect;
    let morphology = FilterEffect::Morphology(anyrender::filters::morphology::MorphologyFilter {
        operator: anyrender::filters::morphology::MorphologyOperator::Dilate,
        radius: 1.0,
    });
    let black = Color::BLACK;
    let commands = shadow_commands(|scene| {
        for (filter, backdrop, drawn) in [
            (
                filter_of(vec![morphology.clone()]),
                None,
                Rect::new(0.0, 0.0, 10.0, 10.0),
            ),
            // A backdrop filter is not run here either.
            (
                filter_of(vec![FilterEffect::invert(1.0)]),
                filter_of(vec![FilterEffect::invert(1.0)]),
                Rect::new(0.0, 0.0, 10.0, 10.0),
            ),
            // Past the largest image.
            (
                filter_of(vec![FilterEffect::invert(1.0)]),
                None,
                Rect::new(0.0, 0.0, 70000.0, 10.0),
            ),
            (
                filter_of(vec![FilterEffect::invert(1.0)]),
                None,
                Rect::new(0.0, 0.0, 10.0, 70000.0),
            ),
            (
                filter_of(vec![FilterEffect::invert(1.0)]),
                None,
                Rect::new(0.0, 0.0, 6000.0, 6000.0),
            ),
        ] {
            let clip = Rect::new(0.0, 0.0, 80000.0, 80000.0);
            scene.push_layer(
                BlendMode::default(),
                1.0,
                Affine::IDENTITY,
                &clip,
                filter,
                backdrop,
            );
            scene.fill(Fill::NonZero, Affine::IDENTITY, black, None, &drawn);
            scene.pop_layer();
        }
        // A layer with nothing drawn in it draws nothing.
        scene.push_layer(
            BlendMode::default(),
            1.0,
            Affine::IDENTITY,
            &Rect::new(0.0, 0.0, 10.0, 10.0),
            filter_of(vec![FilterEffect::invert(1.0)]),
            None,
        );
        scene.pop_layer();
    });
    let filtered = commands
        .iter()
        .filter(
            |command| matches!(command, RenderCommand::PushLayer(layer) if layer.filter.is_some()),
        )
        .count();
    assert_eq!(filtered, 5);
    let fills = commands
        .iter()
        .filter(|command| matches!(command, RenderCommand::Fill(_)))
        .count();
    assert_eq!(fills, 5);
}

#[test]
fn a_reset_drops_the_layer_being_recorded() {
    use anyrender::filters::FilterEffect;
    let commands = shadow_commands(|scene| {
        scene.push_layer(
            BlendMode::default(),
            1.0,
            Affine::IDENTITY,
            &Rect::new(0.0, 0.0, 10.0, 10.0),
            filter_of(vec![FilterEffect::invert(1.0)]),
            None,
        );
        scene.reset();
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::BLACK,
            None,
            &Rect::new(0.0, 0.0, 1.0, 1.0),
        );
    });
    assert!(matches!(commands.as_slice(), [RenderCommand::Fill(_)]));
}

#[test]
fn a_blur_keeps_its_direction_in_a_rotated_and_stretched_layer() {
    use anyrender::filters::FilterEffect;
    let black = Color::from_rgba8(0, 0, 0, 255);
    // The layer is stretched four times along its x axis, then turned by
    // 45 degrees: its blur reaches four times as far along that axis.
    let transform = Affine::translate((100.0, 80.0))
        * Affine::rotate(std::f64::consts::FRAC_PI_4)
        * Affine::scale_non_uniform(4.0, 1.0);
    let image = raster(|scene| {
        let mut scene = ShadowImageScene::new(scene);
        scene.push_layer(
            BlendMode::default(),
            1.0,
            transform,
            &Rect::new(-25.0, -100.0, 25.0, 100.0),
            filter_of(vec![FilterEffect::blur(3.0)]),
            None,
        );
        scene.fill(
            Fill::NonZero,
            transform,
            black,
            None,
            &Rect::new(-1.0, -1.0, 1.0, 1.0),
        );
        scene.pop_layer();
        // A layer drawn through a transform that flattens it shows nothing.
        let flat = Affine::scale_non_uniform(0.0, 1.0) * Affine::rotate(0.5);
        scene.push_layer(
            BlendMode::default(),
            1.0,
            flat,
            &Rect::new(0.0, 0.0, 200.0, 160.0),
            filter_of(vec![FilterEffect::blur(3.0)]),
            None,
        );
        scene.fill(
            Fill::NonZero,
            flat,
            black,
            None,
            &Rect::new(0.0, 0.0, 9.0, 9.0),
        );
        scene.pop_layer();
    });
    // 20 pixels from the center along the stretched axis, and across it.
    let along = pixel(&image, 114, 94)[3];
    let across = pixel(&image, 86, 94)[3];
    assert!(along > 0 && across == 0, "along {along}, across {across}");
}

/// The commands of a scene with `layers` blurred layers past the largest
/// image, and what the scene's check of its filter work says.
fn blurred_layers(layers: usize) -> (Vec<RenderCommand>, Result<(), raikiri_traits::RenderError>) {
    use anyrender::filters::FilterEffect;
    let mut target = Scene::new();
    let mut scene = ShadowImageScene::new(&mut target);
    let page = Rect::new(0.0, 0.0, 8000.0, 8000.0);
    for _ in 0..layers {
        scene.push_layer(
            BlendMode::default(),
            1.0,
            Affine::IDENTITY,
            &page,
            filter_of(vec![FilterEffect::blur(1.0)]),
            None,
        );
        scene.fill(Fill::NonZero, Affine::IDENTITY, Color::BLACK, None, &page);
        scene.pop_layer();
    }
    let check = scene.check_filter_work();
    (target.commands, check)
}

#[test]
fn filters_past_the_work_budget_reject_the_picture() {
    // Each layer is past the largest image, so its work counts as six
    // passes over the largest image's pixels: ten stay within the budget.
    let (commands, check) = blurred_layers(10);
    assert!(check.is_ok(), "{check:?}");
    assert_eq!(commands.len(), 30);
    let (commands, check) = blurred_layers(11);
    assert!(
        matches!(
            check,
            Err(raikiri_traits::RenderError::LimitExceeded {
                kind: raikiri_traits::LimitKind::FilterWork,
                limit: 1_073_741_824,
                actual: 1_107_296_256,
            })
        ),
        "{check:?}"
    );
    // The layer past the budget is left out.
    assert_eq!(commands.len(), 30);
}

#[test]
fn nested_filtered_layers_count_toward_the_work_of_the_scene() {
    use anyrender::filters::FilterEffect;
    let mut target = Scene::new();
    let mut scene = ShadowImageScene::new(&mut target);
    let square = Rect::new(0.0, 0.0, 10.0, 10.0);
    scene.push_layer(
        BlendMode::default(),
        1.0,
        Affine::IDENTITY,
        &square,
        filter_of(vec![FilterEffect::invert(1.0)]),
        None,
    );
    scene.push_layer(
        BlendMode::default(),
        1.0,
        Affine::IDENTITY,
        &square,
        filter_of(vec![FilterEffect::invert(1.0), FilterEffect::opacity(0.5)]),
        None,
    );
    scene.fill(Fill::NonZero, Affine::IDENTITY, Color::BLACK, None, &square);
    scene.pop_layer();
    scene.pop_layer();
    // 100 pixels once for the outer layer, twice for the inner one.
    assert_eq!(scene.filter_work, 300.0);
    scene.reset();
    assert_eq!(scene.filter_work, 0.0);
}

#[test]
fn blurs_and_drop_shadows_weigh_more_than_color_effects() {
    use anyrender::filters::FilterEffect;
    let shadow = FilterEffect::drop_shadow(1.0, 1.0, 2.0, Color::BLACK);
    assert_eq!(effect_work(&FilterEffect::blur(2.0)), 6.0);
    assert_eq!(effect_work(&shadow), 8.0);
    assert_eq!(effect_work(&FilterEffect::invert(1.0)), 1.0);
}
