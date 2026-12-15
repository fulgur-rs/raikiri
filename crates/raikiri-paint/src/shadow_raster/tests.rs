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

#[test]
fn blurred_shadow_is_drawn_as_one_image_fill() {
    let rect = Rect::new(10.0, 20.0, 110.0, 70.0);
    let commands = shadow_commands(|scene| {
        scene.draw_box_shadow(Affine::IDENTITY, rect, GREY, 4.0, 8.0);
    });
    let [RenderCommand::Fill(fill)] = commands.as_slice() else {
        panic!("one fill, got {commands:?}");
    };
    let anyrender::Paint::Image(image) = &fill.brush else {
        panic!("an image brush");
    };
    // Four samples per standard deviation halve the resolution: 50x25
    // pixels, 2.5 standard deviations and one transparent pixel past each
    // side.
    assert_eq!((image.image.width, image.image.height), (72, 47));
    assert_eq!(
        fill.transform,
        Affine::translate((10.0, 20.0)) * Affine::scale(2.0) * Affine::translate((-11.0, -11.0))
    );
    // The pixel outside the painted extent is transparent.
    let pixels = image.image.data.data();
    assert_eq!(pixels[3], 0);
    let center = (23 * 72 + 36) * 4;
    assert_eq!(&pixels[center..center + 3], &[20, 30, 40]);
    assert!(pixels[center + 3] > 190, "the center is nearly opaque");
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
    let [RenderCommand::Fill(fill)] = commands.as_slice() else {
        panic!("one fill, got {commands:?}");
    };
    let anyrender::Paint::Image(image) = &fill.brush else {
        panic!("an image brush");
    };
    // The scale rounds up to 2: 80x40 pixels, an 8 pixel extent and one
    // transparent pixel past each side.
    assert_eq!((image.image.width, image.image.height), (98, 58));
    let expected = Affine::scale(1.8) * Affine::scale(0.5) * Affine::translate((-9.0, -9.0));
    assert!(
        fill.transform
            .as_coeffs()
            .iter()
            .zip(expected.as_coeffs())
            .all(|(a, b)| (a - b).abs() < 1e-9),
        "{:?}",
        fill.transform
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
