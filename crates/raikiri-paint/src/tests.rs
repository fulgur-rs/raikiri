use super::*;
use anyrender::Scene;
use anyrender::recording::RenderCommand;
use peniko::Color;
use raikiri_dom::{Document, layout_single_page};
use raikiri_style::{build_rule_tree, cascade};
use raikiri_traits::PageBox;

/// Return a Document + CascadeResult for hello-world
/// (`<html><head></head><body><p style="color:red">Hi</p></body></html>`)
/// after `layout_single_page`; shared setup for all tests in this module.
fn hello_world_paint_setup() -> (Document, raikiri_style::CascadeResult) {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let p = doc.append_element(Some(body), "p", Some("display:block;color:red"));
    let _t = doc.append_text(p, "Hi");
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");
    (doc, cr)
}

#[test]
fn paint_single_page_empty_list_item_emits_marker() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let _item = doc.append_element(
        Some(body),
        "li",
        Some("display: list-item; list-style-type: disc"),
    );
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");
    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cr, PageBox::A4).expect("paint succeeds");

    assert!(
        scene
            .commands
            .iter()
            .any(|command| matches!(command, RenderCommand::GlyphRun(_)))
    );
}

fn decorated_text_scene(style: &str) -> Scene {
    decorated_text_scene_with_text(style, "Decoration")
}

fn decorated_text_scene_with_text(style: &str, text: &str) -> Scene {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let p = doc.append_element(Some(body), "p", Some(style));
    let _text = doc.append_text(p, text);
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");
    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cr, PageBox::A4).expect("paint succeeds");
    scene
}

#[test]
fn named_page_paint_wrapper_uses_shared_context_entry_point() {
    let (document, cascade) = hello_world_paint_setup();
    let mut scene = Scene::new();
    paint_single_page_with_origin_and_page_context_named(
        &mut scene,
        &document,
        &cascade,
        PageBox::A4,
        0.0,
        0,
        1,
        false,
        None,
        None,
    )
    .expect("paint succeeds");
    assert!(!scene.commands.is_empty());
}

#[test]
fn fixed_width_named_page_entry_points_paint_the_same_document() {
    let (document, cascade) = hello_world_paint_setup();
    let mut scene = Scene::new();
    paint_single_page_with_origin_and_page_context_named_with_fixed_page_width(
        &mut scene,
        &document,
        &cascade,
        PageBox::A4,
        0.0,
        0,
        1,
        false,
        None,
        None,
        PageBox::A4.width,
    )
    .expect("fixed-width page paint succeeds");

    struct EmptyPixels;
    impl raikiri_traits::ImagePixelSource for EmptyPixels {
        fn get_decoded(
            &self,
            _url: &url::Url,
        ) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
            None
        }
    }

    let mut image_scene = Scene::new();
    paint_single_page_with_origin_and_page_context_named_with_fixed_page_width_and_images(
        &mut image_scene,
        &document,
        &cascade,
        PageBox::A4,
        0.0,
        0,
        1,
        false,
        None,
        None,
        PageBox::A4.width,
        &EmptyPixels,
    )
    .expect("fixed-width page paint with images succeeds");
}

#[test]
fn paint_single_page_box_shadow_emits_basic_outer_shadow_command() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let _box = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width: 100px; height: 100px; box-shadow: rgba(0,255,0,1) 10px 10px"),
    );
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");
    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cr, PageBox::A4).expect("paint succeeds");

    let shadow = scene.commands.iter().find_map(|command| match command {
        RenderCommand::BoxShadow(shadow) => Some(shadow),
        _ => None,
    });
    let shadow = shadow.expect("basic outer box-shadow should reach the scene");
    assert_eq!(shadow.rect.x0, 10.0);
    assert_eq!(shadow.rect.y0, 10.0);
    assert_eq!(shadow.rect.x1, 110.0);
    assert_eq!(shadow.rect.y1, 110.0);
    assert_eq!(shadow.radius, 0.0);
    assert_eq!(shadow.std_dev, 0.0);
    assert_eq!(shadow.brush, Color::from_rgba8(0, 255, 0, 255));
}

#[test]
fn paint_single_page_box_shadow_is_clipped_out_of_the_border_box() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    let _box = doc.append_element(
        Some(body),
        "div",
        Some(
            "display:block;margin:30px;width:100px;height:60px;border-radius:10px;\
             background:rgba(0,0,255,0.25);box-shadow:black 0 8px 12px",
        ),
    );
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = 160.0;
    page.height = 140.0;
    layout_single_page(&mut doc, &cr, page).expect("layout Ok");
    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cr, page).expect("paint succeeds");

    let shadow = scene
        .commands
        .iter()
        .position(|command| matches!(command, RenderCommand::BoxShadow(_)))
        .expect("the shadow is painted");
    let RenderCommand::PushClipLayer(clip) = &scene.commands[shadow - 1] else {
        panic!("the shadow is painted in a clip layer");
    };
    assert!(matches!(
        scene.commands[shadow + 1],
        RenderCommand::PopLayer
    ));
    // The clip covers the shadow below the box but not the box itself.
    let inside = |x: f64, y: f64| kurbo::Shape::winding(&clip.clip, kurbo::Point::new(x, y)) != 0;
    assert!(inside(80.0, 100.0), "below the box");
    assert!(inside(31.0, 31.0), "outside the rounded corner");
    assert!(!inside(80.0, 60.0), "inside the box");
    assert!(!inside(40.0, 40.0), "inside the box past its corner curve");

    let rgba = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |painter| {
            paint_single_page(&mut ShadowImageScene::new(painter), &doc, &cr, page)
                .expect("paint succeeds");
        },
        160,
        140,
    );
    let pixel = |x: usize, y: usize| &rgba[(y * 160 + x) * 4..(y * 160 + x) * 4 + 4];
    // Inside the box only its translucent background covers the white page.
    assert_eq!(pixel(80, 60), &[191, 191, 255, 255]);
    // Below the box the shadow darkens the page.
    assert!(pixel(80, 92)[0] < 200, "{:?}", pixel(80, 92));
}

#[test]
fn paint_single_page_box_shadow_shrunk_to_nothing_is_not_painted() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let _box = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:100px;height:60px;box-shadow:black 0 0 4px -40px"),
    );
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");
    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cr, PageBox::A4).expect("paint succeeds");
    assert!(
        !scene.commands.iter().any(|command| matches!(
            command,
            RenderCommand::BoxShadow(_) | RenderCommand::PushClipLayer(_)
        )),
        "{:?}",
        scene.commands
    );
}

#[test]
fn paint_single_page_box_shadow_resolves_current_color_and_skips_transparent() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let _box = doc.append_element(
            Some(body),
            "div",
            Some("display:block;width: 100px; height: 100px; color: #0a141e; box-shadow: currentcolor 4px 3px, transparent 8px 3px, inset black 12px 3px",
            ),
        );
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");
    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cr, PageBox::A4).expect("paint succeeds");

    let shadows: Vec<_> = scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::BoxShadow(shadow) => Some(shadow),
            _ => None,
        })
        .collect();
    assert_eq!(shadows.len(), 1);
    assert_eq!(shadows[0].rect, kurbo::Rect::new(4.0, 3.0, 104.0, 103.0));
    assert_eq!(shadows[0].brush, Color::from_rgba8(10, 20, 30, 255));
}

/// The RGBA pixels of a page `width` x `height` with no margins that holds
/// one block box with `style`, rendered on the CPU.
fn render_box(style: &str, width: u16, height: u16) -> Vec<u8> {
    render_body(width, height, |doc, body| {
        doc.append_element(Some(body), "div", Some(style));
    })
}

/// The RGBA pixels of a page `width` x `height` with no margins whose body
/// `fill` fills, rendered on the CPU.
fn render_body(width: u16, height: u16, fill: impl FnOnce(&mut Document, usize)) -> Vec<u8> {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("display:block;margin:0"));
    fill(&mut doc, body);
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    let mut page = PageBox::new();
    page.width = f32::from(width);
    page.height = f32::from(height);
    layout_single_page(&mut doc, &cr, page).expect("layout Ok");
    anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |painter| {
            paint_single_page(&mut ShadowImageScene::new(painter), &doc, &cr, page)
                .expect("paint succeeds");
        },
        u32::from(width),
        u32::from(height),
    )
}

/// The RGB of the pixel at (`x`, `y`) in `rgba`, a buffer `width` wide.
fn rgb_at(rgba: &[u8], width: usize, x: usize, y: usize) -> [u8; 3] {
    let at = (y * width + x) * 4;
    [rgba[at], rgba[at + 1], rgba[at + 2]]
}

// The expected pixels of the box-shadow tests below are what Chromium
// paints for the same box.

#[test]
fn inset_box_shadow_paints_inside_the_padding_box() {
    let rgba = render_box(
        "display:block;margin:10px;width:181px;height:62px;background:#dbe8ff;\
         border-radius:4px;box-shadow:inset 3px 0 0 #4c8bf5",
        300,
        100,
    );
    assert_eq!(rgb_at(&rgba, 300, 11, 40), [76, 139, 245], "the left band");
    assert_eq!(rgb_at(&rgba, 300, 14, 40), [219, 232, 255], "past the band");

    // The hole is the padding box moved by the offset and shrunk by the
    // spread; the border paints over the shadow's clip.
    let rgba = render_box(
        "display:block;margin:10px;width:100px;height:60px;\
         border:10px solid rgba(0,0,0,.3);border-radius:20px;background:yellow;\
         box-shadow:inset 5px 8px 0 3px green",
        300,
        100,
    );
    assert_eq!(rgb_at(&rgba, 300, 24, 50), [0, 128, 0], "left of the hole");
    assert_eq!(rgb_at(&rgba, 300, 60, 25), [0, 128, 0], "above the hole");
    assert_eq!(rgb_at(&rgba, 300, 60, 50), [255, 255, 0], "in the hole");
    assert_eq!(rgb_at(&rgba, 300, 15, 50), [178, 178, 0], "the border");
    assert_eq!(rgb_at(&rgba, 300, 128, 40), [178, 178, 0], "the border");
}

#[test]
fn inset_box_shadow_takes_the_current_color_and_skips_transparent_ones() {
    let rgba = render_box(
        "display:block;margin:10px;width:100px;height:60px;background:#fff;\
         color:rgb(0,0,255);box-shadow:inset 0 0 0 4px transparent, \
         inset 4px 0 0 currentcolor",
        200,
        100,
    );
    assert_eq!(rgb_at(&rgba, 200, 11, 40), [0, 0, 255], "the band");
    assert_eq!(
        rgb_at(&rgba, 200, 60, 11),
        [255, 255, 255],
        "no transparent band"
    );
}

#[test]
fn inset_box_shadow_of_a_box_its_border_fills_is_not_painted() {
    let rgba = render_box(
        "display:block;margin:10px;width:0;height:0;border:10px solid rgb(0,0,255);\
         box-shadow:inset 0 0 0 4px red",
        100,
        60,
    );
    assert_eq!(rgb_at(&rgba, 100, 20, 20), [0, 0, 255]);
}

#[test]
fn inset_box_shadows_stack_with_the_first_on_top() {
    let rgba = render_box(
        "display:block;margin:30px;width:80px;height:50px;background:#fff;\
         box-shadow:10px 10px 0 red, 15px 15px 0 blue, inset 6px 6px 0 green, \
         inset 12px 12px 0 orange",
        200,
        120,
    );
    assert_eq!(rgb_at(&rgba, 200, 115, 85), [255, 0, 0], "outer, both");
    assert_eq!(rgb_at(&rgba, 200, 122, 92), [0, 0, 255], "outer, second");
    assert_eq!(rgb_at(&rgba, 200, 33, 50), [0, 128, 0], "inset, both");
    assert_eq!(rgb_at(&rgba, 200, 40, 50), [255, 165, 0], "inset, second");
    assert_eq!(rgb_at(&rgba, 200, 60, 60), [255, 255, 255], "no shadow");
}

#[test]
fn inset_box_shadow_spread_can_close_or_open_the_hole() {
    // A negative spread opens the hole past the box, which shows nothing; a
    // spread past half the box closes it, which covers the whole box.
    let rgba = render_box(
        "display:block;margin:10px;width:100px;height:60px;background:#fff;\
         box-shadow:inset 0 0 0 -5px red, inset 4px 4px 0 40px teal",
        200,
        100,
    );
    assert_eq!(rgb_at(&rgba, 200, 60, 40), [0, 128, 128]);
    assert_eq!(rgb_at(&rgba, 200, 11, 11), [0, 128, 128]);
}

#[test]
fn inset_box_shadow_of_a_collapsed_cell_starts_at_its_used_border() {
    // The cell lays out with half of its 10px border line, so its padding
    // box, where the band starts, is 10px into the line's outer edge.
    let rgba = render_body(200, 100, |doc, body| {
        let table = doc.append_element(
            Some(body),
            "table",
            Some("display:table;border-collapse:collapse;margin:10px"),
        );
        let row = doc.append_element(Some(table), "tr", Some("display:table-row"));
        doc.append_element(
            Some(row),
            "td",
            Some(
                "display:table-cell;border:10px solid black;width:50px;height:30px;\
                 padding:0;background:#fff;box-shadow:inset 3px 0 0 red",
            ),
        );
    });
    assert_eq!(rgb_at(&rgba, 200, 19, 30), [0, 0, 0], "the border line");
    assert_eq!(rgb_at(&rgba, 200, 20, 30), [255, 0, 0], "the band");
    assert_eq!(rgb_at(&rgba, 200, 22, 30), [255, 0, 0], "the band");
    assert_eq!(rgb_at(&rgba, 200, 23, 30), [255, 255, 255], "past the band");
}

#[test]
fn a_negative_spread_keeps_square_corners_square() {
    // The hole grows back to the padding box at the top left, whose square
    // corner leaves no sliver of shadow.
    let rgba = render_box(
        "display:block;margin:10px;width:100px;height:60px;background:#fff;\
         box-shadow:inset 5px 5px 0 -5px red",
        200,
        100,
    );
    assert_eq!(rgb_at(&rgba, 200, 10, 10), [255, 255, 255]);
    assert_eq!(rgb_at(&rgba, 200, 109, 69), [255, 255, 255]);
}

#[test]
fn a_spread_shadow_rounds_only_rounded_corners() {
    let radius = |style: &str| {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", Some("display:block"));
        let _head = doc.append_element(Some(html), "head", None::<&str>);
        let body = doc.append_element(Some(html), "body", Some("display:block"));
        doc.append_element(Some(body), "div", Some(style));
        let rules = build_rule_tree(&doc);
        let cr = cascade(&doc, &rules).expect("cascade Ok");
        layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");
        let mut scene = Scene::new();
        paint_single_page(&mut scene, &doc, &cr, PageBox::A4).expect("paint succeeds");
        scene
            .commands
            .iter()
            .find_map(|command| match command {
                RenderCommand::BoxShadow(shadow) => Some(shadow.radius),
                _ => None,
            })
            .expect("the shadow is painted")
    };
    assert_eq!(
        radius("display:block;width:60px;height:40px;box-shadow:0 0 0 10px black"),
        0.0
    );
    // A 4px radius under a 10px spread grows by 10 * (1 + (0.4 - 1)^3)
    // (CSS Backgrounds 3 §7.1.1), with or without a background.
    let rounded = radius(
        "display:block;width:60px;height:40px;border-radius:4px;\
         box-shadow:0 0 0 10px black",
    );
    assert!((rounded - 11.84).abs() < 1e-9, "{rounded}");
}

#[test]
fn blurred_box_shadows_fall_off_as_chromium_draws_them() {
    // A Gaussian of half the blur radius, inside the padding box for an
    // inset shadow and outside the border box for an outer one.
    let near = |got: [u8; 3], red: u8| {
        assert!(got[0].abs_diff(red) <= 12, "{got:?} against {red}");
    };
    let rgba = render_box(
        "display:block;margin:20px;width:120px;height:80px;border:4px solid black;\
         background:#eee;box-shadow:inset 10px 10px 8px #800",
        200,
        140,
    );
    for (x, y, red) in [
        (26, 60, 140),
        (30, 60, 157),
        (35, 60, 200),
        (40, 60, 232),
        (80, 32, 173),
        (140, 60, 238),
    ] {
        near(rgb_at(&rgba, 200, x, y), red);
    }
    let rgba = render_box(
        "display:block;margin:40px;width:120px;height:80px;background:#fff;\
         box-shadow:0 0 12px blue",
        200,
        160,
    );
    for (x, red) in [(24, 254), (30, 239), (34, 206), (38, 151)] {
        near(rgb_at(&rgba, 200, x, 80), red);
    }
}

#[test]
fn paint_single_page_outline_emits_basic_solid_outline() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let _box = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width: 60px; height: 60px; color: green; outline: 20px solid currentcolor"),
    );
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");
    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cr, PageBox::A4).expect("paint succeeds");

    let green_fills: Vec<_> = scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::Fill(fill) => match fill.brush {
                anyrender::Paint::Solid(color) if color == Color::from_rgba8(0, 128, 0, 255) => {
                    Some(fill)
                }
                _ => None,
            },
            _ => None, // cov:ignore: this collector intentionally ignores non-Fill scene commands
        })
        .collect();
    assert_eq!(green_fills.len(), 4);
}

#[test]
fn custom_highlight_paints_selected_text_before_its_glyphs() {
    use anyrender::types::Paint;
    use peniko::Color;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let head = doc.append_element(Some(html), "head", None::<&str>);
    let style = doc.append_element(Some(head), "style", None::<&str>);
    doc.append_text(
        style,
        "::highlight(sample) { background-color: rgb(0, 255, 255); }",
    );
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let paragraph = doc.append_element(Some(body), "p", Some("display:block"));
    let text = doc.append_text(paragraph, "a!");
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");
    let mut scene = Scene::new();
    paint_single_page_with_origin_and_page_context_named_with_fixed_page_width_and_highlights(
        &mut scene,
        &doc,
        &cr,
        PageBox::A4,
        0.0,
        0,
        1,
        false,
        None,
        None,
        PageBox::A4.width,
        &[TextHighlightRange {
            name: "sample".to_owned(),
            node: text,
            start_byte: 1,
            end_byte: 2,
        }],
    )
    .expect("paint succeeds");

    let highlight_index = scene
        .commands
        .iter()
        .position(|command| {
            matches!(command, RenderCommand::Fill(fill) if fill.brush == Paint::Solid(Color::from_rgba8(0, 255, 255, 255)))
        })
        .expect("selected text should have a custom highlight fill");
    let glyph_index = scene
        .commands
        .iter()
        .position(|command| matches!(command, RenderCommand::GlyphRun(_)))
        .expect("paragraph glyphs should be painted");
    assert!(highlight_index < glyph_index);
}

#[test]
fn custom_highlight_paints_only_on_the_line_holding_its_text() {
    use anyrender::types::Paint;
    use peniko::Color;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let head = doc.append_element(Some(html), "head", None::<&str>);
    let style = doc.append_element(Some(head), "style", None::<&str>);
    doc.append_text(
        style,
        "::highlight(sample) { background-color: rgb(0, 255, 255); }",
    );
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    // The paragraph is narrower than a word, so each word has a line of its own.
    let paragraph = doc.append_element(Some(body), "p", Some("display:block;width:1px"));
    let text = doc.append_text(paragraph, "aa bb");
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");
    let mut scene = Scene::new();
    paint_single_page_with_origin_and_page_context_named_with_fixed_page_width_and_highlights(
        &mut scene,
        &doc,
        &cr,
        PageBox::A4,
        0.0,
        0,
        1,
        false,
        None,
        None,
        PageBox::A4.width,
        &[TextHighlightRange {
            name: "sample".to_owned(),
            node: text,
            start_byte: 3,
            end_byte: 5,
        }],
    )
    .expect("paint succeeds");

    // The lines are told apart by the baselines of their glyphs: how a line's
    // text is cut into glyph runs depends on the font.
    let mut baselines: Vec<i64> = scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::GlyphRun(run) => Some(run),
            _ => None,
        })
        .flat_map(|run| {
            let origin = run.transform.translation();
            run.glyphs
                .iter()
                .map(move |glyph| ((origin.y + f64::from(glyph.y)) * 64.0).round() as i64)
        })
        .collect();
    baselines.sort_unstable();
    baselines.dedup();
    assert_eq!(baselines.len(), 2, "each word is on its own line");
    let highlight_fills = scene
        .commands
        .iter()
        .filter(|command| {
            matches!(command, RenderCommand::Fill(fill) if fill.brush == Paint::Solid(Color::from_rgba8(0, 255, 255, 255)))
        })
        .count();
    assert_eq!(
        highlight_fills, 1,
        "only the second line holds the selected text"
    );
}

/// Paint `<ruby>a<rt>…</rt></ruby>` with `ruby_style` in a paragraph with
/// `paragraph_style`, the first three bytes of the text node `annotation`
/// returns highlighted. `annotation` fills the `rt` element.
fn painted_ruby_annotation(
    paragraph_style: &str,
    ruby_style: &str,
    annotation: impl FnOnce(&mut Document, usize) -> usize,
) -> Scene {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let head = doc.append_element(Some(html), "head", None::<&str>);
    let style = doc.append_element(Some(head), "style", None::<&str>);
    doc.append_text(
        style,
        "::highlight(sample) { background-color: rgb(0, 255, 255); }",
    );
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let paragraph = doc.append_element(Some(body), "p", Some(paragraph_style));
    let ruby = doc.append_element(Some(paragraph), "ruby", Some(ruby_style));
    let base = doc.append_element(Some(ruby), "rb", Some("display:ruby-base"));
    doc.append_text(base, "a");
    let rt = doc.append_element(Some(ruby), "rt", Some("display:ruby-text;font-size:10px"));
    let text = annotation(&mut doc, rt);
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");
    let mut scene = Scene::new();
    paint_single_page_with_origin_and_page_context_named_with_fixed_page_width_and_highlights(
        &mut scene,
        &doc,
        &cr,
        PageBox::A4,
        0.0,
        0,
        1,
        false,
        None,
        None,
        PageBox::A4.width,
        &[TextHighlightRange {
            name: "sample".to_owned(),
            node: text,
            start_byte: 0,
            end_byte: 3,
        }],
    )
    .expect("paint succeeds");
    scene
}

/// The rectangles the `::highlight(sample)` background of `scene` fills.
fn highlight_fills(scene: &Scene) -> Vec<kurbo::Rect> {
    use anyrender::types::Paint;

    scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::Fill(fill)
                if fill.brush == Paint::Solid(Color::from_rgba8(0, 255, 255, 255)) =>
            {
                Some(kurbo::Shape::bounding_box(
                    &(fill.transform * fill.shape.clone()),
                ))
            }
            _ => None,
        })
        .collect()
}

/// Paint a ruby `<ruby>a<rt>xyz</rt></ruby>` with `ruby_style` in a
/// paragraph with `paragraph_style`, the text of its annotation
/// highlighted, and return the highlight's rectangles and the origins of the
/// annotation's glyphs.
fn highlighted_ruby_annotation(
    paragraph_style: &str,
    ruby_style: &str,
) -> (Vec<kurbo::Rect>, Vec<kurbo::Point>) {
    let scene = painted_ruby_annotation(paragraph_style, ruby_style, |doc, rt| {
        doc.append_text(rt, "xyz")
    });
    let highlights = highlight_fills(&scene);
    let glyphs = scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::GlyphRun(run) if run.glyphs.len() == 3 => Some(
                run.glyphs
                    .iter()
                    .map(|glyph| {
                        run.transform * kurbo::Point::new(f64::from(glyph.x), f64::from(glyph.y))
                    })
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .next()
        .expect("the annotation's glyphs should be painted");
    (highlights, glyphs)
}

#[test]
fn custom_highlight_of_an_annotation_with_several_runs_paints_once() {
    // The annotation's text changes colour, so its line holds two runs.
    let scene =
        painted_ruby_annotation("display:block;font-size:20px", "display:ruby", |doc, rt| {
            let text = doc.append_text(rt, "xyz");
            let span = doc.append_element(Some(rt), "span", Some("color:rgb(255,0,0)"));
            doc.append_text(span, "w");
            text
        });
    let fills = highlight_fills(&scene);
    assert_eq!(fills.len(), 1, "{fills:?}");
    assert!(fills[0].width() > 0.0, "{fills:?}");
}

#[test]
fn custom_highlight_paints_the_text_of_a_ruby_annotation() {
    let (highlights, glyphs) =
        highlighted_ruby_annotation("display:block;font-size:20px", "display:ruby");
    assert_eq!(highlights.len(), 1, "{highlights:?}");
    let rect = highlights[0];
    for glyph in &glyphs {
        assert!(
            rect.x0 <= glyph.x + 1e-3
                && glyph.x < rect.x1
                && rect.y0 < glyph.y
                && glyph.y <= rect.y1,
            "{rect:?} {glyphs:?}"
        );
    }
    // The highlight covers the annotation's smaller text, not the line of
    // its base.
    assert!(rect.height() < 20.0, "{rect:?}");
}

#[test]
fn custom_highlight_skips_hidden_text_on_a_line_with_visible_text() {
    use anyrender::types::Paint;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let head = doc.append_element(Some(html), "head", None::<&str>);
    let style = doc.append_element(Some(head), "style", None::<&str>);
    doc.append_text(
        style,
        "::highlight(sample) { background-color: rgb(0, 255, 255); }",
    );
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let paragraph = doc.append_element(Some(body), "p", Some("display:block"));
    doc.append_text(paragraph, "seen ");
    let hidden = doc.append_element(Some(paragraph), "span", Some("visibility:hidden"));
    let text = doc.append_text(hidden, "unseen");
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");
    let mut scene = Scene::new();
    paint_single_page_with_origin_and_page_context_named_with_fixed_page_width_and_highlights(
        &mut scene,
        &doc,
        &cr,
        PageBox::A4,
        0.0,
        0,
        1,
        false,
        None,
        None,
        PageBox::A4.width,
        &[TextHighlightRange {
            name: "sample".to_owned(),
            node: text,
            start_byte: 0,
            end_byte: 6,
        }],
    )
    .expect("paint succeeds");
    assert!(!scene.commands.iter().any(|command| matches!(
        command,
        RenderCommand::Fill(fill) if fill.brush == Paint::Solid(Color::from_rgba8(0, 255, 255, 255))
    )));
}

#[test]
fn custom_highlight_of_a_ruby_annotation_follows_it_in_a_right_to_left_line() {
    let (highlights, glyphs) =
        highlighted_ruby_annotation("display:block;font-size:20px;direction:rtl", "display:ruby");
    assert_eq!(highlights.len(), 1, "{highlights:?}");
    let rect = highlights[0];
    for glyph in &glyphs {
        assert!(
            rect.x0 <= glyph.x + 1e-3
                && glyph.x < rect.x1
                && rect.y0 < glyph.y
                && glyph.y <= rect.y1,
            "{rect:?} {glyphs:?}"
        );
    }
}

#[test]
fn custom_highlight_of_an_inter_character_ruby_annotation_runs_down_its_text() {
    let (highlights, glyphs) = highlighted_ruby_annotation(
        "display:block;font-size:20px",
        "display:ruby;ruby-position:inter-character",
    );
    assert!(!highlights.is_empty());
    let bounds = highlights
        .iter()
        .fold(highlights[0], |bounds, rect| bounds.union(*rect));
    assert!(bounds.height() > bounds.width(), "{bounds:?}");
    for glyph in &glyphs {
        assert!(
            bounds.x0 - 1e-3 <= glyph.x && glyph.x <= bounds.x1 + 1e-3,
            "{bounds:?} {glyphs:?}"
        );
    }
}

#[test]
fn paint_single_page_opacity_wraps_element_subtree_in_one_layer() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let _box = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width: 60px; height: 60px; background: red; opacity: 0.5"),
    );
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");
    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cr, PageBox::A4).expect("paint succeeds");

    let layers: Vec<_> = scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::PushLayer(layer) => Some(layer),
            _ => None,
        })
        .collect();
    assert_eq!(layers.len(), 1);
    assert!((layers[0].alpha - 0.5).abs() < f32::EPSILON);
    assert!(
        scene
            .commands
            .iter()
            .filter(|command| matches!(command, RenderCommand::PopLayer))
            .count()
            >= 1
    );
}

#[test]
fn paint_single_page_blurred_text_shadow_uses_a_filtered_layer() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let p = doc.append_element(
        Some(body),
        "p",
        Some("display:block;color: black; text-shadow: 3px 4px 5px red"),
    );
    doc.append_text(p, "blur");
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");
    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cr, PageBox::A4).expect("paint succeeds");

    let filtered_layers = scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::PushLayer(layer) if layer.filter.is_some() => Some(layer),
            _ => None,
        })
        .count();
    assert_eq!(
        filtered_layers, 1,
        "blurred text-shadow should paint its glyph mask through one filtered layer"
    );
}

#[test]
fn paint_single_page_compiles_and_returns_result() {
    let doc = Document::new();
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cr, PageBox::A4).expect("paint succeeds");
    // canvas white fill is now emitted even for empty Document
    assert_eq!(
        scene
            .commands
            .iter()
            .filter(|c| matches!(c, RenderCommand::Fill(_)))
            .count(),
        1,
        "empty Document should emit 1 canvas Fill (white)"
    );
}

#[test]
fn paint_single_page_canvas_background_site_is_noop_at_m1_4() {
    // canvas fill site is now active (paints white page background).
    // This test previously pinned the no-op state; now it pins that 1 canvas Fill is emitted.
    let (doc, cr) = hello_world_paint_setup();
    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cr, PageBox::A4).expect("paint succeeds");
    let fill_commands: Vec<_> = scene
        .commands
        .iter()
        .filter(|c| matches!(c, RenderCommand::Fill(_)))
        .collect();
    assert_eq!(
        fill_commands.len(),
        1,
        "canvas site should emit 1 Fill (white page background), got {:?}",
        fill_commands.len()
    );
}

#[test]
fn paint_single_page_uses_page_background_color_before_document_canvas() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let _text = doc.append_text(body, "Hi");
    let mut rules = build_rule_tree(&doc);
    rules.add_stylesheet(
        "@page { color: green; background-color: yellow; background-image: none }",
        raikiri_style::Origin::Author,
    );
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cr, PageBox::A4).expect("paint succeeds");
    // Force the matcher below through its non-fill arm as well as the
    // page-background fill arm.
    scene.commands.push(RenderCommand::PopLayer);

    let fill = scene
        .commands
        .iter()
        .rev()
        .find_map(|command| match command {
            RenderCommand::Fill(command) => Some(&command.brush),
            _ => None,
        })
        .expect("canvas fill command");
    assert_eq!(
        fill,
        &anyrender::Paint::Solid(peniko::Color::from_rgba8(255, 255, 0, 255))
    );
}

#[test]
fn an_auto_body_margin_places_direct_text_like_a_zero_margin() {
    fn first_glyph_x(style: &str) -> f64 {
        let mut doc = Document::new();
        let html = doc.append_element(Some(0), "html", Some("display:block"));
        // The body is a block box whatever else its style says.
        let style = format!("display:block;{style}");
        let body = doc.append_element(Some(html), "body", Some(&style));
        doc.append_text(body, "direct body text");
        let rules = build_rule_tree(&doc);
        let cascade = cascade(&doc, &rules).expect("cascade Ok");
        layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout Ok");
        let mut scene = Scene::new();
        paint_single_page(&mut scene, &doc, &cascade, PageBox::A4).expect("paint succeeds");
        scene
            .commands
            .iter()
            .find_map(|command| match command {
                RenderCommand::GlyphRun(run) => run
                    .glyphs
                    .first()
                    .map(|glyph| (run.transform * kurbo::Point::new(f64::from(glyph.x), 0.0)).x),
                _ => None,
            })
            .expect("a glyph run")
    }

    // The used value of an `auto` margin on a block whose width is `auto` is
    // zero (CSS 2.1 section 10.3.3).
    let zero = first_glyph_x("margin-left:0;background-color:red");
    assert_eq!(first_glyph_x("margin-left:auto;background-color:red"), zero);
    assert_eq!(first_glyph_x("margin-left:12px"), zero + 12.0);
}

#[test]
fn paint_img_filename_color_uses_padding_aware_background_path() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let img = doc.append_element(
        Some(body),
        "img",
        Some("width:20px;height:10px;padding:2px"),
    );
    doc.set_element_attributes(img, vec![("src".into(), "red.png".into())]);
    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout Ok");
    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cascade, PageBox::A4).expect("paint succeeds");
    assert!(scene.commands.iter().any(|command| {
        matches!(
            command,
            RenderCommand::Fill(fill)
                if fill.brush == anyrender::Paint::Solid(peniko::Color::from_rgba8(255, 0, 0, 255))
        )
    }));
}

#[test]
fn paint_single_page_without_body_returns_early() {
    // Fragment (Document → direct `<p>` child, no `<body>`): `paint_document`
    // returns early, but still emits the white canvas background.
    let mut doc = Document::new();
    let p = doc.append_element(Some(0), "p", Some("display:block"));
    let _t = doc.append_text(p, "Hi");
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    // Do not call `layout_single_page` here (it returns Err); test canvas painting alone.
    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cr, PageBox::A4).expect("paint succeeds");
    assert_eq!(
        scene
            .commands
            .iter()
            .filter(|c| matches!(c, RenderCommand::Fill(_)))
            .count(),
        1,
        "fragment (no body) should emit 1 canvas Fill (white) even without body"
    );
    assert_eq!(
        scene
            .commands
            .iter()
            .filter(|c| matches!(c, RenderCommand::GlyphRun(_)))
            .count(),
        0,
        "fragment should emit no GlyphRun"
    );
}

#[test]
fn paint_single_page_skips_zero_size_subtree() {
    // Pin that a zero-size element modeling display:none (Display::None,
    // explicit size) is not walked. This checks `paint_element`'s early return
    // (the layout-side `empty_display_none_leaf...` test covers that side).
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    // Put the hidden element directly under body (display:none with an explicit size).
    let hidden = doc.append_element(
        Some(body),
        "hidden",
        Some("display:none;width:100px;height:50px"),
    );
    let _child_of_hidden = doc.append_text(hidden, "should not be painted");
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");
    // The hidden element should have zero layout size (taffy LayoutOutput::HIDDEN).
    let hidden_layout = doc.get_node(hidden).unwrap().layout();
    assert_eq!(
        hidden_layout.size.width, 0.0,
        "display:none should have zero size after taffy layout"
    );
    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cr, PageBox::A4).expect("paint succeeds");
    // Its text must emit no glyph runs, whether or not text painting is implemented.
    let glyph_commands: Vec<_> = scene
        .commands
        .iter()
        .filter(|c| matches!(c, RenderCommand::GlyphRun(_)))
        .collect();
    assert!(
        glyph_commands.is_empty(),
        "text inside display:none subtree should not be painted, got {}",
        glyph_commands.len()
    );
}

#[test]
fn paint_single_page_clips_overflow_hidden_descendants() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let container = doc.append_element(
        Some(body),
        "div",
        Some("display:block;width:70px;height:70px;overflow:hidden"),
    );
    let _child = doc.append_element(
        Some(container),
        "div",
        Some("display:block;width:200px;height:20px;background:blue"),
    );
    let rules = raikiri_style::build_rule_tree(&doc);
    let cr = raikiri_style::cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");

    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cr, PageBox::A4).expect("paint succeeds");
    let clips = scene
        .commands
        .iter()
        .filter(|command| matches!(command, RenderCommand::PushClipLayer(_)))
        .count();
    let pops = scene
        .commands
        .iter()
        .filter(|command| matches!(command, RenderCommand::PopLayer))
        .count();
    assert_eq!(clips, 1, "overflow:hidden should push one descendant clip");
    assert_eq!(pops, clips, "every overflow clip must be popped");
}

#[test]
fn paint_single_page_paints_zero_size_display_block_subtree() {
    // The display:none test alone would pass even with the old size == 0
    // skip rule, so it cannot prevent regressions in the `is_display_none`
    // fix. This tests the converse: put a text child inside a display:block
    // container of size 0 and assert that a GlyphRun **is emitted**. Under
    // the old size-based skip, the container and its child would be skipped,
    // losing the GlyphRun. Under the current `is_display_none` check, the
    // Display::Block container is walked and the child's GlyphRun is emitted.
    // This distinguishes zero-size blocks from hidden elements.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let container = doc.append_element(
        Some(body),
        "container",
        Some("display:block; width: 0px; height: 0px"),
    );
    let _text = doc.append_text(container, "visible");
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");

    // Sanity check: honor the explicit zero width and height.
    let container_layout = doc.get_node(container).unwrap().layout();
    assert_eq!(
        container_layout.size.width, 0.0,
        "zero-size Display::Block container should keep size.width = 0"
    );
    assert_eq!(
        container_layout.size.height, 0.0,
        "zero-size Display::Block container should keep size.height = 0"
    );

    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cr, PageBox::A4).expect("paint succeeds");
    let glyph_commands: Vec<_> = scene
        .commands
        .iter()
        .filter(|c| matches!(c, RenderCommand::GlyphRun(_)))
        .collect();
    assert_eq!(
        glyph_commands.len(),
        1,
        "text inside zero-size Display::Block container must still be painted (overflow: visible \
             default), got {}",
        glyph_commands.len()
    );
}

#[test]
fn paint_single_page_hello_world_emits_one_glyph_run() {
    // Pin that hello-world "Hi" emits one GlyphRun.
    let (doc, cr) = hello_world_paint_setup();
    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cr, PageBox::A4).expect("paint succeeds");
    let glyph_commands: Vec<_> = scene
        .commands
        .iter()
        .filter(|c| matches!(c, RenderCommand::GlyphRun(_)))
        .collect();
    assert_eq!(
        glyph_commands.len(),
        1,
        "hello world 'Hi' should emit exactly 1 GlyphRun, got {}",
        glyph_commands.len()
    );
}

#[test]
fn paint_single_page_line_break_anywhere_paints_text() {
    let scene = decorated_text_scene_with_text(
        "width:16px; line-height:1; font-family:monospace; line-break:anywhere",
        "aa-a.a)a,a）a",
    );
    assert!(
        scene
            .commands
            .iter()
            .any(|command| matches!(command, RenderCommand::GlyphRun(_))),
        "line-break:anywhere should still emit a glyph run", // cov:ignore: assertion message runs only on failure
    );
}

#[test]
fn paint_single_page_uses_inherited_color_as_brush() {
    // `<p style="color:red">` passes red through the cascade to its text brush
    // (255, 0, 0, 255); guard the cascade-to-shaping path against regressions.
    use anyrender::types::Paint;
    use peniko::Color;

    let (doc, cr) = hello_world_paint_setup();
    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cr, PageBox::A4).expect("paint succeeds");
    let RenderCommand::GlyphRun(glyph_cmd) = scene
        .commands
        .iter()
        .find(|c| matches!(c, RenderCommand::GlyphRun(_)))
        .expect("must have 1 GlyphRun")
    else {
        unreachable!()
    };
    match &glyph_cmd.brush {
        Paint::Solid(color) => {
            assert_eq!(
                *color,
                Color::from_rgba8(255, 0, 0, 255),
                "inline color:red must produce Color::from_rgba8(255,0,0,255) brush"
            );
        }
        other => panic!(
            "expected Paint::Solid, got {:?}",
            std::mem::discriminant(other)
        ),
    }
}

#[test]
fn paint_single_page_underline_uses_decoration_color() {
    use anyrender::types::Paint;
    use peniko::Color;

    let scene = decorated_text_scene(
        "color:red; text-decoration-line:underline; text-decoration-color:blue",
    );
    let fills: Vec<_> = scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::Fill(fill) => Some(fill),
            _ => None,
        })
        .collect();
    assert_eq!(fills.len(), 2, "canvas + one underline fill expected");
    match &fills[1].brush {
        Paint::Solid(color) => assert_eq!(*color, Color::from_rgba8(0, 0, 255, 255)),
        // cov:ignore: the recording scene stores this brush as a solid
        // color for every supported decoration style.
        other => panic!("expected a solid decoration brush, got {other:?}"),
    }
}

#[test]
fn paint_single_page_text_decoration_line_keywords_paint_all_three_lines() {
    let scene = decorated_text_scene(
        "text-decoration-line: underline overline line-through; text-decoration-color:green",
    );
    let fills = scene
        .commands
        .iter()
        .filter(|command| matches!(command, RenderCommand::Fill(_)))
        .count();
    // cov:ignore: the assertion message is evaluated only when this
    // regression assertion fails.
    assert_eq!(
        fills, 4,
        "canvas plus underline, overline, and line-through fills expected"
    );
}

#[test]
fn paint_single_page_text_decoration_paints_around_glyphs_in_css_order() {
    let scene = decorated_text_scene(
        "text-decoration-line: underline overline line-through; text-decoration-style:solid",
    );
    let glyph_index = scene
        .commands
        .iter()
        .position(|command| matches!(command, RenderCommand::GlyphRun(_)))
        .expect("decorated text must emit a GlyphRun");
    let before_glyph_fills = scene.commands[..glyph_index]
        .iter()
        .filter(|command| matches!(command, RenderCommand::Fill(_)))
        .count();
    let after_glyph_fills = scene.commands[glyph_index + 1..]
        .iter()
        .filter(|command| matches!(command, RenderCommand::Fill(_)))
        .count();
    // The canvas plus underline/overline precede text; line-through is
    // painted after the glyph run.
    assert_eq!(before_glyph_fills, 3);
    assert_eq!(after_glyph_fills, 1);
}

#[test]
fn paint_single_page_nested_decorations_follow_line_order() {
    use anyrender::types::Paint;
    use peniko::Color;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let parent = doc.append_element(
        Some(body),
        "p",
        Some("display:block;text-decoration-line:overline; text-decoration-color:red"),
    );
    let child = doc.append_element(
        Some(parent),
        "span",
        Some("text-decoration-line:underline; text-decoration-color:blue"),
    );
    let _text = doc.append_text(child, "nested");
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");

    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cr, PageBox::A4).expect("paint succeeds");
    let fills: Vec<_> = scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::Fill(fill) => Some(fill),
            _ => None,
        })
        .collect();
    assert_eq!(fills.len(), 3);
    // Underline is the bottommost decoration; overline is above it.
    assert!(matches!(
        &fills[1].brush,
        Paint::Solid(color) if *color == Color::from_rgba8(0, 0, 255, 255)
    ));
    assert!(matches!(
        &fills[2].brush,
        Paint::Solid(color) if *color == Color::from_rgba8(255, 0, 0, 255)
    ));
}

#[test]
fn paint_single_page_text_decoration_styles_reach_scene() {
    let cases = [
        ("solid", Some(2), 0),
        ("double", Some(3), 0),
        ("dotted", None, 0),
        ("dashed", Some(1), 1),
        ("wavy", Some(1), 1),
    ];
    for (style, expected_fills, expected_strokes) in cases {
        let scene = decorated_text_scene(&format!(
            "text-decoration-line:underline; text-decoration-style:{style}"
        ));
        let fills = scene
            .commands
            .iter()
            .filter(|command| matches!(command, RenderCommand::Fill(_)))
            .count();
        let strokes = scene
            .commands
            .iter()
            .filter(|command| matches!(command, RenderCommand::Stroke(_)))
            .count();
        if let Some(expected_fills) = expected_fills {
            // cov:ignore: the assertion message is evaluated only when
            // this per-style regression assertion fails.
            assert_eq!(
                fills, expected_fills,
                "unexpected Fill count for text-decoration-style:{style}"
            );
        } else {
            // cov:ignore: the assertion message is evaluated only when
            // this dotted-style regression assertion fails.
            assert!(
                fills > 1,
                "dotted decoration must emit at least one dot in addition to the canvas fill"
            );
        }
        // cov:ignore: the assertion message is evaluated only when this
        // per-style regression assertion fails.
        assert_eq!(
            strokes, expected_strokes,
            "unexpected Stroke count for text-decoration-style:{style}"
        );
    }
}

#[test]
fn paint_single_page_html_decoration_propagates_into_body() {
    use anyrender::types::Paint;
    use peniko::Color;

    let mut doc = Document::new();
    let html = doc.append_element(
        Some(0),
        "html",
        Some("text-decoration-line:underline; text-decoration-color:red"),
    );
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let p = doc.append_element(
        Some(body),
        "p",
        Some("display:block;color:blue; text-decoration-line:none"),
    );
    let _text = doc.append_text(p, "root");
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");

    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cr, PageBox::A4).expect("paint succeeds");
    let fills: Vec<_> = scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::Fill(fill) => Some(fill),
            _ => None,
        })
        .collect();
    // The canvas and html-originated underline are both fills.
    // cov:ignore: the assertion message is evaluated only when this
    // root-decoration regression assertion fails.
    assert_eq!(fills.len(), 2, "html decoration must reach body text");
    match &fills[1].brush {
        Paint::Solid(color) => assert_eq!(*color, Color::from_rgba8(255, 0, 0, 255)),
        // cov:ignore: the recording scene stores this brush as a solid
        // color for every supported decoration style.
        other => panic!("expected a solid root decoration brush, got {other:?}"),
    }
}

#[test]
fn paint_single_page_ancestor_decoration_propagates_and_keeps_origin_color() {
    use anyrender::types::Paint;
    use peniko::Color;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let parent = doc.append_element(
        Some(body),
        "p",
        Some("display:block;color:red; text-decoration-line:underline"),
    );
    let child = doc.append_element(
        Some(parent),
        "span",
        Some("color:blue; text-decoration-line:none"),
    );
    let _text = doc.append_text(child, "child");
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");

    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cr, PageBox::A4).expect("paint succeeds");
    let glyph = scene
        .commands
        .iter()
        .find_map(|command| match command {
            RenderCommand::GlyphRun(glyph) => Some(glyph),
            _ => None,
        })
        .expect("child text must paint");
    match &glyph.brush {
        Paint::Solid(color) => assert_eq!(*color, Color::from_rgba8(0, 0, 255, 255)),
        // cov:ignore: the recording scene stores the text brush as a
        // solid color on this path.
        other => panic!("expected a solid text brush, got {other:?}"),
    }
    let decoration = scene
        .commands
        .iter()
        .rev()
        .find_map(|command| match command {
            RenderCommand::Fill(fill) => Some(fill),
            // cov:ignore: this search intentionally skips glyph/stroke
            // commands until it reaches the final decoration Fill.
            _ => None,
        })
        .expect("propagated underline must paint");
    match &decoration.brush {
        Paint::Solid(color) => assert_eq!(*color, Color::from_rgba8(255, 0, 0, 255)),
        // cov:ignore: the recording scene stores this brush as a solid
        // color for every supported decoration style.
        other => panic!("expected a solid decoration brush, got {other:?}"),
    }
}

#[test]
fn paint_single_page_positions_glyphs_via_absolute_offset() {
    // Match exactly how the body/p/text accumulated locations appear in the
    // `draw_glyphs` transform.
    //
    // A weak `translation >= 0` check also passes for an identity transform
    // (which omits accumulation entirely). Add a nonzero taffy margin to `<p>`
    // so p.location.x/y is nonzero and the accumulation logic is exercised.
    // Expected: body.location + p.location + text.location (block-flow
    // accumulation).
    //
    // `apply_computed_to_style` converts cascade values to taffy through
    // `bridge_margin`, so the cascade's initial zero overwrites a hand-built
    // taffy `Style { margin: ... }`. Specify the margin through inline CSS
    // (`style="margin: ..."`) instead; this also matches the production
    // code path.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    // `margin: 20px 0px 0px 20px` (top=20, right=0, bottom=0, left=20)
    // recreates the old hand-built shape in CSS. Specify `0px` explicitly:
    // raikiri-style `parse_length_value` does not accept bare unitless `0`
    // in this spec subset, so all four shorthand sides need units.
    // Preserve `color:red` by concatenating it: an existing assertion uses
    // it to catch brush-path regressions.
    let p = doc.append_element(
        Some(body),
        "p",
        Some("display:block;margin: 20px 0px 0px 20px; color: red"),
    );
    let text = doc.append_text(p, "Hi");
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");

    // The paragraph's top margin collapses through its ordinary body;
    // accumulating both boxes must still reach (20,20) in page-area space.
    let p_loc = doc.get_node(p).unwrap().layout().location;
    assert!(
        p_loc.x >= 20.0,
        "p.location.x should reflect margin=20, got {}",
        p_loc.x
    );
    assert!(
        p_loc.y + doc.get_node(body).unwrap().layout().location.y >= 20.0,
        "the body's collapsed margin must contribute to the paragraph origin"
    );

    // Expected accumulated location = body.location + p.location + text.location.
    let (expected_x, expected_y) =
        [body, p, text]
            .iter()
            .fold((0.0f32, 0.0f32), |(ax, ay), &id| {
                let loc = doc.get_node(id).unwrap().layout().location;
                (ax + loc.x, ay + loc.y)
            });

    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cr, PageBox::A4).expect("paint succeeds");
    let RenderCommand::GlyphRun(glyph_cmd) = scene
        .commands
        .iter()
        .find(|c| matches!(c, RenderCommand::GlyphRun(_)))
        .expect("must have 1 GlyphRun")
    else {
        unreachable!()
    };
    // Affine translation is in `[4, 5]` of `as_coeffs()` (2D identity plus
    // translation). kurbo::Affine has no translation() getter, so decode
    // those coefficients directly.
    let coeffs = glyph_cmd.transform.as_coeffs();
    let epsilon = 1e-5f64;
    assert!(
        (coeffs[4] - expected_x as f64).abs() < epsilon,
        "translation.x = {}, expected accumulated = {} (body {} + p {} + text {})",
        coeffs[4],
        expected_x,
        doc.get_node(body).unwrap().layout().location.x,
        doc.get_node(p).unwrap().layout().location.x,
        doc.get_node(text).unwrap().layout().location.x,
    );
    assert!(
        (coeffs[5] - expected_y as f64).abs() < epsilon,
        "translation.y = {}, expected accumulated = {} (body {} + p {} + text {})",
        coeffs[5],
        expected_y,
        doc.get_node(body).unwrap().layout().location.y,
        doc.get_node(p).unwrap().layout().location.y,
        doc.get_node(text).unwrap().layout().location.y,
    );
}

/// `<html><head></head><body><p><span style="{span_style}">Sub</span></p></body></html>`
/// After processing it, return the absolute y of the first glyph (the run's
/// y translation plus the glyph's own y) of the only GlyphRun for the Text inside `<span>`. If `span_style` is `None`,
/// omit the `style` attribute (no author `vertical-align`, so the cascade
/// uses the initial `VerticalAlign::Baseline`).
///
/// Neither `<p>` nor `<span>` specifies an author font-size, so the CSS
/// initial value (16px) is the used font-size. The parent (`<p>`) used
/// font-size underlying the `vertical-align: sub` / `super` shift in
/// [`crate::walk::vertical_align_shift_px`] is thus always 16px here.
/// Shared helper for the `paint_single_page_vertical_align_*` tests.
///
fn span_text_glyph_y(span_style: Option<&str>) -> f32 {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let p = doc.append_element(Some(body), "p", Some("display:block"));
    let span = doc.append_element(Some(p), "span", span_style);
    let _text = doc.append_text(span, "Sub");
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");

    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cr, PageBox::A4).expect("paint succeeds");
    let RenderCommand::GlyphRun(glyph_cmd) = scene
        .commands
        .iter()
        .find(|c| matches!(c, RenderCommand::GlyphRun(_)))
        .expect("must have 1 GlyphRun")
    else {
        unreachable!()
    };
    glyph_y(glyph_cmd)
}

/// Absolute y of the first glyph of `run`: the inline engine places glyphs
/// on the baseline inside the run.
fn glyph_y(run: &anyrender::recording::GlyphRunCommand) -> f32 {
    run.transform.as_coeffs()[5] as f32 + run.glyphs.first().map_or(0.0, |glyph| glyph.y)
}

#[test]
fn paint_single_page_vertical_align_explicit_baseline_matches_implicit_default() {
    // `vertical-align: baseline` (explicit author value, spec initial)
    // must contribute the same zero shift as no author declaration at
    // all — pins that `VerticalAlign::Baseline` isn't accidentally
    // routed into a nonzero arm.
    let implicit_y = span_text_glyph_y(None);
    let explicit_y = span_text_glyph_y(Some("vertical-align: baseline"));
    assert_eq!(
        implicit_y, explicit_y,
        "explicit `vertical-align: baseline` must not shift relative to the implicit default"
    );
}

#[test]
fn paint_single_page_vertical_align_sub_on_block_level_element_does_not_shift() {
    // CSS 2.1 §10.8.1 "Applies to: inline-level and 'table-cell'
    // elements" <https://www.w3.org/TR/CSS21/visudet.html#propdef-vertical-align> —
    // a block-level box's `vertical-align: sub` must not shift its
    // text, pinning `vertical_align_shift_px`'s `DisplayValue` gate.
    let baseline_y = span_text_glyph_y(None); // <span> is inline by default (CSS initial)
    let block_y = span_text_glyph_y(Some("display: block; vertical-align: sub"));
    assert_eq!(
        baseline_y, block_y,
        "block-level vertical-align: sub must not contribute a shift"
    );
}

#[test]
fn paint_single_page_skips_empty_text() {
    // An empty Text node has no glyph on any line and must silently skip
    // `draw_glyphs`.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let p = doc.append_element(Some(body), "p", Some("display:block"));
    let _t = doc.append_text(p, ""); // ← empty text
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");
    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cr, PageBox::A4).expect("paint succeeds");
    let glyph_commands: Vec<_> = scene
        .commands
        .iter()
        .filter(|c| matches!(c, RenderCommand::GlyphRun(_)))
        .collect();
    assert!(
        glyph_commands.is_empty(),
        "empty text should not emit any GlyphRun, got {}",
        glyph_commands.len()
    );
}

#[test]
fn paint_single_page_can_be_called_multiple_times() {
    // Paint the same Document twice and require the same command sequence
    // both times (no state mutation, reentrancy). Catch silent regressions
    // if paint-side caching is added later.
    let (doc, cr) = hello_world_paint_setup();

    let mut scene1 = Scene::new();
    paint_single_page(&mut scene1, &doc, &cr, PageBox::A4).expect("paint succeeds");
    let count1 = scene1.commands.len();
    let glyph_count1 = scene1
        .commands
        .iter()
        .filter(|c| matches!(c, RenderCommand::GlyphRun(_)))
        .count();

    let mut scene2 = Scene::new();
    paint_single_page(&mut scene2, &doc, &cr, PageBox::A4).expect("paint succeeds");
    let count2 = scene2.commands.len();
    let glyph_count2 = scene2
        .commands
        .iter()
        .filter(|c| matches!(c, RenderCommand::GlyphRun(_)))
        .count();

    assert_eq!(
        count1, count2,
        "total command count must be identical across calls"
    );
    assert_eq!(
        glyph_count1, glyph_count2,
        "GlyphRun count must be identical across calls"
    );
    assert_eq!(glyph_count1, 1, "hello world must emit exactly 1 GlyphRun");
}

/// Check that text inside HTML hidden elements (`<style>` / `<script>` /
/// `<noscript>` / `<datalist>` / `<noembed>` / `<noframes>` / `<rp>` and others)
/// does not leak into the rendered output.
/// Surrounding text must remain visible as well.
///
/// In each fixture:
/// - Put "before" text before the inert element and "after" text after it;
///   both must be painted (two GlyphRuns).
/// - Raw text inside the inert element must not be painted (no leak).
///
/// Merely testing for zero painted glyphs would also pass if the inert filter
/// wrongly removed the **entire** subtree. The three-way check (keep before
/// and after; drop inert content) verifies that the filter is precise.
///
/// HTML LS §15.3.1 "Hidden elements"
/// (<https://html.spec.whatwg.org/multipage/rendering.html#hidden-elements>)
/// is the primary source.
fn assert_inert_html_content_not_painted(html: &[u8], fixture_label: &str) {
    use raikiri_html::{ParseOptions, parse};

    let opts = ParseOptions::new();
    // The cascade below has no UA sheet: the body is made a block box so it
    // lays its text out.
    let html = String::from_utf8_lossy(html).replace("<body>", "<body style=\"display:block\">");
    let uncascaded = parse(html.as_bytes(), &opts).expect("parse ok");
    let mut doc = uncascaded.dom;
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");

    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cr, PageBox::A4).expect("paint succeeds");

    let glyph_commands: Vec<_> = scene
        .commands
        .iter()
        .filter_map(|c| match c {
            RenderCommand::GlyphRun(cmd) => Some(cmd),
            _ => None,
        })
        .collect();
    // Exactly two GlyphRuns (before + after): a leak yields three, while a
    // lost boundary yields one or zero. Also detect over-filtering.
    assert_eq!(
        glyph_commands.len(),
        2,
        "[{fixture_label}] expected 2 GlyphRuns (before + after), got {}. \
             Any extra run indicates inert-element text leaked into paint.",
        glyph_commands.len()
    );
    // 2-of-3 selection (before + inert
    // A count of two could still pass if one boundary vanished while inert
    // content survived. Pin the total glyph count to "before" (6 chars) plus
    // "after" (5 chars) = 11. Leaked inert content increases the count;
    // losing boundary text decreases it. Each caller of
    // `assert_inert_html_content_not_painted` must use the same
    // "before…after" fixture text.
    let total_glyphs: usize = glyph_commands.iter().map(|cmd| cmd.glyphs.len()).sum();
    assert_eq!(
        total_glyphs,
        "before".len() + "after".len(),
        "[{fixture_label}] total glyph count must equal len('before') + len('after') = 11, \
             got {total_glyphs}. Any deviation indicates either inert-element leak (too many) \
             or boundary text drop (too few) — 2-of-3 selection also fails this exact match."
    );
}

#[test]
fn paint_single_page_skips_style_subtree_content() {
    // <body>before<style>#a{color:red}</style>after</body>
    // HTML LS §15.3.1 "Hidden elements" covers <style>; its raw text
    // (`#a{color:red}`) must not be painted. The before/after text
    // must be painted (two GlyphRuns).
    assert_inert_html_content_not_painted(
        b"<html><head></head><body>before<style>#a{color:red}</style>after</body></html>",
        "style",
    );
}

#[test]
fn paint_single_page_skips_script_subtree_content() {
    // <body>before<script>alert(1)</script>after</body>
    // Do not paint <script> raw text (HTML LS §4.12.1).
    assert_inert_html_content_not_painted(
        b"<html><head></head><body>before<script>alert(1)</script>after</body></html>",
        "script",
    );
}

#[test]
fn paint_single_page_skips_noscript_subtree_content() {
    // <body>before<noscript>fallback</noscript>after</body>
    // With scripting_enabled=true (html5ever default, inherited in parse.rs),
    // <noscript> content is tokenized as raw text and must not be painted.
    // If scripting_enabled becomes false, quarantine and redesign this test.
    assert_inert_html_content_not_painted(
        b"<html><head></head><body>before<noscript>fallback</noscript>after</body></html>",
        "noscript",
    );
}

// Four remaining §15.3.1 elements (datalist / noembed / noframes / rp).
// Like style / script / noscript / template fixtures, these use the
// same three-way check (`before` + `after` = 11 glyphs; leaked inert text
// makes total_glyphs > 11).
//
// HTML5 parsing behavior for each element:
// - `<datalist>` is a normal element; its character tokens remain Text
//   children (HTML LS §4.10.8). Even if author CSS overrides §15.3.1's
//   UA `display:none`, the paint-side predicate skips its subtree.
// - `<noembed>` / `<noframes>` switch to the RAWTEXT tokenizer in the
//   "in body" insertion mode (HTML LS §13.2.6.4.7); their text is one child.
// - `<rp>` is parsed as a normal element. Even outside `<ruby>`, "in body"
//   inserts it normally (when the current node is not ruby / rtc, only a
//   parse error is marked; structure remains, HTML LS §13.2.6.4.7).
//   The §15.3.1 hidden-elements rule sets `display: none` unconditionally;
//   §15.3.4 "Phrasing content" only styles ruby / rt, not rp. The paint-side
//   defense-in-depth gate prevents content leaks even without ruby support.
//

#[test]
fn paint_single_page_skips_datalist_subtree_content() {
    // <body>before<datalist>hidden</datalist>after</body>
    // §15.3.1 hides <datalist> with a user agent `display: none`, which the
    // fixture writes inline as this cascade has no UA sheet.
    assert_inert_html_content_not_painted(
        b"<html><head></head><body>before<datalist style=\"display:none\">hidden</datalist>after</body></html>",
        "datalist",
    );
}

#[test]
fn paint_single_page_skips_noembed_subtree_content() {
    // <body>before<noembed>hidden</noembed>after</body>
    // <noembed> uses RAWTEXT parsing (§13.2.6.4.7): its internal "hidden"
    // raw text remains a Text child, then §15.3.1 applies display:none.
    assert_inert_html_content_not_painted(
        b"<html><head></head><body>before<noembed>hidden</noembed>after</body></html>",
        "noembed",
    );
}

#[test]
fn paint_single_page_skips_noframes_subtree_content() {
    // <body>before<noframes>hidden</noframes>after</body>
    // <noframes> also uses RAWTEXT parsing (§13.2.6.4.7) and §15.3.1 hiding,
    // a user agent `display: none` written inline as this cascade has no UA
    // sheet.
    assert_inert_html_content_not_painted(
        b"<html><head></head><body>before<noframes style=\"display:none\">hidden</noframes>after</body></html>",
        "noframes",
    );
}

#[test]
fn paint_single_page_skips_rp_subtree_content() {
    // <body>before<rp>hidden</rp>after</body>
    // <rp> is fallback parentheses for ruby. "In body" inserts it normally
    // even outside `<ruby>` (§13.2.6.4.7: a current node other than ruby / rtc
    // marks a parse error but preserves the structure).
    // §15.3.1 hides it via a user agent `display: none`, written inline as
    // this cascade has no UA sheet; §15.3.4 only styles ruby / rt and does
    // not make rp visible.
    assert_inert_html_content_not_painted(
        b"<html><head></head><body>before<rp style=\"display:none\">hidden</rp>after</body></html>",
        "rp",
    );
}

#[test]
fn paint_single_page_skips_template_subtree_content_via_inert_predicate() {
    // <template> is already skipped by the is_in_document() gate. Also pin
    // that is_unrendered_html_element() independently skips it.
    // "before<template>...</template>after" yields two GlyphRuns.
    assert_inert_html_content_not_painted(
        b"<html><head></head><body>before<template><p>secret</p></template>after</body></html>",
        "template",
    );
}

#[test]
fn paint_single_page_skips_template_subtree_without_display_none_ua_rule() {
    // Pin the contract: the is_in_document() predicate explicitly skips
    // template subtrees regardless of any `template { display: none }` rule.
    // Prevent regression of this formerly silent bug.
    //
    // Setup: <body><template><p>should_not_paint</p></template></body>, with
    // an author rule that overrides the UA sheet's `template { display: none }`
    // so the template computes to Display::Block. Before the gate, painting
    // descended into the subtree and emitted a GlyphRun without reporting
    // the bug.
    use raikiri_html::{ParseOptions, parse};

    let html = b"<html><head><style>template{display:block}</style></head><body>\
                     <template><p>should_not_paint</p></template>\
                     </body></html>";
    let opts = ParseOptions::new();
    let uncascaded = parse(&html[..], &opts).expect("parse ok");
    // parse returns an UncascadedDocument; extract its DOM, then cascade, layout, and paint.
    let mut doc = uncascaded.dom;
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");

    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cr, PageBox::A4).expect("paint succeeds");

    let glyph_commands: Vec<_> = scene
        .commands
        .iter()
        .filter(|c| matches!(c, RenderCommand::GlyphRun(_)))
        .collect();
    assert!(
        glyph_commands.is_empty(),
        "text inside <template> subtree should not paint (is_in_document gate), got {} glyph runs",
        glyph_commands.len()
    );
}

#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "must equal document.node_count()")]
fn paint_single_page_debug_asserts_cascade_document_length_match() {
    // Intentionally violate the module doc's `## Contract` (`cascade.computed.len() ==
    // document.node_count()`) by adding a node to the arena after cascading,
    // leaving `cascade.computed` behind. Check that `paint_single_page`'s
    // initial debug_assert catches the violation and panics. In release
    // builds this assertion is omitted, so gate this test with
    // #[cfg(debug_assertions)]; otherwise `cargo test --release` fails.
    // Release builds deliberately do not enforce this invariant.
    let (mut doc, cr) = hello_world_paint_setup();
    doc.append_element(Some(0), "p", Some("display:block"));
    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cr, PageBox::A4).expect("paint succeeds");
}

#[test]
fn img_element_paints_its_decoded_pixels() {
    use raikiri_traits::{DecodedImage, ImagePixelSource, ImageRasterSize};
    use std::sync::Arc;

    struct OneImageSource(
        url::Url,
        Arc<DecodedImage>,
        Arc<std::sync::Mutex<Vec<ImageRasterSize>>>,
    );
    impl ImagePixelSource for OneImageSource {
        fn get_decoded(&self, url: &url::Url) -> Option<Arc<DecodedImage>> {
            (*url == self.0).then(|| self.1.clone())
        }

        fn get_decoded_at_size(
            &self,
            url: &url::Url,
            size: ImageRasterSize,
            _max_output_bytes: Option<u64>,
        ) -> Option<Arc<DecodedImage>> {
            if *url != self.0 {
                return None;
            }
            self.2
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(size);
            Some(self.1.clone())
        }
    }

    // A single `<img src="file:///x.png">` inside <body>, sized via
    // inline style (same idiom as `hello_world_paint_setup`'s
    // `Some("color:red")`) so the content box has a known, non-zero
    // size independent of any resolver-driven intrinsic sizing layout
    // may separately apply — this test only checks paint's own draw
    // call given a known box.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let img = doc.append_element(Some(body), "img", Some("width:10px;height:10px"));
    doc.set_element_attributes(img, vec![("src".into(), "file:///x.png".into())]);
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");

    let url = url::Url::parse("file:///x.png").unwrap();
    let decoded = Arc::new(DecodedImage::new(1, 1, vec![255, 0, 0, 255]));
    let requested_sizes = Arc::new(std::sync::Mutex::new(Vec::new()));
    let pixel_source = OneImageSource(url, decoded, Arc::clone(&requested_sizes));

    let mut scene = Scene::new();
    // Exercises the public entry point, not just the private
    // `walk::paint_document_with_images` it wraps, so this test also
    // covers `paint_single_page_with_images`'s own debug_assert and
    // canvas-background call.
    paint_single_page_with_images(&mut scene, &doc, &cr, PageBox::A4, &pixel_source)
        .expect("paint succeeds");

    let fill = scene
        .commands
        .iter()
        .find_map(|cmd| match cmd {
            RenderCommand::Fill(f) if matches!(f.brush, anyrender::types::Paint::Image(_)) => {
                Some(f)
            }
            _ => None,
        })
        .expect("expected an image fill command in the recorded scene");

    assert_eq!(
        *requested_sizes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
        vec![ImageRasterSize {
            width: 10.0,
            height: 10.0,
        }],
        "paint must request source pixels at the concrete object-fit viewport"
    );

    // `object-fit: fill` (the only value this scope implements, CSS
    // Images 3 §4.3) must stretch the 1×1 source to exactly cover the
    // 10×10 content box (no border/padding here, so content box ==
    // border box) — not draw it at its native size with an identity
    // transform. `Affine::translate(t) * Affine::scale_non_uniform(sx,
    // sy)` composes to coeffs `[sx, 0, 0, sy, tx, ty]` (kurbo's `Mul for
    // Affine`), so `as_coeffs()[0]`/`[3]` are the scale factors and
    // `[4]`/`[5]` are the translation.
    let body_loc = doc.get_node(body).unwrap().layout().location;
    let img_loc = doc.get_node(img).unwrap().layout().location;
    let expected_x = (body_loc.x + img_loc.x) as f64;
    let expected_y = (body_loc.y + img_loc.y) as f64;
    let coeffs = fill.transform.as_coeffs();
    let epsilon = 1e-4;
    assert!(
        (coeffs[0] - 10.0).abs() < epsilon && (coeffs[3] - 10.0).abs() < epsilon,
        "expected the 1x1 source scaled by 10x/10y to fill the 10px content box, got scale ({}, {})",
        coeffs[0],
        coeffs[3]
    );
    assert!(
        (coeffs[4] - expected_x).abs() < epsilon && (coeffs[5] - expected_y).abs() < epsilon,
        "expected the image translated to the content-box origin ({}, {}), got ({}, {})",
        expected_x,
        expected_y,
        coeffs[4],
        coeffs[5]
    );
}

#[test]
fn inline_svg_is_atomic_and_groups_root_opacity_with_decorations() {
    use raikiri_traits::{DecodedImage, ImagePixelSource};
    use std::sync::Arc;

    struct EmptyImageSource;
    impl ImagePixelSource for EmptyImageSource {
        fn get_decoded(&self, _url: &url::Url) -> Option<Arc<DecodedImage>> {
            None
        }
    }

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let style = doc.append_element(Some(html), "style", None::<&str>);
    doc.append_text(
        style,
        ".svg-root { opacity:0.75; background-color:blue; border:1px solid red }",
    );
    let body = doc.append_element(Some(html), "body", Some("color:rgb(0,128,0)"));
    let svg = doc.append_element(Some(body), "svg", Some("width:10px;height:10px"));
    doc.set_element_namespace(svg, Some("http://www.w3.org/2000/svg".into()));
    doc.set_element_attributes(
        svg,
        vec![
            ("class".into(), "svg-root".into()),
            ("opacity".into(), "0.25".into()),
            ("viewBox".into(), "0 0 1 1".into()),
            ("width".into(), "1".into()),
            ("height".into(), "1".into()),
        ],
    );
    let rect = doc.append_element(Some(svg), "rect", None::<&str>);
    doc.set_element_namespace(rect, Some("http://www.w3.org/2000/svg".into()));
    doc.set_element_attributes(
        rect,
        vec![
            ("width".into(), "1".into()),
            ("height".into(), "1".into()),
            ("fill".into(), "currentColor".into()),
        ],
    );

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade succeeds");
    assert_eq!(cascade.computed[svg].opacity, 0.75);
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout succeeds");

    assert!(doc.get_node(svg).unwrap().is_inline_svg_root());
    assert!(doc.get_node(rect).unwrap().is_inline_svg_content());
    assert!(doc.get_node(svg).unwrap().layout_children().is_empty());
    let mut scene = Scene::new();
    let warnings = paint_single_page_with_images_and_warnings(
        &mut scene,
        &doc,
        &cascade,
        PageBox::A4,
        &EmptyImageSource,
    )
    .expect("test paint stays within the counter snapshot budget");
    let image = scene
        .commands
        .iter()
        .find_map(|command| match command {
            RenderCommand::Fill(fill) => match &fill.brush {
                anyrender::types::Paint::Image(brush) => Some(&brush.image),
                _ => None,
            },
            _ => None,
        })
        .expect("inline SVG produces an image fill");

    assert!(warnings.is_empty());
    assert_eq!((image.width, image.height), (10, 10));

    let layer_start = scene
        .commands
        .iter()
        .position(|command| matches!(command, RenderCommand::PushLayer(layer) if (layer.alpha - 0.75).abs() < f32::EPSILON))
        .expect("computed SVG opacity wraps the complete paint item");
    let layer_end = scene
        .commands
        .iter()
        .enumerate()
        .skip(layer_start + 1)
        .find_map(|(index, command)| matches!(command, RenderCommand::PopLayer).then_some(index))
        .expect("opacity layer closes after the SVG paint item");
    let grouped_commands = &scene.commands[layer_start + 1..layer_end];
    assert!(grouped_commands.iter().any(|command| matches!(
        command,
        RenderCommand::Fill(fill)
            if fill.brush == anyrender::Paint::Solid(Color::from_rgba8(0, 0, 255, 255))
    )));
    assert!(grouped_commands.iter().any(|command| matches!(
        command,
        RenderCommand::Fill(fill)
            if fill.brush == anyrender::Paint::Solid(Color::from_rgba8(255, 0, 0, 255))
    )));
    assert!(grouped_commands.iter().any(|command| matches!(
        command,
        RenderCommand::Fill(fill)
            if matches!(&fill.brush, anyrender::Paint::Image(_))
    )));
    assert_eq!(&image.data.as_ref()[..4], &[0, 128, 0, 255]);
}

#[test]
fn html_inline_svg_stylesheet_opacity_groups_the_complete_root() {
    use raikiri_html::{ParseOptions, parse};

    let html = br#"<html><body><svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><style>svg { opacity:0.25 }</style><rect width="10" height="10" fill="red"/></svg></body></html>"#;
    let options = ParseOptions::new();
    let uncascaded = parse(&html[..], &options).expect("HTML parse succeeds");
    assert_eq!(uncascaded.stylesheet_sources.len(), 1);
    let cascade = raikiri_html::build_cascaded(&uncascaded).expect("the cascade succeeds");
    let mut doc = uncascaded.dom;
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout succeeds");

    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cascade, PageBox::A4).expect("paint succeeds");
    let image = scene
        .commands
        .iter()
        .find_map(|command| match command {
            RenderCommand::Fill(fill) => match &fill.brush {
                anyrender::types::Paint::Image(brush) => Some(&brush.image),
                _ => None,
            },
            _ => None,
        })
        .expect("inline SVG produces an image fill");

    assert!(scene.commands.iter().any(|command| matches!(
        command,
        RenderCommand::PushLayer(layer) if (layer.alpha - 0.25).abs() < f32::EPSILON
    )));
    assert_eq!(image.data.as_ref()[3], 255);
}

#[test]
fn html_inline_svg_preserves_stylesheet_inherited_opacity() {
    use raikiri_html::{ParseOptions, parse};

    let html = br#"<html><body><svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" style="opacity:.5"><style>rect { opacity:inherit }</style><rect width="10" height="10" fill="red"/></svg></body></html>"#;
    let options = ParseOptions::new();
    let uncascaded = parse(&html[..], &options).expect("HTML parse succeeds");
    let cascade = raikiri_html::build_cascaded(&uncascaded).expect("the cascade succeeds");
    let mut doc = uncascaded.dom;
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout succeeds");

    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cascade, PageBox::A4).expect("paint succeeds");
    let image = scene
        .commands
        .iter()
        .find_map(|command| match command {
            RenderCommand::Fill(fill) => match &fill.brush {
                anyrender::types::Paint::Image(brush) => Some(&brush.image),
                _ => None,
            },
            _ => None,
        })
        .expect("inline SVG produces an image fill");

    assert!(scene.commands.iter().any(|command| matches!(
        command,
        RenderCommand::PushLayer(layer) if (layer.alpha - 0.5).abs() < f32::EPSILON
    )));
    assert_eq!(image.data.as_ref()[3], 128);
}

#[test]
fn html_inline_svg_root_background_stays_inside_the_opacity_group() {
    use raikiri_html::{ParseOptions, parse};

    let html = br#"<html><body><svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" style="opacity:.5;background-color:rgba(0,0,255,.5)"><rect width="5" height="10" fill="red"/></svg></body></html>"#;
    let options = ParseOptions::new();
    let uncascaded = parse(&html[..], &options).expect("HTML parse succeeds");
    let cascade = raikiri_html::build_cascaded(&uncascaded).expect("the cascade succeeds");
    let mut doc = uncascaded.dom;
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout succeeds");

    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cascade, PageBox::A4).expect("paint succeeds");
    let image = scene
        .commands
        .iter()
        .find_map(|command| match command {
            RenderCommand::Fill(fill) => match &fill.brush {
                anyrender::types::Paint::Image(brush) => Some(&brush.image),
                _ => None,
            },
            _ => None,
        })
        .expect("inline SVG produces an image fill");

    assert!(scene.commands.iter().any(|command| matches!(
        command,
        RenderCommand::PushLayer(layer) if (layer.alpha - 0.5).abs() < f32::EPSILON
    )));
    assert_eq!(&image.data.as_ref()[..4], &[255, 0, 0, 255]);
    assert_eq!(&image.data.as_ref()[9 * 4..10 * 4], &[0, 0, 0, 0]);
    assert!(scene.commands.iter().any(|command| matches!(
        command,
        RenderCommand::Fill(fill)
            if fill.brush == anyrender::Paint::Solid(Color::from_rgba8(0, 0, 255, 128))
    )));
}

#[test]
fn html_inline_svg_host_transparent_background_suppresses_source_background() {
    use raikiri_html::{ParseOptions, parse};

    let html = br#"<html><head><style>svg { background-color: transparent !important }</style></head><body><svg xmlns="http://www.w3.org/2000/svg" width="2" height="1"><style>svg { background-color: blue }</style></svg></body></html>"#;
    let options = ParseOptions::new();
    let uncascaded = parse(&html[..], &options).expect("HTML parse succeeds");
    let cascade = raikiri_html::build_cascaded(&uncascaded).expect("the cascade succeeds");
    let mut doc = uncascaded.dom;
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout succeeds");

    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cascade, PageBox::A4).expect("paint succeeds");
    let image = scene
        .commands
        .iter()
        .find_map(|command| match command {
            RenderCommand::Fill(fill) => match &fill.brush {
                anyrender::types::Paint::Image(brush) => Some(&brush.image),
                _ => None,
            },
            _ => None,
        })
        .expect("inline SVG produces an image fill");

    assert!(
        image
            .data
            .as_ref()
            .chunks_exact(4)
            .all(|rgba| rgba == [0, 0, 0, 0])
    );
}

fn paint_inline_svg_with_external_image(style: &str) -> Vec<raikiri_traits::RenderWarning> {
    use raikiri_traits::{DecodedImage, ImagePixelSource};
    use std::sync::Arc;

    struct EmptyImageSource;
    impl ImagePixelSource for EmptyImageSource {
        fn get_decoded(&self, _url: &url::Url) -> Option<Arc<DecodedImage>> {
            None
        }
    }

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let svg = doc.append_element(Some(body), "svg", Some(style));
    doc.set_element_namespace(svg, Some("http://www.w3.org/2000/svg".into()));
    doc.set_element_attributes(
        svg,
        vec![
            ("viewBox".into(), "0 0 1 1".into()),
            ("width".into(), "1".into()),
            ("height".into(), "1".into()),
        ],
    );
    let image = doc.append_element(Some(svg), "image", None::<&str>);
    doc.set_element_namespace(image, Some("http://www.w3.org/2000/svg".into()));
    doc.set_element_attributes(
        image,
        vec![("href".into(), "https://images.test/external.png".into())],
    );

    let rules = build_rule_tree(&doc);
    let cascade = cascade(&doc, &rules).expect("cascade succeeds");
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout succeeds");
    let mut scene = Scene::new();
    paint_single_page_with_images_and_warnings(
        &mut scene,
        &doc,
        &cascade,
        PageBox::A4,
        &EmptyImageSource,
    )
    .expect("test paint stays within the counter snapshot budget")
}

#[test]
fn inline_svg_raster_failure_warns_only_for_visible_positive_viewport() {
    let visible = paint_inline_svg_with_external_image("width:10px;height:10px");
    assert_eq!(visible.len(), 1);
    assert!(matches!(
        visible[0].kind,
        raikiri_traits::WarningKind::ResourceFallback {
            kind: raikiri_traits::ResourceKind::Image,
            ..
        }
    ));

    let hidden = paint_inline_svg_with_external_image("width:10px;height:10px;visibility:hidden");
    assert!(hidden.is_empty());

    let zero_width = paint_inline_svg_with_external_image("width:0px;height:10px");
    assert!(zero_width.is_empty());
}

#[test]
fn img_padding_percentage_resolves_against_width_not_height() {
    use raikiri_traits::{DecodedImage, ImagePixelSource};
    use std::sync::Arc;

    struct OneImageSource(url::Url, Arc<DecodedImage>);
    impl ImagePixelSource for OneImageSource {
        fn get_decoded(&self, url: &url::Url) -> Option<Arc<DecodedImage>> {
            (*url == self.0).then(|| self.1.clone())
        }
    }

    // CSS 2.1 §8.4 <https://www.w3.org/TR/CSS21/box.html#propdef-padding-top>:
    // every `padding-*` percentage — top/bottom included — resolves
    // against the containing block's *inline size* (width), never the
    // element's own height. Containing width=100px, image height=50px, padding-top:20%
    // deliberately makes "resolved against width" (20px) and "resolved
    // against height" (10px) disagree, so a wrong reference axis
    // produces a different, assertion-failing offset.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let container = doc.append_element(Some(body), "div", Some("display:block;width:100px"));
    let img = doc.append_element(
        Some(container),
        "img",
        Some(
            "width:100px;height:50px;padding-top:20%;padding-right:0px;\
                 padding-bottom:0px;padding-left:0px",
        ),
    );
    doc.set_element_attributes(img, vec![("src".into(), "file:///pad.png".into())]);
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");

    let url = url::Url::parse("file:///pad.png").unwrap();
    let decoded = Arc::new(DecodedImage::new(1, 1, vec![0, 255, 0, 255]));
    let pixel_source = OneImageSource(url, decoded);

    let mut scene = Scene::new();
    paint_single_page_with_images(&mut scene, &doc, &cr, PageBox::A4, &pixel_source)
        .expect("paint succeeds");

    let fill = scene
        .commands
        .iter()
        .find_map(|cmd| match cmd {
            RenderCommand::Fill(f) if matches!(f.brush, anyrender::types::Paint::Image(_)) => {
                Some(f)
            }
            _ => None,
        })
        .expect("expected an image fill command in the recorded scene");

    let body_loc = doc.get_node(body).unwrap().layout().location;
    let container_loc = doc.get_node(container).unwrap().layout().location;
    let img_loc = doc.get_node(img).unwrap().layout().location;
    // Border-box top plus 20% of the containing block width (100px).
    let expected_content_y = (body_loc.y + container_loc.y + img_loc.y + 20.0) as f64;
    let coeffs = fill.transform.as_coeffs();
    let epsilon = 1e-4;
    assert!(
        (coeffs[5] - expected_content_y).abs() < epsilon,
        "content-box y translation = {}, expected {} (padding-top:20% of \
             containing width=100px is 20px, not 20% of height=50px which would be 10px)",
        coeffs[5],
        expected_content_y
    );
}

#[test]
fn img_ch_padding_uses_the_pre_taffy_used_value() {
    use raikiri_traits::{DecodedImage, ImagePixelSource};
    use std::path::PathBuf;
    use std::sync::Arc;

    struct OneImageSource(url::Url, Arc<DecodedImage>);
    impl ImagePixelSource for OneImageSource {
        fn get_decoded(&self, url: &url::Url) -> Option<Arc<DecodedImage>> {
            (*url == self.0).then(|| self.1.clone())
        }
    }

    let fonts_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("target")
        .join("wpt")
        .join("fonts");
    // cov:ignore: this integration fixture is intentionally skippable when shared WPT assets are absent.
    if !fonts_dir.join("Ahem.ttf").exists() {
        eprintln!(
            "skipping ch padding paint regression: Ahem.ttf is required under {}",
            fonts_dir.display()
        );
        return;
    }
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let img = doc.append_element(
            Some(body),
            "img",
            Some(
                "width:100px;height:50px;font-family:Ahem;font-size:16px;padding-top:1ch;                 padding-right:0px;padding-bottom:0px;padding-left:0px;                 background-color:rgb(255,0,0);background-clip:content-box",
            ),
        );
    doc.set_element_attributes(img, vec![("src".into(), "file:///ch-pad.png".into())]);
    doc.set_font_collection(
        raikiri_dom::build_wpt_font_collection(&fonts_dir)
            .expect("bundled WPT fonts should register"),
    );
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");

    let url = url::Url::parse("file:///ch-pad.png").unwrap();
    let decoded = Arc::new(DecodedImage::new(1, 1, vec![0, 255, 0, 255]));
    let pixel_source = OneImageSource(url, decoded);
    let mut scene = Scene::new();
    paint_single_page_with_images(&mut scene, &doc, &cr, PageBox::A4, &pixel_source)
        .expect("paint succeeds");
    let fill = scene
        .commands
        .iter()
        .find_map(|cmd| match cmd {
            RenderCommand::Fill(fill)
                if matches!(fill.brush, anyrender::types::Paint::Image(_)) =>
            {
                Some(fill)
            }
            _ => None,
        })
        .expect("expected an image fill command in the recorded scene");
    let body_loc = doc.get_node(body).unwrap().layout().location;
    let img_loc = doc.get_node(img).unwrap().layout().location;
    let expected_content_y = (body_loc.y + img_loc.y + 16.0) as f64;
    let coeffs = fill.transform.as_coeffs();
    assert!((coeffs[5] - expected_content_y).abs() < 1e-4);
}
#[test]
fn paint_single_page_border_radius_unifies_matching_border_and_background() {
    let mut document = Document::new();
    let html = document.append_element(Some(0), "html", Some("display:block"));
    let _head = document.append_element(Some(html), "head", None::<&str>);
    let body = document.append_element(Some(html), "body", Some("display:block"));
    let _box = document.append_element(
        Some(body),
        "div",
        Some(
            "display:block;width: 100px; height: 80px; background: red; border: 4px solid red; \
                 border-radius: 12px; background-clip: padding-box",
        ),
    );
    let _current_color = document.append_element(
        Some(body),
        "div",
        Some(
            "display:block;width: 100px; height: 80px; color: green; background: red; \
                 border: 4px solid currentcolor; border-radius: 12px; \
                 background-clip: padding-box",
        ),
    );
    let _dashed = document.append_element(
        Some(body),
        "div",
        Some(
            "display:block;width: 100px; height: 80px; background: red; border: 4px dashed blue; \
                 border-radius: 12px",
        ),
    );
    let rules = build_rule_tree(&document);
    let cascade_result = cascade(&document, &rules).expect("cascade Ok");
    let mut document = document;
    layout_single_page(&mut document, &cascade_result, PageBox::A4).expect("layout Ok");
    let mut scene = Scene::new();
    paint_single_page(&mut scene, &document, &cascade_result, PageBox::A4).expect("paint succeeds");
    assert!(
        scene
            .commands
            .iter()
            .any(|command| matches!(command, RenderCommand::Fill(_))),
        "rounded border/background fixture should emit fill commands", // cov:ignore: assertion message is evaluated only on failure
    );
}

#[test]
fn trace_records_the_inner_filter_layer_of_a_masked_element() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let o = doc.append_element(
        Some(body),
        "div",
        Some(
            "display:block;height:50px;filter:invert(1);\
             mask-image:linear-gradient(black, transparent)",
        ),
    );
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");

    let trace = crate::trace_paint_order(&doc, &cr, PageBox::A4, 0.0, None).expect("trace");
    let opened: Vec<f32> = trace
        .iter()
        .filter_map(|e| match e {
            PaintTraceEvent::PushOpacity(id, alpha) if *id == o => Some(*alpha),
            _ => None,
        })
        .collect();
    let closed = trace
        .iter()
        .filter(|e| matches!(e, PaintTraceEvent::PopOpacity))
        .count();
    assert_eq!(opened, [1.0, 1.0]);
    assert_eq!(closed, 2);
}

#[test]
fn trace_records_box_clip_opacity_and_text_in_walk_order() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    // The user agent `display: none` of `head`, as this cascade has no UA
    // sheet.
    let _head = doc.append_element(Some(html), "head", Some("display:none"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let o = doc.append_element(
        Some(body),
        "div",
        Some("display:block;opacity:.5;overflow:hidden;height:50px"),
    );
    let p = doc.append_element(Some(o), "p", Some("display:block"));
    let _t = doc.append_text(p, "hi");
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");

    let trace = crate::trace_paint_order(&doc, &cr, PageBox::A4, 0.0, None).expect("trace");
    let kinds: Vec<&'static str> = trace
        .iter()
        .map(|e| match e {
            PaintTraceEvent::PushOpacity(id, _) if *id == o => "PushOpacity(o)",
            PaintTraceEvent::PushOpacity(..) => "PushOpacity",
            PaintTraceEvent::Box(id) if *id == html => "Box(html)",
            PaintTraceEvent::Box(id) if *id == body => "Box(body)",
            PaintTraceEvent::Box(id) if *id == o => "Box(o)",
            PaintTraceEvent::Box(_) => "Box",
            PaintTraceEvent::PushOverflowClip(id, _) if *id == o => "PushClip(o)",
            PaintTraceEvent::PushOverflowClip(..) => "PushClip",
            PaintTraceEvent::Text(_) => "Text",
            PaintTraceEvent::PopClip => "PopClip",
            PaintTraceEvent::PopOpacity => "PopOpacity",
            _ => "other",
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "Box(html)",
            "Box(body)",
            "PushOpacity(o)",
            "Box(o)",
            "PushClip(o)",
            "Box",
            "Text",
            "PopClip",
            "PopOpacity"
        ]
    );
}

#[test]
fn contextual_custom_highlight_uses_the_texts_inherited_foreground() {
    use anyrender::types::Paint;
    use peniko::Color;

    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let head = doc.append_element(Some(html), "head", None::<&str>);
    let style = doc.append_element(Some(head), "style", None::<&str>);
    doc.append_text(
        style,
        "::highlight(sample) { background-color: red; background-color: color-mix(in srgb,currentcolor,red); }",
    );
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let paragraph = doc.append_element(Some(body), "p", Some("display:block;color:blue"));
    let text = doc.append_text(paragraph, "a!");
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");
    let mut scene = Scene::new();
    paint_single_page_with_origin_and_page_context_named_with_fixed_page_width_and_highlights(
        &mut scene,
        &doc,
        &cr,
        PageBox::A4,
        0.0,
        0,
        1,
        false,
        None,
        None,
        PageBox::A4.width,
        &[TextHighlightRange {
            name: "sample".to_owned(),
            node: text,
            start_byte: 1,
            end_byte: 2,
        }],
    )
    .expect("paint succeeds");

    let highlight_index = scene
        .commands
        .iter()
        .position(|command| {
            matches!(command, RenderCommand::Fill(fill) if fill.brush == Paint::Solid(Color::from_rgba8(128, 0, 128, 255)))
        })
        .expect("selected text should have a custom highlight fill");
    let glyph_index = scene
        .commands
        .iter()
        .position(|command| matches!(command, RenderCommand::GlyphRun(_)))
        .expect("paragraph glyphs should be painted");
    assert!(highlight_index < glyph_index);
}

#[test]
fn padded_dotted_page_border_stays_inside_the_right_page_margin() {
    use kurbo::Shape as _;

    // The page border box is the page area inset by the page margins on every
    // side (CSS Paged Media 3 §3.2), whatever its padding and border style.
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let _head = doc.append_element(Some(html), "head", None::<&str>);
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let _text = doc.append_text(body, "Hi");
    let mut rules = build_rule_tree(&doc);
    rules.add_stylesheet(
        "@page { size: 400px; margin: 50px; color: hotpink; border: 10px dotted; padding: 20px }",
        raikiri_style::Origin::Author,
    );
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    let mut page_box = PageBox::new();
    page_box.width = 400.0;
    page_box.height = 400.0;
    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cr, page_box).expect("paint succeeds");

    let hotpink = anyrender::Paint::Solid(Color::from_rgba8(255, 105, 180, 255));
    let border_bounds = scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::Fill(fill) if fill.brush == hotpink => {
                Some((fill.transform * fill.shape.clone()).bounding_box())
            }
            RenderCommand::Stroke(stroke) if stroke.brush == hotpink => {
                Some((stroke.transform * stroke.shape.clone()).bounding_box())
            }
            _ => None,
        })
        .reduce(|a, b| a.union(b))
        .expect("the dotted page border paints");
    assert!(
        (border_bounds.x0 - 50.0).abs() < 1.0 && (border_bounds.x1 - 350.0).abs() < 1.0,
        "page border must span x=50..350, got {border_bounds:?}"
    );
}

/// A translucent `::before` composites its background and its text as one
/// group (CSS Color 4 §3.3), after the rest of the paragraph, as a stacking
/// context with `z-index: auto`.
#[test]
fn translucent_before_groups_its_box_and_text() {
    use raikiri_html::{ParseOptions, parse};

    let html = br#"<html><head><style>p::before{content:'X';opacity:.5;background:red}</style></head><body><p>abc</p></body></html>"#;
    let options = ParseOptions::new();
    let uncascaded = parse(&html[..], &options).expect("HTML parse succeeds");
    let cascade = raikiri_html::build_cascaded(&uncascaded).expect("the cascade succeeds");
    let mut doc = uncascaded.dom;
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout succeeds");
    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cascade, PageBox::A4).expect("paint succeeds");

    let push = scene
        .commands
        .iter()
        .position(|command| {
            matches!(command, RenderCommand::PushLayer(layer) if (layer.alpha - 0.5).abs() < f32::EPSILON)
        })
        .expect("the pseudo-element opens an opacity group");
    let pop = push
        + scene.commands[push..]
            .iter()
            .position(|command| matches!(command, RenderCommand::PopLayer))
            .expect("the group closes");
    let glyphs = |range: &[RenderCommand]| -> Vec<usize> {
        range
            .iter()
            .filter_map(|command| match command {
                RenderCommand::GlyphRun(run) => Some(run.glyphs.len()),
                _ => None,
            })
            .collect()
    };
    let inside = &scene.commands[push..pop];
    assert!(
        inside
            .iter()
            .any(|command| matches!(command, RenderCommand::Fill(_)))
    );
    assert_eq!(glyphs(inside), [1]);
    assert_eq!(glyphs(&scene.commands[..push]), [3]);
}

/// The scene of `html` laid out and painted on an A4 page.
fn painted_html(html: &[u8]) -> Scene {
    use raikiri_html::{ParseOptions, parse};

    let options = ParseOptions::new();
    let uncascaded = parse(html, &options).expect("HTML parse succeeds");
    let cascade = raikiri_html::build_cascaded(&uncascaded).expect("the cascade succeeds");
    let mut doc = uncascaded.dom;
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout succeeds");
    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cascade, PageBox::A4).expect("paint succeeds");
    scene
}

fn painted_html_with_ahem(html: &[u8]) -> Scene {
    use raikiri_html::{ParseOptions, parse};

    let options = ParseOptions::new();
    let uncascaded = parse(html, &options).expect("HTML parse succeeds");
    let cascade = raikiri_html::build_cascaded(&uncascaded).expect("the cascade succeeds");
    let mut doc = uncascaded.dom;
    doc.set_font_collection(
        raikiri_dom::build_bundled_font_collection(
            vec![raikiri_dom::BundledFace {
                family: "Ahem".into(),
                bytes: include_bytes!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../raikiri-dom/tests/data/text-autospace/Ahem.ttf"
                ))
                .to_vec(),
            }],
            false,
        )
        .expect("bundled Ahem font should register"),
    );
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout succeeds");
    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cascade, PageBox::A4).expect("paint succeeds");
    scene
}

/// The commands of `scene`, as `push`, `pop`, `fill` and the glyph count of
/// each glyph run.
fn command_kinds(scene: &Scene) -> Vec<String> {
    scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::PushLayer(layer) => Some(format!("push {}", layer.alpha)),
            RenderCommand::PushClipLayer(_) => Some("clip".into()),
            RenderCommand::PopLayer => Some("pop".into()),
            RenderCommand::Fill(_) => Some("fill".into()),
            RenderCommand::GlyphRun(run) => Some(format!("glyphs {}", run.glyphs.len())),
            _ => None,
        })
        .collect()
}

/// A translucent `::before` split over lines is one opacity group.
#[test]
fn translucent_before_over_several_lines_is_one_group() {
    let scene = painted_html_with_ahem(
        br#"<html><head><style>p{width:40px;font:10px/10px Ahem} p::before{content:'aaaa bbbb cccc';opacity:.5}</style></head><body><p>d</p></body></html>"#,
    );
    assert_eq!(
        command_kinds(&scene),
        [
            "fill", "glyphs 1", "push 0.5", "clip", "pop", "clip", "pop", "clip", "pop",
            "glyphs 5", "glyphs 5", "glyphs 4", "pop"
        ]
    );
}

/// A first letter taken from a translucent `::before` paints inside that
/// pseudo-element's group.
#[test]
fn first_letter_of_a_translucent_before_paints_in_its_group() {
    let scene = painted_html(
        br#"<html><head><style>p::before{content:'AB';opacity:.5} p::first-letter{background:red}</style></head><body><p>c</p></body></html>"#,
    );
    let kinds = command_kinds(&scene);
    let push = kinds.iter().position(|kind| kind == "push 0.5").unwrap();
    let pop = push + kinds[push..].iter().position(|kind| kind == "pop").unwrap();
    assert_eq!(
        kinds[push + 1..pop],
        ["fill", "glyphs 1", "glyphs 1"],
        "{kinds:?}"
    );
}

/// Translucent pseudo-elements composite by stack level, not tree order.
#[test]
fn translucent_pseudo_groups_follow_their_stack_level() {
    let scene = painted_html(
        br#"<html><head><style>p::before{content:'AB';position:relative;z-index:2;opacity:.5} p::after{content:'C';position:relative;z-index:1;opacity:.25}</style></head><body><p>c</p></body></html>"#,
    );
    assert_eq!(
        command_kinds(&scene),
        [
            "fill",
            "glyphs 1",
            "push 0.25",
            "glyphs 1",
            "pop",
            "push 0.5",
            "glyphs 2",
            "pop"
        ]
    );
}

/// A translucent inline element composites its background and text as one
/// group, after the rest of the paragraph.
#[test]
fn translucent_inline_element_is_one_group() {
    let scene = painted_html(
        br#"<html><body><p>a <span style="opacity:.5;background:red">BB</span> c</p></body></html>"#,
    );
    assert_eq!(
        command_kinds(&scene),
        [
            "fill", "glyphs 2", "glyphs 2", "push 0.5", "fill", "glyphs 2", "pop"
        ]
    );
}

/// Translucent inline elements nest their groups, and groups of the same
/// paragraph composite by stack level.
#[test]
fn translucent_inline_groups_nest_and_follow_their_stack_level() {
    let nested = painted_html(
        br#"<html><body><p>A<span style="opacity:.5">B<b style="opacity:.25">C</b>D</span>E</p></body></html>"#,
    );
    assert_eq!(
        command_kinds(&nested),
        [
            "fill",
            "glyphs 1",
            "glyphs 1",
            "push 0.5",
            "glyphs 1",
            "glyphs 1",
            "push 0.25",
            "glyphs 1",
            "pop",
            "pop"
        ]
    );
    let stacked = painted_html(
        br#"<html><body><p>A<span style="opacity:.5;position:relative;z-index:1">B</span><span style="opacity:.25">C</span></p></body></html>"#,
    );
    assert_eq!(
        command_kinds(&stacked),
        [
            "fill",
            "glyphs 1",
            "push 0.25",
            "glyphs 1",
            "pop",
            "push 0.5",
            "glyphs 1",
            "pop"
        ]
    );
}

/// A group with a negative stack level paints below the paragraph's text,
/// and inside a group, above that group's own box.
#[test]
fn negative_inline_groups_paint_below_the_text() {
    let scene = painted_html(
        br#"<html><body><p>A<span style="opacity:.5;position:relative;z-index:-1">B</span></p></body></html>"#,
    );
    assert_eq!(
        command_kinds(&scene),
        ["fill", "push 0.5", "glyphs 1", "pop", "glyphs 1"]
    );
    let nested = painted_html(
        br#"<html><body><p>A<span style="opacity:.5;background:blue">B<b style="opacity:.25;position:relative;z-index:-1;background:red">C</b>D</span></p></body></html>"#,
    );
    assert_eq!(
        command_kinds(&nested),
        [
            "fill",
            "glyphs 1",
            "push 0.5",
            "fill",
            "push 0.25",
            "fill",
            "glyphs 1",
            "pop",
            "glyphs 1",
            "glyphs 1",
            "pop"
        ]
    );
}

/// An atomic inline inside a translucent inline element paints in the
/// element's opacity group, composited once with the element's text.
#[test]
fn atomic_inline_in_a_translucent_element_paints_inside_its_opacity() {
    let scene = painted_html(
        br#"<html><body><p>a <span style="opacity:.5">B<span style="display:inline-block;width:5px;height:5px;background:blue"></span>B</span> c</p></body></html>"#,
    );
    assert_eq!(
        command_kinds(&scene),
        [
            "fill", "glyphs 2", "glyphs 2", "push 0.5", "glyphs 1", "glyphs 1", "fill", "pop"
        ]
    );
}
/// The atomic inlines of one translucent inline element share its single
/// opacity group, so where they overlap they composite once.
#[test]
fn atomic_inlines_of_a_translucent_element_share_its_group() {
    let scene = painted_html(
        br#"<html><body><p><span style="opacity:.5"><i style="display:inline-block;width:5px;height:5px;background:blue"></i><i style="display:inline-block;width:5px;height:5px;margin-left:-3px;background:red"></i></span></p></body></html>"#,
    );
    assert_eq!(
        command_kinds(&scene),
        ["fill", "push 0.5", "fill", "fill", "pop"]
    );
}

/// A positioned atomic inline and a translucent inline element composite by
/// stack level, whichever comes first in the paragraph.
#[test]
fn positioned_atomic_inline_and_inline_group_paint_by_stack_level() {
    let scene = painted_html(
        br#"<html><body><p>A<i style="display:inline-block;width:5px;height:5px;position:relative;z-index:1;background:red"></i><span style="opacity:.5;position:relative;z-index:2">B</span></p></body></html>"#,
    );
    assert_eq!(
        command_kinds(&scene),
        ["fill", "glyphs 1", "fill", "push 0.5", "glyphs 1", "pop"]
    );
    let above = painted_html(
        br#"<html><body><p>A<i style="display:inline-block;width:5px;height:5px;position:relative;z-index:3;background:red"></i><span style="opacity:.5;position:relative;z-index:2">B</span></p></body></html>"#,
    );
    assert_eq!(
        command_kinds(&above),
        ["fill", "glyphs 1", "push 0.5", "glyphs 1", "pop", "fill"]
    );
}

/// An atomic inline that is not positioned is inline content, painted below
/// the inline groups of its paragraph wherever it is in tree order (CSS 2.1
/// Appendix E steps 7 and 8); a positioned one with `z-index: auto` paints
/// among them in tree order.
#[test]
fn atomic_inlines_paint_below_or_among_inline_groups() {
    let scene = painted_html(
        br#"<html><body><p><span style="opacity:.5">A</span><i style="display:inline-block;width:5px;height:5px;background:red"></i></p></body></html>"#,
    );
    assert_eq!(
        command_kinds(&scene),
        ["fill", "fill", "push 0.5", "glyphs 1", "pop"]
    );
    let positioned = painted_html(
        br#"<html><body><p><span style="opacity:.5">A</span><i style="display:inline-block;width:5px;height:5px;position:relative;background:red"></i><span style="opacity:.25">B</span></p></body></html>"#,
    );
    assert_eq!(
        command_kinds(&positioned),
        [
            "fill",
            "push 0.5",
            "glyphs 1",
            "pop",
            "fill",
            "push 0.25",
            "glyphs 1",
            "pop"
        ]
    );
}

/// Boxes and groups with the same negative stack level paint in tree order.
#[test]
fn negative_atomic_inline_and_group_paint_in_tree_order() {
    let scene = painted_html(
        br#"<html><body><p>A<span style="opacity:.5;position:relative;z-index:-1">B</span><i style="display:inline-block;width:5px;height:5px;position:relative;z-index:-1;background:red"></i></p></body></html>"#,
    );
    assert_eq!(
        command_kinds(&scene),
        ["fill", "push 0.5", "glyphs 1", "pop", "fill", "glyphs 1"]
    );
}

/// An atomic inline with a negative stack level inside a translucent inline
/// element paints in the element's group, above the element's own box and
/// below its text.
#[test]
fn negative_atomic_inline_paints_in_its_translucent_element() {
    let scene = painted_html(
        br#"<html><body><p>A<span style="opacity:.5;background:blue">B<i style="display:inline-block;width:5px;height:5px;position:relative;z-index:-1;background:red"></i></span></p></body></html>"#,
    );
    assert_eq!(
        command_kinds(&scene),
        [
            "fill", "glyphs 1", "push 0.5", "fill", "fill", "glyphs 1", "pop"
        ]
    );
}

/// A paragraph under a singular transform has no ink, so the boxes beside
/// its lines place nothing in its groups.
#[test]
fn atomic_inline_under_a_singular_transform_places_nothing() {
    let scene = painted_html(
        br#"<html><body><p style="transform:scale(0)">A<span style="opacity:.5"><i style="display:inline-block;width:5px;height:5px;background:red"></i></span></p></body></html>"#,
    );
    assert!(
        !command_kinds(&scene).iter().any(|kind| kind == "push 0.5"),
        "{:?}",
        command_kinds(&scene)
    );
}

/// An atomic inline on the first line composites in a translucent
/// `::first-line` group; one on a later line is inline content of the other
/// lines, below that group.
#[test]
fn atomic_inline_on_the_first_line_paints_in_its_group() {
    let scene = painted_html_with_ahem(
        br#"<html><head><style>p{width:40px;font:10px/10px Ahem} p::first-line{opacity:.5}</style></head><body><p>A<i style="display:inline-block;width:5px;height:5px;background:red"></i> BBBB CCCC<i style="display:inline-block;width:5px;height:5px;background:blue"></i></p></body></html>"#,
    );
    assert_eq!(
        command_kinds(&scene),
        [
            "fill", "glyphs 5", "glyphs 4", "fill", "push 0.5", "glyphs 1", "glyphs 1", "fill",
            "pop"
        ]
    );
}

/// The positioned boxes inside an atomic inline on a translucent first line
/// paint in the `::first-line` group with it.
#[test]
fn positioned_box_in_an_atomic_inline_on_the_first_line_paints_in_its_group() {
    let scene = painted_html(
        br#"<html><head><style>p::first-line{opacity:.5}</style></head><body><p>A<i style="display:inline-block;width:5px;height:5px"><b style="display:block;position:relative;z-index:1;width:5px;height:5px;background:red"></b></i></p></body></html>"#,
    );
    assert_eq!(
        command_kinds(&scene),
        ["fill", "push 0.5", "glyphs 1", "fill", "pop"]
    );
}

/// A box beside the lines with a negative stack level paints below the
/// paragraph's text.
#[test]
fn negative_atomic_inline_paints_below_the_paragraph_text() {
    let scene = painted_html(
        br#"<html><body><p>A<i style="display:inline-block;width:5px;height:5px;position:relative;z-index:-1;background:red"></i>B</p></body></html>"#,
    );
    assert_eq!(
        command_kinds(&scene),
        ["fill", "fill", "glyphs 1", "glyphs 1"]
    );
}

/// A first letter taken from a translucent inline element's text paints in
/// that element's group, and its own group nests in it.
#[test]
fn first_letter_in_a_translucent_inline_element_paints_in_its_group() {
    let plain = painted_html(
        br#"<html><head><style>p::first-letter{color:red}</style></head><body><p><span style="opacity:.5">Hi</span></p></body></html>"#,
    );
    assert_eq!(
        command_kinds(&plain),
        ["fill", "push 0.5", "glyphs 1", "glyphs 1", "pop"]
    );
    let translucent = painted_html(
        br#"<html><head><style>p::first-letter{opacity:.25}</style></head><body><p><span style="opacity:.5">Hi</span></p></body></html>"#,
    );
    assert_eq!(
        command_kinds(&translucent),
        [
            "fill",
            "push 0.5",
            "glyphs 1",
            "push 0.25",
            "glyphs 1",
            "pop",
            "pop"
        ]
    );
}

/// A nested group with a negative stack level paints above every line's
/// box of the group it is in.
#[test]
fn negative_inline_group_paints_above_its_split_parent_box() {
    let scene = painted_html_with_ahem(
        br#"<html><body><p style="width:40px;font:10px/10px Ahem">A<span style="opacity:.5;background:blue">BBBB CCCC <b style="opacity:.25;position:relative;z-index:-1;background:red">D</b></span></p></body></html>"#,
    );
    assert_eq!(
        command_kinds(&scene),
        [
            "fill",
            "glyphs 1",
            "push 0.5",
            "fill",
            "clip",
            "pop",
            "fill",
            "clip",
            "pop",
            "fill",
            "clip",
            "pop",
            "push 0.25",
            "fill",
            "glyphs 1",
            "pop",
            "glyphs 5",
            "glyphs 5",
            "pop"
        ]
    );
}

/// A sticky inline element keeps its negative stack level.
#[test]
fn negative_sticky_inline_group_paints_below_the_text() {
    let scene = painted_html(
        br#"<html><body><p>A<span style="opacity:.5;position:sticky;z-index:-1">B</span></p></body></html>"#,
    );
    assert_eq!(
        command_kinds(&scene),
        ["fill", "push 0.5", "glyphs 1", "pop", "glyphs 1"]
    );
}

/// The trace records the opacity of a translucent inline element around a
/// box laid out beside its paragraph's lines.
#[test]
fn trace_records_inline_opacity_around_an_atomic_inline() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let p = doc.append_element(Some(body), "p", Some("display:block"));
    let span = doc.append_element(Some(p), "span", Some("display:inline;opacity:.5"));
    let atomic = doc.append_element(
        Some(span),
        "i",
        Some("display:inline-block;width:5px;height:5px;background:blue"),
    );
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");

    let trace = crate::trace_paint_order(&doc, &cr, PageBox::A4, 0.0, None).expect("trace");
    let kinds: Vec<&'static str> = trace
        .iter()
        .filter_map(|e| match e {
            PaintTraceEvent::PushOpacity(id, alpha) if *id == span && *alpha == 0.5 => {
                Some("PushOpacity(span)")
            }
            PaintTraceEvent::Box(id) if *id == atomic => Some("Box(atomic)"),
            PaintTraceEvent::PopOpacity => Some("PopOpacity"),
            _ => None,
        })
        .collect();
    assert_eq!(kinds, ["PushOpacity(span)", "Box(atomic)", "PopOpacity"]);
}

/// A positioned inline element with `z-index: auto` composites at level 0,
/// in tree order with the other groups.
#[test]
fn positioned_inline_group_with_auto_z_index_keeps_tree_order() {
    let scene = painted_html(
        br#"<html><body><p>A<span style="opacity:.5;position:relative">B</span><span style="opacity:.25">C</span></p></body></html>"#,
    );
    assert_eq!(
        command_kinds(&scene),
        [
            "fill",
            "glyphs 1",
            "push 0.5",
            "glyphs 1",
            "pop",
            "push 0.25",
            "glyphs 1",
            "pop"
        ]
    );
}

/// A paragraph that paints its content in place also paints a box with a
/// negative stack level below its text.
#[test]
fn negative_atomic_inline_paints_below_the_text_of_a_clipping_paragraph() {
    let scene = painted_html(
        br#"<html><body><p style="overflow:hidden">A<i style="display:inline-block;width:5px;height:5px;position:relative;z-index:-1;background:red"></i>B</p></body></html>"#,
    );
    let kinds = command_kinds(&scene);
    let first_glyphs = kinds.iter().position(|kind| kind.starts_with("glyphs"));
    let last_fill = kinds.iter().rposition(|kind| kind == "fill");
    assert!(last_fill < first_glyphs, "{kinds:?}");
}

/// A custom highlight of text inside a translucent inline element paints in
/// that element's group, below its text.
#[test]
fn custom_highlight_in_a_translucent_inline_element_paints_in_its_group() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block"));
    let head = doc.append_element(Some(html), "head", None::<&str>);
    let style = doc.append_element(Some(head), "style", None::<&str>);
    doc.append_text(
        style,
        "::highlight(sample) { background-color: rgb(0, 255, 255); }",
    );
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let paragraph = doc.append_element(Some(body), "p", Some("display:block"));
    doc.append_text(paragraph, "a");
    let span = doc.append_element(Some(paragraph), "span", Some("display:inline;opacity:.5"));
    let text = doc.append_text(span, "b!");
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");
    let mut scene = Scene::new();
    paint_single_page_with_origin_and_page_context_named_with_fixed_page_width_and_highlights(
        &mut scene,
        &doc,
        &cr,
        PageBox::A4,
        0.0,
        0,
        1,
        false,
        None,
        None,
        PageBox::A4.width,
        &[TextHighlightRange {
            name: "sample".to_owned(),
            node: text,
            start_byte: 1,
            end_byte: 2,
        }],
    )
    .expect("paint succeeds");
    assert_eq!(
        command_kinds(&scene),
        ["fill", "glyphs 1", "push 0.5", "fill", "glyphs 2", "pop"]
    );
}

/// A translucent `::first-line` composites the paint of the first line as
/// one group, after the paragraph's other lines.
#[test]
fn translucent_first_line_is_one_group() {
    let scene = painted_html_with_ahem(
        br#"<html><head><style>p{font:10px/10px Ahem} p::first-line{opacity:.5}</style></head><body><p>First<br>Second</p></body></html>"#,
    );
    assert_eq!(
        command_kinds(&scene),
        ["fill", "glyphs 6", "push 0.5", "glyphs 5", "pop"]
    );
}

/// The `::first-line` box splits the inline elements on its line: their
/// first-line part is a group of its own inside the line's group, which
/// comes first in tree order.
#[test]
fn first_line_splits_the_groups_of_inline_elements() {
    let scene = painted_html(
        br#"<html><head><style>p::first-line{opacity:.5}</style></head><body><p>A<span style="opacity:.25;background:red">B<br>C</span>D</p></body></html>"#,
    );
    assert_eq!(
        command_kinds(&scene),
        [
            "fill",
            "glyphs 1",
            "push 0.5",
            "glyphs 1",
            "push 0.25",
            "fill",
            "clip",
            "pop",
            "glyphs 1",
            "pop",
            "pop",
            "push 0.25",
            "fill",
            "clip",
            "pop",
            "glyphs 1",
            "pop"
        ]
    );
}

/// The first line of a paragraph is also the first formatted line of the
/// blocks it starts, whose `::first-line` boxes nest around it; a block
/// after other content of its parent starts no line of the parent's.
#[test]
fn first_line_of_ancestor_blocks() {
    let nested = painted_html(
        br#"<html><head><style>div::first-line{opacity:.5} p::first-line{opacity:.5}</style></head><body><div><p>A<br>B</p></div></body></html>"#,
    );
    assert_eq!(
        command_kinds(&nested),
        ["fill", "glyphs 1", "push 0.25", "glyphs 1", "pop"]
    );
    let after_text = painted_html(
        br#"<html><head><style>div::first-line{opacity:.5}</style></head><body><div>A<p>BB</p></div></body></html>"#,
    );
    assert_eq!(
        command_kinds(&after_text),
        ["fill", "push 0.5", "glyphs 1", "pop", "glyphs 2"]
    );
    let after_block = painted_html(
        br#"<html><head><style>div::first-line{opacity:.5}</style></head><body><div><p>A</p>BB</div></body></html>"#,
    );
    assert_eq!(
        command_kinds(&after_block),
        ["fill", "glyphs 2", "push 0.5", "glyphs 1", "pop"]
    );
}

/// The solid fills of `scene` with their bounding boxes, in paint order, as
/// ([red, green, blue, alpha], [left, top, right, bottom]); the page's own
/// fill is left out.
fn solid_fills(scene: &Scene) -> Vec<([u8; 4], [f64; 4])> {
    use kurbo::Shape;
    scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::Fill(fill) => {
                let anyrender::Paint::Solid(color) = &fill.brush else {
                    return None;
                };
                let bounds = fill.shape.bounding_box();
                Some((
                    color.to_rgba8().to_u8_array(),
                    [bounds.x0, bounds.y0, bounds.x1, bounds.y1],
                ))
            }
            _ => None,
        })
        .skip(1)
        .collect()
}

/// The fills of the page `html` paints, with the Ahem font and no body
/// margin; the glyphs are transparent, so only boxes show.
fn first_line_fills(css: &str, body: &str) -> Vec<([u8; 4], [f64; 4])> {
    let html = format!(
        "<html><head><style>body{{margin:0}}p,div,section{{margin:0;width:100px;font:10px/10px Ahem;color:transparent}}{css}</style></head><body>{body}</body></html>"
    );
    solid_fills(&painted_html_with_ahem(html.as_bytes()))
}

const FIRST_LINE_RED: [u8; 4] = [255, 0, 0, 255];

/// A `::first-line` background covers the content of the first line as an
/// inline box around it would, as Chromium draws it (CSS Pseudo 4 §2.1.2):
/// the content area of the line's font along the block axis, and the text
/// along the inline axis without the space that hangs at the line end.
#[test]
fn first_line_background_covers_the_content_of_the_first_line() {
    let red = "p::first-line{background:rgb(255,0,0)}";
    // (css, body, the box of the red fill)
    let cases: [(&str, &str, [f64; 4]); 15] = [
        ("", "<p>XXXX XXXX XXXX</p>", [0.0, 0.0, 90.0, 10.0]),
        // The content area, not the line box.
        (
            "p{line-height:20px}",
            "<p>XXXX XXXX XXXX</p>",
            [0.0, 5.0, 90.0, 15.0],
        ),
        // The font of the `::first-line`, centered on the line.
        (
            "p::first-line{font-size:20px}",
            "<p>XX XXXX XXXX</p>",
            [0.0, -5.0, 40.0, 15.0],
        ),
        (
            "p{text-align:center}",
            "<p>XXXX XXXX XXXX</p>",
            [5.0, 0.0, 95.0, 10.0],
        ),
        (
            "p{text-indent:20px}",
            "<p>XXXX XXXX XXXX</p>",
            [20.0, 0.0, 60.0, 10.0],
        ),
        ("", "<p>XX<br>XXXX</p>", [0.0, 0.0, 20.0, 10.0]),
        (
            "p{padding:5px 7px}",
            "<p>XXXX XXXX XXXX</p>",
            [7.0, 5.0, 97.0, 15.0],
        ),
        // The hanging space is at the other end of a right-to-left line.
        (
            "p{direction:rtl}",
            "<p>XXXX XXXX XXXX</p>",
            [10.0, 0.0, 100.0, 10.0],
        ),
        // The font's content area sits on the baseline, under an inline
        // block that is taller than the line.
        (
            "",
            "<p>X<i style=\"display:inline-block;width:10px;height:30px\"></i>X XXXX XXXX</p>",
            [0.0, 22.0, 80.0, 32.0],
        ),
        (
            "p{width:auto;height:100px;writing-mode:vertical-rl}",
            "<p>XXXX XXXX XXXX</p>",
            [10.0, 0.0, 20.0, 90.0],
        ),
        (
            "p{width:auto;height:100px;writing-mode:vertical-lr}",
            "<p>XXXX XXXX XXXX</p>",
            [0.0, 0.0, 10.0, 90.0],
        ),
        // The padding of an inline element at either end is inside the box,
        // even when nothing else is.
        (
            "",
            "<p><span style=\"padding:0 10px\">XX</span></p>",
            [0.0, 0.0, 40.0, 10.0],
        ),
        (
            "",
            "<p>X<span style=\"padding:0 10px\">XX</span></p>",
            [0.0, 0.0, 50.0, 10.0],
        ),
        (
            "",
            "<p><span style=\"padding:0 10px\"></span></p>",
            [0.0, 0.0, 20.0, 10.0],
        ),
        (
            "",
            "<p><span style=\"padding:0 10px\"></span>XX</p>",
            [0.0, 0.0, 40.0, 10.0],
        ),
    ];
    for (css, body, expected) in cases {
        let fills = first_line_fills(&format!("{red}{css}"), body);
        assert_eq!(fills, [(FIRST_LINE_RED, expected)], "{css} {body}");
    }
}

/// The margins of the inline elements at the ends of the first line are
/// inside its box, as in Chromium: the box runs from the margin edge of what
/// starts the line to the margin edge of what ends it.
#[test]
fn first_line_background_covers_the_margins_of_the_inline_elements_at_its_ends() {
    let red = "p::first-line{background:rgb(255,0,0)}";
    let vertical = "p{width:auto;height:100px;writing-mode:vertical-rl}";
    // (css, body, the box of the red fill)
    let cases: [(&str, &str, [f64; 4]); 24] = [
        (
            "",
            "<p><span style=\"margin:0 7px\">XX</span>XX</p>",
            [0.0, 0.0, 54.0, 10.0],
        ),
        (
            "",
            "<p>XX<span style=\"margin:0 7px\">XX</span></p>",
            [0.0, 0.0, 54.0, 10.0],
        ),
        // The margins of nested elements add up at both ends.
        (
            "",
            "<p><span style=\"margin:0 3px\"><span style=\"margin:0 5px\">XX</span></span>XX<span style=\"margin-right:4px\"><b style=\"margin-right:6px\">X</b></span></p>",
            [0.0, 0.0, 76.0, 10.0],
        ),
        // A negative margin pulls the end of the box in, past the glyphs.
        (
            "",
            "<p><span style=\"margin:0 -3px\">XX</span>XX<span style=\"margin-right:-4px\">X</span></p>",
            [0.0, 0.0, 40.0, 10.0],
        ),
        (
            "",
            "<p><span style=\"margin-left:5px\"><span style=\"margin-left:-3px\">XX</span></span>XX</p>",
            [0.0, 0.0, 42.0, 10.0],
        ),
        // A percentage refers to the width of the paragraph.
        (
            "",
            "<p><span style=\"margin-left:10%\">XX</span>XX</p>",
            [0.0, 0.0, 50.0, 10.0],
        ),
        (
            "",
            "<p><span style=\"margin:0 7px;padding:0 2px;border:solid transparent;border-width:0 1px\">XX</span>XX</p>",
            [0.0, 0.0, 60.0, 10.0],
        ),
        // Only the start edge of an element that goes on is on the line.
        (
            "",
            "<p><span style=\"margin:0 7px\">XX XX XX XX XX XX</span></p>",
            [0.0, 0.0, 87.0, 10.0],
        ),
        (
            "",
            "<p><span style=\"margin:0 7px\"><i style=\"display:inline-block;width:10px;height:10px\"></i></span>XX</p>",
            [0.0, 2.0, 44.0, 12.0],
        ),
        (
            "p{direction:rtl}",
            "<p><span style=\"margin:0 7px 0 2px\">XX</span>XX</p>",
            [51.0, 0.0, 100.0, 10.0],
        ),
        // A right-to-left element has its start margin on the right.
        (
            "",
            "<p><span dir=rtl style=\"margin:0 7px 0 2px\">XX</span>XX</p>",
            [0.0, 0.0, 49.0, 10.0],
        ),
        (
            "",
            "<p>XX<span dir=rtl style=\"margin:0 7px 0 2px\">XX</span></p>",
            [0.0, 0.0, 49.0, 10.0],
        ),
        (
            vertical,
            "<p><span style=\"margin:7px 0 2px\">XX</span>XX</p>",
            [0.0, 0.0, 10.0, 49.0],
        ),
        (
            "p{width:auto;height:100px;writing-mode:vertical-lr}",
            "<p>XX<span style=\"margin:7px 0 2px\">XX</span></p>",
            [0.0, 0.0, 10.0, 49.0],
        ),
        // Text after an element whose negative margin takes back its padding
        // is outside the element.
        (
            "",
            "<p><span style=\"padding-right:30px;margin-right:-30px\">XX</span>YY</p>",
            [0.0, 0.0, 40.0, 10.0],
        ),
        // Text an element's negative margin overlaps is still outside it.
        (
            "",
            "<p>XX<span style=\"margin-left:-20px\">YY</span></p>",
            [0.0, 0.0, 20.0, 10.0],
        ),
        (
            "",
            "<p>XX<span style=\"margin-left:-20px\">YY</span>XX</p>",
            [0.0, 0.0, 40.0, 10.0],
        ),
        // A space hanging in an element at the end of the line is outside the
        // box, which still ends at the element's margin edge.
        (
            "",
            "<p>XX<span style=\"margin-left:-20px;margin-right:-10px\">YY </span>XXXXXXXXXX</p>",
            [0.0, 0.0, 10.0, 10.0],
        ),
        (
            "",
            "<p>XX <span>YY </span>XXXXXXXXXX</p>",
            [0.0, 0.0, 50.0, 10.0],
        ),
        // Generated boxes, first letters and ruby containers have margins too.
        (
            "p::before{content:\"XX\";margin:0 7px}",
            "<p>XX</p>",
            [0.0, 0.0, 54.0, 10.0],
        ),
        (
            "p::first-letter{margin:0 7px}",
            "<p>XX</p>",
            [0.0, 0.0, 34.0, 10.0],
        ),
        (
            "",
            "<p><ruby style=\"margin:0 7px\">XX<rt>X</rt></ruby>XX</p>",
            [0.0, 5.0, 54.0, 15.0],
        ),
        // An inside marker has no margins of its own on the line.
        (
            "p{display:list-item;list-style:inside \"X\";margin-left:40px}",
            "<p>XX</p>",
            [40.0, 0.0, 70.0, 10.0],
        ),
        (
            "p{display:list-item;list-style:inside square;margin-left:40px}",
            "<p>XX</p>",
            [40.0, 0.0, 74.0, 10.0],
        ),
    ];
    for (css, body, expected) in cases {
        let fills = first_line_fills(&format!("{red}{css}"), body);
        assert_eq!(fills, [(FIRST_LINE_RED, expected)], "{css} {body}");
    }
}

/// An inside `disc`, `circle` or `square` marker is as wide as Chromium's:
/// a bullet of `(ascent * 2 / 3 + 1) / 2` px with 1px before it and one font
/// size after it, whatever the advance of its glyph. The first line's
/// background shows where the text after it ends.
#[test]
fn inside_symbol_markers_are_as_wide_as_chromiums() {
    // (list-style-type, font size, the end of the text after the marker),
    // measured in Chromium with Ahem, whose ascent is 0.8em.
    let cases = [
        ("disc", 10.0, 34.0),
        ("circle", 10.0, 34.0),
        ("square", 10.0, 34.0),
        ("disc", 20.0, 66.0),
        ("square", 33.0, 109.0),
    ];
    for (style, size, end) in cases {
        for rtl in [false, true] {
            let css = format!(
                "p{{width:200px;font-size:{size}px;line-height:1;display:list-item;list-style:inside {style}{}}}p::first-line{{background:rgb(255,0,0)}}",
                if rtl { ";direction:rtl" } else { "" }
            );
            let fills = first_line_fills(&css, "<p>XX</p>");
            let [(color, [x0, _, x1, _])] = fills[..] else {
                panic!("{css}: {fills:?}");
            };
            assert_eq!(color, FIRST_LINE_RED, "{css}");
            let expected = if rtl {
                [200.0 - end, 200.0]
            } else {
                [0.0, end]
            };
            assert_eq!([x0, x1], expected, "{css}");
        }
    }
}

/// A first line with no content has nothing to cover.
#[test]
fn first_line_background_skips_an_empty_first_line() {
    let fills = first_line_fills("p::first-line{background:rgb(255,0,0)}", "<p><br>XX</p>");
    assert_eq!(fills, []);
}

/// The background is only on the first line, and each paragraph has one.
#[test]
fn first_line_background_is_on_the_first_line_of_each_block() {
    let fills = first_line_fills(
        "p::first-line{background:rgb(255,0,0)}",
        "<p>XXXX XXXX XXXX</p><p style=\"margin-top:10px\">XX</p>",
    );
    assert_eq!(
        fills,
        [
            (FIRST_LINE_RED, [0.0, 0.0, 90.0, 10.0]),
            (FIRST_LINE_RED, [0.0, 30.0, 20.0, 40.0]),
        ]
    );
}

/// The `::first-line` is an inline box around the line, so the boxes of the
/// inline elements on it paint above its background.
#[test]
fn first_line_background_is_below_inline_boxes() {
    let fills = first_line_fills(
        "p::first-line{background:rgb(255,0,0)}span{background:rgb(0,0,255)}",
        "<p>X<span>XX</span>X XXXX XXXX</p>",
    );
    assert_eq!(
        fills,
        [
            (FIRST_LINE_RED, [0.0, 0.0, 90.0, 10.0]),
            ([0, 0, 255, 255], [10.0, 0.0, 30.0, 10.0]),
        ]
    );
}

/// The `::first-line` of the innermost block that has one paints alone, as in
/// Chromium: it shadows the backgrounds of the blocks around it, even when it
/// sets none itself.
#[test]
fn nested_first_lines_paint_only_the_innermost_background() {
    let translucent_red = ([255, 0, 0, 128], [0.0, 0.0, 90.0, 10.0]);
    let translucent_blue = ([0, 0, 255, 128], [0.0, 0.0, 90.0, 10.0]);
    let translucent_green = ([0, 255, 0, 128], [0.0, 0.0, 90.0, 10.0]);
    let outer = "div::first-line{background:rgba(255,0,0,.5)}";
    for (css, body, expected) in [
        (
            outer,
            "<div><p>XXXX XXXX XXXX</p></div>",
            vec![translucent_red],
        ),
        (
            "div::first-line{background:rgba(255,0,0,.5)}p::first-line{background:rgba(0,0,255,.5)}",
            "<div><p>XXXX XXXX XXXX</p></div>",
            vec![translucent_blue],
        ),
        (
            "div::first-line{background:rgba(255,0,0,.5)}p::first-line{color:transparent}",
            "<div><p>XXXX XXXX XXXX</p></div>",
            vec![],
        ),
        (
            "div::first-line{background:rgba(255,0,0,.5)}section::first-line{background:rgba(0,255,0,.5)}",
            "<div><section><p>XXXX XXXX XXXX</p></section></div>",
            vec![translucent_green],
        ),
    ] {
        assert_eq!(first_line_fills(css, body), expected, "{css}");
    }
}

/// A translucent `::first-line` composites its background with the rest of
/// its first line.
#[test]
fn translucent_first_line_holds_its_background() {
    let scene = painted_html_with_ahem(
        br#"<html><head><style>body{margin:0}p{width:100px;font:10px/10px Ahem} p::first-line{opacity:.5;background:red}</style></head><body><p>XXXX XXXX XXXX</p></body></html>"#,
    );
    assert_eq!(
        command_kinds(&scene),
        ["fill", "glyphs 4", "push 0.5", "fill", "glyphs 10", "pop"]
    );
}

/// The box of a translucent `::first-line` is a stacking context: its
/// background is below what is inside it, a positioned inline element with a
/// negative `z-index` included. The box of an opaque one is not, and its
/// background paints over that element, as Chromium draws it.
#[test]
fn translucent_first_line_background_is_below_negative_children() {
    let blue = ([0, 0, 255, 255], [0.0, 0.0, 20.0, 10.0]);
    let red = (FIRST_LINE_RED, [0.0, 0.0, 70.0, 10.0]);
    let span = "span{position:relative;z-index:-1;background:rgb(0,0,255)}";
    let body = "<p><span>XX</span> XXXX XXXX</p>";
    assert_eq!(
        first_line_fills(
            &format!("p::first-line{{opacity:.5;background:rgb(255,0,0)}}{span}"),
            body
        ),
        [red, blue]
    );
    assert_eq!(
        first_line_fills(
            &format!("p::first-line{{background:rgb(255,0,0)}}{span}"),
            body
        ),
        [blue, red]
    );
}

/// An image background is laid out over the box of the first line.
#[test]
fn first_line_gradient_fills_the_box_of_the_first_line() {
    use kurbo::Shape;
    let scene = painted_html_with_ahem(
        br#"<html><head><style>body{margin:0}p{width:100px;font:10px/10px Ahem;color:transparent} p::first-line{background:linear-gradient(red,blue)}</style></head><body><p>XXXX XXXX XXXX</p></body></html>"#,
    );
    let gradients: Vec<[f64; 4]> = scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::Fill(fill) if !matches!(fill.brush, anyrender::Paint::Solid(_)) => {
                let bounds = fill.shape.bounding_box();
                Some([bounds.x0, bounds.y0, bounds.x1, bounds.y1])
            }
            _ => None,
        })
        .collect();
    assert_eq!(gradients, [[0.0, 0.0, 90.0, 10.0]]);
}

/// The fragments of a `::first-letter` composite with the opacity of the
/// style they retain for the text they wrap; one resolving it to 1 is no
/// group, even when the pseudo-element's own opacity is below one.
#[test]
fn first_letter_fragments_composite_with_their_retained_opacity() {
    let painted = |css: &str| {
        let html = format!(
            "<html><head><style>p{{--o:.5}}{css}p::first-letter{{background:red;opacity:var(--o)}}</style></head>\
             <body><p><span id=a>'</span><span id=b>AB</span></p></body></html>"
        );
        command_kinds(&painted_html(html.as_bytes()))
    };
    assert_eq!(
        painted("#a{--o:0}#b{--o:1}"),
        [
            "fill", "fill", "clip", "pop", "glyphs 1", "glyphs 1", "push 0", "fill", "clip", "pop",
            "glyphs 1", "pop"
        ]
    );
    assert_eq!(
        painted("#a{--o:.25}#b{--o:.75}"),
        [
            "fill",
            "glyphs 1",
            "push 0.25",
            "fill",
            "clip",
            "pop",
            "glyphs 1",
            "pop",
            "push 0.75",
            "fill",
            "clip",
            "pop",
            "glyphs 1",
            "pop"
        ]
    );
}

#[test]
fn paint_with_images_skips_the_content_of_a_singular_root() {
    let mut doc = Document::new();
    let html = doc.append_element(Some(0), "html", Some("display:block; transform: scale(0)"));
    let body = doc.append_element(Some(html), "body", Some("display:block"));
    let img = doc.append_element(Some(body), "img", Some("width:10px;height:10px"));
    doc.set_element_attributes(img, vec![("src".into(), "file:///x.png".into())]);
    let rules = build_rule_tree(&doc);
    let cr = cascade(&doc, &rules).expect("cascade Ok");
    layout_single_page(&mut doc, &cr, PageBox::A4).expect("layout Ok");
    struct RedPixel;
    impl raikiri_traits::ImagePixelSource for RedPixel {
        fn get_decoded(
            &self,
            _: &url::Url,
        ) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
            Some(std::sync::Arc::new(raikiri_traits::DecodedImage::new(
                1,
                1,
                vec![255, 0, 0, 255],
            )))
        }
    }
    let pixel_source = RedPixel;
    let mut scene = Scene::new();
    paint_single_page_with_images(&mut scene, &doc, &cr, PageBox::A4, &pixel_source)
        .expect("paint succeeds");
    // Only the paper is painted: the image is in the root's content.
    assert!(!scene.commands.iter().any(|cmd| matches!(
        cmd,
        RenderCommand::Fill(f) if matches!(f.brush, anyrender::types::Paint::Image(_))
    )));
}

/// An atomic `::before` with a singular transform paints none of its box
/// and text (CSS Transforms 1 §5), and the rest of the paragraph stays.
#[test]
fn singularly_transformed_before_paints_nothing() {
    use raikiri_html::{ParseOptions, parse};

    let html = br#"<html><head><style>p::before{content:'X';display:inline-block;background:red;transform:scale(0)}</style></head><body><p>abc</p></body></html>"#;
    let options = ParseOptions::new();
    let uncascaded = parse(&html[..], &options).expect("HTML parse succeeds");
    let cascade = raikiri_html::build_cascaded(&uncascaded).expect("the cascade succeeds");
    let mut doc = uncascaded.dom;
    layout_single_page(&mut doc, &cascade, PageBox::A4).expect("layout succeeds");
    let mut scene = Scene::new();
    paint_single_page(&mut scene, &doc, &cascade, PageBox::A4).expect("paint succeeds");

    let glyphs: Vec<usize> = scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::GlyphRun(run) => Some(run.glyphs.len()),
            _ => None,
        })
        .collect();
    assert_eq!(glyphs, [3]);
    assert!(!scene.commands.iter().any(|command| matches!(
        command,
        RenderCommand::Fill(fill) if fill.brush == anyrender::Paint::Solid(peniko::color::AlphaColor::from_rgb8(255, 0, 0))
    )));
}

/// The page bounds of the solid fills of `rgb` in `scene`.
fn solid_fill_bounds(scene: &Scene, rgb: (u8, u8, u8)) -> Vec<kurbo::Rect> {
    let color = anyrender::Paint::Solid(peniko::color::AlphaColor::from_rgb8(rgb.0, rgb.1, rgb.2));
    scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::Fill(fill) if fill.brush == color => Some(kurbo::Shape::bounding_box(
                &(fill.transform * fill.shape.clone()),
            )),
            _ => None,
        })
        .collect()
}

/// The part of each solid fill of `rgb` that its enclosing clips leave
/// visible, with the fill itself beside it.
fn visible_fill_bounds(scene: &Scene, rgb: (u8, u8, u8)) -> Vec<(kurbo::Rect, kurbo::Rect)> {
    let color = anyrender::Paint::Solid(peniko::color::AlphaColor::from_rgb8(rgb.0, rgb.1, rgb.2));
    let mut clips: Vec<kurbo::Rect> = Vec::new();
    let mut fills = Vec::new();
    for command in &scene.commands {
        match command {
            RenderCommand::PushClipLayer(clip) => clips.push(kurbo::Shape::bounding_box(
                &(clip.transform * clip.clip.clone()),
            )),
            RenderCommand::PushLayer(layer) => clips.push(kurbo::Shape::bounding_box(
                &(layer.transform * layer.clip.clone()),
            )),
            RenderCommand::PopLayer => {
                clips.pop();
            }
            RenderCommand::Fill(fill) if fill.brush == color => {
                let bounds = kurbo::Shape::bounding_box(&(fill.transform * fill.shape.clone()));
                let visible = clips
                    .iter()
                    .fold(bounds, |visible, clip| visible.intersect(*clip));
                fills.push((visible, bounds));
            }
            _ => {}
        }
    }
    fills
}

/// The columns cut a grid or a table in them off at the bottom, not at the
/// sides or at the top, so its outline and what overflows it show there.
#[test]
fn the_outline_of_a_grid_or_a_table_in_columns_is_not_cut_by_them() {
    for (child, outline) in [
        (
            r#"<div style="column-span:all;display:grid">spanner</div>"#,
            "outline:3px solid blue",
        ),
        (
            r#"<table style="column-span:all"><tr><td>spanner</td></tr></table>"#,
            "outline:3px solid blue",
        ),
        (
            r#"<div style="display:grid">in a column</div>"#,
            "outline:3px solid blue;outline-offset:2px",
        ),
    ] {
        let html = format!(
            "<html><head><style>body{{margin:10px}} article{{column-count:3;width:400px}} article>:nth-child(2){{{outline}}}</style></head><body><article><div>block1</div>{child}<div>block2</div></article></body></html>"
        );
        let scene = painted_html(html.as_bytes());
        let fills = visible_fill_bounds(&scene, (0, 0, 255));
        assert_eq!(fills.len(), 4, "{child}: {fills:?}");
        // The clip of a table is as wide as its wrapper box, which can be a
        // fraction of a pixel narrower than the grid box its outline follows.
        for (visible, bounds) in fills {
            assert!(
                (visible.x0 - bounds.x0).abs() < 0.5
                    && (visible.y0 - bounds.y0).abs() < 0.5
                    && (visible.x1 - bounds.x1).abs() < 0.5
                    && (visible.y1 - bounds.y1).abs() < 0.5,
                "{child}: {visible:?} of {bounds:?}"
            );
        }
    }
}

/// A grid in columns without an outline paints its background whole.
#[test]
fn a_grid_in_columns_without_an_outline_paints_its_background_whole() {
    let scene = painted_html(
        br#"<html><head><style>body{margin:10px} article{column-count:3;width:400px} article>:nth-child(2){display:grid;background:blue}</style></head><body><article><div>block1</div><div>grid</div><div>block2</div></article></body></html>"#,
    );
    let fills = visible_fill_bounds(&scene, (0, 0, 255));
    assert_eq!(fills.len(), 1, "{fills:?}");
    assert_eq!(fills[0].0, fills[0].1);
}

/// A grid that the columns cut off at the bottom has no bottom edge for its
/// outline to follow.
#[test]
fn a_grid_cut_off_by_the_columns_loses_its_bottom_outline() {
    let scene = painted_html(
        br#"<html><head><style>body{margin:10px} article{column-count:3;width:400px;height:20px} article>div{display:grid;height:50px;outline:3px solid blue}</style></head><body><article><div>grid</div></article></body></html>"#,
    );
    let mut fills = visible_fill_bounds(&scene, (0, 0, 255));
    fills.sort_by(|a, b| a.1.y0.total_cmp(&b.1.y0));
    assert_eq!(fills.len(), 4, "{fills:?}");
    let (top, bottom) = (fills[0], fills[3]);
    assert_eq!(top.0, top.1, "{fills:?}");
    assert!(bottom.0.height() == 0.0, "{fills:?}");
}

/// A grid that layout breaks into column pieces is drawn in each of them,
/// not cut off at the bottom of the first column.
#[test]
fn a_grid_broken_into_column_pieces_is_drawn_in_each_column() {
    let scene = painted_html(
        br#"<html><head><style>body{margin:0} article{columns:2;column-gap:0;width:100px;height:100px}</style></head><body><article><div style="display:grid;height:200px;background:#00f"></div></article></body></html>"#,
    );
    let mut fills = visible_fill_bounds(&scene, (0, 0, 255));
    fills.sort_by(|a, b| a.0.x0.total_cmp(&b.0.x0));
    assert_eq!(fills.len(), 2, "{fills:?}");
    for (fill, x) in fills.iter().zip([0.0, 50.0]) {
        assert_eq!(
            (fill.0.x0, fill.0.y0, fill.0.width(), fill.0.height()),
            (x, 0.0, 50.0, 100.0),
            "{fills:?}"
        );
    }
}

/// A table whose cells hold no lines, which layout breaks into column
/// pieces, is drawn in each of them, caption, rows and all, not cut off at
/// the bottom of the first column.
#[test]
fn a_table_broken_into_column_pieces_is_drawn_in_each_column() {
    let scene = painted_html(
        br#"<html><head><style>body{margin:0} article{columns:2;column-gap:0;width:100px;height:100px} table{border-spacing:0;width:100%}</style></head><body><article><table><caption style="height:30px;background:#0f0"></caption><tr style="height:170px"><td style="background:#00f"></td></tr></table></article></body></html>"#,
    );
    let caption = visible_fill_bounds(&scene, (0, 255, 0));
    assert_eq!(caption.len(), 1, "{caption:?}");
    assert_eq!(
        (
            caption[0].0.x0,
            caption[0].0.y0,
            caption[0].0.width(),
            caption[0].0.height()
        ),
        (0.0, 0.0, 50.0, 30.0),
        "{caption:?}"
    );
    let mut rows = visible_fill_bounds(&scene, (0, 0, 255));
    rows.sort_by(|a, b| a.0.x0.total_cmp(&b.0.x0));
    assert_eq!(rows.len(), 2, "{rows:?}");
    for (row, (x, y, height)) in rows.iter().zip([(0.0, 30.0, 70.0), (50.0, 0.0, 100.0)]) {
        assert_eq!(
            (row.0.x0, row.0.y0, row.0.width(), row.0.height()),
            (x, y, 50.0, height),
            "{rows:?}"
        );
    }
}

/// A caption below the rows of a table broken into column pieces continues
/// where the rows end, in the column the break puts it in.
#[test]
fn a_caption_below_a_table_broken_into_column_pieces_follows_its_rows() {
    let scene = painted_html(
        br#"<html><head><style>body{margin:0} article{columns:2;column-gap:0;width:100px;height:100px} table{border-spacing:0;width:100%}</style></head><body><article><table><caption style="caption-side:bottom;height:40px;background:#0f0"></caption><tr style="height:90px"><td style="background:#00f"></td></tr></table></article></body></html>"#,
    );
    let shown = |rgb| {
        let mut fills: Vec<_> = visible_fill_bounds(&scene, rgb)
            .into_iter()
            .filter(|fill| fill.0.height() > 0.0)
            .map(|fill| (fill.0.x0, fill.0.y0, fill.0.width(), fill.0.height()))
            .collect();
        fills.sort_by(|a, b| a.0.total_cmp(&b.0));
        fills
    };
    assert_eq!(shown((0, 255, 0)), [(50.0, 25.0, 50.0, 40.0)]);
    assert_eq!(
        shown((0, 0, 255)),
        [(0.0, 0.0, 50.0, 65.0), (50.0, 0.0, 50.0, 25.0)]
    );
}

/// What overflows a grid or a table in columns shows beside it and above it
/// whether the box has an outline or not (CSS Multi-column 1, section 8): the
/// columns cut the box off at the bottom only.
#[test]
fn what_overflows_a_grid_or_a_table_in_columns_shows_at_the_sides_and_at_the_top() {
    let green = "background:#0f0;height:20px";
    for (name, child) in [
        // Wider than the grid.
        (
            "sideways",
            r#"<div style="display:grid;width:10px;STYLE"><div style="width:20px;GREEN"></div></div>"#,
        ),
        // Above the box of the grid, and of the table.
        (
            "above the grid",
            r#"<div style="display:grid;STYLE"><div style="position:relative;top:-6px;GREEN"></div></div>"#,
        ),
        (
            "above the table",
            r#"<table style="STYLE"><tr><td style="padding:0"><div style="position:relative;top:-6px;width:20px;GREEN"></div></td></tr></table>"#,
        ),
    ] {
        for style in [
            "",
            "outline:3px solid blue",
            "column-span:all",
            "column-span:all;outline:3px solid blue",
        ] {
            let child = child.replace("STYLE", style).replace("GREEN", green);
            let html = format!(
                "<html><head><style>body{{margin:10px}} article{{column-count:3;width:400px}}</style></head><body><article><div>block1</div>{child}<div>block2</div></article></body></html>"
            );
            let scene = painted_html(html.as_bytes());
            let fills = visible_fill_bounds(&scene, (0, 255, 0));
            assert_eq!(fills.len(), 1, "{name} {style}: {fills:?}");
            assert_eq!(fills[0].0, fills[0].1, "{name} {style}: {fills:?}");
        }
    }
}

#[test]
fn absolute_box_paints_from_its_containing_block_through_static_wrappers() {
    use raikiri_html::{ParseOptions, parse};

    let html = br#"<html><head><style>@page{margin:0}body{margin:0}#cb{position:relative;left:40px;top:50px;width:200px;height:200px}#wrapper{margin-left:30px;margin-top:25px}#oof{position:absolute;left:10px;top:15px;width:20px;height:20px;background:red}</style></head><body><div id=cb><div id=wrapper><div id=oof></div></div></div></body></html>"#;
    let uncascaded = parse(&html[..], &ParseOptions::new()).expect("HTML parse succeeds");
    let cascade = raikiri_html::build_cascaded(&uncascaded).expect("cascade succeeds");
    let mut document = uncascaded.dom;
    layout_single_page(&mut document, &cascade, PageBox::A4).expect("layout succeeds");
    let oof = (0..document.node_count())
        .find(|&id| document.element_attribute(id, "id") == Some("oof"))
        .expect("absolute box exists");
    let origin = document
        .layout_origin_of(oof)
        .expect("absolute box has a layout origin");
    let mut scene = Scene::new();
    paint_single_page(&mut scene, &document, &cascade, PageBox::A4).expect("paint succeeds");
    let fills = solid_fill_bounds(&scene, (255, 0, 0));
    assert_eq!(fills.len(), 1);
    assert_eq!(
        (
            fills[0].x0,
            fills[0].y0,
            fills[0].width(),
            fills[0].height(),
        ),
        (f64::from(origin.x), f64::from(origin.y), 20.0, 20.0)
    );
}

/// An inline-block `::before` whose content generates nothing is still a
/// box of its own size, with its padding and border, ahead of the text.
#[test]
fn empty_inline_block_before_paints_its_box() {
    let scene = painted_html(
        br#"<html><head><style>body{margin:0} p{margin:0} p::before{content:'';display:inline-block;width:30px;height:40px;padding:1px;border:1px solid blue;background:red;margin-right:5px}</style></head><body><p>abc</p></body></html>"#,
    );
    let fills = solid_fill_bounds(&scene, (255, 0, 0));
    assert_eq!(fills.len(), 1, "{fills:?}");
    let fill = fills[0];
    assert!(
        (fill.width() - 34.0).abs() < 0.01 && (fill.height() - 44.0).abs() < 0.01,
        "{fill:?}"
    );
    assert!(fill.x0.abs() < 0.01, "{fill:?}");
    // The text follows the box and its margin.
    let text_x = scene
        .commands
        .iter()
        .find_map(|command| match command {
            RenderCommand::GlyphRun(run) => run
                .glyphs
                .first()
                .map(|glyph| (run.transform * kurbo::Point::new(f64::from(glyph.x), 0.0)).x),
            _ => None,
        })
        .expect("the text paints");
    assert!(text_x >= 38.99, "{text_x}");
}

/// A percentage width of an empty inline-block `::after` refers to the
/// paragraph's width, and `box-sizing: border-box` keeps its edges inside.
#[test]
fn empty_inline_block_after_resolves_a_percentage_width() {
    let scene = painted_html(
        br#"<html><head><style>p{width:200px} p::after{content:'';display:inline-block;width:50%;height:10px;padding:0 10px;box-sizing:border-box;background:red}</style></head><body><p>abc</p></body></html>"#,
    );
    let fills = solid_fill_bounds(&scene, (255, 0, 0));
    assert_eq!(fills.len(), 1, "{fills:?}");
    assert!((fills[0].width() - 100.0).abs() < 0.01, "{fills:?}");
}

/// A shrink-to-fit box holds the margin box of an empty inline-block
/// `::before`.
#[test]
fn empty_inline_block_before_sizes_a_shrink_to_fit_box() {
    let scene = painted_html(
        br#"<html><head><style>div{float:left;background:lime} div::before{content:'';display:inline-block;width:30px;height:10px;margin-left:5px;background:red}</style></head><body><div></div></body></html>"#,
    );
    let fills = solid_fill_bounds(&scene, (0, 255, 0));
    assert_eq!(fills.len(), 1, "{fills:?}");
    assert!((fills[0].width() - 35.0).abs() < 0.01, "{fills:?}");
}

/// In a vertical paragraph the box keeps its physical width and height.
#[test]
fn empty_inline_block_before_in_a_vertical_paragraph_keeps_its_physical_size() {
    let scene = painted_html(
        br#"<html><head><style>p{writing-mode:vertical-rl;height:200px} p::before{content:'';display:inline-block;width:30px;height:40px;margin-top:3px;background:red}</style></head><body><p>abc</p></body></html>"#,
    );
    let fills = solid_fill_bounds(&scene, (255, 0, 0));
    assert_eq!(fills.len(), 1, "{fills:?}");
    assert!(
        (fills[0].width() - 30.0).abs() < 0.01 && (fills[0].height() - 40.0).abs() < 0.01,
        "{fills:?}"
    );
}

/// A percentage height of an empty inline-block `::before` refers to the
/// paragraph's definite height, which is its inline size when vertical.
#[test]
fn empty_inline_block_before_resolves_a_percentage_height() {
    for (paragraph, expected) in [
        ("height:100px", 50.0),
        ("writing-mode:vertical-rl;height:200px", 100.0),
    ] {
        let html = format!(
            "<html><head><style>p{{{paragraph}}} p::before{{content:'';display:inline-block;width:10px;height:50%;background:red}}</style></head><body><p>abc</p></body></html>"
        );
        let scene = painted_html(html.as_bytes());
        let fills = solid_fill_bounds(&scene, (255, 0, 0));
        assert_eq!(fills.len(), 1, "{paragraph}: {fills:?}");
        assert!(
            (fills[0].height() - expected).abs() < 0.01,
            "{paragraph}: {fills:?}"
        );
    }
}

/// In a vertical paragraph a percentage width refers to the paragraph's
/// physical width, its block extent.
#[test]
fn empty_inline_block_before_in_a_vertical_paragraph_resolves_a_percentage_width() {
    let scene = painted_html(
        br#"<html><head><style>p{writing-mode:vertical-rl;width:200px;height:200px} p::before{content:'';display:inline-block;width:50%;height:10px;background:red}</style></head><body><p>abc</p></body></html>"#,
    );
    let fills = solid_fill_bounds(&scene, (255, 0, 0));
    assert_eq!(fills.len(), 1, "{fills:?}");
    assert!((fills[0].width() - 100.0).abs() < 0.01, "{fills:?}");
}

/// In a right-to-left paragraph the physical right margin of an empty
/// inline-block `::before` stays on its right, against the line's start.
#[test]
fn empty_inline_block_before_keeps_its_physical_margins_right_to_left() {
    let scene = painted_html(
        br#"<html><head><style>body{margin:0} p{margin:0;width:200px;direction:rtl} p::before{content:'';display:inline-block;width:10px;height:10px;margin-right:20px;background:red}</style></head><body><p>abc</p></body></html>"#,
    );
    let fills = solid_fill_bounds(&scene, (255, 0, 0));
    assert_eq!(fills.len(), 1, "{fills:?}");
    assert!((fills[0].x1 - 180.0).abs() < 0.01, "{fills:?}");
}

/// An empty inline-block `::before` keeps its paragraph in its columns.
#[test]
fn empty_inline_block_before_keeps_a_multicol_paragraph_in_columns() {
    let scene = painted_html(
        br#"<html><head><style>body{margin:0} p{margin:0;width:200px;columns:2;column-gap:0} p::before{content:'';display:inline-block;width:10px;height:10px;background:red}</style></head><body><p>a<br>b<br>c<br>d</p></body></html>"#,
    );
    let fills = solid_fill_bounds(&scene, (255, 0, 0));
    assert_eq!(fills.len(), 1, "{fills:?}");
    assert!(fills[0].x0.abs() < 0.01, "{fills:?}");
    let in_second_column = scene.commands.iter().any(|command| match command {
        RenderCommand::GlyphRun(run) => run.glyphs.first().is_some_and(|glyph| {
            (run.transform * kurbo::Point::new(f64::from(glyph.x), 0.0)).x >= 100.0
        }),
        _ => false,
    });
    assert!(in_second_column);
}

/// Each glyph run of `scene`, in paint order, with its first glyph's
/// position.
fn glyph_runs(scene: &Scene) -> Vec<(&anyrender::recording::GlyphRunCommand, (f64, f64))> {
    scene
        .commands
        .iter()
        .filter_map(|command| match command {
            RenderCommand::GlyphRun(run) => {
                let glyph = run.glyphs.first()?;
                let at = run.transform * kurbo::Point::new(f64::from(glyph.x), f64::from(glyph.y));
                Some((run, (at.x, at.y)))
            }
            _ => None,
        })
        .collect()
}

/// The text of a ruby's base, here inside an inline element, and of its
/// annotation takes the values of the `::first-line` on the first line, as
/// in Chromium, and the annotation's underline its color; on a later line
/// they keep their own.
#[test]
fn first_line_styles_reach_the_base_and_annotation_of_a_ruby() {
    use anyrender::types::Paint;
    let scene = painted_html_with_ahem(
        br#"<html><head><style>body{margin:0} p{margin:0;font:10px/30px Ahem;color:rgb(255,0,0)} rt{font-size:5px;text-decoration:underline} p::first-line{color:rgb(0,0,255)}</style></head><body><p><ruby><span>X</span><rt>Y</rt></ruby><br><ruby>Q<rt>R</rt></ruby></p></body></html>"#,
    );
    let colors: Vec<([u8; 4], bool)> = glyph_runs(&scene)
        .iter()
        .filter_map(|(run, (_, y))| match &run.brush {
            Paint::Solid(color) => Some((color.to_rgba8().to_u8_array(), *y < 30.0)),
            _ => None,
        })
        .collect();
    let (blue, red) = ([0, 0, 255, 255], [255, 0, 0, 255]);
    assert_eq!(
        colors,
        [(blue, true), (blue, true), (red, false), (red, false)]
    );
    let lines = |rgb| {
        solid_fill_bounds(&scene, rgb)
            .iter()
            .map(|rect| rect.y0 < 30.0)
            .collect::<Vec<_>>()
    };
    assert_eq!(lines((0, 0, 255)), [true]);
    assert_eq!(lines((255, 0, 0)), [false]);
}

/// The font size of a `::first-line` reaches the base of a ruby on the first
/// line and, through inheritance, its 50% annotation, as in Chromium: there
/// the base is 20px, 40px wide, and its annotation 10px; on the next line
/// they are 10px and 5px.
#[test]
fn first_line_font_size_reaches_the_base_and_annotation_of_a_ruby() {
    let scene = painted_html_with_ahem(
        br#"<html><head><style>body{margin:0} p{margin:0;font:10px/30px Ahem} p::first-line{font-size:20px}</style></head><body><p><ruby><rb>XX</rb><rt>YY</rt></ruby>Z<br><ruby><rb>QQ</rb><rt>RR</rt></ruby></p></body></html>"#,
    );
    let sizes: Vec<(f32, f64)> = glyph_runs(&scene)
        .iter()
        .map(|(run, (x, _))| (run.font_size, *x))
        .collect();
    assert_eq!(
        sizes,
        [
            (20.0, 0.0),
            (10.0, 5.0),
            (20.0, 40.0),
            (10.0, 0.0),
            (5.0, 2.5)
        ]
    );
}

/// The colors of the glyph runs of `<p>` laid out with `css` and holding
/// `body`, in paint order.
fn ruby_run_colors(css: &str, body: &str) -> Vec<[u8; 4]> {
    use anyrender::types::Paint;
    let html = format!(
        "<html><head><style>body{{margin:0}} p{{margin:0;font:10px/30px Ahem;color:rgb(255,0,0)}} rt{{font-size:5px}} p::first-line{{color:rgb(0,0,255)}} {css}</style></head><body><p>{body}</p></body></html>"
    );
    glyph_runs(&painted_html_with_ahem(html.as_bytes()))
        .iter()
        .filter_map(|(run, _)| match &run.brush {
            Paint::Solid(color) => Some(color.to_rgba8().to_u8_array()),
            _ => None,
        })
        .collect()
}

/// White space between the bases and between the annotations of a ruby on
/// the first line takes the `::first-line` values as the text around it
/// does; a ruby after a block `::before` whose line is the first line keeps
/// its own values. Both as in Chromium.
#[test]
fn first_line_styles_reach_ruby_white_space_but_not_past_a_block_before() {
    let (blue, red) = ([0, 0, 255, 255], [255, 0, 0, 255]);
    let colors = ruby_run_colors(
        "",
        "<ruby><rb>a</rb> <rb>b</rb><rt>x</rt> <rt>y</rt></ruby>",
    );
    assert!(
        !colors.is_empty() && colors.iter().all(|&color| color == blue),
        "{colors:?}"
    );
    let colors = ruby_run_colors(
        "p::before{content:'A';display:block}",
        "<ruby>X<rt>Y</rt></ruby>",
    );
    assert_eq!(colors, [blue, red, red]);
}

/// Floats paint below the inline content of the lines beside them (CSS 2.1
/// Appendix E steps 5 and 7), which overlaps them where a negative margin or
/// a float shape lets it in.
#[test]
fn an_inline_block_paints_over_the_float_it_overlaps() {
    let rgba = render_body(100, 60, |doc, body| {
        let div = doc.append_element(
            Some(body),
            "div",
            Some("display:block;width:100px;line-height:0"),
        );
        doc.append_element(
            Some(div),
            "div",
            Some("display:block;float:left;width:50px;height:50px;background:red"),
        );
        doc.append_element(
            Some(div),
            "span",
            Some("display:inline-block;width:50px;height:50px;margin-left:-50px;background:blue"),
        );
    });
    assert_eq!(rgb_at(&rgba, 100, 25, 25), [0, 0, 255]);
    assert_eq!(rgb_at(&rgba, 100, 75, 25), [255, 255, 255]);
}

#[test]
fn a_float_that_forms_a_stacking_context_paints_over_the_lines() {
    let rgba = render_body(100, 60, |doc, body| {
        let div = doc.append_element(
            Some(body),
            "div",
            Some("display:block;width:100px;line-height:0"),
        );
        doc.append_element(
            Some(div),
            "div",
            Some(
                "display:block;float:left;width:50px;height:50px;background:red;\
                 transform:translateX(0)",
            ),
        );
        doc.append_element(
            Some(div),
            "span",
            Some("display:inline-block;width:50px;height:50px;margin-left:-50px;background:blue"),
        );
    });
    assert_eq!(rgb_at(&rgba, 100, 25, 25), [255, 0, 0]);
}

#[test]
fn a_float_paints_over_the_blocks_of_a_paragraph_with_negative_content() {
    let rgba = render_body(100, 60, |doc, body| {
        let div = doc.append_element(
            Some(body),
            "div",
            Some("display:block;width:100px;line-height:0"),
        );
        doc.append_element(
            Some(div),
            "div",
            Some("display:block;float:left;width:50px;height:50px;background:red"),
        );
        doc.append_element(Some(div), "span", Some("position:relative;z-index:-1"));
        let span = doc.append_element(Some(div), "span", Some("display:inline"));
        doc.append_element(
            Some(span),
            "div",
            Some("display:block;height:50px;background:blue"),
        );
    });
    assert_eq!(rgb_at(&rgba, 100, 25, 25), [255, 0, 0]);
    assert_eq!(rgb_at(&rgba, 100, 75, 25), [0, 0, 255]);
}
