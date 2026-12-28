use super::*;
use crate::ShadowImageScene;
use anyrender::filters::FilterEffect;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use kurbo::RoundedRect;

const RED: Color = Color::from_rgba8(255, 0, 0, 255);
const WIDTH: u32 = 100;

/// Rasterize a 100x100 scene drawn through a [`ShadowImageScene`].
fn raster(
    draw: impl FnOnce(&mut ShadowImageScene<'_, anyrender_vello_cpu::VelloCpuScenePainter>),
) -> Vec<u8> {
    anyrender::render_to_buffer::<VelloCpuImageRenderer, _>(
        |painter| draw(&mut ShadowImageScene::new(painter)),
        WIDTH,
        WIDTH,
    )
}

fn pixel(image: &[u8], x: u32, y: u32) -> [u8; 4] {
    let at = ((y * WIDTH + x) * 4) as usize;
    [image[at], image[at + 1], image[at + 2], image[at + 3]]
}

fn invert() -> Arc<anyrender::Filter> {
    Arc::new(anyrender::Filter::linear_list(
        [FilterEffect::invert(1.0)].into_iter(),
    ))
}

fn blur(std_dev: f32) -> Arc<anyrender::Filter> {
    Arc::new(anyrender::Filter::linear_list(
        [FilterEffect::blur(std_dev)].into_iter(),
    ))
}

const AREA: Rect = Rect::new(0.0, 0.0, 100.0, 100.0);

/// Push a group and an empty layer with `filter` as its backdrop filter,
/// clipped to `clip`, as the painter does for an element.
fn element(scene: &mut impl PaintScene, clip: Rect, filter: Arc<anyrender::Filter>) {
    scene.push_layer(
        BlendMode::default(),
        1.0,
        Affine::IDENTITY,
        &AREA,
        None,
        None,
    );
    scene.push_layer(
        BlendMode::default(),
        1.0,
        Affine::IDENTITY,
        &clip,
        None,
        Some(filter),
    );
    scene.pop_layer();
    scene.pop_layer();
}

#[test]
fn the_backdrop_is_filtered_within_the_clip() {
    let image = raster(|scene| {
        mark(scene, Mark::Record);
        scene.fill(Fill::NonZero, Affine::IDENTITY, RED, None, &AREA);
        element(scene, Rect::new(20.0, 20.0, 60.0, 60.0), invert());
    });
    assert_eq!(pixel(&image, 40, 40), [0, 255, 255, 255]);
    assert_eq!(pixel(&image, 10, 10), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 70, 40), [255, 0, 0, 255]);
}

#[test]
fn without_the_record_marker_the_backend_gets_the_backdrop_filter() {
    let image = raster(|scene| {
        scene.fill(Fill::NonZero, Affine::IDENTITY, RED, None, &AREA);
        element(scene, Rect::new(20.0, 20.0, 60.0, 60.0), invert());
    });
    // The CPU backend runs no backdrop filter.
    assert_eq!(pixel(&image, 40, 40), [255, 0, 0, 255]);
}

#[test]
fn a_backdrop_root_bounds_the_backdrop() {
    let image = raster(|scene| {
        mark(scene, Mark::Record);
        scene.fill(Fill::NonZero, Affine::IDENTITY, RED, None, &AREA);
        scene.push_layer(
            BlendMode::default(),
            1.0,
            Affine::IDENTITY,
            &AREA,
            None,
            None,
        );
        mark(scene, Mark::Root);
        // A layer opened inside the root stays in the backdrop, closed.
        scene.push_clip_layer(Affine::IDENTITY, &Rect::new(0.0, 0.0, 50.0, 100.0));
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgba8(0, 0, 255, 255),
            None,
            &Rect::new(0.0, 0.0, 100.0, 30.0),
        );
        element(scene, Rect::new(20.0, 20.0, 80.0, 80.0), invert());
        scene.pop_layer();
        scene.pop_layer();
    });
    // The blue band, inverted to yellow, within the clip layer.
    assert_eq!(pixel(&image, 30, 25), [255, 255, 0, 255]);
    // What lies outside the root is not in the backdrop: the red shows.
    assert_eq!(pixel(&image, 30, 50), [255, 0, 0, 255]);
}

#[test]
fn a_blurred_backdrop_reads_no_color_from_outside_it() {
    let image = raster(|scene| {
        mark(scene, Mark::Record);
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            RED,
            None,
            &Rect::new(0.0, 0.0, 30.0, 100.0),
        );
        element(scene, Rect::new(30.0, 20.0, 70.0, 60.0), blur(4.0));
    });
    // Mirrored at the clip's edge, the backdrop holds no red.
    assert_eq!(pixel(&image, 31, 40), [0, 0, 0, 0]);
    assert_eq!(pixel(&image, 29, 40), [255, 0, 0, 255]);
}

#[test]
fn a_backdrop_first_in_a_filtered_group_comes_from_outside_it() {
    let image = raster(|scene| {
        mark(scene, Mark::Record);
        scene.fill(Fill::NonZero, Affine::IDENTITY, RED, None, &AREA);
        // The element's own group carries a filter, which applies to its
        // backdrop filtered.
        scene.push_layer(
            BlendMode::default(),
            1.0,
            Affine::IDENTITY,
            &AREA,
            Some(invert()),
            None,
        );
        mark(scene, Mark::Root);
        scene.push_layer(
            BlendMode::default(),
            1.0,
            Affine::IDENTITY,
            &Rect::new(20.0, 20.0, 60.0, 60.0),
            None,
            Some(invert()),
        );
        scene.pop_layer();
        scene.pop_layer();
    });
    // Inverted twice.
    assert_eq!(pixel(&image, 40, 40), [255, 0, 0, 255]);
}

#[test]
fn a_backdrop_inside_a_filtered_group_reads_the_group() {
    let image = raster(|scene| {
        mark(scene, Mark::Record);
        scene.fill(Fill::NonZero, Affine::IDENTITY, RED, None, &AREA);
        scene.push_layer(
            BlendMode::default(),
            1.0,
            Affine::IDENTITY,
            &AREA,
            Some(blur(0.0001)),
            None,
        );
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgba8(0, 0, 255, 255),
            None,
            &Rect::new(0.0, 0.0, 100.0, 50.0),
        );
        element(scene, Rect::new(20.0, 20.0, 60.0, 80.0), invert());
        scene.pop_layer();
    });
    // The blue of the group, inverted.
    assert_eq!(pixel(&image, 40, 30), [255, 255, 0, 255]);
    // Below the blue the group holds nothing, which inverts to nothing.
    assert_eq!(pixel(&image, 40, 70), [255, 0, 0, 255]);
}

#[test]
fn a_rotated_clip_draws_the_backdrop_through_its_edges() {
    let image = raster(|scene| {
        mark(scene, Mark::Record);
        scene.fill(Fill::NonZero, Affine::IDENTITY, RED, None, &AREA);
        scene.push_layer(
            BlendMode::default(),
            1.0,
            Affine::IDENTITY,
            &AREA,
            None,
            None,
        );
        scene.push_layer(
            BlendMode::default(),
            1.0,
            Affine::rotate_about(0.5, (50.0, 50.0)),
            &RoundedRect::new(30.0, 30.0, 70.0, 70.0, 4.0),
            None,
            Some(blur(1.0)),
        );
        scene.pop_layer();
        scene.pop_layer();
    });
    assert_eq!(pixel(&image, 50, 50), [255, 0, 0, 255]);
}

#[test]
fn a_backdrop_that_cannot_be_drawn_leaves_the_layer_empty() {
    let image = raster(|scene| {
        mark(scene, Mark::Record);
        scene.fill(Fill::NonZero, Affine::IDENTITY, RED, None, &AREA);
        // A singular transform, an empty clip and too large a clip.
        for (transform, clip) in [
            (Affine::scale(0.0), Rect::new(20.0, 20.0, 60.0, 60.0)),
            (Affine::IDENTITY, Rect::new(20.0, 20.0, 20.5, 60.0)),
            (Affine::IDENTITY, Rect::new(0.0, 0.0, 70000.0, 10.0)),
            (Affine::IDENTITY, Rect::new(0.0, 0.0, 5000.0, 5000.0)),
        ] {
            scene.push_layer(
                BlendMode::default(),
                1.0,
                transform,
                &clip,
                None,
                Some(invert()),
            );
            scene.pop_layer();
        }
    });
    assert_eq!(pixel(&image, 40, 40), [255, 0, 0, 255]);
}

#[test]
fn backdrop_work_counts_toward_the_filter_limit() {
    let mut scene = Scene::new();
    // Most of the work is spent: the backdrop is left out.
    let mut wrapped = ShadowImageScene::with_filter_work(&mut scene, (1u64 << 30) as f64 - 10.0);
    mark(&mut wrapped, Mark::Record);
    wrapped.push_layer(
        BlendMode::default(),
        1.0,
        Affine::IDENTITY,
        &Rect::new(0.0, 0.0, 40.0, 40.0),
        None,
        Some(blur(1.0)),
    );
    wrapped.pop_layer();
    assert!(wrapped.check_filter_work().is_err());
}

#[test]
fn drawing_the_backdrop_again_counts_toward_the_filter_limit() {
    let mut scene = Scene::new();
    let mut wrapped = ShadowImageScene::with_filter_work(&mut scene, (1u64 << 30) as f64 - 2000.0);
    mark(&mut wrapped, Mark::Record);
    for _ in 0..4 {
        wrapped.fill(Fill::NonZero, Affine::IDENTITY, RED, None, &AREA);
    }
    wrapped.push_layer(
        BlendMode::default(),
        1.0,
        Affine::IDENTITY,
        &Rect::new(0.0, 0.0, 1.0, 1.0),
        None,
        Some(invert()),
    );
    wrapped.pop_layer();
    assert!(wrapped.check_filter_work().is_err());
}

#[test]
fn markers_are_left_out_of_what_is_drawn() {
    let mut scene = Scene::new();
    let mut wrapped = ShadowImageScene::new(&mut scene);
    mark(&mut wrapped, Mark::Root);
    mark(&mut wrapped, Mark::Record);
    mark(&mut wrapped, Mark::Record);
    mark(&mut wrapped, Mark::Root);
    assert!(scene.commands.is_empty());
}

#[test]
fn only_empty_fills_of_the_marker_colors_are_markers() {
    let solid = |color| PaintRef::Solid(color);
    assert_eq!(marker(&solid(RECORD), &Rect::ZERO), Some(Mark::Record));
    assert_eq!(
        marker(&solid(ROOT), &Rect::ZERO.to_path(0.1)),
        Some(Mark::Root)
    );
    assert_eq!(marker(&solid(RED), &Rect::ZERO), None);
    assert_eq!(marker(&solid(ROOT), &AREA), None);
    let gradient = peniko::Gradient::default();
    assert_eq!(marker(&PaintRef::Gradient(&gradient), &Rect::ZERO), None);
}

#[test]
fn a_recording_forwards_and_records_every_command() {
    let mut forwarded = Scene::new();
    let mut recording = Recording {
        scene: &mut forwarded,
        backdrops: Some(Backdrops::default()),
    };
    recording.push_layer(
        BlendMode::default(),
        0.5,
        Affine::IDENTITY,
        &AREA,
        None,
        None,
    );
    recording.push_clip_layer(Affine::IDENTITY, &AREA);
    recording.stroke(&Stroke::new(2.0), Affine::IDENTITY, RED, None, &AREA);
    recording.fill(Fill::NonZero, Affine::IDENTITY, RED, None, &AREA);
    let font = FontData::new(peniko::Blob::from(vec![0_u8; 4]), 0);
    recording.draw_glyphs(
        &font,
        12.0,
        false,
        &[],
        Vec2::ZERO,
        Fill::NonZero,
        RED,
        1.0,
        Affine::IDENTITY,
        None,
        [Glyph {
            id: 7,
            x: 1.0,
            y: 2.0,
        }]
        .into_iter(),
    );
    recording.draw_box_shadow(Affine::IDENTITY, AREA, RED, 0.0, 2.0);
    recording.pop_layer();
    let backdrops = recording.backdrops.take().unwrap();
    assert_eq!(backdrops.open.len(), 1);
    recording.pop_layer();
    assert_eq!(
        backdrops.history.commands.len(),
        forwarded.commands.len() - 1
    );
    assert_eq!(
        backdrops.history.commands,
        forwarded.commands[..forwarded.commands.len() - 1]
    );
    // The backdrop of a layer pushed last holds what was drawn before it.
    assert_eq!(backdrops.backdrop(true).commands, Vec::new());
    assert_eq!(backdrops.backdrop(false).commands.len(), 8);
}

#[test]
fn a_recording_passes_resource_calls_on_and_reset_stops_it() {
    let mut inner = Scene::new();
    let mut recording = Recording {
        scene: &mut inner,
        backdrops: Some(Backdrops::default()),
    };
    assert!(
        recording
            .try_register_custom_resource(Box::new(0_u8))
            .is_err()
    );
    recording.unregister_resource(anyrender::ResourceId::new());
    assert!(recording.renderer_specific_context().is_none());
    recording.reset();
    assert!(recording.backdrops.is_none());
}

#[test]
fn mirroring_repeats_the_image_both_ways_and_cropping_undoes_it() {
    let image = crate::filter_raster::FilterImage {
        width: 2,
        height: 1,
        pixels: vec![[0.0; 4], [1.0; 4]],
    };
    let padded = mirrored(&image, 3);
    assert_eq!((padded.width, padded.height), (8, 7));
    let row: Vec<f32> = padded.pixels[..8].iter().map(|pixel| pixel[0]).collect();
    assert_eq!(row, [1.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0]);
    let back = cropped(&padded, 3);
    assert_eq!((back.width, back.height), (2, 1));
    assert_eq!(back.pixels, image.pixels);
}

/// Paint a 100x100 page whose body holds `boxes`, each a style of a `div`
/// inside the one before, through a raster scene.
fn page(root_style: &str, boxes: &[&str]) -> Vec<u8> {
    use raikiri_dom::{Document, layout_single_page};
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some(root_style));
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let mut parent = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    for style in boxes {
        parent = doc.append_element(Some(parent), "div", Some(*style));
    }
    let rules = raikiri_style::build_rule_tree(&doc);
    let cascade = raikiri_style::cascade(&doc, &rules).expect("cascade Ok");
    let mut page = raikiri_traits::PageBox::new();
    page.width = WIDTH as f32;
    page.height = WIDTH as f32;
    layout_single_page(&mut doc, &cascade, page).expect("layout Ok");
    anyrender::render_to_buffer::<VelloCpuImageRenderer, _>(
        |painter| {
            crate::paint_single_page(&mut ShadowImageScene::new(painter), &doc, &cascade, page)
                .expect("paint succeeds");
        },
        WIDTH,
        WIDTH,
    )
}

const RED_BOX: &str = "display:block;width:100px;height:100px;background:red";
const FILTERED: &str = "display:block;position:absolute;left:20px;top:20px;width:40px;height:40px;\
                        border-radius:8px;backdrop-filter:invert(1)";

#[test]
fn a_page_draws_the_backdrop_filter_of_an_element() {
    let image = page("display:block", &[RED_BOX, FILTERED]);
    assert_eq!(pixel(&image, 40, 40), [0, 255, 255, 255]);
    // The border box's corners are rounded.
    assert_eq!(pixel(&image, 20, 20), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 70, 70), [255, 0, 0, 255]);
}

#[test]
fn a_will_change_backdrop_root_bounds_the_backdrop() {
    let image = page(
        "display:block",
        &[
            RED_BOX,
            "display:block;width:100px;height:100px;will-change:opacity",
            FILTERED,
        ],
    );
    // The root holds nothing behind the element: the red shows.
    assert_eq!(pixel(&image, 40, 40), [255, 0, 0, 255]);
}

#[test]
fn a_contents_box_is_no_backdrop_root() {
    let image = page(
        "display:block",
        &[RED_BOX, "display:contents;opacity:0.5", FILTERED],
    );
    assert_eq!(pixel(&image, 40, 40), [0, 255, 255, 255]);
}

#[test]
fn the_root_element_has_no_backdrop_filter() {
    let image = page(
        "display:block;background:red;backdrop-filter:invert(1)",
        &[],
    );
    assert_eq!(pixel(&image, 40, 40), [255, 0, 0, 255]);
}

#[test]
fn a_masked_element_filters_its_backdrop_with_the_rest() {
    let image = page(
        "display:block",
        &[
            RED_BOX,
            "display:block;position:absolute;left:20px;top:20px;width:40px;height:40px;\
             mask-image:linear-gradient(black,black);filter:invert(1);backdrop-filter:invert(1)",
        ],
    );
    // The backdrop is inverted, then inverted again by the element's filter.
    assert_eq!(pixel(&image, 40, 40), [255, 0, 0, 255]);
}
